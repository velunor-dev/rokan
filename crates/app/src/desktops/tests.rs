//! `win` and `spare` run Windows with a running agent, `bare` runs it without one. `spare` has two monitors. All are
//! connected at first.

mod cards;
mod settings;

use super::*;
use crate::app::App;
use crate::backend::Installed;
use crate::backend::mock::{MockBackend, MockDesktop, MockScenario, TEST_PASSWORD};
use crate::monitor::Watched;
use crate::settings::DESKTOP_REFRESH_SECONDS;
use crate::testing::{Recorder, add_with_route, agent, make, turn};
use rokan_core::connections::AuthRef;

struct Net {
    app: Arc<App>,
    mock: Arc<MockBackend>,
    rec: Arc<Recorder>,
    desktops: Arc<Desktops>,
    win: Uuid,
    spare: Uuid,
    bare: Uuid,
}

async fn wait(ms: u64) {
    for _ in 0..ms / 100 {
        tokio::time::advance(Duration::from_millis(100)).await;
        turn().await;
    }
}

async fn net() -> Net {
    let (app, mock, rec) = make(MockScenario::Locked).await;
    app.unlock(TEST_PASSWORD.into()).await;
    let save = async |name, address| add_with_route(&mock, name, address, vec![AuthRef::Agent], vec![]).await.id;
    let net = Net {
        win: save("win", "192.0.2.1").await,
        spare: save("spare", "192.0.2.2").await,
        bare: save("bare", "192.0.2.3").await,
        desktops: app.desktops(),
        app,
        mock,
        rec,
    };
    net.app.hosts().reload().await.unwrap();
    for (host, installed) in [(net.win, Installed::Running), (net.spare, Installed::Running), (net.bare, Installed::Absent)] {
        net.mock.set_agent(host, agent(installed));
        net.mock.set_windows(host, true);
    }
    net.mock.edit_desktop(net.spare, |screen| screen.monitors = 2);
    net.connect(1, &[net.win, net.spare, net.bare]).await;
    net
}

impl Net {
    async fn connect(&self, seq: u64, hosts: &[Uuid]) {
        let line = |i: usize| Line(seq * 100 + i as u64);
        let hosts = hosts.iter().enumerate().map(|(i, &id)| (id, Watched { token: seq, line: line(i) }));
        self.app.monitor().sessions(seq, hosts.collect());
        wait(8000).await;
    }

    async fn refresh(&self, seconds: u32) {
        self.app.settings().set_desktop_refresh_seconds(seconds).await.unwrap();
        turn().await;
    }

    async fn show(&self, hosts: &[Uuid]) {
        self.desktops.show("overview".into(), hosts.iter().map(Uuid::to_string).collect());
        turn().await;
    }

    fn card(&self, host: Uuid) -> Option<DesktopCard> {
        self.desktops.snapshot().into_iter().find(|card| card.host == host.to_string())
    }

    fn state(&self, host: Uuid) -> DesktopState {
        self.card(host).unwrap().state
    }

    fn shot(&self, host: Uuid) -> DesktopPicture {
        self.card(host).unwrap().picture.unwrap()
    }

    fn jpeg(&self, host: Uuid, id: &str) -> Option<Vec<u8>> {
        self.desktops.picture(host.to_string(), id.into())
    }

    fn asked(&self, host: Uuid) -> Vec<(u32, String)> {
        self.mock.edit_desktop(host, |screen| screen.asked.clone())
    }

    fn told(&self) -> usize {
        self.rec.changed().iter().filter(|model| **model == ModelId::Desktops).count()
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_runs_without_shown_hosts() {
    let net = net().await;
    let hosts = [net.win, net.spare, net.bare];
    let listed: BTreeSet<_> = net.desktops.hosts().into_iter().collect();
    assert_eq!(listed, hosts.iter().map(Uuid::to_string).collect());
    let idle = || net.desktops.inner.lock().cards.is_empty() && net.told() == 0;
    wait(20_000).await;
    assert!(idle() && net.desktops.snapshot().is_empty());
    assert!(hosts.iter().all(|host| net.asked(*host).is_empty()));
}

#[tokio::test(start_paused = true)]
async fn one_host_is_answered_like_all() {
    let net = net().await;
    let linux = add_with_route(&net.mock, "web", "192.0.2.9", vec![AuthRef::Agent], vec![]).await.id;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_desktop(net.spare, MockDesktop::Fail(ManageFault::Unavailable));
    net.show(&[net.win, net.spare]).await;
    wait(1000).await;
    let agrees = |case: &str| {
        let (listed, cards) = (net.desktops.hosts(), net.desktops.snapshot());
        for host in [net.win, net.spare, net.bare, linux].map(|host| host.to_string()) {
            assert_eq!(net.desktops.has(host.clone()), listed.contains(&host), "{case}");
            assert_eq!(net.desktops.card(host.clone()), cards.iter().find(|card| card.host == host).cloned(), "{case}");
        }
    };
    agrees("shown");
    assert!(net.desktops.has(net.win.to_string()) && !net.desktops.has(net.spare.to_string()));
    assert!(net.desktops.card(net.win.to_string()).unwrap().picture.is_some());
    assert!(!net.desktops.has("nope".into()) && net.desktops.card("nope".into()).is_none());
    net.app.monitor().sessions(2, HashMap::new());
    turn().await;
    agrees("offline");
    net.app.lock().await;
    agrees("locked");
    assert!(!net.desktops.has(net.win.to_string()) && net.desktops.card(net.win.to_string()).is_none());
}

#[tokio::test(start_paused = true)]
async fn settings_need_a_line_and_a_running_agent() {
    use crate::backend::mock::method;
    let net = net().await;
    let monitor = net.app.monitor();
    let settable = |host: Uuid| net.desktops.settable(host.to_string());
    let linux = add_with_route(&net.mock, "web", "192.0.2.9", vec![AuthRef::Agent], vec![]).await.id;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_agent(linux, agent(Installed::Running));
    net.connect(2, &[net.win, net.spare, net.bare, linux]).await;
    assert_eq!([net.win, net.spare, net.bare, linux].map(settable), [true, true, false, false]);

    let gate = net.mock.gate(method::AGENT_PROBE, net.mock.count(method::AGENT_PROBE) + 1);
    assert!(monitor.look_again(net.win, Line(200)));
    gate.entered().await;
    assert!(settable(net.win), "a probe changes nothing");
    gate.release();
    turn().await;
    let gate = net.mock.gate(method::AGENT_UNINSTALL, 1);
    monitor.uninstall_agent(net.win.to_string(), false).await.unwrap();
    gate.entered().await;
    assert!(!settable(net.win));
    gate.release();
    wait(1000).await;
    assert!(!settable(net.win));

    net.app.lock().await;
    assert!(!settable(net.spare));
    net.app.unlock(TEST_PASSWORD.into()).await;
    monitor.sessions(3, HashMap::new());
    turn().await;
    assert!(!settable(net.spare), "not connected");
}

#[tokio::test(start_paused = true)]
async fn only_shown_hosts_are_asked() {
    let net = net().await;
    net.show(&[net.win]).await;
    wait(10_000).await;
    assert_eq!((net.asked(net.win).len(), net.asked(net.spare).len()), (3, 0));
    net.show(&[net.spare]).await;
    wait(10_000).await;
    assert_eq!((net.asked(net.win).len(), net.asked(net.spare).len()), (3, 3));
    net.desktops.hide("overview".into());
    wait(10_000).await;
    assert_eq!((net.asked(net.win).len(), net.asked(net.spare).len()), (3, 3));
}

#[tokio::test(start_paused = true)]
async fn asks_at_every_interval_with_the_known_id() {
    for seconds in DESKTOP_REFRESH_SECONDS {
        let net = net().await;
        net.refresh(seconds).await;
        net.show(&[net.win]).await;
        let first = net.shot(net.win);
        assert_eq!(
            (net.state(net.win), first.width, first.height, first.user.as_str()),
            (DesktopState::Live, 1280, 720, "alex")
        );
        assert!(net.jpeg(net.win, &first.id).unwrap().starts_with(&[0xff, 0xd8]));
        wait(u64::from(seconds) * 1000 - 100).await;
        assert_eq!(net.asked(net.win), [(0, String::new())]);
        wait(100).await;
        assert_eq!(net.asked(net.win), [(0, String::new()), (0, first.id.clone())]);
        assert_eq!(net.jpeg(net.win, &first.id), None);
        assert_ne!(net.shot(net.win).id, first.id);
        assert_eq!(net.mock.edit_desktop(net.win, |screen| screen.opened), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_interval_counts_at_once() {
    let net = net().await;
    net.show(&[net.win]).await;
    let first = net.shot(net.win);
    net.refresh(60).await;
    wait(10_000).await;
    assert_eq!((net.asked(net.win).len(), net.shot(net.win)), (1, first.clone()));
    net.refresh(5).await;
    assert_eq!(net.asked(net.win), [(0, String::new()), (0, first.id)]);
    net.refresh(30).await;
    wait(29_900).await;
    assert_eq!(net.asked(net.win).len(), 2);
    wait(100).await;
    assert_eq!(net.asked(net.win).len(), 3);
    assert_eq!(net.mock.edit_desktop(net.win, |screen| screen.opened), 1);
}

#[tokio::test(start_paused = true)]
async fn a_card_without_a_picture_does_not_wait_for_a_long_interval() {
    for answer in [MockDesktop::Fail(ManageFault::Busy), MockDesktop::Reason(NoPicture::Locked)] {
        let net = net().await;
        net.refresh(60).await;
        net.mock.set_desktop(net.win, answer);
        net.show(&[net.win]).await;
        net.mock.set_desktop(net.win, MockDesktop::Picture);
        wait(5000).await;
        assert_eq!((net.asked(net.win).len(), net.state(net.win)), (2, DesktopState::Live), "{answer:?}");
        wait(59_900).await;
        assert_eq!(net.asked(net.win).len(), 2, "{answer:?}");
        wait(100).await;
        assert_eq!(net.asked(net.win).len(), 3, "{answer:?}");
        net.mock.set_desktop(net.win, answer);
        net.desktops.set_monitor(net.win.to_string(), 1);
        wait(100).await;
        net.mock.set_desktop(net.win, MockDesktop::Picture);
        wait(5000).await;
        assert_eq!((net.asked(net.win).len(), net.state(net.win)), (5, DesktopState::Live), "{answer:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn never_two_requests_at_once() {
    let net = net().await;
    net.mock.set_desktop(net.win, MockDesktop::Hang);
    net.show(&[net.win]).await;
    wait(65_000).await;
    let (asked, most, opened) = net.mock.edit_desktop(net.win, |screen| (screen.asked.len(), screen.most, screen.opened));
    assert_eq!((asked, most, opened, net.state(net.win)), (3, 1, 3, DesktopState::Failed));
}

#[tokio::test(start_paused = true)]
async fn stale_after_three_intervals_or_fifteen_seconds() {
    let broken = [MockDesktop::Hang, MockDesktop::Fail(ManageFault::Busy)];
    for (broken, (seconds, stale)) in broken
        .into_iter()
        .flat_map(|broken| [(2, 15_000), (5, 15_000), (60, 180_000)].map(|times| (broken, times)))
    {
        let net = net().await;
        net.show(&[net.win]).await;
        net.refresh(seconds).await;
        let shot = net.shot(net.win);
        net.mock.set_desktop(net.win, broken);
        wait(stale - 100).await;
        assert!(!net.card(net.win).unwrap().stale);
        let told = net.told();
        wait(100).await;
        let card = net.card(net.win).unwrap();
        assert!(card.stale && card.picture == Some(shot), "{broken:?} {seconds}");
        wait(10_000).await;
        assert_eq!(net.told(), told + 1, "{broken:?} {seconds}");
        net.mock.set_desktop(net.win, MockDesktop::Picture);
        wait(30_000 + u64::from(seconds) * 1000).await;
        let card = net.card(net.win).unwrap();
        assert_eq!((card.state, card.stale), (DesktopState::Live, false));
    }
}

#[tokio::test(start_paused = true)]
async fn same_keeps_a_picture_fresh() {
    let net = net().await;
    net.show(&[net.win]).await;
    let first = net.shot(net.win);
    net.mock.set_desktop(net.win, MockDesktop::Same);
    let told = net.told();
    wait(40_000).await;
    let card = net.card(net.win).unwrap();
    assert_eq!((card.state, card.stale, net.told()), (DesktopState::Live, false, told));
    assert_eq!(card.picture.unwrap().id, first.id);
}

#[tokio::test(start_paused = true)]
async fn pictures_vanish_when() {
    use NoPicture::*;
    enum Cause {
        Hidden,
        Locked,
        Gone,
        Replaced,
        PreviewOff,
        Reason(NoPicture),
    }
    let reasons = [Locked, NoUser, OtherUser, Off, Stopped].map(Cause::Reason);
    let causes = [Cause::Hidden, Cause::Locked, Cause::Gone, Cause::Replaced, Cause::PreviewOff];
    for (case, cause) in causes.into_iter().chain(reasons).enumerate() {
        let net = net().await;
        let host = net.win.to_string();
        net.show(&[net.win]).await;
        let id = net.shot(net.win).id;
        wait(1000).await;
        let gone = || net.jpeg(net.win, &id).is_none() && net.card(net.win).is_none_or(|card| card.picture.is_none());
        match cause {
            Cause::Hidden => {
                net.desktops.hide("overview".into());
                assert!(gone(), "{case}");
                net.show(&[net.win]).await;
            }
            Cause::Locked => {
                net.app.lock().await;
                assert!(net.desktops.inner.lock().cards.values().all(|card| card.held.is_none()), "{case}");
                let asked = net.asked(net.win).len();
                wait(20_000).await;
                assert_eq!(net.asked(net.win).len(), asked, "{case}");
                net.app.unlock(TEST_PASSWORD.into()).await;
                wait(5000).await;
            }
            Cause::Gone => {
                net.app.monitor().sessions(2, HashMap::new());
                turn().await;
                assert!(gone() && net.state(net.win) == DesktopState::Offline, "{case}");
                assert!(net.desktops.hosts().contains(&host), "{case}");
                net.connect(3, &[net.win]).await;
            }
            Cause::Replaced => {
                net.app.monitor().sessions(2, [(net.win, Watched { token: 2, line: Line(900) })].into());
                turn().await;
                assert!(gone(), "{case}");
                wait(8000).await;
            }
            Cause::PreviewOff => {
                net.desktops.allow_preview(host.clone(), false);
                turn().await;
                assert!(gone() && net.state(net.win) == DesktopState::Off, "{case}");
                wait(5000).await;
            }
            Cause::Reason(reason) => {
                net.mock.set_desktop(net.win, MockDesktop::Reason(reason));
                wait(4000).await;
                assert!(gone() && net.state(net.win) == reason.into(), "{case}");
                wait(5000).await;
            }
        }
        let asked = net.asked(net.win);
        let after = asked.iter().rposition(|(_, known)| *known == id).map_or(1, |last| last + 1);
        assert_eq!(asked[after].1, "", "{case}: {asked:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_after_lock_is_dropped() {
    let net = net().await;
    net.show(&[net.win]).await;
    let inner = &net.desktops.inner;
    let held = || inner.lock().cards[&net.win].held.is_some();
    let answer = Ok(Preview::Picture(inner.lock().cards[&net.win].held.as_ref().unwrap().shot.clone()));
    let before = inner.ask(net.win).unwrap();
    net.desktops.clear();
    inner.accept(net.win, &before, answer.clone());
    assert!(!held(), "asked before the clearing");
    net.app.lock().await;
    let locked = inner.ask(net.win).unwrap();
    inner.accept(net.win, &locked, answer);
    assert!(!held(), "answered while locked");
}

#[tokio::test(start_paused = true)]
async fn two_owners_share_a_host() {
    let net = net().await;
    net.show(&[net.win]).await;
    net.desktops.show("second".into(), vec![net.win.to_string(), net.spare.to_string()]);
    wait(1000).await;
    let shot = net.shot(net.win);
    net.desktops.hide("overview".into());
    turn().await;
    assert_eq!(net.shot(net.win), shot);
    wait(9000).await;
    assert_eq!(net.asked(net.win).len(), 3);
    net.desktops.hide("second".into());
    assert!(net.desktops.snapshot().is_empty());
}

#[tokio::test(start_paused = true)]
async fn old_agents_need_an_update_and_are_not_asked_again() {
    for (fault, state) in [
        (ManageFault::Invalid, DesktopState::NeedsUpdate),
        (ManageFault::NeedsUpdate, DesktopState::NeedsUpdate),
        (ManageFault::Unavailable, DesktopState::Unsupported),
    ] {
        let net = net().await;
        net.show(&[net.win]).await;
        net.mock.set_desktop(net.win, MockDesktop::Fail(fault));
        wait(30_000).await;
        assert_eq!((net.asked(net.win).len(), net.state(net.win)), (2, state));
        assert_eq!(net.card(net.win).unwrap().picture, None);
        net.mock.set_desktop(net.win, MockDesktop::Picture);
        net.connect(2, &[net.win]).await;
        assert_eq!(net.state(net.win), DesktopState::Live);
    }
}

#[tokio::test(start_paused = true)]
async fn an_agent_replaced_during_a_request_is_asked_again() {
    let net = net().await;
    net.mock.set_desktop(net.win, MockDesktop::Hang);
    net.show(&[net.win]).await;
    let mut newer = agent(Installed::Running);
    newer.probe.as_mut().unwrap().as_mut().unwrap().version = Some("9.9.9".into());
    net.mock.set_agent(net.win, newer);
    net.mock.set_windows(net.win, true);
    assert!(net.app.monitor().look_again(net.win, Line(100)));
    wait(5000).await;
    net.mock.set_desktop(net.win, MockDesktop::Fail(ManageFault::Invalid));
    wait(60_000).await;
    assert_eq!((net.asked(net.win).len(), net.state(net.win)), (2, DesktopState::NeedsUpdate));
}

#[tokio::test(start_paused = true)]
async fn a_host_that_is_deleted_or_becomes_linux_is_forgotten() {
    for deleted in [true, false] {
        let net = net().await;
        let host = net.spare.to_string();
        net.show(&[net.spare, net.win]).await;
        net.desktops.set_monitor(host.clone(), 1);
        wait(1000).await;
        let id = net.shot(net.spare).id;
        if deleted {
            net.app.hosts().delete(vec![host.clone()], Vec::new()).await.unwrap();
            turn().await;
        } else {
            net.mock.set_windows(net.spare, false);
            net.connect(2, &[net.win, net.spare]).await;
        }
        assert_eq!((net.card(net.spare), net.jpeg(net.spare, &id)), (None, None), "{deleted}");
        {
            let state = net.desktops.inner.lock();
            assert!(
                !state.chosen.contains_key(&net.spare) && state.shown.values().all(|hosts| !hosts.contains(&net.spare)),
                "{deleted}"
            );
        }
        let asked = net.asked(net.spare).len();
        net.show(&[net.spare, net.win]).await;
        net.desktops.show_settings("overview".into(), Some(host.clone()));
        net.desktops.allow_preview(host.clone(), false);
        wait(10_000).await;
        assert_eq!((net.asked(net.spare).len(), net.card(net.spare)), (asked, None), "{deleted}");
        assert_eq!(net.desktops.settings(host), None, "{deleted}");
        assert!(net.mock.edit_desktop(net.spare, |screen| screen.preview), "{deleted}");
        assert_eq!(net.state(net.win), DesktopState::Live, "{deleted}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_line_that_was_just_lost_keeps_the_card() {
    let net = net().await;
    net.show(&[net.win]).await;
    net.mock.set_windows(net.win, false);
    wait(6000).await;
    assert!(net.card(net.win).is_some() && net.desktops.hosts().contains(&net.win.to_string()));
}

#[tokio::test(start_paused = true)]
async fn no_agent_needs_agent_without_a_request() {
    let net = net().await;
    net.show(&[net.bare]).await;
    wait(10_000).await;
    assert_eq!(
        (net.state(net.bare), net.asked(net.bare).len()),
        (DesktopState::NeedsAgent { refusal: None }, 0)
    );
    net.app.monitor().install_agent(net.bare.to_string()).await.unwrap();
    wait(5000).await;
    assert_eq!(net.state(net.bare), DesktopState::Live);
}

#[tokio::test(start_paused = true)]
async fn turning_preview_on_asks_at_once() {
    let net = net().await;
    let host = net.win.to_string();
    net.desktops.allow_preview(host.clone(), false);
    turn().await;
    net.show(&[net.win]).await;
    wait(1000).await;
    assert_eq!((net.asked(net.win).len(), net.state(net.win)), (1, DesktopState::Off));
    net.desktops.allow_preview(host, true);
    turn().await;
    assert_eq!((net.asked(net.win).len(), net.state(net.win)), (2, DesktopState::Live));
}

#[tokio::test(start_paused = true)]
async fn another_monitor_is_asked_for_at_once_and_replaces_the_picture_when_it_is_there() {
    let net = net().await;
    net.show(&[net.spare]).await;
    let first = net.shot(net.spare);
    assert_eq!((first.monitor, first.monitors.len()), (0, 2));
    wait(1000).await;
    net.mock.set_desktop(net.spare, MockDesktop::Hang);
    net.desktops.set_monitor(net.spare.to_string(), 1);
    turn().await;
    assert_eq!(net.asked(net.spare).last(), Some(&(1, String::new())));
    assert_eq!(net.shot(net.spare), first);
    net.mock.set_desktop(net.spare, MockDesktop::Picture);
    wait(30_000).await;
    let second = net.shot(net.spare);
    assert_eq!(second.monitor, 1);
    let asked = net.asked(net.spare).len();
    net.desktops.set_monitor(net.spare.to_string(), 1);
    turn().await;
    assert_eq!(net.asked(net.spare).len(), asked, "it is chosen already");
    net.desktops.hide("overview".into());
    net.show(&[net.spare]).await;
    assert_eq!(net.shot(net.spare).monitor, 1);
}

#[tokio::test(start_paused = true)]
async fn a_picture_of_a_monitor_that_is_no_longer_chosen_is_dropped() {
    let net = net().await;
    let host = net.spare.to_string();
    net.show(&[net.spare]).await;
    let first = net.shot(net.spare);
    wait(1000).await;
    net.mock.set_desktop(net.spare, MockDesktop::Hang);
    net.desktops.set_monitor(host.clone(), 1);
    turn().await;
    net.desktops.set_monitor(host, 0);
    net.mock.set_desktop(net.spare, MockDesktop::Picture);
    wait(30_000).await;
    let asked = net.asked(net.spare);
    assert_eq!(asked[..3], [(0, String::new()), (1, String::new()), (0, first.id)]);
    assert_eq!(net.shot(net.spare).monitor, 0);
}

#[tokio::test(start_paused = true)]
async fn a_monitor_that_is_gone_gives_way_to_the_primary_one() {
    let net = net().await;
    net.desktops.set_monitor(net.spare.to_string(), 1);
    net.show(&[net.spare]).await;
    assert_eq!(net.shot(net.spare).monitor, 1);
    net.mock.edit_desktop(net.spare, |screen| screen.monitors = 1);
    wait(5000).await;
    let shot = net.shot(net.spare);
    assert_eq!((shot.monitor, shot.monitors.len()), (0, 1));
    wait(5000).await;
    assert_eq!(net.asked(net.spare).last(), Some(&(0, shot.id)));
}

#[tokio::test(start_paused = true)]
async fn cards_do_not_print_the_picture_or_the_user() {
    let net = net().await;
    net.show(&[net.win]).await;
    let text = format!("{:?}", net.card(net.win));
    let shot = net.shot(net.win);
    assert!(text.contains("1280") && !text.contains("alex") && !text.contains(&shot.id), "{text}");
}
