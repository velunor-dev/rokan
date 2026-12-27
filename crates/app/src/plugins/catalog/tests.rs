use super::super::library::Checked;
use super::super::testing::{bundle, manifest};
use super::*;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::testing::make;
use crate::update::now;
use rokan_update::sign_feed;
use serde_json::json;
use ssh_key::private::Ed25519Keypair;

const SEED: [u8; 32] = [7; 32];
const HOUR: i64 = 3600;

type Files = Vec<(String, Vec<u8>)>;

fn package(id: &str, version: &str, agent: &str) -> Arc<Bundle> {
    let more = json!({"id": id, "version": version, "agent": agent, "commands": [{"name": {"en": "A"}, "command": "a"}]});
    bundle(manifest(more), &[], PluginSource::Official)
}

fn name(b: &Bundle) -> String {
    format!("{}-{}.tar.gz", b.package.manifest.id, b.package.manifest.version)
}

fn published(seed: &[u8; 32], serial: u64, packages: &[Arc<Bundle>]) -> Files {
    let listed = |b: &Arc<Bundle>| {
        let m = &b.package.manifest;
        json!({"agent": m.agent, "id": m.id, "sha256": b.sha256, "size": b.bytes.len(), "version": m.version})
    };
    let index = json!({"serial": serial, "packages": packages.iter().map(listed).collect::<Vec<_>>()}).to_string();
    let files = packages.iter().map(|b| (name(b), b.bytes.to_vec()));
    files.chain([(INDEX.into(), sign_feed(seed, index.as_bytes()))]).collect()
}

async fn app() -> (Arc<App>, Arc<MockBackend>) {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    app.library.trust(Ed25519Keypair::from_seed(&SEED).public.0).await;
    (app, mock)
}

fn offered(app: &App) -> Vec<String> {
    let shown = |b: Arc<Bundle>| (!embedded().iter().any(|e| Arc::ptr_eq(e, &b))).then(|| name(&b));
    app.library.offered().into_iter().filter_map(shown).collect()
}

fn requests(mock: &MockBackend) -> Vec<String> {
    let calls = mock.calls();
    calls.iter().filter_map(|call| call.strip_prefix("plugin_download ")).map(Into::into).collect()
}

fn held(mock: &MockBackend, name: &str) -> Option<Vec<u8>> {
    mock.plugin_file(&format!("{DIR}{name}"))
}

#[tokio::test]
async fn a_check_fetches_only_what_this_version_can_use() {
    let (app, mock) = app().await;
    let [old, new, later, carried] = [
        ("demo", "1.0.0", "0.1.1"),
        ("demo", "1.1.0", AGENT_VERSION),
        ("demo", "1.2.0", "99.0.0"),
        ("redis", "1.0.0", "0.1.1"),
    ]
    .map(|(id, version, agent)| package(id, version, agent));
    mock.set_catalog(published(&SEED, 3, &[old, new, later, carried]));
    let gate = mock.gate(method::PLUGIN_DOWNLOAD, 1);
    let first = tokio::spawn({
        let library = app.library.clone();
        async move { library.check(false).await }
    });
    gate.entered().await;
    let checked = Checked {
        available: true,
        at: None,
        busy: true,
        failed: false,
    };
    assert_eq!(app.library.checked(), checked);
    app.library.check(true).await;
    gate.release();
    first.await.unwrap();
    assert_eq!(requests(&mock), ["index.json", "demo-1.1.0.tar.gz"]);
    assert_eq!(offered(&app), ["demo-1.1.0.tar.gz"]);
    let at = app.library.checked().at;
    assert!(at.is_some_and(|at| (0..HOUR).contains(&(now() - at))));
    assert_eq!(app.library.checked(), Checked { at, busy: false, ..checked });

    app.library.check(false).await;
    assert_eq!(requests(&mock).len(), 2, "checked today");
    app.library.check(true).await;
    assert_eq!(requests(&mock)[2..], ["index.json"], "the package is held");

    mock.set_catalog(published(&SEED, 4, &[package("demo", "1.3.0", "0.1.1")]));
    app.library.check(true).await;
    assert!(held(&mock, "demo-1.1.0.tar.gz").is_none() && held(&mock, "demo-1.3.0.tar.gz").is_some());
    let made = requests(&mock).len();
    app.library.load().await;
    assert_eq!(offered(&app), ["demo-1.3.0.tar.gz"]);
    app.library.check(false).await;
    assert_eq!(requests(&mock).len(), made, "the time survives a restart");
    for (ago, more) in [(23 * HOUR, 0), (25 * HOUR, 1), (-HOUR, 1)] {
        mock.set_plugin_file("catalog/checked", (now() - ago).to_string().into_bytes());
        app.library.load().await;
        let before = requests(&mock).len();
        app.library.check(false).await;
        assert_eq!(requests(&mock).len() - before, more, "{ago}");
    }

    mock.set_catalog(published(&SEED, 5, &[]));
    app.library.check(true).await;
    assert_eq!((offered(&app), app.library.offered().len()), (vec![], embedded().len()), "withdrawn");
}

#[tokio::test]
async fn a_failed_check_changes_nothing() {
    let (app, mock) = app().await;
    let demo = package("demo", "1.0.0", "0.1.1");
    mock.set_catalog(published(&SEED, 3, std::slice::from_ref(&demo)));
    app.library.check(false).await;
    let (index, at) = (held(&mock, INDEX), app.library.checked().at);
    let next = package("demo", "1.1.0", "0.1.1");
    let good = published(&SEED, 4, std::slice::from_ref(&next));
    let edited = |file: usize, edit: &dyn Fn(&mut Vec<u8>)| {
        let mut files = good.clone();
        edit(&mut files[file].1);
        files
    };
    let relisted = |other: Arc<Bundle>, id: &str| {
        let mut files = published(&SEED, 4, std::slice::from_ref(&other));
        let index = String::from_utf8(files[1].1.split(|b| *b == b'\n').next().unwrap().to_vec()).unwrap();
        let (index, _) = index.split_once("<!--").unwrap();
        files[1].1 = sign_feed(&SEED, index.replace(&format!(r#""id":"{}""#, other.package.manifest.id), id).as_bytes());
        files[0].0 = "demo-1.1.0.tar.gz".into();
        files
    };
    for (case, files) in [
        ("offline", vec![]),
        ("a changed index", edited(1, &|index| index[12] ^= 1)),
        ("another key", published(&[8; 32], 4, std::slice::from_ref(&next))),
        ("an older serial", published(&SEED, 2, std::slice::from_ref(&next))),
        ("no package", good[1..].to_vec()),
        ("another hash", edited(0, &|bytes| *bytes.last_mut().unwrap() ^= 1)),
        ("another size", edited(0, &|bytes| bytes.truncate(9))),
        ("another id", relisted(package("other", "1.1.0", "0.1.1"), r#""id":"demo""#)),
        ("a path for an id", relisted(package("other", "1.1.0", "0.1.1"), r#""id":"../demo""#)),
    ] {
        mock.set_catalog(files);
        app.library.check(true).await;
        assert_eq!(
            app.library.checked(),
            Checked {
                available: true,
                at,
                busy: false,
                failed: true
            },
            "{case}"
        );
        assert_eq!((offered(&app), held(&mock, INDEX)), (vec![name(&demo)], index.clone()), "{case}");
        app.library.load().await;
        assert_eq!(offered(&app), [name(&demo)], "{case}");
    }
    mock.set_catalog(good);
    app.library.check(true).await;
    assert_eq!((offered(&app), app.library.checked().failed), (vec![name(&next)], false));
}

#[tokio::test]
async fn held_files_that_changed_give_way_to_the_embedded_plugins() {
    let (app, mock) = app().await;
    let [demo, redis] = ["demo", "redis"].map(|id| package(id, "9.0.0", "0.1.1"));
    mock.set_catalog(published(&SEED, 3, &[demo.clone(), redis.clone()]));
    app.library.check(false).await;
    assert_eq!(offered(&app), [name(&demo), name(&redis)]);
    for (file, left) in [(name(&redis), vec![name(&demo)]), (INDEX.into(), vec![])] {
        let mut bytes = held(&mock, &file).unwrap();
        bytes[20] ^= 1;
        mock.set_plugin_file(&format!("{DIR}{file}"), bytes);
        app.library.load().await;
        assert_eq!(offered(&app), left, "{file}");
        assert!(app.library.offered().iter().any(|b| b.package.manifest.id == "redis"), "{file}");
        assert_eq!(app.library.checked().at, None, "{file}: the next check repairs it");
    }
    app.library.check(false).await;
    assert_eq!(offered(&app), [name(&demo), name(&redis)]);
}

#[tokio::test]
async fn without_a_key_nothing_is_requested() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    assert_eq!(KEY, [0; 32], "a build with a key needs this test no more");
    mock.set_catalog(published(&SEED, 3, &[package("demo", "1.0.0", "0.1.1")]));
    app.library.check(true).await;
    assert!(requests(&mock).is_empty() && offered(&app).is_empty());
    assert_eq!(
        app.library.checked(),
        Checked {
            available: false,
            at: None,
            busy: false,
            failed: false
        }
    );
}
