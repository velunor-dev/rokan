use super::*;
use crate::app::App;
use crate::backend::mock::{MockScenario, SHOWCASE_HOSTS};
use crate::monitor::Watched;
use crate::testing::{make, set_clock, until};
use BenchAvailability::*;

async fn tick(seconds: usize) {
    for _ in 0..seconds {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..18 {
            tokio::task::yield_now().await;
        }
    }
}

async fn remote() -> Arc<App> {
    monitored().await.0
}

async fn monitored() -> (Arc<App>, Arc<crate::backend::mock::MockBackend>) {
    set_clock(1_800_000_000_000);
    let (app, mock, _) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    app.monitor().sessions(
        1,
        [0, 4]
            .into_iter()
            .map(|i| {
                (
                    SHOWCASE_HOSTS[i],
                    Watched {
                        token: 1,
                        line: Line(i as u64 + 1),
                    },
                )
            })
            .collect(),
    );
    tick(8).await;
    (app, mock)
}

#[tokio::test(start_paused = true)]
async fn bench_interrupts_a_blocked_status_on_cancel_or_line_change() {
    for disconnect in [false, true] {
        let (app, mock) = monitored().await;
        let gate = mock.gate("bench_status", 1);
        let id = SHOWCASE_HOSTS[0].to_string();
        let bench = app.bench();
        bench.start(id.clone(), vec![BenchItem::Cpu], String::new()).await.unwrap();
        tick(1).await;
        gate.entered().await;
        if disconnect {
            app.monitor().sessions(2, Default::default());
        } else {
            bench.cancel(id.clone());
        }
        tokio::time::advance(Duration::from_millis(500)).await;
        for _ in 0..15 {
            tokio::task::yield_now().await;
        }
        assert!(mock.calls().iter().any(|op| op == "bench_cancel"));
        assert!(!app.monitor().host(id.clone()).is_some_and(|h| h.benching));
        assert_eq!(bench.history(id).len(), 3);
        assert!(
            matches!(bench.snapshot().entries[0].state, BenchState::Failed { .. } if disconnect)
                || matches!(bench.snapshot().entries[0].state, BenchState::Cancelled if !disconnect)
        );
        gate.release();
    }
}

#[tokio::test]
async fn bench_local_disk_is_tracked_until_shutdown_cleanup() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let dir = std::env::temp_dir().join(format!("rokan-local-shutdown-{}", std::process::id()));
    let bench = app.bench();
    bench
        .start(LOCAL.to_string(), vec![BenchItem::Disk], dir.to_str().unwrap().into())
        .await
        .unwrap();
    until("disk started", || dir.is_dir()).await;
    let tracked = bench.inner.core.busy.count();
    app.shutdown();
    assert!(tracked > 0 && !dir.exists());
}

#[tokio::test(start_paused = true)]
async fn existing_alerts_survive_busy_cancelled_and_completed_benchmarks() {
    let (app, mock) = monitored().await;
    let monitor = app.monitor();
    monitor.set_limits(1, 1, 1).await.unwrap();
    tick(70).await;
    let before = monitor.state().alerts;
    mock.fail_next("bench_start", crate::backend::BackendError::Unavailable);
    let id = SHOWCASE_HOSTS[0].to_string();
    assert!(matches!(
        app.bench().start(id.clone(), vec![BenchItem::Cpu], String::new()).await,
        Err(BenchFailure::Busy)
    ));
    assert_eq!(monitor.state().alerts, before);
    assert!(!monitor.host(id.clone()).unwrap().benching);
    let alerts = || {
        monitor
            .state()
            .alerts
            .into_iter()
            .filter(|a| a.connection == id)
            .map(|a| (a.id, a.serial))
            .collect::<BTreeMap<_, _>>()
    };
    let before = alerts();
    assert_eq!(before.len(), 3);
    for cancel in [true, false] {
        app.bench().start(id.clone(), vec![BenchItem::Cpu], String::new()).await.unwrap();
        tick(1).await;
        assert_eq!(alerts(), before, "during run, cancel: {cancel}");
        if cancel {
            app.bench().cancel(id.clone());
        }
        tick(70).await;
        assert_eq!(alerts(), before, "after run, cancel: {cancel}");
    }
}

#[tokio::test(start_paused = true)]
async fn unmonitored_bench_retries_paused_probes_and_upgrades_outdated_agents() {
    use crate::backend::AgentInfo;
    use crate::backend::{AgentFault, Installed, mock::MockAgent};
    for (case, installed, expected) in [("paused", Installed::Absent, NeedsAgent), ("outdated", Installed::Outdated, Ready)] {
        let (app, mock, _) = make(MockScenario::Management).await;
        app.monitor().set_enabled(false).await.unwrap();
        let id = SHOWCASE_HOSTS[0];
        let agent = |probe| MockAgent {
            probe,
            install: Ok(()),
            uninstall: Ok(()),
            upgrade: Ok(()),
            root_check: Ok(()),
            past: None,
        };
        let available = agent(Ok(Some(AgentInfo::linux(installed))));
        if case == "paused" {
            mock.set_agent(id, agent(Err(AgentFault::Paused)));
        } else {
            app.hosts().reload().await.unwrap();
            mock.set_agent(id, available.clone());
        }
        app.monitor().sessions(1, [(id, Watched { token: 1, line: Line(1) })].into());
        assert_eq!(app.bench().availability(id.to_string()), Offline);
        if case == "paused" {
            for _ in 0..15 {
                tokio::task::yield_now().await;
            }
            mock.set_agent(id, available);
        }
        tick(2).await;
        assert_eq!(app.bench().availability(id.to_string()), expected, "{case}");
    }
}

#[tokio::test]
async fn history_and_report_format_scores_and_only_measured_network_results() {
    let (app, _, _) = make(MockScenario::Management).await;
    let bench = app.bench();
    let web = bench.history(SHOWCASE_HOSTS[0].to_string());
    let local = bench.history(LOCAL.to_string()).remove(0);
    assert_eq!(local.lines[0].value_text, "1,000", "local score");
    let result = &web[0];
    assert_eq!(result.multiplier.as_deref(), Some("3.7×"));
    let report = bench.report_text(result.id);
    assert_eq!(report.matches("SHA-256").count(), 2);
    assert_eq!(report.matches("Deflate").count(), 2);
    assert_eq!(
        result.lines.iter().map(|l| l.value_text.as_str()).collect::<Vec<_>>(),
        ["750", "2,775", "40.7 GB/s", "1,710 MB/s", "2,280 MB/s", "74.1k IOPS", "1,282 Mbps", "570 Mbps"]
    );
    let speeds = |record: &BenchRecord| record.lines.iter().filter(|line| line.value_text.ends_with(" Mbps")).count();
    assert_eq!(speeds(&web[0]), 2);
    assert!(web[0].lines[6..].iter().all(|l| l.delta_text.is_none()));
    assert_eq!(web[0].latency.len(), 10);
    assert_eq!(web[0].latency[0].ms_text, "8.0 ms");
    assert!(web[1..].iter().all(|r| r.latency.is_empty()));
    assert!(web[1..].iter().all(|r| speeds(r) == 0));
    assert_eq!(speeds(&local), 2);
    assert_eq!(speeds(&bench.history(SHOWCASE_HOSTS[1].to_string())[0]), 0);
    app.hosts().reload().await.unwrap();
    let report = bench.report_text(result.id);
    assert!(report.contains("prod-web-01"), "report after loading host names");
    assert_eq!(report.matches(" Mbps").count(), 2);
    assert_eq!(report.matches(" ms").count(), 9);
    assert!(report.contains("杭州  超时") || report.contains("Hangzhou  Timed out"));
    assert!(report.contains("Cloudflare 最近节点  8.0 ms") || report.contains("Cloudflare nearest  8.0 ms"));
    let endpoint = app.hosts().endpoint(SHOWCASE_HOSTS[0]).unwrap();
    assert!(!report.contains(&endpoint.host) && !report.contains(&endpoint.user));
    for (_, host, _) in rokan_bench::Endpoints::fixed().regions {
        assert!(!report.contains(&host));
    }
}

#[tokio::test]
async fn local_bench_runs_and_saves_a_record() {
    let (app, _, rec) = make(MockScenario::Showcase).await;
    let bench = app.bench();
    let id = LOCAL.to_string();
    assert_eq!(bench.availability(id.clone()), Ready);
    let dir = if cfg!(target_os = "linux") {
        "~/.cache/rokan-bench"
    } else {
        "~/Library/Caches/Rokan/bench"
    };
    assert_eq!(bench.default_dir(id.clone()), dir);
    rec.reenter(&app);
    let mut options = bench.options(id.clone(), false);
    options.cpu = false;
    options.disk = false;
    options.dir = "ignored".into();
    bench.start_options(id.clone(), options).await.unwrap();
    assert_eq!(bench.snapshot().entries[0].phases.len(), 1);
    tokio::time::timeout(Duration::from_secs(5), rec.until(|_| !bench.history(id.clone()).is_empty()))
        .await
        .unwrap();
    let history = bench.history(id);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].lines.len(), 1);
    assert!(matches!(bench.snapshot().entries[0].state, BenchState::Done{record_id} if record_id == history[0].id));
    assert!(rec.changed().contains(&ModelId::Monitor));
}

#[tokio::test]
async fn busy_local_bench_can_be_cancelled_without_saving() {
    let (app, _, rec) = make(MockScenario::FirstRun).await;
    let bench = app.bench();

    let start = || async { bench.start(LOCAL.to_string(), vec![BenchItem::Cpu], String::new()).await };
    start().await.unwrap();
    assert!(matches!(start().await, Err(BenchFailure::Busy)));
    bench.cancel(LOCAL.to_string());
    tokio::time::timeout(
        Duration::from_secs(5),
        rec.until(|_| matches!(bench.snapshot().entries[0].state, BenchState::Cancelled)),
    )
    .await
    .unwrap();
    assert!(bench.history(LOCAL.to_string()).is_empty(), "cancelled run");
}

#[tokio::test(start_paused = true)]
async fn benching_suppresses_only_this_hosts_alerts_and_ends_on_done_cancel_or_disconnect() {
    let app = remote().await;
    let bench = app.bench();
    let id = SHOWCASE_HOSTS[0].to_string();
    let start = || bench.start(id.clone(), vec![BenchItem::Cpu], String::new());
    let running = || app.monitor().host(id.clone()).is_some_and(|h| h.benching);

    let monitor = app.monitor();
    monitor.set_limits(1, 0, 0).await.unwrap();
    tick(59).await;
    start().await.unwrap();
    assert!(running());
    tick(2).await;
    assert!(monitor.host(id.clone()).unwrap().benching);
    let alerts = monitor.state().alerts;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].connection, SHOWCASE_HOSTS[4].to_string());
    tick(6).await;
    assert!(!running());
    assert!(matches!(bench.snapshot().entries[0].state, BenchState::Done { .. }));
    start().await.unwrap();
    bench.cancel(id.clone());
    tick(2).await;
    assert!(!running());
    assert!(matches!(bench.snapshot().entries[0].state, BenchState::Cancelled));
    start().await.unwrap();
    app.monitor().sessions(2, Default::default());
    tick(2).await;
    assert!(!running());
    assert_eq!(bench.availability(id.clone()), Offline);
    assert_eq!(bench.history(id).len(), 4);
}

#[tokio::test]
async fn previous_and_compare_use_the_same_version() {
    let (app, _, _) = make(MockScenario::Showcase).await;
    let bench = app.bench();
    let id = SHOWCASE_HOSTS[0].to_string();
    let history = bench.history(id.clone());
    assert_eq!(history.len(), 3);
    assert_eq!(history[1].version, 0);
    assert_eq!(history[0].previous, Some(history[2].id));
    assert_eq!(history[1].previous, None);
    assert!(history[0].lines[0].delta_text.is_some());
}

#[tokio::test]
async fn a_comparison_lists_this_host_first_and_ticks_two_hosts_and_this_computer() {
    let (app, _, _) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    let bench = app.bench();
    let ids = [LOCAL, SHOWCASE_HOSTS[0], SHOWCASE_HOSTS[1], SHOWCASE_HOSTS[2], SHOWCASE_HOSTS[4]].map(|id| id.to_string());
    let cases = [
        (1, [(1, true), (2, true), (4, false), (0, true), (3, false)]),
        (3, [(2, true), (1, true), (4, false), (0, true), (3, false)]),
        (0, [(0, true), (2, true), (1, false), (4, false), (3, false)]),
    ];
    for (asked, expected) in cases {
        let comparison = bench.compare(ids[asked].clone());
        assert_eq!(comparison.notes.len(), 2);
        let (measured, empty) = comparison.hosts.split_at(expected.len());
        let shown: Vec<_> = measured.iter().map(|h| (h.id.as_str(), h.chosen)).collect();
        assert_eq!(shown, expected.map(|(i, chosen)| (ids[i].as_str(), chosen)), "asked {asked}");
        assert!(measured.iter().all(|h| h.record.is_some() == (h.id != ids[3])));
        assert_eq!(measured[4].detail, "Old score version");
        assert!(empty.iter().all(|h| h.record.is_none() && !h.chosen && h.detail == "No results"));
    }
}

#[test]
fn phases_count_down_the_expected_seconds() {
    use BenchStage::*;
    let stages = [Memory, DiskWrite, DiskRead, NetDown];
    let cases = [
        (Memory, 0.0, [(0.0, true), (0.0, false), (0.0, false), (0.0, false)], "16"),
        (DiskRead, 0.5, [(1.0, false), (1.0, false), (0.5, true), (0.0, false)], "8"),
        (NetDown, 1.0, [(1.0, false), (1.0, false), (1.0, false), (1.0, true)], "1"),
    ];
    for (stage, fraction, expected, seconds) in cases {
        let (phases, remaining) = phases(&stages, &running(stage, fraction));
        assert_eq!(phases.iter().map(|p| (p.fraction, p.active)).collect::<Vec<_>>(), expected, "{stage:?}");
        let status = |p: &BenchPhase| match (p.active, p.fraction) {
            (true, _) => "In progress",
            (_, 1.0) => "Complete",
            _ => "Waiting",
        };
        assert!(phases.iter().all(|p| p.status == status(p)), "{phases:?}");
        assert!(remaining.starts_with(&format!("About {seconds} s left")), "{remaining}");
    }
    assert_eq!(phases(&stages, &BenchState::Cancelled), Default::default());
}

#[tokio::test(start_paused = true)]
async fn a_result_finished_while_locked_is_saved_after_unlock() {
    let app = remote().await;
    app.set_password(None, "a".into()).await.unwrap();
    let bench = app.bench();
    let id = SHOWCASE_HOSTS[0].to_string();
    bench.start(id.clone(), vec![BenchItem::Memory], String::new()).await.unwrap();
    let report = bench.report_text(5);
    assert!(report.contains("prod-web-01"));
    let endpoint = app.hosts().endpoint(SHOWCASE_HOSTS[0]).unwrap();
    assert!(!report.contains(&endpoint.host) && !report.contains(&endpoint.user));
    app.lock().await;
    assert!(app.state().lock.locked);
    assert!(app.monitor().host(id.clone()).unwrap().benching);
    tick(6).await;
    assert!(!app.monitor().host(id.clone()).unwrap().benching);
    assert!(bench.history(id.clone()).is_empty());
    assert!(bench.compare(id.clone()).hosts.is_empty() && bench.table(vec![1]).is_empty());
    assert!(bench.report_text(1).is_empty());
    assert!(bench.snapshot().entries.is_empty());
    app.unlock("a".into()).await;
    until("deferred save", || bench.history(id.clone()).len() == 4).await;
    assert!(matches!(bench.snapshot().entries[0].state, BenchState::Done { .. }));
}

#[test]
fn availability_follows_the_agent() {
    use crate::manage::ManageStatus::*;
    assert_eq!(availability(Some(NotInstalled)), NeedsAgent);
    assert_eq!(availability(Some(ManageStatus::NeedsUpdate)), BenchAvailability::NeedsUpdate);
    assert_eq!(availability(Some(Available)), Ready);
    assert_eq!(availability(Some(crate::manage::ManageStatus::Unsupported)), BenchAvailability::Unsupported);
    assert_eq!(availability(None), Offline);
}

#[test]
fn report_text_has_no_address_or_user() {
    for name in ["192.0.2.1", "[2001:db8::1]", "deploy@192.0.2.1", "prod (192.0.2.1)"] {
        assert_eq!(report_name(name, "example.test", "deploy", "zh-Hans"), "主机");
    }
    assert_eq!(report_name("prod-web-01", "example.test", "deploy", "en"), "prod-web-01");
}

#[test]
fn bench_lines_follow_the_language() {
    let score = |n| rokan_bench::CpuScore {
        integer: n,
        deflate: n,
        sha256: n,
        matrix: n,
        total: n,
    };
    let outcome = Outcome {
        version: 1,
        cpu_single: Some(score(200)),
        cpu_multi: Some(score(400)),
        threads: 2,
        memory_gbps: Some(20.0),
        disk: Disk::Skipped(Skip::Memory),
        network: rokan_bench::Network::NotRun,
    };
    let previous = Outcome {
        cpu_single: Some(score(100)),
        ..outcome.clone()
    };
    for (lang, label, reason) in [("en", "Single-core", "memory"), ("zh-Hans", "单核", "内存")] {
        let lines = lines(&outcome, Some(&previous), lang, false);
        assert!(lines[0].label.contains(label), "{lines:?}");
        assert_eq!(lines[0].delta_text.as_deref(), Some("+100.0%"));
        assert!(lines.last().unwrap().skipped_text.as_ref().unwrap().contains(reason));
    }
    let measured = Outcome {
        memory_gbps: Some(40.7),
        disk: Disk::Measured {
            write_mbps: 1710.0,
            read_mbps: 2280.0,
            random_iops: 74100.0,
        },
        ..outcome
    };
    for (lang, memory, disk, delta) in [
        ("ru", "40,7 GB/s", "1\u{a0}710 MB/s", "+100,0%"),
        ("en", "40.7 GB/s", "1,710 MB/s", "+100.0%"),
        ("zh-Hans", "40.7 GB/s", "1,710 MB/s", "+100.0%"),
    ] {
        let lines = lines(&measured, Some(&previous), lang, false);
        assert_eq!(lines[2].value_text, memory);
        assert_eq!(lines[3].value_text, disk);
        assert_eq!(lines[0].delta_text.as_deref(), Some(delta));
    }
}

#[tokio::test(start_paused = true)]
async fn management_has_a_missing_agent_and_deleting_a_host_clears_its_last_result() {
    let (app, _, _) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    let bench = app.bench();
    let absent = SHOWCASE_HOSTS[1];
    let other = SHOWCASE_HOSTS[4];
    app.monitor().sessions(
        1,
        [(absent, Watched { token: 1, line: Line(1) }), (other, Watched { token: 2, line: Line(2) })].into(),
    );
    tick(8).await;
    assert_eq!(bench.availability(absent.to_string()), NeedsAgent);
    let id = other.to_string();
    bench.start(id.clone(), vec![BenchItem::Memory], String::new()).await.unwrap();
    tick(6).await;
    assert_eq!(bench.history(id.clone()).len(), 2);
    let latest = bench.history(id.clone())[0].id;
    app.hosts().delete(vec![id.clone()], vec![]).await.unwrap();
    assert!(bench.history(id).is_empty());
    assert!(bench.report_text(latest).is_empty());
    assert!(bench.snapshot().entries.is_empty());
}

#[tokio::test(start_paused = true)]
async fn net_only_run_reports_all_stages_and_compares_speeds() {
    let app = remote().await;
    let bench = app.bench();
    let id = SHOWCASE_HOSTS[0].to_string();
    bench.start(id.clone(), vec![BenchItem::Net], String::new()).await.unwrap();
    for expected in [BenchStage::NetDown, BenchStage::NetUp, BenchStage::Latency] {
        tick(1).await;
        assert!(matches!(bench.snapshot().entries[0].state, BenchState::Running { stage, .. } if stage == expected));
    }
    tick(2).await;
    let latest = bench.history(id).remove(0);
    assert_eq!(latest.lines.len(), 2);
    assert_eq!(latest.lines[0].delta_text.as_deref(), Some("-26.5%"));
    assert_eq!(latest.lines[1].delta_text.as_deref(), Some("-32.1%"));
    let local = bench.history(LOCAL.to_string()).remove(0);
    assert_ne!(latest.latency[0].ms_text, local.latency[0].ms_text);
    assert_eq!(latest.latency.len(), 10);
}

#[tokio::test]
async fn comparison_uses_short_skip_reasons_and_dashes_for_missing_network_results() {
    let (app, _, _) = make(MockScenario::Management).await;
    let bench = app.bench();
    let latest = |i: usize| bench.history(SHOWCASE_HOSTS[i].to_string()).remove(0);
    let table = bench.table(vec![latest(0).id, latest(1).id]);
    let values = |label: &str| table.iter().find(|row| row.label == label).map(|row| [row.values[0].as_str(), &row.values[1]]);
    assert_eq!(table.len(), 18);
    assert_eq!(table[0].values, ["750", "690"]);
    assert_eq!(values("Sequential write"), Some(["1,710 MB/s", "Skip · Network"]));
    assert_eq!(values("Sequential read"), Some(["2,280 MB/s", "—"]));
    assert_eq!(values("Download"), Some(["1,282 Mbps", "—"]));
    assert_eq!(values("Latency · Cloudflare"), Some(["8.0 ms", "—"]));
    assert_eq!(values("Latency · Hangzhou"), Some(["Timed out", "—"]));
    assert_ne!(latest(1).lines.last().unwrap().skipped_text.as_deref(), Some("Skip · Network"));
    assert_eq!(bench.table(vec![latest(1).id]).len(), 6, "no network rows without a network result");
    assert_eq!(bench.table(vec![0, latest(1).id])[0].values, ["—", "690"], "a deleted record keeps its column");
}

#[tokio::test]
async fn failed_network_keeps_hardware_results() {
    let (app, _, _) = make(MockScenario::Management).await;
    let bench = app.bench();
    let mut result = bench.inner.core.bench.results.lock().unwrap()[0].clone();
    result.outcome.network = Network::Failed(NetFault::Connect);
    let failed = record(&result, None, "zh-Hans", false);
    assert_eq!(failed.lines[0].value_text, "750");
    assert_eq!(failed.lines[5].value_text, "74.1k IOPS");
    assert_eq!(failed.lines[6].value_text, "失败 · 无法连接");
    assert_eq!(failed.lines[7].value_text, "失败 · 无法连接");
    assert!(failed.latency.is_empty());
    result.outcome.network = Network::Measured {
        down_mbps: None,
        up_mbps: Some(1234.6),
        down_fault: Some(NetFault::Tls),
        up_fault: None,
        latency: vec![rokan_bench::Latency {
            region: "tokyo".into(),
            ms: Some(1234.5),
        }],
    };
    let partial = record(&result, None, "en", false);
    assert!(partial.lines[6].value_text.contains("TLS"));
    assert_eq!(partial.lines[7].value_text, "1,235 Mbps");
    assert_eq!(partial.latency[0].region_text, "Tokyo");
    assert_eq!(partial.latency[0].ms_text, "1,234.5 ms");
}

#[tokio::test]
async fn options_validate_only_selected_disks_and_expand_in_run_order() {
    use BenchStage::*;
    let (app, _, _) = make(MockScenario::Showcase).await;
    let bench = app.bench();
    let id = SHOWCASE_HOSTS[0].to_string();
    let mut options = bench.options(id.clone(), false);
    assert_eq!(options.dir, "~/.cache/rokan-bench");
    assert!(options.cpu && options.memory && options.disk && !options.net);
    for (dir, ok) in [
        ("", false),
        ("~user", false),
        ("relative", false),
        ("~", true),
        ("~/folder", true),
        ("/tmp", true),
    ] {
        options.dir = dir.into();
        assert_eq!(bench_can_start(options.clone()), ok);
    }
    for dir in [r"C:\x", "D:/x", r"~\x", r"\\host\share"] {
        options.dir = dir.into();
        assert!(!options.can_start(false), "{dir}");
        assert_eq!(options.can_start(true), cfg!(windows), "{dir}");
    }
    options = bench.options(id, true);
    assert_eq!(
        options.stages(),
        [Cpu, CpuMulti, Memory, DiskWrite, DiskRead, DiskRandom, NetDown, NetUp, Latency]
    );
    options.disk = false;
    options.cpu = false;
    options.memory = false;
    options.dir = "ignored".into();
    assert!(bench_can_start(options.clone()));
    assert_eq!(options.stages(), [NetDown, NetUp, Latency]);
    let spec = options.clone().spec();
    assert_eq!(spec.items, [Item::Net]);
    assert!(spec.dir.as_os_str().is_empty());
    options.net = false;
    assert!(!bench_can_start(options));
}

#[test]
fn local_bench_dirs_per_platform() {
    for (dir, unix, windows) in [
        (r"C:\x", false, true),
        ("d:/x", false, true),
        (r"~\x", false, true),
        (r"\\host\share", false, true),
        ("/x", true, true),
        ("~/x", true, true),
        ("~", true, true),
        ("C:x", false, false),
        ("1:/x", false, false),
        ("x", false, false),
    ] {
        assert_eq!(dir_ok(dir, true), windows, "{dir}");
        assert_eq!(dir_ok(dir, false), unix, "{dir}");
    }
}
