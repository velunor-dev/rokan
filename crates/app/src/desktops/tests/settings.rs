//! Each test holds the calls to the host whose order matters. `asked` counts the readings of the settings of all hosts.

use super::*;
use crate::backend::BackendError;
use crate::backend::mock::{Gate, method};

const STOPPED: DesktopAccess = DesktopAccess {
    allowed: false,
    stopped_at: Some(1_765_000_000),
};

fn access(allowed: bool) -> DesktopAccess {
    DesktopAccess { allowed, stopped_at: None }
}

fn settings(preview: bool, access: DesktopAccess) -> Option<DesktopSettings> {
    Some(DesktopSettings {
        preview: Some(preview),
        access: Some(access),
        saving: false,
        error: None,
    })
}

impl Net {
    async fn open(&self, host: Option<Uuid>) {
        self.desktops.show_settings("window".into(), host.map(|host| host.to_string()));
        turn().await;
    }

    fn settings(&self, host: Uuid) -> Option<DesktopSettings> {
        self.desktops.settings(host.to_string())
    }

    fn allow_ai(&self, host: Uuid, on: bool) {
        self.desktops.allow_ai(host.to_string(), on);
    }

    fn calls(&self, op: &str) -> u32 {
        self.mock.count(op)
    }

    fn reads(&self) -> u32 {
        self.calls(method::DESKTOP_SETTINGS)
    }

    fn hold(&self, op: &'static str) -> Gate {
        self.mock.gate(op, self.calls(op) + 1)
    }

    fn fail(&self, op: &str) {
        self.mock.fail_next(op, BackendError::Unavailable);
    }
}

#[tokio::test(start_paused = true)]
async fn settings_are_read_only_while_they_are_shown() {
    let net = net().await;
    net.show(&[net.win]).await;
    wait(20_000).await;
    assert_eq!((net.reads(), net.settings(net.win)), (0, None));
    net.open(Some(net.win)).await;
    assert_eq!((net.reads(), net.settings(net.win)), (1, settings(true, access(false))));
    net.desktops.show_settings("second".into(), Some(net.win.to_string()));
    net.desktops.hide("overview".into());
    let told = net.told();
    wait(10_000).await;
    assert_eq!((net.reads(), net.told()), (3, told), "the same answer is not told again");
    net.open(None).await;
    wait(5000).await;
    assert_eq!(net.reads(), 4, "another window still shows it");
    net.desktops.show_settings("second".into(), None);
    wait(20_000).await;
    assert_eq!((net.reads(), net.settings(net.win)), (4, None));
    assert!(net.desktops.inner.lock().settings.is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_is_said_before_the_host_answered() {
    let net = net().await;
    let gate = net.hold(method::DESKTOP_SETTINGS);
    net.open(Some(net.win)).await;
    gate.entered().await;
    let shown = net.settings(net.win).unwrap();
    assert_eq!((shown.preview, shown.access, shown.saving, shown.error), (None, None, false, None));
    gate.release();
    turn().await;
    assert_eq!(net.settings(net.win), settings(true, access(false)));
}

#[tokio::test(start_paused = true)]
async fn a_stop_shows_with_the_next_reading_and_can_be_taken_back() {
    let net = net().await;
    net.mock.set_desktop_access(net.win, access(true));
    net.open(Some(net.win)).await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));
    net.mock.set_desktop_access(net.win, DesktopAccess { allowed: true, ..STOPPED });
    wait(4900).await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));
    wait(100).await;
    assert_eq!(net.settings(net.win), settings(true, STOPPED));
    net.allow_ai(net.win, true);
    turn().await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));
}

#[tokio::test(start_paused = true)]
async fn a_failed_reading_keeps_what_was_known_and_is_repeated() {
    let net = net().await;
    net.fail(method::DESKTOP_SETTINGS);
    net.open(Some(net.win)).await;
    let shown = net.settings(net.win).unwrap();
    assert!(shown.preview.is_none() && shown.error.is_some());
    wait(5000).await;
    assert_eq!(net.settings(net.win), settings(true, access(false)));
    net.fail(method::DESKTOP_SETTINGS);
    wait(5000).await;
    let shown = net.settings(net.win).unwrap();
    assert!(shown.preview == Some(true) && shown.error.is_some());
    wait(5000).await;
    assert_eq!(net.settings(net.win), settings(true, access(false)));
}

#[tokio::test(start_paused = true)]
async fn a_new_line_agent_or_state_of_the_preview_is_read_at_once() {
    let net = net().await;
    net.show(&[net.win]).await;
    net.open(Some(net.win)).await;
    net.mock.set_desktop_access(net.win, access(true));
    let line = |line| [(net.win, Watched { token: line, line: Line(line) })].into();
    net.app.monitor().sessions(2, line(900));
    wait(8000).await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));
    net.app.monitor().sessions(3, HashMap::new());
    turn().await;
    let reads = net.reads();
    assert_eq!(net.settings(net.win), None, "not connected");
    wait(10_000).await;
    assert_eq!(net.reads(), reads);
    net.connect(4, &[net.win, net.bare]).await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));

    wait(2000).await;
    let reads = net.reads();
    net.mock.edit_desktop(net.win, |screen| screen.preview = false);
    net.desktops.set_monitor(net.win.to_string(), 1);
    turn().await;
    assert_eq!((net.state(net.win), net.reads()), (DesktopState::Off, reads + 1));
    assert_eq!(net.settings(net.win), settings(false, access(true)));

    net.open(Some(net.bare)).await;
    assert_eq!(net.settings(net.bare), None, "no agent");
    net.app.monitor().install_agent(net.bare.to_string()).await.unwrap();
    wait(1000).await;
    assert_eq!(net.settings(net.bare), settings(true, access(false)));
}

#[tokio::test(start_paused = true)]
async fn a_change_shows_at_once_and_goes_back_when_it_fails() {
    let net = net().await;
    net.open(Some(net.win)).await;
    net.fail(method::ALLOW_DESKTOP_USE);
    let gate = net.hold(method::ALLOW_DESKTOP_USE);
    net.allow_ai(net.win, true);
    let saving = net.settings(net.win).unwrap();
    assert_eq!((saving.access, saving.saving), (Some(access(true)), true));
    gate.entered().await;
    net.desktops.allow_preview(net.win.to_string(), false);
    turn().await;
    assert_eq!(net.calls(method::SET_DESKTOP_PREVIEW), 0, "one change at a time");
    let reads = net.reads();
    gate.release();
    turn().await;
    let failed = net.settings(net.win).unwrap();
    assert_eq!((failed.preview, failed.access, failed.saving), (Some(true), Some(access(false)), false));
    assert!(failed.error.is_some() && net.desktops.take_failure().is_none());
    assert_eq!(net.reads(), reads + 1, "read again after the change");
    wait(5000).await;
    assert_eq!(net.settings(net.win), Some(failed), "a reading does not take the error away");
    net.allow_ai(net.win, true);
    turn().await;
    assert_eq!(net.settings(net.win), settings(true, access(true)));
}

#[tokio::test(start_paused = true)]
async fn a_change_of_the_preview_while_the_other_is_saved_is_kept() {
    for fails in [false, true] {
        let net = net().await;
        net.open(Some(net.win)).await;
        if fails {
            net.fail(method::ALLOW_DESKTOP_USE)
        }
        let gate = net.hold(method::ALLOW_DESKTOP_USE);
        net.allow_ai(net.win, true);
        gate.entered().await;
        net.mock.edit_desktop(net.win, |screen| screen.preview = false);
        wait(5000).await;
        let during = net.settings(net.win).unwrap();
        assert_eq!((during.preview, during.access, during.saving), (Some(false), Some(access(true)), true));
        let last = net.hold(method::DESKTOP_SETTINGS);
        gate.release();
        turn().await;
        let after = net.settings(net.win).unwrap();
        assert_eq!((after.preview, after.access), (Some(false), Some(access(!fails))), "{fails}");
        last.release();
    }
}

#[tokio::test(start_paused = true)]
async fn a_reading_from_before_or_during_a_change_does_not_undo_it() {
    for during in [false, true] {
        let net = net().await;
        net.open(Some(net.win)).await;
        let read = net.mock.gate_after(method::DESKTOP_SETTINGS, net.reads() + 1);
        let write = net.hold(method::ALLOW_DESKTOP_USE);
        if during {
            net.allow_ai(net.win, true);
            write.entered().await;
        }
        wait(5000).await;
        read.entered().await;
        if !during {
            net.allow_ai(net.win, true);
            write.entered().await;
        }
        write.release();
        turn().await;
        let again = net.hold(method::DESKTOP_SETTINGS);
        read.release();
        turn().await;
        assert_eq!(net.settings(net.win), settings(true, access(true)), "{during}");
        again.release();
        turn().await;
        assert_eq!(net.settings(net.win), settings(true, access(true)), "{during}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_change_that_fails_out_of_sight_is_told_with_its_host() {
    let net = net().await;
    net.open(Some(net.win)).await;
    net.fail(method::ALLOW_DESKTOP_USE);
    let gate = net.hold(method::ALLOW_DESKTOP_USE);
    net.allow_ai(net.win, true);
    gate.entered().await;
    net.open(Some(net.spare)).await;
    let told = net.told();
    gate.release();
    turn().await;
    assert!(net.told() > told);
    let failure = net.desktops.take_failure().unwrap();
    assert!(failure.contains("win"), "{failure}");
    assert_eq!(net.desktops.take_failure(), None);
    assert_eq!(net.settings(net.spare), settings(true, access(false)));
    net.open(Some(net.win)).await;
    assert_eq!(net.settings(net.win), settings(true, access(false)));

    net.open(None).await;
    net.allow_ai(net.win, true);
    turn().await;
    assert!(net.mock.edit_desktop(net.win, |screen| screen.access.allowed), "it does not need a window");
    assert_eq!(net.desktops.take_failure(), None);
    net.app.monitor().sessions(2, HashMap::new());
    turn().await;
    net.allow_ai(net.win, false);
    turn().await;
    assert!(net.desktops.take_failure().is_some(), "not connected");
}

#[tokio::test(start_paused = true)]
async fn the_lock_clears_the_settings() {
    let net = net().await;
    net.open(Some(net.win)).await;
    net.fail(method::ALLOW_DESKTOP_USE);
    let gate = net.hold(method::ALLOW_DESKTOP_USE);
    net.allow_ai(net.win, true);
    gate.entered().await;
    net.app.lock().await;
    let reads = net.reads();
    let cleared = |case: &str| {
        assert_eq!((net.settings(net.win), net.desktops.take_failure()), (None, None), "{case}");
        let state = net.desktops.inner.lock();
        assert!(state.failure.is_none() && state.settings.values().all(|setup| setup.is_empty()), "{case}");
    };
    cleared("locked");
    gate.release();
    wait(10_000).await;
    cleared("answered while locked");
    net.allow_ai(net.win, true);
    wait(1000).await;
    assert_eq!((net.reads(), net.calls(method::ALLOW_DESKTOP_USE)), (reads, 1));
    net.app.unlock(TEST_PASSWORD.into()).await;
    wait(8000).await;
    assert_eq!(net.settings(net.win), settings(true, access(false)));
}
