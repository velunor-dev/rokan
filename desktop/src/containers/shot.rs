//! Mirrors Rokan/ProbeShots.swift and ContainerRunSheet.sampleRun. Only the Showcase mock uses these overrides.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use ShotPage::{ContainerImages, ContainerLogs, ContainerRun, ContainerStates, ContainerVolumes};
pub const HOST: &str = "5c020000-0000-4000-8000-000000000000";
pub fn sample() -> RunSpec {
    RunSpec {
        image: "acme/app:2.4.1".into(),
        name: "app-web-2".into(),
        ports: vec!["8081:80/tcp".into()],
        env: vec!["NODE_ENV=production".into(), "LOG_LEVEL=info".into()],
        mounts: vec!["app_cache:/app/.cache".into()],
        restart: "unless-stopped".into(),
    }
}
pub fn setup(page: ShotPage, shell: &Entity<Shell>, w: &mut Window, cx: &mut App) -> bool {
    let root = shell.read(cx).store.clone();
    let s = root.read(cx);
    let mut ids = s.core().hosts().command_targets().into_iter().map(|h| h.id).collect::<Vec<_>>();
    ids.sort();
    let names = [
        "prod-web-01",
        "prod-web-02",
        "prod-db-01",
        "test-api-01",
        "test-worker-01",
        "nas-home",
        "pi-lab",
        "vps-tokyo",
    ];
    let (host, status) = if page == ContainerStates {
        ("5c020000-0000-4000-8000-000000000001", ContainerStatus::PermissionDenied)
    } else {
        (HOST, ContainerStatus::Ready)
    };
    if !s.core().mock_containers(host.into(), status) {
        return false;
    }
    s.features.containers.clone().update(cx, |c, cx| {
        c.sample_hosts = ids.into_iter().zip(names.map(String::from)).collect();
        c.sample_run = page == ContainerRun;
        c.model.watch_target(host.into(), None, false);
        c.refresh(cx)
    });
    shell.update(cx, |s, cx| s.show(Some(AppPage::Containers), w, cx));
    true
}
pub fn logs_ready(s: &Store, cx: &App) -> bool {
    let c = s.features.containers.read(cx);
    c.snapshot.details.as_ref().is_some_and(|d| d.name == "app-web") && c.polling() && !c.logs.lines.is_empty()
}
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let name = page.name();
    if !setup(page, &shell, w, cx) {
        eprintln!("SHOT {name}: missing mock Docker host");
        return;
    }
    let motion = shell.read(cx).store.read(cx).theme().motion;
    w.spawn(cx, async move |cx| {
        for _ in 0..800 {
            let Ok(ready) = cx.update(|_, cx| {
                let shell = shell.read(cx);
                let s = shell.store.read(cx);
                let c = s.features.containers.read(cx);
                match page {
                    ContainerStates => c.snapshot.status == ContainerStatus::PermissionDenied,
                    ContainerImages | ContainerVolumes if c.snapshot.status == ContainerStatus::Ready => {
                        let tab = if page == ContainerImages { Tab::Images } else { Tab::Volumes };
                        if c.snapshot.tab != tab {
                            c.model.set_tab(tab);
                            false
                        } else {
                            c.rows().len() == 5 && c.selected().is_some()
                        }
                    }
                    ContainerRun if logs_ready(s, cx) => {
                        if c.snapshot.sheet.is_none() {
                            c.model.present(Some(ContainerSheet::Run), sample().image)
                        }
                        shell.sheet.is_some()
                    }
                    ShotPage::Containers | ContainerLogs => logs_ready(s, cx),
                    _ => false,
                }
            }) else {
                return;
            };
            if ready {
                let _ = cx.update(|w, _| page.after_transition(motion, w));
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(10)).await
        }
        eprintln!("SHOT {name}: timeout")
    })
    .detach()
}
