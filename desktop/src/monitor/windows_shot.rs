//! The pages that show a Windows host outside the overview: its agent in each state, the question before the agent goes,
//! and its files, services and processes. The hosts are those of the mock scenes.
//!
//! The agents stand side by side as the inspector draws each of them, one after the other is selected for that. No mock
//! host blocks its agent and none has an OpenSSH server of Rokan, so these two take the words of the core for them.
//! The host that installs its agent had none before, so the rest of it is that of the one without.
use super::*;
use crate::{sheet, shell::Shell, shot::ShotPage};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockAgentMode, MockDesktopScene, MockEntry},
    manage::{ManageSection, ManageSystem},
};
use std::{sync::Arc, time::Duration};

const CHOSEN: &str = "office-pc";
const AGENTS: [(&str, MonitorAgentState); 5] = [
    ("pc-no-agent", MonitorAgentState::Absent),
    ("pc-newer-agent", MonitorAgentState::Installing),
    ("pc-standard-user", MonitorAgentState::Unsupported),
    ("pc-old-windows", MonitorAgentState::Unsupported),
    ("pc-agent-stopped", MonitorAgentState::Stopped),
];
const FILES: [(&str, u64); 3] = [("notes.txt", 2_150), ("report.docx", 84_992), ("setup.exe", 18_874_368)];

struct Agents(Entity<Store>, Vec<(String, HostMonitor)>);
impl Render for Agents {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.0.read(cx);
        let (theme, m) = (s.theme(), &s.theme().metrics);
        let width = m.detail_width;
        let agents = self.1.iter().enumerate().map(|(i, (name, h))| {
            let state = display::state(Some(&h.usage.connection), true, true, Some(h));
            div()
                .debug_selector(move || format!("windows-agent-{i}"))
                .w(px(width))
                .rounded(px(m.radius_panel))
                .bg(theme.color(Panel))
                .child(ui::panel_header(theme).child(name.clone()))
                .child(display::message(state, Some(h), s, cx))
        });
        div().size_full().flex().items_center().justify_center().child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap(px(m.spacing[3]))
                .w(px(3. * width + 2. * m.spacing[3]))
                .children(agents),
        )
    }
}

struct Shot {
    page: ShotPage,
    shell: Entity<Shell>,
    root: Entity<Store>,
    core: Arc<Core>,
    agents: Vec<(String, HostMonitor)>,
}

impl Shot {
    fn id(&self, name: &str) -> Option<String> {
        self.core
            .hosts()
            .command_targets()
            .into_iter()
            .find(|host| host.name == name)
            .map(|host| host.id)
    }

    fn on(&self, page: AppPage, cx: &App) -> bool {
        let there = self.root.read(cx).boot().page == page;
        if !there {
            self.core.navigate(page)
        }
        there
    }

    fn collect(&mut self, cx: &App) -> bool {
        let Some((name, state)) = AGENTS.get(self.agents.len()) else { return true };
        let id = self.id(name);
        self.core.hosts().select_host(id.clone());
        let shown = self.root.read(cx).features.monitor.read(cx).host.as_ref();
        let shown = shown.filter(|h| Some(&h.usage.connection) == id.as_ref() && h.agent.as_ref().is_some_and(|agent| agent.state == *state));
        if let Some(h) = shown {
            self.agents.push(((*name).into(), h.clone()))
        }
        false
    }

    fn ready(&mut self, id: &str, session: &str, cx: &App) -> bool {
        use rokan_app::sessions::SessionStatus;
        match self.page {
            ShotPage::WindowsAgentStates => self.on(AppPage::Overview, cx) && self.collect(cx),
            ShotPage::WindowsAgentUninstall => {
                let agent = self.core.monitor().agent(id.into());
                self.on(AppPage::Overview, cx) && agent.is_some_and(|agent| agent.state == MonitorAgentState::Running)
            }
            ShotPage::FilesWindows => {
                let sessions = self.core.sessions().state().sessions;
                self.on(AppPage::Terminal, cx) && sessions.iter().any(|s| s.id == session && s.status == SessionStatus::Connected)
            }
            ShotPage::ManageWindows => {
                let m = self.root.read(cx).features.manage.read(cx);
                m.snapshot.system == ManageSystem::Windows && m.model.settled() && m.count(ManageSection::Services).is_some_and(|n| n > 0)
            }
            _ => crate::processes::shot::ready(self.root.read(cx), id, cx),
        }
    }

    async fn begin(&self, id: &str) -> Result<(), String> {
        for (name, size) in FILES {
            let file = MockEntry::File {
                size,
                modified: 1_795_932_120,
                mode: 0o644,
            };
            self.core.mock_put(id.into(), format!("/C:/Users/li/{name}"), file);
        }
        for folder in ["Desktop", "Documents", "Downloads"] {
            self.core.mock_put(id.into(), format!("/C:/Users/li/{folder}"), MockEntry::Folder);
        }
        if self.page == ShotPage::ProcessesWindowsMenu {
            crate::processes::shot::arrange(&self.core).await?
        }
        Ok(())
    }

    fn show(&self, id: &str, w: &mut Window, cx: &mut App) {
        match self.page {
            ShotPage::ManageWindows => {
                let manage = self.root.read(cx).features.manage.clone();
                manage.update(cx, |m, cx| m.jump(id.into(), ManageSection::Services, cx));
                self.shell.update(cx, |s, cx| s.show(Some(AppPage::Manage), w, cx))
            }
            ShotPage::ProcessesWindowsMenu => crate::processes::shot::show(&self.shell, w, cx),
            _ => {}
        }
    }

    async fn finish(&mut self, id: String, session: String, cx: &mut gpui_kit::AsyncWindowContext) -> Result<(), String> {
        match self.page {
            ShotPage::FilesWindows => {
                let files = self.core.files();
                files.open(session.clone()).await.map_err(|e| e.to_string())?;
                files.go(session, "/C:/Users/li".into()).await.map_err(|e| e.to_string())?;
                let _ = cx.update(|_, cx| {
                    if let Some(dock) = self.shell.read(cx).dock().cloned() {
                        dock.update(cx, |dock, cx| dock.activate("files", cx))
                    }
                });
            }
            ShotPage::WindowsAgentUninstall => {
                let prompt = self.core.monitor().uninstall_confirmation(id.clone()).await.ok_or("no confirmation")?;
                let openssh = Some(OpensshOption {
                    label: t("win-openssh-remove"),
                    note: t("win-openssh-remove-note"),
                });
                let _ = cx.update(|w, cx| agent::uninstall(self.root.clone(), id, UninstallPrompt { openssh, ..prompt }, w, cx));
            }
            ShotPage::WindowsAgentStates => {
                let absent = self.agents[0].1.clone();
                let installing = &mut self.agents[1].1;
                *installing = HostMonitor {
                    agent: installing.agent.take(),
                    ..absent.clone()
                };
                let mut blocked = absent;
                if let Some(agent) = &mut blocked.agent {
                    (agent.state, agent.failed, agent.detail) = (MonitorAgentState::Blocked, true, None);
                    agent.note = t("win-agent-blocked")
                }
                self.agents.push(("pc-blocked".into(), blocked));
                let (root, agents) = (self.root.clone(), std::mem::take(&mut self.agents));
                let _ = cx.update(|w, cx| sheet::present(cx.new(|_| Agents(root, agents)).into(), w, cx));
            }
            ShotPage::ProcessesWindowsMenu => {
                let _ = cx.update(|w, cx| {
                    let m = &self.root.read(cx).theme().metrics;
                    let at = gpui_kit::point(px(m.sidebar_width), px(m.h44 + m.h44 + m.h28 + m.h32 * 1.5));
                    crate::ui::press_right(at, w, cx)
                });
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let root = shell.read(cx).store.clone();
    let (core, motion) = (root.read(cx).core().clone(), root.read(cx).theme().motion);
    let mut shot = Shot {
        page,
        shell,
        root,
        core: core.clone(),
        agents: vec![],
    };
    w.spawn(cx, async move |cx| {
        let states = page == ShotPage::WindowsAgentStates;
        let scene = if states { MockDesktopScene::States } else { MockDesktopScene::Mixed };
        let Some(hosts) = core.mock_desktops(scene).await else {
            eprintln!("SHOT {}: mock desktops failed", page.name());
            return;
        };
        if let Some(id) = shot.id(AGENTS[1].0) {
            core.mock_agent(id, MockAgentMode::Installing);
        }
        let id = shot.id(CHOSEN).unwrap_or_default();
        if let Err(error) = shot.begin(&id).await {
            eprintln!("SHOT {}: {error}", page.name());
            return;
        }
        let mut session = String::new();
        for host in if states { hosts } else { vec![id.clone()] } {
            session = core.sessions().connect(host)
        }
        if cx.update(|w, cx| shot.show(&id, w, cx)).is_err() {
            return;
        }
        for _ in 0..1500 {
            let Ok(ready) = cx.update(|_, cx| shot.ready(&id, &session, cx)) else {
                return;
            };
            if ready {
                if let Err(error) = shot.finish(id, session, cx).await {
                    eprintln!("SHOT {}: {error}", page.name());
                    return;
                }
                let _ = cx.update(|w, _| page.after_transition(motion, w));
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await
        }
        eprintln!("SHOT {}: timed out", page.name())
    })
    .detach()
}
