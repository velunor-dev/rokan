//! The file of `support` knows two networks: one for every IPv4 address below 128.0.0.0, one for 2000::/3.

use super::*;
use crate::route::networks::{Download, Fault, OLD, PACKED, USUAL, crc32, unpack};
use miniz_oxide::deflate::compress_to_vec;
use rokan_https::Cancel;
use rokan_mmdb::Countries;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::{Instant, SystemTime};
use support::{asn, database, fixture};
use tempfile::TempDir;

#[path = "../../../../mmdb/tests/support/mod.rs"]
mod support;

fn gzip(flags: u8, note: &str, data: &[u8]) -> Vec<u8> {
    let mut out = vec![31, 139, 8, flags, 0, 0, 0, 0, 0, 255];
    for (flag, field) in [
        (4, &b"\x03\0\0\x01\0"[..]),
        (8, b"name\0"),
        (16, &[note.as_bytes(), b"\0"].concat()),
        (2, &[7, 7]),
    ] {
        if flags & flag != 0 {
            out.extend(field);
        }
    }
    out.extend(compress_to_vec(data, 6));
    out.extend(crc32(data).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

fn file() -> Vec<u8> {
    database("DBIP-ASN-Lite", &asn(4134, "CHINANET-BACKBONE"), &asn(64500, "Example"))
}

fn accept(socket: &TcpListener) -> (std::net::TcpStream, Vec<String>) {
    let stream = socket.accept().unwrap().0;
    let lines = BufReader::new(&stream).lines().map(Result::unwrap);
    let head = lines.take_while(|line| !line.is_empty()).collect();
    (stream, head)
}

impl Net {
    fn listen(&self) -> TcpListener {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        self.route.inner.port.store(socket.local_addr().unwrap().port(), Ordering::Relaxed);
        socket
    }

    fn serve(&self, answers: Vec<(u16, Vec<u8>)>) -> mpsc::Receiver<Vec<String>> {
        let socket = self.listen();
        let (heads, seen) = mpsc::channel();
        thread::spawn(move || {
            for (status, body) in answers {
                let (mut stream, head) = accept(&socket);
                let _ = heads.send(head);
                let _ = write!(stream, "HTTP/1.1 {status} \r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        seen
    }

    fn folder(&self) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        self.mock.set_data_dir(dir.path());
        let path = dir.path().join("networks/asn.mmdb");
        fs::create_dir(path.parent().unwrap()).unwrap();
        (dir, path)
    }

    async fn wait(&self, what: &str, done: impl Fn(&RouteNetworks) -> bool) {
        let limit = Instant::now() + Duration::from_secs(10);
        while !done(&self.snapshot().networks) {
            assert!(Instant::now() < limit, "{what}");
            turn().await;
        }
    }

    async fn loaded(&self) {
        self.wait("the file is read", |line| !line.text.is_empty()).await;
    }

    async fn downloaded(&self) {
        self.wait("the download ends", |line| !matches!(line.state, NetworksState::Downloading { .. }))
            .await;
    }

    fn idle(&self) -> bool {
        matches!(*self.route.inner.download.lock().unwrap(), Download::Idle)
    }
}

#[test]
fn gzip_headers() {
    let data = b"123456789";
    assert_eq!(crc32(data), 0xcbf4_3926);
    for flags in 0..32 {
        let file = gzip(flags, "note", data);
        assert_eq!(unpack(&file).as_deref(), Some(&data[..]), "{flags}");
        for end in 0..file.len() {
            assert!(unpack(&file[..end]).is_none(), "{flags} {end}");
        }
    }
    let good = gzip(0, "", data);
    for at in [0, 1, 2].into_iter().chain(good.len() - 8..good.len()) {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert!(unpack(&bad).is_none(), "{at}");
    }
    assert!(unpack(&gzip(32, "", data)).is_none(), "a flag that nobody knows");
}

#[tokio::test(start_paused = true)]
async fn last_month_when_this_month_is_missing() {
    let net = net().await;
    let now = "2027-01-15T12:00:00Z".parse().unwrap();
    let get = || net.route.inner.packed(now, &Cancel::default());
    let head = |month| {
        let first = format!("GET /free/dbip-asn-lite-{month}.mmdb.gz HTTP/1.1");
        [&first, "Host: 127.0.0.1", "Connection: close", "Content-Length: 0"]
            .map(str::to_owned)
            .to_vec()
    };
    for (answers, months, expected) in [
        (&[200][..], &["2027-01"][..], Ok(b"200".to_vec())),
        (&[404, 200], &["2027-01", "2026-12"], Ok(b"200".to_vec())),
        (&[404, 404], &["2027-01", "2026-12"], Err(Fault::Unusable)),
        (&[500], &["2027-01"], Err(Fault::Unusable)),
    ] {
        let seen = net.serve(answers.iter().map(|status| (*status, status.to_string().into())).collect());
        assert_eq!(get(), expected, "{answers:?}");
        assert!(seen.try_iter().eq(months.iter().map(head)), "{answers:?}");
    }
    drop(net.listen());
    assert_eq!(get(), Err(Fault::Unreachable));
}

#[tokio::test(start_paused = true)]
async fn a_bad_download_keeps_the_old_file() {
    let net = net().await;
    let (_dir, path) = net.folder();
    fs::write(&path, file()).unwrap();
    net.open_host(net.web).await;
    net.loaded().await;
    let good = gzip(0, "", &file());
    for (what, answer) in [
        ("country file", gzip(0, "", &fixture("DBIP-Country-Lite"))),
        ("cut file", good[..good.len() / 2].to_vec()),
        ("too large", vec![0; PACKED + 1]),
    ] {
        let seen = net.serve(vec![(200, answer)]);
        net.route.download_networks();
        net.downloaded().await;
        assert!(!net.idle() && seen.try_iter().count() == 1, "{what}");
        assert_eq!(fs::read(&path).unwrap(), file(), "{what}");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "{what}");
        assert_eq!(net.snapshot().networks.state, NetworksState::Ready, "{what}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_file_is_refreshed_once() {
    let net = net().await;
    let (_dir, path) = net.folder();
    fs::write(&path, file()).unwrap();
    let age = |days: u64| {
        let time = SystemTime::now() - Duration::from_secs(days * 86_400);
        File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    };
    age(34);
    net.open_host(net.web).await;
    net.loaded().await;
    assert!(net.idle(), "young enough");
    net.route.close();

    age(36);
    for _ in 0..2 {
        let seen = net.serve(vec![(500, Vec::new())]);
        net.open_host(net.web).await;
        net.loaded().await;
        net.downloaded().await;
        assert_eq!(seen.try_iter().count(), 1, "each dialog tries again after a failure");
        assert_eq!(net.snapshot().networks.state, NetworksState::Ready);
        net.route.close();
    }
    let seen = net.serve(vec![(200, gzip(0, "", &file()))]);
    net.open_host(net.web).await;
    net.loaded().await;
    net.downloaded().await;
    assert_eq!(seen.try_iter().count(), 1);
    net.route.close();
    assert!(path.metadata().unwrap().modified().unwrap().elapsed().unwrap() < OLD);
    net.open_host(net.web).await;
    net.loaded().await;
    assert!(net.idle(), "nothing listens any more, a second download would have failed");
}

#[tokio::test(start_paused = true)]
async fn names_of_networks() {
    let net = net().await;
    let (_dir, _) = net.folder();
    let hops = ["192.168.1.1", "fd00::1", "100.64.0.1", "1.1.1.1", "2001:db8::1", "150.0.0.1", "59.43.187.61"].map(|ip| (ip, 1, 0));
    let names = || net.view().rows.into_iter().map(|row| row.network).collect::<Vec<_>>();
    net.open_host(net.web).await;
    net.answer(RouteSide::Out, path(RouteEnd::Reached, &hops)).await;
    assert_eq!(names(), ["局域网", "局域网", "运营商内网", "", "", "", "CN2 · AS4809"]);
    let line = || {
        let line = net.view().networks;
        (line.state, line.text)
    };
    net.loaded().await;
    assert_eq!(line(), (NetworksState::Missing, "网络名称数据未下载 · 5.3 MB，来自 DB-IP".into()));

    drop(net.listen());
    net.route.download_networks();
    net.downloaded().await;
    assert_eq!(line(), (NetworksState::Failed, "网络名称数据下载失败：无法连接到 download.db-ip.com".into()));

    let _seen = net.serve(vec![(200, gzip(0, "", &file()))]);
    net.route.download_networks();
    net.wait("the names are read", |line| line.state == NetworksState::Ready).await;
    let known = ["局域网", "局域网", "运营商内网", "163 · AS4134", "Example · AS64500", "", "CN2 · AS4809"];
    assert_eq!(names(), known);
    assert!(net.copied().contains(" 163 · AS4134\n"));
    net.open_host(net.web).await;
    net.loaded().await;
    net.answer(RouteSide::Out, path(RouteEnd::Reached, &hops)).await;
    assert_eq!(names(), known, "read again with the next dialog");

    net.mock.set_route_scene(MockRouteScene::Home);
    net.open_host(net.web).await;
    assert_eq!(names()[9..], ["示例机房 · AS64500"; 3], "the mock has names of its own");
    assert_eq!(line(), (NetworksState::Ready, "网络名称数据来自 DB-IP · 2026 年 12 月".into()));
}

#[test]
fn names_are_kept_for_a_limited_number_of_addresses() {
    let mut names = Names::default();
    let ip = |n: u16| IpAddr::from([59, 43, (n >> 8) as u8, n as u8]);
    for n in 0..5000 {
        names.learn(&one_hop(&ip(n).to_string()));
    }
    let known = |n| names.of(ip(n), "en");
    assert_eq!([known(0), known(4095), known(4096)], ["CN2 · AS4809", "CN2 · AS4809", ""]);
}

#[tokio::test(start_paused = true)]
async fn a_download_outlives_the_dialog_but_not_the_app() {
    for quit in [false, true] {
        let net = net().await;
        let (_dir, path) = net.folder();
        let body = gzip(16, &"n".repeat(USUAL), &file());
        let (go, wait) = mpsc::channel::<()>();
        let socket = net.listen();
        let server = thread::spawn(move || {
            let mut stream = accept(&socket).0;
            let (first, rest) = body.split_at(USUAL / 2);
            write!(stream, "HTTP/1.1 200 \r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            stream.write_all(first).unwrap();
            let _ = wait.recv();
            let _ = stream.write_all(rest);
        });
        net.open_host(net.web).await;
        net.loaded().await;
        net.route.download_networks();
        net.route.download_networks();
        net.wait("half of the file", |line| line.state == NetworksState::Downloading { percent: 50 })
            .await;
        assert_eq!(net.view().networks.text, "正在下载网络名称数据 · 50%");
        let busy = &net.app.core.busy;
        if quit {
            net.app.shutdown();
            assert_eq!(busy.count(), 0, "it did not wait for the server");
        } else {
            net.route.close();
            go.send(()).unwrap();
            busy.wait(Instant::now() + Duration::from_secs(10));
        }
        drop(go);
        server.join().unwrap();
        assert_eq!(path.exists(), !quit);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_never_misses_its_names() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let web = add_with_route(&mock, "prod-web-01", "203.0.113.24", vec![AuthRef::Agent], vec![]).await.id;
    app.hosts().reload().await.unwrap();
    let route = app.route();
    for at in 0..200 {
        route.open(RouteEntry::Host { connection: web.to_string() });
        let deadline = Instant::now() + Duration::from_secs(5);
        while route.inner.state.lock().unwrap().open.as_ref().unwrap().names.waiting() {
            assert!(Instant::now() < deadline, "dialog {at}");
            tokio::time::sleep(Duration::from_micros(50)).await;
        }
        route.close();
    }
}
