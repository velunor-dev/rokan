//! The desktop of each Windows host as its agent answers for it. A picture has a new `id` each time and always the same
//! JPEG. `edit_desktop` changes the script and shows what was asked. The app asks by itself again and again, so
//! the requests are not among the calls of the backend, and those for its settings are only counted. A `Hang` ends after
//! 30 seconds as a request that was lost.
//!
//! `MockDesktopScene` is what the boards of the overview show. `Mixed` has the hosts of the first board, `States` one
//! host for each state of a card, `Many` enough cards to scroll, and `Only` no other hosts. `Overview` adds the hosts of
//! `Mixed` to those that are there, for the picture of the readme.
//!
//! `usage` is the CPU and the memory in thousandths and the disk in GB of 1000.

use super::MockBackend;
#[cfg(feature = "mock")]
use super::{MockLatencyScene, MockMonitor, MockUsage, NOW, demo_info};
#[cfg(feature = "mock")]
use crate::backend::{AgentFault, AgentInfo, Backend as _, Installed};
use crate::backend::{BoxFuture, DesktopLink};
use crate::desktops::DesktopAccess;
use rokan_core::collect::desktop::{DesktopSettings, Monitor, NoPicture};
#[cfg(feature = "mock")]
use rokan_core::collect::{Filesystem, System};
#[cfg(feature = "mock")]
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
#[cfg(feature = "mock")]
use rokan_core::groups::Group;
#[cfg(feature = "mock")]
use rokan_core::ssh::{AgentFailure, RootAccess};
use rokan_core::ssh::{ManageFault, Preview, Shot};
use std::sync::Weak;
use std::time::Duration;
use uuid::Uuid;

const JPEG: &[u8] = include_bytes!("desktop.jpg");
#[cfg(feature = "mock")]
const RENDER: &[u8] = include_bytes!("desktop_render.jpg");
const HANG: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MockDesktop {
    #[default]
    Picture,
    Same,
    Reason(NoPicture),
    Hang,
    Fail(ManageFault),
}

pub struct MockScreen {
    pub answer: MockDesktop,
    pub jpeg: &'static [u8],
    pub monitors: u32,
    pub preview: bool,
    pub access: DesktopAccess,
    /// The monitor and `known` of each request.
    pub asked: Vec<(u32, String)>,
    pub opened: u32,
    pub running: u32,
    pub most: u32,
}

impl Default for MockScreen {
    fn default() -> Self {
        Self {
            answer: MockDesktop::default(),
            jpeg: JPEG,
            monitors: 1,
            preview: true,
            access: DesktopAccess::default(),
            asked: vec![],
            opened: 0,
            running: 0,
            most: 0,
        }
    }
}

impl MockScreen {
    fn settings(&self) -> DesktopSettings {
        DesktopSettings {
            preview: self.preview,
            stopped_at: None,
            ai: self.access.allowed,
            ai_stopped_at: self.access.stopped_at,
        }
    }

    pub(super) fn set_preview(&mut self, on: bool) {
        self.preview = on;
        if on && matches!(self.answer, MockDesktop::Reason(NoPicture::Off | NoPicture::Stopped)) {
            self.answer = MockDesktop::Picture;
        }
    }

    pub(super) fn allow(&mut self, on: bool) {
        self.access.allowed = on;
        self.access.stopped_at = self.access.stopped_at.filter(|_| !on);
    }

    fn reply(&self) -> Result<Preview, ManageFault> {
        match self.answer {
            _ if !self.preview => Ok(Preview::None(NoPicture::Off)),
            MockDesktop::Picture => Ok(Preview::Picture(Shot {
                id: format!("{:016x}", self.asked.len()),
                width: 1280,
                height: 720,
                user: "alex".into(),
                monitors: (0..self.monitors).map(screen).collect(),
                jpeg: self.jpeg.into(),
            })),
            MockDesktop::Same => Ok(Preview::Same),
            MockDesktop::Reason(reason) => Ok(Preview::None(reason)),
            MockDesktop::Hang => Err(ManageFault::Timeout),
            MockDesktop::Fail(fault) => Err(fault),
        }
    }
}

fn screen(number: u32) -> Monitor {
    Monitor {
        number,
        x: number as i32 * 1920,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 100,
        primary: number == 0,
    }
}

struct MockDesktopLink {
    mock: Weak<MockBackend>,
    host: Uuid,
}

struct Running<'a>(&'a MockBackend, Uuid);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.edit_desktop(self.1, |screen| screen.running -= 1);
    }
}

impl DesktopLink for MockDesktopLink {
    fn picture<'a>(&'a mut self, monitor: u32, known: &'a str) -> BoxFuture<'a, Result<Preview, ManageFault>> {
        Box::pin(async move {
            let mock = self.mock.upgrade().ok_or(ManageFault::Timeout)?;
            let hangs = mock.edit_desktop(self.host, |screen| {
                screen.asked.push((monitor, known.to_owned()));
                screen.running += 1;
                screen.most = screen.most.max(screen.running);
                screen.answer == MockDesktop::Hang
            });
            let _running = Running(&mock, self.host);
            if hangs {
                tokio::time::sleep(HANG).await;
            }
            mock.edit_desktop(self.host, |screen| screen.reply())
        })
    }
}

impl MockBackend {
    pub fn set_desktop(&self, host: Uuid, answer: MockDesktop) {
        self.edit_desktop(host, |screen| screen.answer = answer);
    }

    pub fn set_desktop_access(&self, host: Uuid, access: DesktopAccess) {
        self.edit_desktop(host, |screen| screen.access = access);
    }

    pub fn edit_desktop<T>(&self, host: Uuid, edit: impl FnOnce(&mut MockScreen) -> T) -> T {
        edit(self.lock().desktops.entry(host).or_default())
    }

    pub(super) fn desktop_link(&self, host: Uuid) -> Box<dyn DesktopLink> {
        self.edit_desktop(host, |screen| screen.opened += 1);
        Box::new(MockDesktopLink { mock: self.me.clone(), host })
    }

    pub(super) fn desktop_call<'a>(
        &'a self,
        op: &'static str,
        host: Uuid,
        change: impl FnOnce(&mut MockScreen) + Send + 'a,
    ) -> BoxFuture<'a, Result<DesktopSettings, ManageFault>> {
        let call = self.finish(self.quiet(op), move |state| {
            state.unlocked()?;
            let screen = state.desktops.entry(host).or_default();
            change(screen);
            Ok(screen.settings())
        });
        Box::pin(async move { call.await.map_err(|_| ManageFault::Unavailable) })
    }
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockDesktopScene {
    Mixed,
    States,
    Many,
    Only,
    Overview,
}

#[cfg(feature = "mock")]
struct Computer {
    name: String,
    user: &'static str,
    address: String,
    group: Uuid,
    system: &'static str,
    usage: [u64; 3],
    latency: u64,
}

#[cfg(feature = "mock")]
const OFFICE: Uuid = super::showcase::showcase(0x5c01, 4);

#[cfg(feature = "mock")]
fn computer(name: &str, user: &'static str, address: &str, usage: [u64; 3], latency: u64) -> Computer {
    let home = name == "home-pc";
    Computer {
        name: name.into(),
        user,
        address: address.into(),
        group: if home { super::latency_scene::PERSONAL } else { OFFICE },
        system: if home { "Windows 10" } else { "Windows 11" },
        usage,
        latency,
    }
}

#[cfg(feature = "mock")]
fn boards() -> Vec<Computer> {
    vec![
        computer("office-pc", "li", "192.0.2.40", [230, 640, 470], 4),
        computer("render-01", "render", "192.0.2.41", [910, 780, 620], 5),
        computer("home-pc", "li", "198.51.100.12", [20, 310, 550], 18),
    ]
}

#[cfg(feature = "mock")]
const STATES: [(&str, MockDesktop); 9] = [
    ("live", MockDesktop::Picture),
    ("loading", MockDesktop::Hang),
    ("locked", MockDesktop::Reason(NoPicture::Locked)),
    ("no-user", MockDesktop::Reason(NoPicture::NoUser)),
    ("other-user", MockDesktop::Reason(NoPicture::OtherUser)),
    ("stopped", MockDesktop::Reason(NoPicture::Stopped)),
    ("off", MockDesktop::Reason(NoPicture::Off)),
    ("old-agent", MockDesktop::Fail(ManageFault::Invalid)),
    ("failed", MockDesktop::Fail(ManageFault::Busy)),
];

#[cfg(feature = "mock")]
impl MockBackend {
    async fn add_computer(&self, computer: Computer) -> Option<Uuid> {
        let draft = ConnectionDraft {
            name: computer.name,
            host: computer.address,
            port: 22,
            user: computer.user.into(),
            auth: vec![AuthRef::Agent],
            jump: vec![],
            proxy: None,
            known_hosts: None,
            group: Some(computer.group),
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: Default::default(),
        };
        let host = self.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep).await.ok()?.id;
        self.set_windows(host, true);
        self.set_system(
            host,
            System {
                os: computer.system.into(),
                short: computer.system.into(),
                distro_id: "windows".into(),
                kernel: "10.0.22631".into(),
            },
        );
        self.set_latency(host, Duration::from_millis(computer.latency));
        let [cpu, memory, disk] = computer.usage;
        let usage = MockUsage {
            cpu,
            memory,
            swap: 0,
            load: 0,
            rx: 0,
            tx: 0,
        };
        self.set_monitor(host, MockMonitor::Steady(usage));
        let drive = Filesystem {
            display_name: None,
            path: "C:".into(),
            total: 1000 << 30,
            used: disk << 30,
            available: (1000 - disk) << 30,
        };
        self.set_filesystems(host, Some(vec![drive]));
        Some(host)
    }

    pub(super) async fn set_desktop_scene(&self, scene: MockDesktopScene) -> Option<Vec<Uuid>> {
        if scene != MockDesktopScene::Overview {
            self.set_latency_scene(MockLatencyScene::Empty);
        }
        {
            let mut state = self.lock();
            if scene == MockDesktopScene::Only {
                state.connections.clear();
                state.forwards.clear();
            }
            for (id, name) in [(OFFICE, "Office"), (super::latency_scene::PERSONAL, "Personal")] {
                if !state.groups.iter().any(|group| group.id == id) {
                    state.groups.push(Group {
                        id,
                        parent: None,
                        name: name.into(),
                        updated_at: NOW,
                    });
                }
            }
        }
        let mut hosts = Vec::new();
        match scene {
            MockDesktopScene::Mixed | MockDesktopScene::Only | MockDesktopScene::Overview => {
                for computer in boards() {
                    hosts.push(self.add_computer(computer).await?);
                }
                self.edit_desktop(hosts[0], |screen| screen.monitors = 2);
                self.edit_desktop(hosts[1], |screen| screen.jpeg = RENDER);
                self.set_desktop(hosts[2], MockDesktop::Reason(NoPicture::Locked));
            }
            MockDesktopScene::Many => {
                for n in 1..=20 {
                    let usage = [n * 37 % 700, 300 + n * 53 % 500, 200 + n * 71 % 600];
                    hosts.push(
                        self.add_computer(computer(&format!("pc-{n:02}"), "li", &format!("192.0.2.{}", 100 + n), usage, 3 + n % 9))
                            .await?,
                    );
                }
            }
            MockDesktopScene::States => {
                let pc = |name: &str, n: usize| computer(&format!("pc-{name}"), "li", &format!("192.0.2.{}", 100 + n), [230, 640, 470], 4);
                for (n, (name, answer)) in STATES.into_iter().enumerate() {
                    let host = self.add_computer(pc(name, n)).await?;
                    self.set_desktop(host, answer);
                    hosts.push(host);
                }
                self.edit_desktop(hosts[0], |screen| screen.monitors = 2);
                let absent = AgentInfo::linux(Installed::Absent);
                let standard = AgentInfo {
                    root: RootAccess::None,
                    ..absent.clone()
                };
                let probes = [
                    ("no-agent", Ok(Some(absent))),
                    ("standard-user", Ok(Some(standard))),
                    ("agent-stopped", Ok(Some(AgentInfo::linux(Installed::Stopped)))),
                    ("newer-agent", Ok(Some(AgentInfo::linux(Installed::AppOutdated)))),
                    ("old-windows", Err(AgentFault::Failed(AgentFailure::UnsupportedSystem))),
                ];
                for (n, (name, probe)) in probes.into_iter().enumerate() {
                    let host = self.add_computer(pc(name, 20 + n)).await?;
                    self.set_monitor(host, MockMonitor::Unsupported);
                    self.lock().monitor(host).agent.as_mut()?.probe = probe;
                    self.set_windows(host, true);
                    hosts.push(host);
                }
                let offline = self.add_computer(pc("offline", 30)).await?;
                let mut info = demo_info(offline);
                info.os = "Windows 11".into();
                self.lock().host_info.insert(offline, (info, NOW));
            }
        }
        Some(hosts)
    }
}
