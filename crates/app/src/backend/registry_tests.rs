//! Everything is served on this computer. The addresses of the registries come from a stored table, and without one the
//! client refuses https:// addresses, so nothing is asked elsewhere.

use super::*;
use crate::testing::server;
use rokan_core::costs::{Expires, Phase};
use rustls::RootCertStore;
use serde_json::json;
use tempfile::TempDir;

fn reply(status: &str, headers: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len())
}

fn stored(base: &str) -> (TempDir, Registries) {
    let dir = tempfile::tempdir().unwrap();
    let table = json!({"table": {"net": format!("{base}/")}, "table_checked": jiff::Timestamp::now(), "servers": {}});
    fs::write(dir.path().join(FILE), table.to_string()).unwrap();
    let registries = Registries::new(dir.path());
    (dir, registries)
}

fn https(roots: &RootCertStore) -> Https {
    Https::new(Client::new(roots.clone(), TIMEOUT), Arc::default())
}

fn ask(registries: &Registries, roots: &RootCertStore) -> Result<Found, Fault> {
    registries.look_up_with("example.net", https(roots), Duration::from_secs(3))
}

#[test]
fn registry_requests_go_through_rokan_https() {
    let record = json!({
        "objectClassName": "domain",
        "status": ["auto renew period"],
        "events": [{"eventAction": "expiration", "eventDate": "2027-08-13T04:00:00Z"}],
        "entities": [{"roles": ["registrar"], "vcardArray": ["vcard", [["fn", {}, "text", "Example Registrar"]]]}],
    })
    .to_string();
    let mut asked = 0;
    let (base, roots) = server::serve(7, move |base, path, _| {
        asked += 1;
        assert_eq!(path, if asked == 2 { "/moved" } else { "/domain/example.net" });
        match asked {
            1 => reply("302 Found", &format!("Location: {base}/moved\r\n"), ""),
            2 => reply("200 OK", "", &record),
            3 => "HTTP/1.1 404 Not Found\r\n\r\n".into(),
            4 => reply("429 Too Many Requests", "Retry-After: 3600\r\n", ""),
            5 => reply("403 Forbidden", "", ""),
            6 => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", LIMIT + 1),
            _ => {
                std::thread::sleep(Duration::from_secs(4));
                String::new()
            }
        }
    });
    let (_dir, registries) = stored(&base);
    let Ok(Found::Registered { expires, registrar, phase }) = ask(&registries, &roots) else {
        panic!("the redirect is followed");
    };
    let at = Expires::At("2027-08-13T04:00:00Z".parse().unwrap());
    assert_eq!(
        (expires, registrar.as_deref(), phase),
        (Some(at), Some("Example Registrar"), Phase::AutoRenewed)
    );
    assert!(matches!(ask(&registries, &roots), Ok(Found::NotFound)));
    let hour = Some(Duration::from_secs(3600));
    for fault in [Fault::Limited { after: hour }, Fault::Refused, Fault::Unreadable, Fault::Offline] {
        assert_eq!(ask(&registries, &roots).err(), Some(fault));
    }
}

#[test]
fn an_unreachable_registry_is_offline() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (_dir, registries) = stored(&format!("https://127.0.0.1:{port}"));
    assert_eq!(ask(&registries, &RootCertStore::empty()).err(), Some(Fault::Offline));
}

#[test]
fn an_aborted_lookup_sends_nothing_more() {
    let (sent, asked) = std::sync::mpsc::channel();
    let cancel = Arc::new(Cancel::default());
    let abort = cancel.clone();
    let (base, roots) = server::serve(3, move |base, path, _| {
        sent.send(path.to_owned()).unwrap();
        if path == "/domain/example.net" {
            abort.abort();
        }
        reply("302 Found", &format!("Location: {base}/moved\r\n"), "")
    });
    let (dir, registries) = stored(&base);
    let look_up = |name| registries.look_up_with(name, Https::new(Client::new(roots.clone(), TIMEOUT), cancel.clone()), TIMEOUT);
    assert!(look_up("example.net").is_err());
    assert_eq!(asked.recv().unwrap(), "/domain/example.net");
    fs::remove_file(dir.path().join(FILE)).unwrap();
    for name in ["example.net", "example.test"] {
        assert_eq!(look_up(name).err(), Some(Fault::Offline), "{name}");
    }
    assert!(asked.try_recv().is_err(), "neither the redirect nor another lookup");
    assert!(!dir.path().join(FILE).exists());
}

#[test]
fn what_a_lookup_learns_is_stored_without_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let local = || Https::new(Client::plain_local(1), Arc::default());
    let registries = Registries::new(dir.path());
    assert_eq!(registries.look_up_with("example.net", local(), TIMEOUT).err(), Some(Fault::Unreadable));
    let file = dir.path().join(FILE);
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("table_checked") && !text.contains("example"));

    fs::remove_file(&file).unwrap();
    assert!(registries.look_up_with("example.org", local(), TIMEOUT).is_err());
    assert!(!file.exists(), "nothing new was learnt");
}

#[test]
fn only_a_complete_answer_has_rates() {
    let (base, roots) = server::serve(2, |_, path, _| {
        assert_eq!(path, "/rates.xml");
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nrates".to_owned()
    });
    assert_eq!(fetch_rates(&https(&roots), &format!("{base}/rates.xml")).unwrap(), b"rates");
    let (base, roots) = server::serve(1, |_, _, _| reply("503 Service Unavailable", "", "busy"));
    assert!(fetch_rates(&https(&roots), &format!("{base}/rates.xml")).is_err());
}
