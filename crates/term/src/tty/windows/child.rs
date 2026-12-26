// Modified by the Rokan project; see UPSTREAM.md.
// A process stays signaled after exit, including exits before registration.
// Remove the one-shot wait before closing the owned process handle.
use std::io;
use std::num::NonZeroU32;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::Arc;

use polling::os::iocp::PollerIocpExt;
use polling::{Event, PollMode, Poller};
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessId, WaitForSingleObject};

use crate::tty::ChildEvent;

pub struct ChildExitWatcher {
    process: OwnedHandle,
    poller: Option<Arc<Poller>>,
}

impl ChildExitWatcher {
    pub fn new(process: OwnedHandle) -> Self {
        Self { process, poller: None }
    }

    pub fn register(&mut self, poller: &Arc<Poller>, event: Event) -> io::Result<()> {
        unsafe { poller.add_waitable(&self.process, event, PollMode::Oneshot)? };
        self.poller = Some(poller.clone());
        Ok(())
    }

    pub fn deregister(&mut self) -> io::Result<()> {
        if let Some(poller) = self.poller.take() {
            poller.remove_waitable(&self.process)?;
        }
        Ok(())
    }

    pub fn next_event(&self) -> Option<ChildEvent> {
        if unsafe { WaitForSingleObject(self.raw_handle(), 0) } != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 0;
        let ok = unsafe { GetExitCodeProcess(self.raw_handle(), &mut code) };
        Some(ChildEvent::Exited((ok != 0).then(|| ExitStatus::from_raw(code))))
    }

    pub fn raw_handle(&self) -> HANDLE {
        self.process.as_raw_handle()
    }

    pub fn pid(&self) -> Option<NonZeroU32> {
        NonZeroU32::new(unsafe { GetProcessId(self.raw_handle()) })
    }
}

impl Drop for ChildExitWatcher {
    fn drop(&mut self) {
        let _ = self.deregister();
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::AsHandle;
    use std::process::Command;
    use std::sync::Arc;
    use std::time::Duration;

    use super::super::PTY_CHILD_EVENT_TOKEN;
    use super::*;

    #[test]
    pub fn event_is_emitted_when_child_exits() {
        const WAIT_TIMEOUT: Duration = Duration::from_millis(200);

        let poller = Arc::new(Poller::new().unwrap());

        let mut child = Command::new("cmd.exe").spawn().unwrap();
        let mut child_exit_watcher = ChildExitWatcher::new(child.as_handle().try_clone_to_owned().unwrap());
        child_exit_watcher.register(&poller, Event::readable(PTY_CHILD_EVENT_TOKEN)).unwrap();

        child.kill().unwrap();

        // Poll for the event or fail with timeout if nothing has been sent.
        let mut events = polling::Events::new();
        poller.wait(&mut events, Some(WAIT_TIMEOUT)).unwrap();
        assert_eq!(events.iter().next().unwrap().key, PTY_CHILD_EVENT_TOKEN);
        // Verify that at least one `ChildEvent::Exited` was received.
        let expected_status = ExitStatus::from_raw(1);
        assert_eq!(child_exit_watcher.next_event(), Some(ChildEvent::Exited(Some(expected_status))));
    }
}
