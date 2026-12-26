//! The agent as a service. Windows starts it at boot and again after it failed.
//!
//! The control handler gets the Control that `main` keeps for the life of the process. It only notes that the service
//! is stopping and sets the stop event, and `main` does the rest. Once the end was reported nothing is reported after
//! it, else a late control would leave the service stopping for ever.
//!
//! The exit code of a start that failed says why: 1 the pipe's name is taken, 2 a folder is not the agent's, 3 anything
//! else. Any of them counts as a failure, so Windows tries again after 1 and 5 seconds and then every minute. The
//! service sets that up whenever it has started, and an installation takes it back while it works. That needs a handle
//! with SERVICE_CHANGE_CONFIG and SERVICE_START.
//!
//! Standard error is agent.log from the start on, and starts over when it is larger than 1 MiB. It is only appended to,
//! since an installer that an upgrade started writes there too. The handle stays open until the process ends, as the
//! standard handle needs.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, IntoRawHandle};
use std::process::ExitCode;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{FILE_APPEND_DATA, FILE_FLAG_OPEN_REPARSE_POINT};
use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
use windows_sys::Win32::System::Services::*;
use windows_sys::core::PWSTR;

use super::install::Fault;
use super::pipe::Event;
use super::services::Handle;
use super::{Layout, folders, install, serve, wide};
use crate::{LOG_LIMIT, log};

const START_WAIT: u32 = 15_000;
const STOP_WAIT: u32 = 30_000;
pub(super) const PIPE_TAKEN: u32 = 1;

static LAYOUT: OnceLock<Layout> = OnceLock::new();

struct Control {
    stop: Arc<Event>,
    status: Mutex<Status>,
}

struct Status {
    handle: usize,
    ended: bool,
}

impl Control {
    fn report(&self, state: SERVICE_STATUS_CURRENT_STATE, wait: u32, code: u32) {
        let mut status = crate::wire::lock(&self.status);
        if status.ended {
            return;
        }
        status.ended = state == SERVICE_STOPPED;
        let report = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: if code == 0 { NO_ERROR } else { ERROR_SERVICE_SPECIFIC_ERROR },
            dwServiceSpecificExitCode: code,
            dwCheckPoint: 0,
            dwWaitHint: wait,
        };
        unsafe { SetServiceStatus(status.handle as SERVICE_STATUS_HANDLE, &report) };
    }
}

pub(super) fn run(layout: Layout) -> ExitCode {
    let layout = LAYOUT.get_or_init(|| layout);
    let mut name = wide(&layout.name);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: null_mut(),
            lpServiceProc: None,
        },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } != 0 {
        return ExitCode::SUCCESS;
    }
    let error = io::Error::last_os_error();
    let result = if error.raw_os_error() == Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT as i32) {
        Event::new().map_err(Failure::Other).and_then(|stop| {
            folders::data(layout)
                .map_err(Failure::Folder)
                .and_then(|()| serve::run(layout, &Arc::new(stop), || {}))
        })
    } else {
        Err(Failure::Other(error))
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            failure.log();
            ExitCode::FAILURE
        }
    }
}

unsafe extern "system" fn main(_: u32, _: *mut PWSTR) {
    let (Some(layout), Ok(stop)) = (LAYOUT.get(), Event::new()) else { return };
    let control: &'static Control = Box::leak(Box::new(Control {
        stop: Arc::new(stop),
        status: Mutex::new(Status { handle: 0, ended: false }),
    }));
    {
        let mut status = crate::wire::lock(&control.status);
        let context = (&raw const *control).cast();
        status.handle = unsafe { RegisterServiceCtrlHandlerExW(wide(&layout.name).as_ptr(), Some(handler), context) } as usize;
    }
    control.report(SERVICE_START_PENDING, START_WAIT, 0);
    let result = folders::data(layout)
        .map_err(Failure::Folder)
        .and_then(|()| log_to_file(layout).map_err(Failure::Other))
        .and_then(|()| {
            serve::run(layout, &control.stop, || {
                control.report(SERVICE_RUNNING, 0, 0);
                if let Err(error) = install::started(layout) {
                    log(format_args!("rokan-agent: after the start: {error}"));
                }
            })
        });
    let code = result.map_or_else(
        |failure| {
            failure.log();
            failure.code()
        },
        |()| 0,
    );
    control.report(SERVICE_STOPPED, 0, code);
}

unsafe extern "system" fn handler(code: u32, _: u32, _: *mut c_void, context: *mut c_void) -> u32 {
    let control = unsafe { &*context.cast::<Control>() };
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            control.report(SERVICE_STOP_PENDING, STOP_WAIT, 0);
            control.stop.set();
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

pub(super) enum Failure {
    Pipe(io::Error),
    Folder(Fault),
    Other(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Other(error)
    }
}

impl Failure {
    fn code(&self) -> u32 {
        match self {
            Self::Pipe(_) => PIPE_TAKEN,
            Self::Folder(_) => 2,
            Self::Other(_) => 3,
        }
    }

    fn log(&self) {
        match self {
            Self::Pipe(error) => log(format_args!("rokan-agent: the pipe: {error}")),
            Self::Folder(fault) => log(format_args!("rokan-agent: the data folder: {}", fault.word())),
            Self::Other(error) => log(format_args!("rokan-agent: {error}")),
        }
    }
}

fn log_to_file(layout: &Layout) -> io::Result<()> {
    let path = layout.data.join("agent.log");
    let open = |access: u32| {
        File::options()
            .access_mode(access)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
    };
    let file = open(GENERIC_WRITE)?;
    if file.metadata()?.len() > LOG_LIMIT as u64 {
        file.set_len(0)?;
    }
    let file = open(FILE_APPEND_DATA)?;
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, file.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _ = file.into_raw_handle();
    Ok(())
}

pub(super) fn restart_after_failure(service: &Handle, restart: bool) -> io::Result<()> {
    let mut actions = [1_000, 5_000, 60_000].map(|delay| SC_ACTION {
        Type: SC_ACTION_RESTART,
        Delay: delay,
    });
    let failure = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: 86_400,
        lpRebootMsg: null_mut(),
        lpCommand: null_mut(),
        cActions: if restart { actions.len() as u32 } else { 0 },
        lpsaActions: actions.as_mut_ptr(),
    };
    let flag = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: i32::from(restart),
    };
    unsafe {
        if ChangeServiceConfig2W(service.raw(), SERVICE_CONFIG_FAILURE_ACTIONS, (&raw const failure).cast()) == 0
            || ChangeServiceConfig2W(service.raw(), SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, (&raw const flag).cast()) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
