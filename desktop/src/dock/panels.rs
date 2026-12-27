//! Mirrors RokanViews/Dock/Panels.swift.
use super::*;
use rokan_app::{app::AppPage, i18n::label_count};

pub fn catalogue(page: AppPage, store: Entity<Store>, cx: &mut App) -> Vec<PanelDef> {
    use AppPage::*;
    let hosts = |cx: &mut App| PanelDef {
        own_header: true,
        summary: |s, _| Some(label_count("ui-panel-hosts-count".into(), s.hosts().total)),
        ..PanelDef::new("hosts", Leading, "ui-panel-hosts", crate::sidebar::panel(page, store.clone(), cx))
    };
    match page {
        Manage => vec![
            PanelDef {
                own_header: true,
                rail: Some(crate::manage::sidebar::compact(store.clone(), cx)),
                ..PanelDef::new("manage-hosts", Leading, "ui-panel-hosts", crate::manage::sidebar::panel(store.clone(), cx))
            },
            PanelDef {
                own_header: true,
                heading: Some(|s, cx| crate::manage::sidebar::title(s.features.manage.read(cx).section())),
                shown: |s, cx| s.features.manage.read(cx).snapshot.detail_shown,
                ..PanelDef::new("manage-detail", Trailing, "ui-nav-manage", crate::manage::inspector::panel(store.clone(), cx))
            },
        ],
        Overview => {
            let mut make = |id, dock, title| PanelDef {
                own_header: true,
                ..PanelDef::new(id, dock, title, crate::overview::panel(id, store.clone(), cx))
            };
            let log = PanelDef {
                shown: |s, _| s.hosts().total > 0,
                summary: |s, _| s.activity().latest.as_ref().map(|a| a.text.clone()),
                count: |s, _| s.activity().unread_alerts,
                ..make("overview-bottom", Bottom, "ui-panel-overview-bottom")
            };
            let detail = PanelDef {
                shown: |s, cx| s.hosts().selected.is_some() || s.overview.read(cx).batch.active() || s.core().tunnels().topology_detail().is_some(),
                summary: |s, _| match &s.hosts().selected {
                    Some(host) => Some(host.name.clone()),
                    None => s.core().tunnels().topology_detail().map(|link| link.title),
                },
                ..make("host-detail", Trailing, "ui-host-detail")
            };
            let results = PanelDef {
                shown: |s, _| !s.batches().is_empty(),
                ..make("batch-results", Bottom, "ui-batch-results")
            };
            vec![hosts(cx), log, detail, results]
        }
        Terminal => vec![
            hosts(cx),
            crate::files::panel("files", store.clone(), cx),
            crate::transfers::panel("transfers", store.clone(), cx),
            crate::forwards::panel("forwards", store.clone(), cx),
            PanelDef {
                summary: |s, _| Some(label_count("ui-command-history-count".into(), s.commands().entries.len() as u32)),
                ..PanelDef::new(
                    "command-history",
                    Bottom,
                    "ui-command-history",
                    crate::terminal::page::panel("command-history", store.clone(), cx),
                )
            },
            crate::monitor::panel("monitor", store.clone(), cx),
            crate::processes::panel("processes", store.clone(), cx),
            crate::monitor::panel("system", store.clone(), cx),
            PanelDef::new(
                "commands",
                Trailing,
                "ui-panel-commands",
                crate::terminal::page::panel("commands", store.clone(), cx),
            ),
        ],
        Transfers => vec![
            crate::transfers::panel("transfers-filter", store.clone(), cx),
            crate::transfers::panel("transfer-detail", store.clone(), cx),
        ],
        Containers => vec![
            crate::containers::panel("container-hosts", store.clone(), cx),
            crate::containers::panel("container-detail", store.clone(), cx),
            crate::containers::panel("container-console", store.clone(), cx),
        ],
        Forwards => vec![
            crate::forwards::panel("forwards-filter", store.clone(), cx),
            crate::forwards::panel("forward-detail", store.clone(), cx),
        ],
        Ai => vec![
            crate::ai::panel("ai-sidebar", store.clone(), cx),
            crate::ai::panel("ai-history", store.clone(), cx),
            crate::ai::panel("ai-detail", store.clone(), cx),
        ],
        Costs => vec![
            crate::costs::panel("costs-filter", store.clone(), cx),
            crate::costs::panel("cost-detail", store.clone(), cx),
        ],
        Plugins => vec![
            crate::plugins::panel("plugins-filter", store.clone(), cx),
            crate::plugins::panel("plugins-detail", store.clone(), cx),
        ],
        Settings => vec![],
    }
}

pub fn pulses(page: AppPage) -> &'static [ModelId] {
    use ModelId::*;
    match page {
        AppPage::Overview => &[Tunnels, Costs],
        AppPage::Terminal => &[Files, Transfers, Forwards, Monitor, Processes],
        AppPage::Transfers => &[Transfers],
        AppPage::Forwards => &[Forwards],
        AppPage::Manage => &[Manage],
        AppPage::Containers => &[Containers],
        AppPage::Ai => &[Ai],
        AppPage::Costs => &[Costs],
        AppPage::Plugins => &[Plugins],
        _ => &[],
    }
}
