use super::*;
use crate::backend::mock::{MockBackend, MockScenario, SHOWCASE_HOSTS, method};
use crate::backend::{Backend, BackendError};
use crate::settings::{ColumnState, QuickClick, SortState};
use crate::testing::{make, settle, start};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionProfile, SecretChange};
use rokan_core::import::Incomplete;
use std::collections::HashSet;

fn draft(name: &str) -> ConnectionDraft {
    crate::testing::draft(name, &format!("{}.example", name.to_lowercase()), vec![AuthRef::Agent], Vec::new())
}

async fn add(mock: &MockBackend, draft: ConnectionDraft) -> ConnectionProfile {
    mock.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep).await.unwrap()
}

async fn group(mock: &MockBackend, parent: Option<Uuid>, name: &str) -> Uuid {
    mock.create_group(parent, name.into()).await.unwrap().id
}

async fn loaded(app: &crate::app::App) -> Arc<Hosts> {
    let hosts = app.hosts();
    hosts.reload().await.unwrap();
    hosts
}

fn names(hosts: &Hosts) -> Vec<String> {
    hosts.rows(0, hosts.state().shown).rows.into_iter().map(|row| row.name).collect()
}

fn shown(hosts: &Hosts, scope: Scope) -> u32 {
    hosts.set_scope(scope);
    hosts.state().shown
}

#[tokio::test]
async fn filters_scopes_and_sort_persist_only_supported_columns() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let ops = group(&mock, None, "ops").await;
    let edge = group(&mock, Some(ops), "edge").await;
    let mut web2 = draft("web2");
    (web2.port, web2.group, web2.tags) = (2222, Some(edge), vec!["prod".into()]);
    let mut web10 = draft("web10");
    web10.favorite = true;
    let mut db = draft("db-main");
    db.group = Some(ops);
    let mut xen = draft("xen");
    (xen.port, xen.tags) = (2200, vec!["prod".into()]);
    let mut zed = draft("zed");
    (zed.user, zed.auth, zed.incomplete) = (String::new(), Vec::new(), vec![Incomplete::MissingUser]);
    for draft in [zed, web10, xen, draft("Yak"), web2, db] {
        add(&mock, draft).await;
    }
    let column = ColumnState {
        id: "host".into(),
        visible: false,
        user_set: true,
        width: Some(150),
    };
    app.settings().set_columns("hosts".into(), vec![column.clone()]).wait().await.unwrap();
    let hosts = loaded(&app).await;
    hosts.set_grouped(false).await.unwrap();
    let state = hosts.state();
    assert_eq!((state.total, state.shown, state.grouped), (6, 6, false));
    assert_eq!(names(&hosts), ["db-main", "web2", "web10", "xen", "Yak", "zed"]);
    assert_eq!(state.tags, ["prod"]);

    hosts.set_query("WEB  Prod".into());
    assert_eq!(names(&hosts), ["web2"]);
    assert_eq!(hosts.state().query, "WEB  Prod");
    hosts.set_query("YÁK".into());
    assert_eq!(names(&hosts), ["Yak"]);
    hosts.set_query("\u{301}".into());
    assert!(names(&hosts).is_empty());
    hosts.set_query(String::new());
    assert_eq!(shown(&hosts, Scope::Tag { tag: "prod".into() }), 2);
    assert_eq!(shown(&hosts, Scope::Favorites), 1);
    assert_eq!(names(&hosts), ["web10"]);
    assert_eq!(shown(&hosts, Scope::Group { id: ops.to_string() }), 2);
    assert_eq!(names(&hosts), ["db-main", "web2"]);
    assert_eq!(shown(&hosts, Scope::Group { id: edge.to_string() }), 1);
    assert_eq!(shown(&hosts, Scope::Group { id: "not-a-uuid".into() }), 0);
    assert_eq!(shown(&hosts, Scope::All), 6);

    hosts.set_sort("port".into(), false).await.unwrap();
    assert_eq!(names(&hosts), ["web2", "xen", "db-main", "web10", "Yak", "zed"]);
    let sort = SortState {
        column: "port".into(),
        ascending: false,
    };
    assert_eq!(hosts.state().sort, sort);

    for column in [
        "tags", "bogus", "os", "cpu", "memory", "disk", "load", "network", "latency", "expires", "uptime", "kernel", "actions",
    ] {
        assert!(hosts.set_sort(column.into(), true).await.is_err(), "{column}");
    }
    assert_eq!(hosts.state().sort, sort);
    let saved = app.settings().table("hosts".into()).unwrap();
    assert_eq!((saved.columns, saved.sort, saved.grouped), (vec![column], Some(sort), false));
}

#[tokio::test]
async fn status_counts_tags_and_filters() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let hosts = loaded(&app).await;
    let [web, db, offline, _, _, staging, ..] = SHOWCASE_HOSTS;
    hosts.set_sessions(
        1,
        HashMap::from([(web, HostStatus::Connected { sessions: 1 }), (db, HostStatus::Connected { sessions: 2 })]),
    );
    assert!(hosts.update_alerting(HashSet::from([db, staging, Uuid::from_u128(99)])));
    assert!(!hosts.update_alerting(HashSet::from([db, staging, Uuid::from_u128(99)])));
    let state = hosts.state();
    assert_eq!(
        (state.total, state.connected, state.alerting, state.favorites),
        (SHOWCASE_HOSTS.len() as u32, 2, 2, 2)
    );
    let profiles = mock.connections().await.unwrap();
    let counted: Vec<TagCount> = state
        .tags
        .iter()
        .map(|tag| TagCount {
            name: tag.clone(),
            count: profiles.iter().filter(|profile| profile.tags.contains(tag)).count() as u32,
        })
        .collect();
    assert!(!counted.is_empty());
    assert_eq!(state.tag_counts, counted);
    assert_eq!(state.status_filter, HostStatusFilter::All);
    let counts: Vec<_> = state.filters.iter().map(|item| (item.filter, item.count)).collect();
    use HostStatusFilter::*;
    assert_eq!(counts, [(All, state.total), (Connected, 2), (Disconnected, state.total - 2), (Alerting, 2)]);

    let ids = |hosts: &Hosts| -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = hosts.rows(0, 100).rows.iter().map(|row| row.id.parse().unwrap()).collect();
        ids.sort();
        ids
    };
    hosts.set_status_filter(HostStatusFilter::Connected);
    assert_eq!((hosts.state().status_filter, ids(&hosts)), (HostStatusFilter::Connected, vec![web, db]));
    hosts.set_status_filter(HostStatusFilter::Alerting);
    assert_eq!(ids(&hosts), [db, staging]);
    hosts.set_scope(Scope::Favorites);
    assert_eq!(ids(&hosts), [db]);
    hosts.set_scope(Scope::All);
    hosts.set_status_filter(HostStatusFilter::Disconnected);
    assert_eq!(hosts.state().shown, SHOWCASE_HOSTS.len() as u32 - 2);
    assert!(!ids(&hosts).contains(&web) && ids(&hosts).contains(&offline));
    let shown = hosts.state().revision;
    hosts.set_sessions(2, HashMap::from([(web, HostStatus::Connected { sessions: 1 })]));
    assert_eq!(hosts.state().shown, SHOWCASE_HOSTS.len() as u32 - 1);
    assert!(hosts.update_alerting(HashSet::new()));
    assert!(hosts.state().revision > shown);
    assert_eq!((hosts.state().alerting, hosts.state().connected), (0, 1));
    hosts.set_status_filter(HostStatusFilter::All);
    assert_eq!(hosts.state().shown, SHOWCASE_HOSTS.len() as u32);
}

#[tokio::test]
async fn the_page_names_its_scope_and_tells_why_it_is_empty() {
    use crate::backend::mock::SHOWCASE_DATABASES;
    let (app, _mock, _rec) = make(MockScenario::Showcase).await;
    let hosts = loaded(&app).await;
    let tag = hosts.state().tags[0].clone();
    for (scope, title) in [
        (Scope::Favorites, "Favorites".to_owned()),
        (Scope::Recent, "Recent".into()),
        (
            Scope::Group {
                id: SHOWCASE_DATABASES.to_string(),
            },
            "Databases".into(),
        ),
        (Scope::Group { id: Uuid::nil().to_string() }, String::new()),
        (Scope::Tag { tag: tag.clone() }, format!("#{tag}")),
        (Scope::All, "All Hosts".into()),
    ] {
        hosts.set_scope(scope);
        assert_eq!(hosts.state().title, title);
    }
    let shown = || (hosts.state().content, hosts.state().no_match_note);
    assert_eq!(shown(), (HostsContent::Table, None));
    hosts.set_status_filter(HostStatusFilter::Connected);
    assert_eq!(shown(), (HostsContent::NoMatch, None));
    hosts.set_query("zzz".into());
    let note = i18n::tf(
        "ui-hosts-no-match-note",
        &[("query", Arg::Str("zzz".into())), ("filter", Arg::Str("Connected".into()))],
    );
    assert_eq!(shown(), (HostsContent::NoMatch, Some(note)));

    let (app, ..) = make(MockScenario::FirstRun).await;
    let hosts = app.hosts();
    hosts.inner.lock().loading = true;
    assert_eq!(hosts.state().content, HostsContent::Loading);
    hosts.reload().await.unwrap();
    assert_eq!(hosts.state().content, HostsContent::Empty);
}

#[test]
fn group_lines_follow_the_page_the_filter_and_the_toggled_groups() {
    let node = |id: &str, parent: Option<&str>, members, matching| GroupNode {
        id: id.into(),
        parent: parent.map(str::to_owned),
        name: id.into(),
        count: members,
        members,
        matching,
    };
    let groups = [
        node("a", None, 2, 3),
        node("b", Some("a"), 1, 1),
        node("c", None, 4, 0),
        node("d", Some("a"), 0, 0),
    ];
    let cases: [(bool, bool, &[Option<&str>], &str); 7] = [
        (false, false, &[], "+a0 +c0"),
        (false, false, &[Some("a")], "-a0 +b1 +d1 a:2@1 +c0"),
        (false, true, &[Some("a"), Some("b"), Some("c")], "-a0 -b1 b:1@2 +d1 a:2@1 -c0 c:4@1"),
        (true, false, &[], "-a0 a:2@0 -b1 b:1@1 -d1 -c0 c:4@0 - :3@0"),
        (true, false, &[Some("a"), None], "+a0 -c0 c:4@0 +"),
        (true, true, &[], "-a0 a:2@0 -b1 b:1@1 - :3@0"),
        (true, true, &[Some("b")], "-a0 a:2@0 +b1 - :3@0"),
    ];
    for (terminal, filtered, toggled, expected) in cases {
        let toggled = toggled.iter().map(|id| id.map(str::to_owned)).collect();
        let lines = group_lines(groups.to_vec(), 3, filtered, terminal, toggled);
        let sign = |open| if open { "-" } else { "+" };
        let shown: Vec<_> = lines
            .into_iter()
            .map(|line| match line {
                GroupLine::Group { group, depth, open } => format!("{}{}{depth}", sign(open), group.id),
                GroupLine::Ungrouped { open } => sign(open).into(),
                GroupLine::Hosts { group, count, depth } => format!("{}:{count}@{depth}", group.unwrap_or_default()),
            })
            .collect();
        assert_eq!(shown.join(" "), expected, "{terminal} {filtered}");
    }
}

#[tokio::test]
async fn recent_scope() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 25, groups: 0 }).await;
    let all = mock.connections().await.unwrap();
    let latest = all.iter().filter_map(|profile| profile.last_used_at).max().unwrap();
    let touched = [(4, 500), (0, 300), (7, 900), (2, 100), (9, 700)];
    for (i, at) in touched {
        mock.touch_connection(all[i].id, latest + at).await.unwrap();
    }
    let mut untouched: Vec<&ConnectionProfile> = (0..all.len()).filter(|i| touched.iter().all(|(t, _)| t != i)).map(|i| &all[i]).collect();
    untouched.sort_by_key(|profile| std::cmp::Reverse(profile.last_used_at));
    let expected: Vec<_> = [7, 9, 4, 0, 2]
        .iter()
        .map(|i| all[*i].name.clone())
        .chain(untouched.iter().take(15).map(|profile| profile.name.clone()))
        .collect();
    add(&mock, draft("never")).await;
    let hosts = loaded(&app).await;
    hosts.set_scope(Scope::Recent);
    assert_eq!(names(&hosts), expected);
    assert!(hosts.state().sections.is_empty());
    hosts.set_sort("name".into(), false).await.unwrap();
    assert_eq!(names(&hosts), expected);
    assert_eq!((hosts.state().shown, hosts.state().total), (20, 26));
    hosts.set_query("never".into());
    assert_eq!(hosts.state().shown, 0);
    hosts.set_scope(Scope::All);
    let rows = hosts.rows(0, 10).rows;
    assert_eq!(
        rows.iter().map(|row| (row.name.as_str(), row.last_used.as_str())).collect::<Vec<_>>(),
        [("never", "")]
    );
}

#[tokio::test]
async fn rows_paging() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 10, groups: 0 }).await;
    add(&mock, draft("zz-never")).await;
    let hosts = loaded(&app).await;
    let page = |offset, limit| hosts.rows(offset, limit).rows.into_iter().map(|row| row.name).collect::<Vec<_>>();
    assert_eq!(page(2, 2), ["cache-8", "db-1"]);
    assert_eq!(page(8, 5), ["web-6", "web-9", "zz-never"]);
    assert!(page(11, 5).is_empty());
    assert!(page(u32::MAX, u32::MAX).is_empty());
    let row = &hosts.rows(0, 1).rows[0];
    assert_eq!((row.port, row.user.as_str(), row.status.clone()), (22, "root", HostStatus::Idle));
    assert_eq!((row.group.as_str(), row.auth.as_str()), ("", "Local ssh-agent"));
    assert!(!row.last_used.is_empty());
    assert_eq!(hosts.rows(10, 1).rows[0].last_used, "");

    let snapshot = hosts.state();
    hosts.set_query("db".into());
    assert_eq!(hosts.state().revision, snapshot.revision + 1);
    assert!(hosts.rows(0, 10).revision > snapshot.revision);
    hosts.set_scope(Scope::Favorites);
    assert_eq!(hosts.state().revision, snapshot.revision + 2);
    hosts.reload().await.unwrap();
    assert_eq!(hosts.state().revision, snapshot.revision + 3);

    assert_eq!(hosts.state().shown, 0);
    hosts.set_scope(Scope::All);
    hosts.set_query(String::new());
    let first = Uuid::parse_str(&hosts.rows(0, 1).rows[0].id).unwrap();
    hosts.set_sessions(1, HashMap::from([(first, HostStatus::Connected { sessions: 2 })]));
    assert_eq!(hosts.rows(0, 1).rows[0].status, HostStatus::Connected { sessions: 2 });
    hosts.set_sort("status".into(), false).await.unwrap();
    assert_eq!(hosts.rows(10, 1).rows[0].status, HostStatus::Connected { sessions: 2 });
}

#[tokio::test]
async fn grouped_sections() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let alpha = group(&mock, None, "alpha").await;
    let beta = group(&mock, None, "beta").await;
    for (name, group) in [("b2", beta), ("a2", alpha), ("aaa", alpha), ("b1", beta)] {
        let mut draft = draft(name);
        draft.group = Some(group);
        add(&mock, draft).await;
    }
    let loose = add(&mock, draft("0-loose")).await;
    let hosts = loaded(&app).await;
    let section = |group: Option<Uuid>, title: &str, start, count, header| Section {
        header,
        collapsed: false,
        group: group.map(|id| id.to_string()),
        title: title.into(),
        start,
        count,
    };
    let state = hosts.state();
    assert!(state.grouped);
    assert_eq!(
        state.sections,
        [
            section(Some(alpha), "alpha", 0, 2, 0),
            section(Some(beta), "beta", 2, 2, 3),
            section(None, "Ungrouped", 4, 1, 6)
        ]
    );
    assert_eq!(names(&hosts), ["a2", "aaa", "b1", "b2", "0-loose"]);
    assert_eq!(hosts.rows(0, 1).rows[0].group, "alpha");

    assert_eq!(state.display_count, 8);
    let before = rec.changed().len();
    hosts.select_host(Some(loose.id.to_string()));
    hosts.toggle_section(Some(alpha.to_string()));
    hosts.toggle_section(None);
    assert_eq!(rec.changed()[before..], [ModelId::Hosts; 3]);
    let folded = hosts.state();
    assert_eq!(folded.revision, state.revision);
    assert_eq!(folded.display_count, 5);
    assert_eq!(
        folded.sections.iter().map(|s| (s.header, s.collapsed)).collect::<Vec<_>>(),
        [(0, true), (1, false), (4, true)]
    );
    hosts.toggle_section(None);
    assert_eq!(hosts.state().display_count, 6);
    hosts.set_sessions(1, HashMap::from([(loose.id, HostStatus::Connected { sessions: 2 })]));
    assert_eq!(hosts.state().selected.unwrap().status, HostStatus::Connected { sessions: 2 });
    let page = hosts.group_hosts(None, 0, 1);
    assert_eq!(
        page.hosts,
        [GroupHost {
            id: loose.id.to_string(),
            name: "0-loose".into(),
            status: HostStatus::Connected { sessions: 2 },
            status_text: "Connected, 2 sessions".into()
        }]
    );
    hosts.set_grouped(false).await.unwrap();
    assert!(hosts.state().sections.is_empty());
    assert_eq!(hosts.state().display_count, 5);
    hosts.select_host(None);
    assert!(hosts.state().selected.is_none());
    assert_eq!(names(&hosts)[0], "0-loose");
    let (app, _rec) = start(mock.clone(), "en-US").await;
    let hosts = loaded(&app).await;
    assert!(!hosts.state().grouped);
    assert!(hosts.state().sections.is_empty());

    hosts.set_grouped(true).await.unwrap();
    assert_eq!(hosts.state().sections.len(), 3);
    mock.touch_connection(loose.id, 100).await.unwrap();
    hosts.reload().await.unwrap();
    hosts.set_scope(Scope::Recent);
    assert!(hosts.state().grouped);
    assert!(hosts.state().sections.is_empty());
}

#[tokio::test]
async fn lookup_by_id_after_a_stale_reload_ignores_the_query() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await.id;
    let hosts = app.hosts();
    let gate = mock.gate(method::CONNECTIONS, 1);
    let first = tokio::spawn({
        let hosts = hosts.clone();
        async move { hosts.reload().await }
    });
    gate.entered().await;
    assert!(hosts.state().loading);
    let b = add(&mock, draft("beta")).await.id;
    hosts.reload().await.unwrap();
    assert_eq!(names(&hosts), ["alpha", "beta"]);
    assert!(!hosts.state().loading);
    add(&mock, draft("c")).await;
    gate.release();
    first.await.unwrap().unwrap();
    settle(&app).await;
    assert_eq!(names(&hosts), ["alpha", "beta"]);
    assert!(!hosts.state().loading);
    hosts.set_query("beta".into());
    let row = hosts.row(a.to_string()).unwrap();
    assert_eq!((row.id, row.name), (a.to_string(), "alpha".to_owned()));
    assert_eq!(hosts.row(b.to_string()), hosts.rows(0, 1).rows.into_iter().next());
    hosts.delete(vec![a.to_string()], Vec::new()).await.unwrap();
    assert_eq!(hosts.row(a.to_string()), None);
    assert_eq!(hosts.row("nope".into()), None);
}

#[tokio::test]
async fn menu_items() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let plain = add(&mock, draft("plain")).await.id.to_string();
    let mut broken = draft("broken");
    (broken.user, broken.incomplete) = (String::new(), vec![Incomplete::MissingUser]);
    let broken = add(&mock, broken).await.id.to_string();
    let mut starred = draft("starred");
    starred.favorite = true;
    let starred = add(&mock, starred).await.id.to_string();
    let hosts = loaded(&app).await;
    let items = |ids: &[&String]| {
        hosts
            .menu(ids.iter().map(|id| (*id).clone()).collect())
            .into_iter()
            .map(|item| (item.action, item.enabled))
            .collect::<Vec<_>>()
    };
    use HostAction::*;
    let single = |complete, favorite, pin| {
        let mut items = vec![
            (Connect, true),
            (Edit, true),
            (RouteTest, true),
            (ForwardToHost, true),
            (DuplicateConnection, true),
            (favorite, true),
            (CopyAddress, true),
            (MoveToGroup, true),
            (Disconnect, false),
            (Delete, true),
        ];
        if pin {
            items.insert(6, (PinToMenuBar, complete));
        }
        items
    };
    assert_eq!(items(&[&plain]), single(true, Favorite, true));
    assert_eq!(items(&[&broken]), single(false, Favorite, true));
    assert_eq!(hosts.row(broken.clone()).unwrap().status, HostStatus::Idle);
    assert!(hosts.requires_edit(broken.clone()));
    assert!(!hosts.requires_edit(plain.clone()));
    assert_eq!(items(&[&starred]), single(true, Unfavorite, true));
    let multi = |favorite, unfavorite| {
        vec![
            (Favorite, favorite),
            (Unfavorite, unfavorite),
            (MonitorLatency, false),
            (MoveToGroup, true),
            (Delete, true),
        ]
    };
    assert_eq!(items(&[&plain, &starred]), multi(true, true));
    assert_eq!(items(&[&plain, &broken]), multi(true, false));
    assert_eq!(items(&[&starred, &"nope".to_owned()]), single(true, Unfavorite, false));
    assert!(items(&[&"nope".to_owned()]).is_empty());

    hosts.set_favorite(vec![plain.clone(), broken.clone()], true).await.unwrap();
    assert_eq!(items(&[&plain, &broken]), multi(false, true));
    let connected = HashMap::from([(Uuid::parse_str(&plain).unwrap(), HostStatus::Connected { sessions: 1 })]);
    hosts.set_sessions(1, connected);
    assert_eq!(items(&[&plain, &broken])[2], (MonitorLatency, true));
    assert!(items(&[&plain]).contains(&(Disconnect, true)));
    assert!(hosts.set_favorite(vec!["nope".into()], true).await.is_err());
    hosts.set_tags(plain.clone(), vec![" lab ".into(), "lab".into()]).await.unwrap();
    assert_eq!(hosts.state().tags, ["lab"]);
}

#[tokio::test]
async fn group_actions() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let hosts = loaded(&app).await;
    let ops = hosts.create_group(None, "ops".into()).await.unwrap();
    let edge = hosts.create_group(Some(ops.clone()), "edge".into()).await.unwrap();
    let id = add(&mock, draft("web")).await.id.to_string();
    hosts.move_to_group(vec![id.clone()], Some(edge.clone()), None).await.unwrap();
    let path = |hosts: &Hosts| hosts.rows(0, 1).rows[0].group.clone();
    let node = |id: &String, parent: Option<&String>, name: &str, count, members| GroupNode {
        id: id.clone(),
        parent: parent.cloned(),
        name: name.into(),
        count,
        members,
        matching: count,
    };
    assert_eq!(path(&hosts), "ops / edge");
    assert_eq!(hosts.state().groups, [node(&ops, None, "ops", 1, 0), node(&edge, Some(&ops), "edge", 1, 1)]);

    hosts.rename_group(ops.clone(), "infra".into()).await.unwrap();
    assert_eq!(path(&hosts), "infra / edge");
    let lab = hosts.create_group(None, "lab".into()).await.unwrap();
    assert_eq!(
        hosts.state().groups,
        [
            node(&ops, None, "infra", 1, 0),
            node(&edge, Some(&ops), "edge", 1, 1),
            node(&lab, None, "lab", 0, 0)
        ]
    );
    assert!(hosts.create_group(Some(ops.clone()), "edge".into()).await.is_err());
    assert!(hosts.rename_group(lab.clone(), "infra".into()).await.is_err());
    assert!(hosts.create_group(Some("nope".into()), "x".into()).await.is_err());

    hosts.delete_group(ops).await.unwrap();
    assert_eq!(path(&hosts), "edge");
    assert_eq!(hosts.state().groups, [node(&edge, None, "edge", 1, 1), node(&lab, None, "lab", 0, 0)]);
    hosts.move_to_group(vec![id], None, None).await.unwrap();
    assert_eq!(path(&hosts), "");
}

#[tokio::test]
async fn jump_dependencies_block_deletion_and_appear_in_rows() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let hop = add(&mock, draft("hop")).await;
    let mut bastion = draft("bastion");
    bastion.jump = vec![hop.id];
    add(&mock, bastion).await;
    let x = add(&mock, draft("x")).await;
    let y = add(&mock, draft("y")).await;
    let hosts = loaded(&app).await;
    let Err(AppError::Failed { message }) = hosts.delete(vec![hop.id.to_string(), x.id.to_string(), y.id.to_string()], Vec::new()).await else {
        panic!("deleting a jump host in use succeeded");
    };
    assert!(message.contains("bastion") && message.contains("hop"), "{message}");
    assert_eq!(names(&hosts), ["bastion", "hop"]);

    let bastion = mock.connections().await.unwrap().into_iter().find(|profile| profile.name == "bastion").unwrap();
    let z = add(&mock, draft("z")).await;
    hosts.reload().await.unwrap();
    let Err(AppError::Failed { message }) = hosts.delete(vec![hop.id.to_string(), bastion.id.to_string()], Vec::new()).await else {
        panic!("deleting a jump host in use succeeded");
    };
    assert_eq!(message, "hop: jump host of bastion");
    assert_eq!(names(&hosts), ["hop", "z"]);
    assert!(hosts.delete(vec![z.id.to_string()], Vec::new()).await.is_ok());

    let edge = add(&mock, draft("edge")).await;
    let mut inner = draft("inner");
    inner.jump = vec![hop.id, edge.id];
    let inner = add(&mock, inner).await;
    let hosts = loaded(&app).await;
    let id = inner.id.to_string();
    let selected = HashSet::from([id.clone()]);
    assert_eq!(hosts.selected_ids(&selected), std::slice::from_ref(&id));
    assert_eq!(hosts.batch_row(&id), Some((inner.name, inner.user, false)));
    let targets = hosts.batch_targets(Some(&selected));
    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets[0].route.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        [hop.id.to_string(), edge.id.to_string(), id]
    );
    let jumps: Vec<(String, String)> = hosts.rows(0, hosts.state().shown).rows.into_iter().map(|row| (row.name, row.jump)).collect();
    let expected = [("edge", ""), ("hop", ""), ("inner", "hop → edge")].map(|(name, jump)| (name.to_string(), jump.to_string()));
    assert_eq!(jumps, expected, "multi-hop route");
}

#[tokio::test]
async fn search_groups_current_then_connected_by_latency_before_limiting() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let mut ids = Vec::new();
    for n in 0..25 {
        ids.push(add(&mock, draft(&format!("node-{n:02}"))).await.id);
    }
    let hosts = loaded(&app).await;
    hosts.set_sessions(1, ids[21..].iter().map(|&id| (id, HostStatus::Connected { sessions: 1 })).collect());
    let ranked = |q: &str| {
        let latency = HashMap::from([(ids[22].to_string(), 42), (ids[23].to_string(), 7)]);
        hosts.global_matches(q, Some(ids[24].to_string()), latency, HashMap::new())
    };
    let hits = ranked("node");
    assert_eq!(hits.len(), 20);
    assert!(hits[0].current);
    assert_eq!(&hits[..4], ranked(""));
    assert_eq!(
        hits[..4].iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["node-24", "node-23", "node-22", "node-21"]
    );
    assert_eq!(hits[1].latency, Some(7));
    assert!(hits[3].connected && !hits[4].connected);
}

#[tokio::test]
async fn search_scoring() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut api = draft("api");
    api.host = "web-1.internal".into();
    let api = add(&mock, api).await;
    for draft in [draft("my-web-1"), draft("web-10"), draft("web-1")] {
        add(&mock, draft).await;
    }
    for n in 0..25 {
        add(&mock, draft(&format!("node-{n}"))).await;
    }
    let hosts = loaded(&app).await;
    let found = |query: &str| app.global_search(query.into(), None).into_iter().map(|result| result.name).collect::<Vec<_>>();
    assert_eq!(found("web-1"), ["web-1", "web-10", "my-web-1", "api"]);
    assert_eq!(found("WEB int"), ["api"]);
    assert_eq!(found("node").len(), 20);
    assert!(found("  ").is_empty());
    assert!(found("\u{301}").is_empty());
    assert!(found("web \u{301}").is_empty());
    let result = &app.global_search("api".into(), None)[0];
    assert_eq!((result.kind, result.detail.as_str()), (SearchKind::Host, "Not connected"));
    hosts.set_sessions(1, HashMap::from([(api.id, HostStatus::Connected { sessions: 1 })]));
    assert_eq!(found(""), ["api"]);
    assert_eq!(app.global_search("api".into(), None)[0].detail, i18n::t("ui-host-status-connected"));
    assert_eq!(found("web-1")[0], "web-1");
}

#[tokio::test]
async fn auth_and_last_used_render_in_the_requested_language() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let plain = mock.generate_key("plain".into()).await.unwrap().id;
    let mut keyed = draft("web");
    let other = mock.generate_key("second".into()).await.unwrap().id;
    keyed.auth = vec![AuthRef::Key(plain), AuthRef::Key(other)];

    let mut password = draft("password");
    password.auth = vec![AuthRef::Password, AuthRef::KeyboardInteractive];
    let password = add(&mock, password).await;
    mock.touch_connection(password.id, 1_000_000).await.unwrap();
    let web = add(&mock, keyed).await;
    let hosts = loaded(&app).await;
    let row = |lang| {
        let row = hosts.page(0, 1, lang, 1_000_030).rows.remove(0);
        [row.auth, row.last_used, row.status_text]
    };
    assert_eq!(row("zh-Hans"), ["密码 · 键盘交互", "刚刚", "未连接"]);
    assert_eq!(row("en"), ["Password · Keyboard-interactive", "just now", "Not connected"]);
    let reason = "error-connection-changed".to_owned();
    hosts.set_sessions(1, HashMap::from([(password.id, HostStatus::LoginFailed { reason })]));
    assert!(row("zh-Hans")[2].contains("此主机的设置已在其他位置修改") && row("en")[2].contains("changed elsewhere"));
    let auth = |lang| hosts.page(1, 1, lang, 0).rows.remove(0).auth;
    assert_eq!(auth("en"), "SSH key · SSH key");
    assert_eq!(auth("zh-Hans"), "SSH 密钥 · SSH 密钥");

    let editor = app.editor();
    editor.open(Some(web.id.to_string()), None).await.unwrap();
    let titles: Vec<String> = editor.state().options.keys.into_iter().map(|choice| choice.title).collect();
    assert_eq!(titles, ["plain · SHA256:mock1", "second · SHA256:mock2"]);
    assert_eq!(hosts.login_key(web.id), None);
    let mut db = draft("db");
    db.auth = vec![AuthRef::Key(plain)];
    let db = add(&mock, db).await;
    hosts.reload().await.unwrap();
    assert_eq!(hosts.login_key(db.id).as_deref(), Some("plain"));
}

fn io() -> BackendError {
    BackendError::Io(std::io::Error::other("injected"))
}

#[tokio::test]
async fn refresh_failures_preserve_favorite_changes_and_new_group_ids() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let x = add(&mock, draft("x")).await;
    let hosts = loaded(&app).await;
    assert_eq!(hosts.state().refresh_error, None);
    mock.fail_next(method::CONNECTIONS, io());
    let notified = rec.changed().len();
    assert_eq!(hosts.set_favorite(vec![x.id.to_string()], true).await, Ok(()));
    let state = hosts.state();
    assert_eq!(state.refresh_error.as_deref(), Some("File read or write failed"));
    assert!(!state.loading);
    assert!(rec.changed()[notified..].contains(&ModelId::Hosts));
    assert!(!hosts.rows(0, 1).rows[0].favorite, "the last good list stays");
    assert!(mock.connections().await.unwrap()[0].favorite);
    mock.fail_next(method::GROUPS, io());
    assert!(hosts.reload().await.is_err());
    assert!(hosts.state().refresh_error.is_some());
    hosts.reload().await.unwrap();
    assert_eq!(hosts.state().refresh_error, None);
    assert!(hosts.rows(0, 1).rows[0].favorite);
    mock.fail_next(method::GROUPS, io());
    let id = hosts.create_group(None, "ops".into()).await.expect("the group was created");
    hosts.reload().await.unwrap();
    assert_eq!(hosts.state().groups.iter().map(|group| &group.id).collect::<Vec<_>>(), [&id]);
}

#[tokio::test]
async fn delete_reports_only_delete_failures() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let x = add(&mock, draft("x")).await;
    let hosts = loaded(&app).await;
    mock.fail_next(method::CONNECTIONS, io());
    assert_eq!(hosts.delete(vec![x.id.to_string()], Vec::new()).await, Ok(()));
    mock.fail_next(method::CONNECTIONS, io());
    let missing = Uuid::from_u128(999).to_string();
    let Err(AppError::Failed { message }) = hosts.delete(vec!["nope".into(), missing], Vec::new()).await else {
        panic!("deleting unknown connections succeeded");
    };
    assert_eq!(message, "Host not found\nHost not found");
}

#[tokio::test]
async fn in_use_names_after_reload() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let hop = add(&mock, draft("hop")).await;
    let mut bastion = draft("bastion");
    bastion.jump = vec![hop.id];
    let bastion = add(&mock, bastion).await;
    let hosts = loaded(&app).await;
    let mut late = draft("late");
    late.jump = vec![hop.id];
    add(&mock, late).await;
    let Err(AppError::Failed { message }) = hosts.delete(vec![hop.id.to_string(), bastion.id.to_string()], Vec::new()).await else {
        panic!("deleting a jump host in use succeeded");
    };
    assert_eq!(message, "hop: jump host of bastion, late");
}

#[tokio::test]
async fn address_format() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut plain = draft("a");
    plain.host = "a.example".into();
    let mut ported = plain.clone();
    ported.port = 2222;
    let mut v6 = ported.clone();
    v6.host = "[::1]".into();
    let ids = [add(&mock, plain).await.id, add(&mock, ported).await.id, add(&mock, v6).await.id];
    let hosts = loaded(&app).await;
    let addresses: Vec<_> = ids.iter().map(|id| hosts.address(id.to_string())).collect();
    assert_eq!(addresses, ["root@a.example", "root@a.example:2222", "root@[::1]:2222"]);
    assert_eq!(hosts.address("nope".into()), "");
}

#[test]
fn natural_order() {
    let mut names = ["web10", "web2", "Web1", "db", "web02x", "web2a", ""];
    names.sort_by(|a, b| natural(&a.to_lowercase(), &b.to_lowercase()));
    assert_eq!(names, ["", "db", "Web1", "web2", "web2a", "web02x", "web10"]);
}

#[tokio::test]
async fn group_hosts() {
    use crate::backend::mock::SHOWCASE_DATABASES;
    let (app, _mock, _rec) = make(MockScenario::Showcase).await;
    let hosts = loaded(&app).await;
    let names = |group: Option<String>, offset, limit| {
        hosts
            .group_hosts(group, offset, limit)
            .hosts
            .into_iter()
            .map(|host| host.name)
            .collect::<Vec<_>>()
    };

    let counts = |hosts: &Hosts| {
        let state = hosts.state();
        let groups: Vec<_> = state.groups.into_iter().map(|g| (g.name, g.count, g.members, g.matching)).collect();
        (groups, state.ungrouped)
    };
    let expect = |rows: [(&str, u32, u32, u32); 3], ungrouped: u32| (rows.map(|(name, a, b, c)| (name.to_owned(), a, b, c)).to_vec(), ungrouped);
    assert_eq!(
        counts(&hosts),
        expect([("Production", 10, 5, 10), ("Databases", 5, 5, 5), ("Staging", 5, 5, 5)], 5)
    );
    hosts.set_query("cache-2".into());
    assert_eq!(
        counts(&hosts),
        expect([("Production", 10, 0, 1), ("Databases", 5, 1, 1), ("Staging", 5, 0, 0)], 0)
    );
    hosts.set_query(String::new());
    let databases = Some(SHOWCASE_DATABASES.to_string());
    assert_eq!(names(databases.clone(), 0, 200), ["cache-2", "db-10", "web-6", "worker-02", "worker-03"]);
    assert_eq!(names(None, 0, 200), ["cache-8", "db-4", "edge-03", "staging-04", "web-12"]);
    assert_eq!(names(databases.clone(), 1, 1), ["db-10"]);
    assert_eq!(names(databases.clone(), 2, 5), ["web-6", "worker-02", "worker-03"]);
    assert!(names(databases.clone(), 5, 5).is_empty());
    hosts.set_scope(Scope::Favorites);
    assert_eq!(names(databases.clone(), 0, 200), ["cache-2", "db-10", "web-6", "worker-02", "worker-03"]);
    hosts.set_query("DB".into());
    assert_eq!(
        counts(&hosts),
        expect([("Production", 10, 1, 2), ("Databases", 5, 1, 1), ("Staging", 5, 1, 1)], 1)
    );

    assert_eq!(names(databases.clone(), 0, 200), ["db-10"]);
    assert_eq!(names(None, 0, 200), ["db-4"]);
    hosts.set_query("zzz".into());
    assert_eq!(hosts.state().shown, 0);
    assert!(names(databases.clone(), 0, 200).is_empty());
    assert_eq!(hosts.group_hosts(databases, 0, 1).revision, hosts.rows(0, 1).revision);
    assert!(names(Some(Uuid::nil().to_string()), 0, 200).is_empty());
    assert!(names(Some("nope".into()), 0, 200).is_empty());
}

#[tokio::test]
async fn menu_offers_pin_or_unpin_for_exactly_one_resolved_selection() {
    let (app, mock, _) = make(MockScenario::Populated { connections: 7, groups: 0 }).await;
    let ids: Vec<_> = mock.connections().await.unwrap().into_iter().map(|p| p.id).collect();
    mock.set_incomplete_pin_route(ids[6], ids[5]);
    let hosts = loaded(&app).await;
    let actions = |ids: &[Uuid]| {
        hosts
            .menu(ids.iter().map(Uuid::to_string).collect())
            .into_iter()
            .filter(|item| matches!(item.action, HostAction::PinToMenuBar | HostAction::UnpinFromMenuBar))
            .map(|item| (item.action, item.enabled))
            .collect::<Vec<_>>()
    };
    assert_eq!(actions(&[ids[0]]), [(HostAction::PinToMenuBar, true)]);
    for id in &ids[5..] {
        assert_eq!(actions(&[*id]), [(HostAction::PinToMenuBar, false)]);
    }
    for id in &ids[..4] {
        app.pins().pin(id.to_string()).await.unwrap();
    }
    assert_eq!(actions(&[ids[0]]), [(HostAction::UnpinFromMenuBar, true)]);
    assert_eq!(actions(&[ids[4]]), [(HostAction::PinToMenuBar, false)]);
    for selection in [vec![ids[0], ids[1]], vec![ids[0], Uuid::nil()], vec![Uuid::nil()]] {
        assert!(actions(&selection).is_empty());
    }
}

#[tokio::test]
async fn deleting_pinned_hosts_stops_the_line_despite_cleanup_errors() {
    for failure in [method::GROUPS, method::SAVE_SETTINGS] {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        let id = add(&mock, draft("pin")).await.id.to_string();
        app.pins().pin(id.clone()).await.unwrap();
        mock.fail_next(failure, BackendError::Unavailable);
        let deleted = app.hosts().delete(vec![id], vec![]).await;
        assert_eq!(deleted.is_err(), failure == method::SAVE_SETTINGS, "{failure}");
        assert!(app.pins().state().rows.is_empty());
        assert!(app.monitor().state().hosts.is_empty());
        assert_eq!(mock.pin_links()[0].stops(), 1);
        assert_eq!(app.tray().state().counts.pinned, 0);
        if failure == method::GROUPS {
            assert!(app.hosts().state().refresh_error.is_some());
            let saved: serde_json::Value = serde_json::from_slice(&mock.settings().unwrap()).unwrap();
            assert_eq!(saved["pinned_hosts"], serde_json::json!([]));
        }
    }
}

#[tokio::test]
async fn pin_restarts_for_target_and_jump_edits_but_not_renames() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let hop = add(&mock, draft("jump")).await;
    let mut target = draft("target");
    target.jump.push(hop.id);
    let target = add(&mock, target).await;
    app.pins().pin(target.id.to_string()).await.unwrap();

    let editor = app.editor();
    editor.open(Some(target.id.to_string()), None).await.unwrap();
    editor.set_text(crate::editor::EditorField::Name, "new".into());
    editor.save(None).await.unwrap();
    assert_eq!(app.pins().state().rows[0].name, "new");
    assert_eq!(mock.pin_links().len(), 1);
    assert_eq!(mock.pin_links()[0].stops(), 0);
    for (i, id) in [target.id, hop.id].into_iter().enumerate() {
        let line = mock.line(target.id);
        let editor = app.editor();
        editor.open(Some(id.to_string()), None).await.unwrap();
        editor.set_text(crate::editor::EditorField::Host, "changed.example".into());
        editor.save(None).await.unwrap();
        assert_eq!(mock.pin_links().len(), i + 2);
        assert_eq!(mock.pin_links()[i].stops(), 1);
        assert_ne!(mock.line(target.id), line);
    }
}

#[tokio::test]
async fn files_precede_commands_and_refresh_preserves_other_sources() {
    let (app, _, _) = make(MockScenario::Showcase).await;
    app.hosts().reload().await.unwrap();
    let session = app.sessions().connect(SHOWCASE_HOSTS[0].to_string());
    settle(&app).await;
    let files = app.files();
    files.open(session.clone()).await.unwrap();
    for path in ["/home/mock/releases/41", "/home/mock"] {
        files.go(session.clone(), path.into()).await.unwrap();
    }
    let place = files.state(session.clone());
    app.transfers()
        .download(
            session.clone(),
            place.path,
            place.visit,
            vec!["notes.txt".into()],
            "/tmp/rokan-test-downloads".into(),
        )
        .await
        .unwrap();
    settle(&app).await;
    assert_eq!(files.search("notes".into()).len(), 1);
    assert_eq!(files.search("41".into()).len(), 1);
    assert!(app.commands().send(Some(session), "docker ps".into(), QuickClick::Execute).sent);
    settle(&app).await;
    assert_eq!(app.commands().state().entries[0].line, "docker ps");
    let hosts = app.hosts().global_matches("o", None, HashMap::new(), HashMap::new());
    let items = files.search("o".into());
    let commands = app.commands().search("o".into());
    assert!(hosts.iter().all(|item| item.kind == SearchKind::Host));
    assert!(commands.iter().any(|item| item.kind == SearchKind::Command && item.name == "docker ps"));
    let results = merge_search_results(hosts.clone(), items.clone(), commands.clone(), vec![]);
    assert_eq!(results, [hosts.clone(), items.clone(), commands.clone()].concat());
    let container = SearchResult {
        kind: SearchKind::Container,
        id: "session:id".into(),
        ..items[0].clone()
    };
    let results = merge_search_results(hosts.clone(), items, commands.clone(), vec![container.clone()]);
    let updated = files.search("notes".into());
    assert_eq!(
        replace_search_files(results, updated.clone()),
        [hosts, updated, commands, vec![container]].concat()
    );
}

#[tokio::test]
async fn shell_loads_catalogs_and_routes_host_actions() {
    use crate::app::{AppPage, HostOpen};
    let (app, _, _) = make(MockScenario::Showcase).await;
    app.enter_shell();
    settle(&app).await;
    assert_eq!(app.hosts().state().total, SHOWCASE_HOSTS.len() as u32);
    assert_eq!(app.keys().state().keys.len(), 2);
    let missing = SHOWCASE_HOSTS[2].to_string();
    assert_eq!(app.hosts().row(missing.clone()).unwrap().status, HostStatus::Idle);
    assert!(
        app.hosts()
            .menu(vec![missing.clone()])
            .iter()
            .any(|item| item.action == HostAction::Connect && item.enabled)
    );
    assert_eq!(app.open_host(missing.clone()).await.unwrap(), HostOpen::Editing);
    assert_eq!(app.editor().state().id, Some(missing));
    assert_eq!(app.state().page, AppPage::Overview);
    let host = SHOWCASE_HOSTS[0].to_string();
    assert!(!app.focus_host(host.clone()));
    let HostOpen::Connected { tab } = app.open_host(host.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(app.sessions().state().active.as_ref(), Some(&tab));
    assert_eq!(app.state().page, AppPage::Terminal);
    settle(&app).await;
    let other = app.sessions().connect(host.clone());
    settle(&app).await;
    app.navigate(AppPage::Overview);
    assert!(app.focus_host(host.clone()));
    assert_eq!(app.sessions().state().active, Some(tab));
    assert_eq!(app.state().page, AppPage::Terminal);
    app.review_host_key(other.clone());
    assert_eq!(app.sessions().state().tabs.last().unwrap().focused, other);
    app.disconnect_host(host);
    assert!(app.sessions().state().tabs.is_empty());
}

#[test]
fn host_status_includes_count_and_login_reason() {
    let count = HostStatus::Connected { sessions: 3 }.text(false, "en");
    assert!(count.contains('3'));
    assert!(HostStatus::LoginFailed { reason: "denied".into() }.text(false, "en").contains("denied"));
}

#[test]
fn stale_sidebar_readings_override_alerts() {
    use crate::monitor::MonitorLevel::*;
    for (cpu, disk) in [(Alert, Normal), (Normal, Alert)] {
        assert_eq!(sidebar_tone(true, cpu, disk), SidebarTone::Stale);
        assert_eq!(sidebar_tone(false, cpu, disk), SidebarTone::Alert);
    }
}

#[tokio::test]
async fn hosts_with_the_same_name_carry_their_address_in_a_choice() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    for (name, host) in [("web", "192.0.2.1"), ("web", "192.0.2.2"), ("db", "192.0.2.3")] {
        let mut draft = draft(name);
        draft.host = host.into();
        add(&mock, draft).await;
    }
    app.hosts().reload().await.unwrap();
    let mut names: Vec<_> = app.hosts().names().into_iter().map(|(_, name, _)| name).collect();
    names.sort_unstable();
    assert_eq!(names, ["db", "web · 192.0.2.1", "web · 192.0.2.2"]);
}
