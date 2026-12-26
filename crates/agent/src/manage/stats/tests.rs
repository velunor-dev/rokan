use super::*;
use rokan_collect::stats::{StatsRange::*, *};
use serde_json::{Value, json};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;

const NOW: i64 = 1_735_732_800;
fn packet() -> Value {
    json!({"t":format!("{NOW}.125"),"site":"web","ip":"8.8.8.8","m":"GET","u":"/page?q=1","ct":"text/html","s":"200","b":"120","in":"5","r":"","ua":"Firefox/123","rt":"0.125"})
}

struct Fixture {
    dir: tempfile::TempDir,
    state: State,
}
impl Fixture {
    fn new() -> Self {
        let f = Self {
            dir: tempfile::tempdir().unwrap(),
            state: State::default(),
        };
        f.enable("web");
        f
    }
    fn enable(&self, name: &str) {
        self.state.set_site(name, Some(vec!["example.org".into()]));
    }
    fn root(&self) -> PathBuf {
        self.dir.path().join("data/stats")
    }
    fn send(&self, p: &Value) {
        self.state.receive(&self.root(), format!("<190>Jan  1 12:00:00 rokan: {p}").as_bytes(), NOW)
    }
    fn query(&self, range: StatsRange) -> SiteStats {
        self.state.query(&self.root(), None, range, NOW).unwrap()
    }
    fn flush(&self) {
        self.state.flush(&self.root(), NOW).unwrap();
    }
    fn day(&self) -> PathBuf {
        self.root().join("web").join(format!("{}.json", date(NOW, 0)))
    }
}

#[test]
fn parse_syslog_with_pri_and_tag() {
    let f = Fixture::new();
    f.send(&packet());
    let s = f.query(Today);
    assert_eq!((s.totals.requests, s.totals.bytes_in, s.totals.bytes_out, s.totals.s2xx), (1, 5, 120, 1));
    assert_eq!(s.paths[0].key, StatsKey::Value { text: "/page".into() });
}
#[test]
fn truncated_json_counted_as_dropped() {
    let f = Fixture::new();
    f.state.receive(&f.root(), br#"<190>Jan  1 rokan: {"t":"12"#, NOW);
    let s = f.query(Today);
    assert_eq!((s.dropped, s.totals.requests), (1, 0));
}
#[test]
fn unknown_site_dropped() {
    let f = Fixture::new();
    let mut p = packet();
    for name in ["unknown", "../bad"] {
        p["site"] = name.into();
        f.send(&p);
    }
    let s = f.query(Today);
    assert_eq!((s.dropped, s.totals.requests), (0, 0));
}
#[test]
fn stale_socket_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stats.sock");
    drop(UnixDatagram::bind(&path).unwrap());
    let socket = receive::bind(dir.path(), None).unwrap();
    UnixDatagram::unbound().unwrap().send_to(b"ok", &path).unwrap();
    let mut b = [0; 2];
    socket.recv(&mut b).unwrap();
    assert_eq!(&b, b"ok");
}
#[test]
fn socket_mode_and_group() {
    let dir = tempfile::tempdir().unwrap();
    let gid = unsafe { libc::getegid() };
    for (group, mode) in [(Some(gid), 0o660), (None, 0o600)] {
        let _socket = receive::bind(dir.path(), group).unwrap();
        let m = dir.path().join("stats.sock").metadata().unwrap();
        assert_eq!(m.mode() & 0o777, mode);
        if group.is_some() {
            assert_eq!(m.gid(), gid);
        }
        assert_eq!(dir.path().metadata().unwrap().mode() & 0o777, 0o755);
    }
}
#[test]
fn pv_counts_html_and_extensionless_pages() {
    let f = Fixture::new();
    for (path, ct, status) in [
        ("/a.js", "text/html; charset=utf-8", "200"),
        ("/a", "", "302"),
        ("/b.css", "", "200"),
        ("/c.png", "", "200"),
        ("/d", "text/html", "404"),
        ("/e", "text/html", "500"),
    ] {
        let mut p = packet();
        p["u"] = path.into();
        p["ct"] = ct.into();
        p["s"] = status.into();
        f.send(&p);
    }
    let t = f.query(Today).totals;
    assert_eq!((t.pv, t.s2xx, t.s3xx, t.s4xx, t.s5xx), (2, 3, 1, 1, 1));
}
#[test]
fn spiders_excluded_from_pv_uv_ip() {
    let f = Fixture::new();
    let mut p = packet();
    p["ua"] = "Mozilla Googlebot/2.1".into();
    f.send(&p);
    let t = f.query(Today).totals;
    assert_eq!((t.requests, t.spiders, t.pv, t.uv, t.ips), (1, 1, 0, 0, 0));
}
#[test]
fn referrer_same_site_ignored_and_empty_is_direct() {
    let f = Fixture::new();
    for r in ["https://Example.org:443/a", "", "https://remote.test/foo"] {
        let mut p = packet();
        p["r"] = r.into();
        f.send(&p);
    }
    let rows = f.query(Today).referrers;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.key == StatsKey::Direct));
    assert!(rows.iter().any(|r| r.key == StatsKey::Value { text: "remote.test".into() }));
}
#[test]
fn slow_paths_need_five_hits_and_strip_query() {
    let f = Fixture::new();
    for _ in 0..4 {
        f.send(&packet());
    }
    assert!(f.query(Today).slow.is_empty());
    let mut p = packet();
    p["u"] = "/page?other".into();
    p["rt"] = "1.000".into();
    f.send(&p);
    let s = f.query(Today);
    let r = &s.slow[0];
    assert_eq!((r.path.as_str(), r.count, r.avg_ms, r.max_ms), ("/page", 5, 300, 1000));
}
#[test]
fn day_boundary_uses_host_local_time() {
    if std::env::var("TZ").as_deref() != Ok("Asia/Shanghai") {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "manage::stats::tests::day_boundary_uses_host_local_time"])
                .env("TZ", "Asia/Shanghai")
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    assert_eq!(date(1735747140, 0), "2025-01-01");
    assert_eq!(date(1735747260, 0), "2025-01-02");
}
#[test]
fn hll_dedups_across_days() {
    let f = Fixture::new();
    for n in 0..3 {
        let mut p = packet();
        p["t"] = format!("{}.000", NOW - n * 86400).into();
        f.send(&p);
    }
    f.flush();
    let t = f.query(Last7).totals;
    assert_eq!((t.requests, t.uv, t.ips), (3, 1, 1));
}
#[test]
fn hll_error_within_two_percent() {
    let mut h = hll::Hll::<12>::default();
    for n in 0..100000 {
        h.insert(hll::hash(&n.to_string(), "agent"));
    }
    assert!(h.count().abs_diff(100000) < 2000, "{}", h.count());
}
#[test]
fn memory_tables_capped_under_scan() {
    let f = Fixture::new();
    let mut p = packet();
    for n in 0..3000 {
        p["u"] = format!("/{n}").into();
        f.send(&p);
    }
    {
        let pending = lock(&f.state.pending);
        assert_eq!(pending.days.values().next().unwrap().paths.len(), 2001);
    }
    f.flush();
    let s = f.query(Today);
    let other = s.paths.iter().find(|r| r.key == StatsKey::Other).unwrap();
    assert_eq!((other.count, other.bytes), (1000, 120000));
}
#[test]
fn restart_keeps_counts() {
    let mut f = Fixture::new();
    f.send(&packet());
    f.flush();
    assert!(f.day().is_file());
    f.state = State::default();
    f.enable("web");
    f.send(&packet());
    f.flush();
    let s = f.query(Today);
    assert_eq!((s.totals.requests, s.totals.uv, s.totals.ips), (2, 1, 1));
    assert_eq!(s.series.iter().map(|p| p.uv).sum::<u64>(), 1);
}
#[test]
fn flush_failure_keeps_pending() {
    let f = Fixture::new();
    f.send(&packet());
    fs::create_dir_all(f.root()).unwrap();
    fs::set_permissions(f.root(), fs::Permissions::from_mode(0o500)).unwrap();
    if unsafe { libc::geteuid() } == 0 {
        fs::write(f.root().join("web"), "blocked").unwrap();
    }
    assert!(f.state.flush(&f.root(), NOW).is_err());
    fs::set_permissions(f.root(), fs::Permissions::from_mode(0o700)).unwrap();
    if unsafe { libc::geteuid() } == 0 {
        fs::remove_file(f.root().join("web")).unwrap();
    }
    f.send(&packet());
    f.flush();
    assert_eq!(f.query(Today).totals.requests, 2);
}
#[test]
fn late_entry_lands_in_its_own_hour() {
    let f = Fixture::new();
    let mut p = packet();
    p["t"] = format!("{}.100", NOW - 86400).into();
    f.send(&p);
    f.flush();
    assert_eq!(f.query(Yesterday).series[local(NOW - 86400).tm_hour as usize].requests, 1);
    assert_eq!(f.query(Today).totals.requests, 0);
}
#[test]
fn retention_removes_old_days() {
    let f = Fixture::new();
    let mut p = packet();
    p["t"] = format!("{}.100", NOW - 172800).into();
    f.send(&p);
    f.flush();
    assert_eq!(f.query(Last7).totals.requests, 1);
    f.state.save(&f.root(), StatsSettings { retention_days: 2 }).unwrap();
    f.send(&p);
    f.flush();
    let s = f.query(Last7);
    assert_eq!((s.dropped, s.totals.requests), (0, 0));
    assert!(!f.root().join("web").join(format!("{}.json", date(NOW, 2))).exists());
}
#[test]
fn errors_keep_last_500() {
    let f = Fixture::new();
    let mut p = packet();
    p["s"] = "404".into();
    for i in 0..505 {
        p["t"] = format!("{NOW}.{i:03}").into();
        f.send(&p);
        if i == 250 {
            f.flush();
        }
    }
    f.flush();
    let e = f.state.errors(&f.root(), None, 800).unwrap();
    assert_eq!(e.len(), 500);
    assert_eq!((e[0].at_ms, e[499].at_ms), (NOW * 1000 + 504, NOW * 1000 + 5));
    assert_eq!(e[0].path, "/page");
    assert_eq!(fs::read_to_string(f.root().join("web/errors.jsonl")).unwrap().lines().count(), 500);
}

#[test]
fn disabled_site_keeps_existing_data() {
    let f = Fixture::new();
    f.send(&packet());
    f.flush();
    f.state.set_site("web", None);
    f.send(&packet());
    let s = f.query(Today);
    assert_eq!((s.dropped, s.totals.requests), (0, 1));
    f.enable("web");
    f.send(&packet());
    assert_eq!(f.query(Today).totals.requests, 2);
}
#[test]
fn today_is_hourly_and_last7_is_daily() {
    let f = Fixture::new();
    f.send(&packet());
    let t = f.query(Today);
    assert!(t.hourly);
    assert_eq!(t.series.len(), 24);
    assert_eq!(t.series[0].label, "00");
    let w = f.query(Last7);
    assert!(!w.hourly);
    assert_eq!(w.series.len(), 7);
    assert_eq!(w.series[0].requests, 0);
    assert_eq!(w.series[6].requests, 1);
    assert_eq!(w.to, t.from);
}
#[test]
fn all_sites_merges_totals_and_tables() {
    let f = Fixture::new();
    f.enable("two");
    f.send(&packet());
    f.flush();
    let mut p = packet();
    p["site"] = "two".into();
    f.send(&p);
    let s = f.query(Today);
    assert_eq!((s.totals.requests, s.totals.uv, s.paths[0].count, s.paths[0].bytes), (2, 1, 2, 240));
    assert_eq!(f.state.query(&f.root(), Some("web"), Today, NOW).unwrap().totals.requests, 1);
}
#[test]
fn tables_return_top_100() {
    let f = Fixture::new();
    let mut p = packet();
    for i in 0..105 {
        p["u"] = format!("/{i}").into();
        f.send(&p);
    }
    f.send(&p);
    let rows = f.query(Today).paths;
    assert_eq!(rows.len(), 100);
    assert_eq!(rows[0].count, 2);
}
#[test]
fn earliest_and_dropped_reported() {
    let f = Fixture::new();
    let mut p = packet();
    p["t"] = format!("{}.100", NOW - 172800).into();
    f.send(&p);
    p["t"] = format!("{}.000", NOW + 3601).into();
    f.send(&p);
    f.state.receive(&f.root(), b"bad", NOW);
    f.flush();
    let s = f.query(Today);
    assert_eq!((s.dropped, s.totals.requests), (1, 0));
    assert_eq!(s.earliest, Some(date(NOW, 2)));
    assert_eq!(f.query(Yesterday).dropped, 0);
}
#[test]
fn settings_roundtrip_and_bounds() {
    let f = Fixture::new();
    assert_eq!(store::settings(&f.root()).unwrap().retention_days, 30);
    for retention_days in [0, 366] {
        assert_eq!(f.state.save(&f.root(), StatsSettings { retention_days }), Err(ManageError::Invalid));
    }
    for retention_days in [1, 365] {
        let s = StatsSettings { retention_days };
        f.state.save(&f.root(), s).unwrap();
        assert_eq!(store::settings(&f.root()).unwrap(), s);
    }
}

#[test]
fn settings_filename_is_also_a_valid_site_name() {
    let f = Fixture::new();
    f.enable("settings.json");
    f.state.save(&f.root(), StatsSettings { retention_days: 7 }).unwrap();
    let mut p = packet();
    p["site"] = "settings.json".into();
    f.send(&p);
    f.flush();
    assert_eq!(f.query(Today).totals.requests, 1);
    assert_eq!(store::settings(&f.root()).unwrap().retention_days, 7);
}

#[test]
fn hot_path_survives_flush_query_and_restart() {
    let mut f = Fixture::new();
    f.send(&packet());
    f.flush();
    let mut p = packet();
    for batch in 0..3 {
        if batch == 2 {
            f.flush();
            f.state = State::default();
            f.enable("web");
        }
        for n in 0..2000 {
            p["u"] = format!("/{batch}/{n}").into();
            f.send(&p);
        }
        for _ in 0..5 {
            f.send(&packet());
        }
        let rows = f.query(Today).paths;
        let hot = rows.iter().find(|r| matches!(&r.key, StatsKey::Value { text } if text == "/page")).unwrap();
        assert_eq!(hot.count, 1 + 5 * (batch + 1));
    }
}

#[test]
fn detail_keys_are_bounded_on_utf8_boundaries() {
    let f = Fixture::new();
    let mut p = packet();
    let long = "界".repeat(200);
    p["u"] = format!("/{long}").into();
    p["r"] = format!("https://{long}/").into();
    f.send(&p);
    f.flush();
    let s = f.query(Today);
    assert_eq!(
        s.paths[0].key,
        StatsKey::Value {
            text: format!("/{}", "界".repeat(170))
        }
    );
    assert_eq!(s.referrers[0].key, StatsKey::Value { text: "界".repeat(170) });
}

#[test]
fn disjoint_site_tables_prune_by_count() {
    let mut all = Day::default();
    let hot = StatsKey::Value { text: "/hot".into() };
    for site in 0..26 {
        let mut data = Day::default();
        data.paths.insert(hot.clone(), (5, 0, 0, 0));
        for n in 0..1999 {
            data.paths.insert(StatsKey::Value { text: format!("/{site}/{n}") }, (1, 0, 0, 0));
        }
        all.merge(data);
        assert!(all.paths.len() <= 50_000);
    }
    assert!(all.paths.len() <= 12_000);
    assert_eq!(all.paths[&hot].0, 130);
}

#[test]
fn deletion_isolates_old_data_even_when_cleanup_fails() {
    let f = Fixture::new();
    f.send(&packet());
    fs::create_dir_all(f.root()).unwrap();
    fs::write(f.root().join("web"), "undeletable as directory").unwrap();
    f.state.forget(&f.dir.path().join("data"), "web", true).unwrap();
    assert!(
        fs::read_dir(f.root())
            .unwrap()
            .any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".deleted-"))
    );
    f.enable("web");
    f.send(&packet());
    f.flush();
    assert_eq!(f.query(Today).totals.requests, 1);
}
