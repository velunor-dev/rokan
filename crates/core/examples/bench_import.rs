//! Release benchmark for SSH config, FinalShell and CSV imports. Exclude fixture
//! and vault creation from timings. Commit budgets include parsing, preview and
//! selection. Verify stored password counts without reading plaintext.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use rokan_core::datadir::{DB_FILE, DataDir};
use rokan_core::import::{Action, ImportChoices, ImportGroup, ImportPreview, ImportReport, KeyChoice, KeyState};
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_core::vault::secrets::{FIELD_PASSWORD, RECORD_CONNECTION};
use rokan_import::ssh_config::{self, SshEnv};
use rokan_import::{Batch, finalshell, tabular};
use rokan_ssh_testkit::ed25519_key;
use ssh_key::LineEnding;
use tempfile::TempDir;

const COUNT: usize = 5000;
const ROUNDS: usize = 5;
const MATCH_EVERY: usize = 250;
const FOLDERS: usize = 200;
const CHAINS: usize = 10;
const VECTORS: [&str; 5] = [
    "UU8hWV51DmVNgmX/pUd0LlaEo53VTa6s",
    "OGNqLj1Le11Br3AIelAiPaDJpfhBzmEN",
    "LABpMVJ5IAufWGUiMDLFm1KLFStvYimb",
    "AwcLDRETFx1OXQgZJNatCplesw+x/P04",
    "P0ozS3J4AWkNuqb4kAgtdw==",
];

type Result<T> = std::result::Result<T, String>;

struct Round {
    _tmp: TempDir,
    data: PathBuf,
    vault: Vault,
}

struct Timed {
    preview_ms: f64,
    commit_ms: Option<f64>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn host(i: usize) -> String {
    format!("10.{}.{}.{}", i / 65536, i / 256 % 256, i % 256)
}

fn round() -> Result<Round> {
    let tmp = tempfile::tempdir().map_err(text)?;
    let data = tmp.path().join("data");
    fs::create_dir(&data).map_err(text)?;
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(&data).map_err(text)?, Arc::new(MemoryKeyStore::new())).map_err(text)? else {
        return Err("fresh vault not ready".to_owned());
    };
    Ok(Round { _tmp: tmp, data, vault })
}

fn check(ok: bool, what: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(format!("check failed: {what}")) }
}

fn check_preview(batch: &Batch, preview: &ImportPreview) -> Result<()> {
    check(batch.skipped.is_empty() && preview.skipped.is_empty(), "nothing skipped")?;
    check(preview.items.len() == COUNT, "preview items == generated")
}

fn check_report(report: &ImportReport) -> Result<()> {
    check(report.created.len() == COUNT, "created == generated")?;
    check(report.password_failed.is_empty(), "no password_failed")
}

fn select_all(preview: &ImportPreview) -> ImportChoices {
    ImportChoices {
        actions: preview.items.iter().map(|item| (item.index, Action::Create)).collect(),
        keys: preview
            .keys
            .iter()
            .filter_map(|key| {
                let (fingerprint, vault_key) = match &key.state {
                    KeyState::Importable { fingerprint, .. } => (fingerprint, None),
                    KeyState::InVault { id, fingerprint } => (fingerprint, Some(*id)),
                    KeyState::Unusable(_) => return None,
                };
                Some(KeyChoice {
                    path: key.path.clone(),
                    fingerprint: fingerprint.clone(),
                    vault_key,
                    import: true,
                    passphrase: None,
                })
            })
            .collect(),
        group: ImportGroup::Keep,
    }
}

fn ssh_config_round(home: &Path) -> Result<SshEnv> {
    let ssh = home.join(".ssh");
    fs::create_dir_all(&ssh).map_err(text)?;
    let key = ed25519_key(1).to_openssh(LineEnding::LF).map_err(text)?;
    fs::write(ssh.join("id_bench"), key.as_bytes()).map_err(text)?;
    let mut config = String::new();
    for i in 0..COUNT {
        let _ = write!(
            config,
            "Host bench-{i}\n    HostName {}\n    User user{}\n    Port {}\n    IdentityFile ~/.ssh/id_bench\n",
            host(i),
            i % 50,
            2200 + i % 100
        );
        if (i + 1) % MATCH_EVERY == 0 {
            let _ = write!(config, "Match host 10.0.{}.*\n    ServerAliveInterval 30\n", i / MATCH_EVERY);
        }
    }
    config.push_str("Host *\n    ServerAliveInterval 60\n    ServerAliveCountMax 3\n    Compression no\n    ForwardAgent no\n    IdentitiesOnly yes\n");
    let path = ssh.join("config");
    fs::write(&path, config).map_err(text)?;
    Ok(SshEnv {
        home: home.to_owned(),
        local_user: "bench".to_owned(),
        config: path,
    })
}

fn bench_ssh_config() -> Result<Timed> {
    let round = round()?;
    let home = round.data.with_file_name("home");
    let env = ssh_config_round(&home)?;

    let start = Instant::now();
    let batch = ssh_config::import(&env).map_err(text)?;
    let preview = round.vault.preview_import(&batch).map_err(text)?;
    let preview_ms = ms(start);
    let report = round.vault.commit_import(&batch, &select_all(&preview)).map_err(text)?;
    let commit_ms = ms(start);

    check_preview(&batch, &preview)?;
    check_report(&report)?;
    check(report.keys_imported.len() == 1, "ssh_config keys_imported == 1")?;
    Ok(Timed {
        preview_ms,
        commit_ms: Some(commit_ms),
    })
}

fn finalshell_round(dir: &Path) -> Result<()> {
    let conn = dir.join("conn");
    let mut dirs: Vec<PathBuf> = Vec::with_capacity(FOLDERS);
    for k in 0..FOLDERS {
        let (parent_id, parent_dir) = match k.checked_sub(CHAINS) {
            Some(parent) => (format!("f{parent}"), dirs[parent].clone()),
            None => ("root".to_owned(), conn.clone()),
        };
        let folder = parent_dir.join(format!("f{k}"));
        fs::create_dir_all(&folder).map_err(text)?;
        let json = format!(r#"{{"id": "f{k}", "name": "Group {k}", "parent_id": "{parent_id}", "delete_time": 0}}"#);
        fs::write(folder.join("folder.json"), json).map_err(text)?;
        dirs.push(folder);
    }
    for i in 0..COUNT {
        let k = i % FOLDERS;
        let json = format!(
            r#"{{"id": "{i}", "name": "fs-{i}", "host": "{}", "port": 22, "user_name": "root", "password": "{}", "authentication_type": 1, "conection_type": 100, "parent_id": "f{k}", "delete_time": 0, "description": "", "proxy_id": "0"}}"#,
            host(i),
            VECTORS[i % VECTORS.len()]
        );
        fs::write(dirs[k].join(format!("{i}_connect_config.json")), json).map_err(text)?;
    }
    Ok(())
}

fn bench_finalshell() -> Result<Timed> {
    let round = round()?;
    let dir = round.data.with_file_name("FinalShell");
    finalshell_round(&dir)?;

    let start = Instant::now();
    let batch = finalshell::import(&dir).map_err(text)?;
    let preview = round.vault.preview_import(&batch).map_err(text)?;
    let preview_ms = ms(start);
    let report = round.vault.commit_import(&batch, &select_all(&preview)).map_err(text)?;
    let commit_ms = ms(start);

    check_preview(&batch, &preview)?;
    check_report(&report)?;
    let db = rusqlite::Connection::open_with_flags(round.data.join(DB_FILE), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(text)?;
    let stored: usize = db
        .query_row(
            "SELECT COUNT(*) FROM secrets WHERE record_type = ?1 AND field = ?2",
            [RECORD_CONNECTION, FIELD_PASSWORD],
            |row| row.get(0),
        )
        .map_err(text)?;
    check(stored == COUNT, "stored connection passwords == generated")?;
    Ok(Timed {
        preview_ms,
        commit_ms: Some(commit_ms),
    })
}

fn bench_csv() -> Result<Timed> {
    let round = round()?;
    let mut csv = String::from("name,host,port,user,auth\n");
    for i in 0..COUNT {
        let _ = writeln!(csv, "csv-{i},{},22,root,password", host(i));
    }
    let file = round.data.with_file_name("import.csv");

    let start = Instant::now();
    let batch = tabular::csv(csv.as_bytes(), &file).map_err(text)?;
    let preview = round.vault.preview_import(&batch).map_err(text)?;
    let preview_ms = ms(start);

    check_preview(&batch, &preview)?;
    Ok(Timed { preview_ms, commit_ms: None })
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}

fn sysctl(name: &str) -> String {
    std::process::Command::new("sysctl")
        .args(["-n", name])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_else(|e| format!("unknown ({e})"))
}

fn verdict(pass: bool) -> &'static str {
    if pass { "PASS" } else { "FAIL" }
}

fn rounds(bench: fn() -> Result<Timed>) -> Result<Vec<Timed>> {
    (0..ROUNDS).map(|_| bench()).collect()
}

fn main() -> ExitCode {
    let release = !cfg!(debug_assertions);
    println!("machine: {}", sysctl("hw.model"));
    println!("build: {}", if release { "release" } else { "debug (not a gate run)" });

    let mut rows = Vec::new();
    for (source, bench, preview_budget, commit_budget) in [
        ("ssh_config", bench_ssh_config as fn() -> Result<Timed>, 400.0, Some(1000.0)),
        ("FinalShell", bench_finalshell, 300.0, Some(1500.0)),
        ("CSV", bench_csv, 200.0, None),
    ] {
        let timed = match rounds(bench) {
            Ok(timed) => timed,
            Err(e) => {
                eprintln!("{source}: {e}");
                println!("FAIL");
                return ExitCode::FAILURE;
            }
        };
        rows.push((
            format!("{source} {COUNT}: parse + preview"),
            timed.iter().map(|t| t.preview_ms).collect::<Vec<_>>(),
            preview_budget,
        ));
        if let Some(budget) = commit_budget {
            rows.push((
                format!("{source} {COUNT}: parse + preview + commit"),
                timed.iter().filter_map(|t| t.commit_ms).collect(),
                budget,
            ));
        }
    }

    println!("| item | rounds (ms) | median (ms) | budget (ms) | result |");
    println!("|---|---|---|---|---|");
    let mut pass = true;
    for (name, values, budget) in rows {
        let list = values.iter().map(|v| format!("{v:.1}")).collect::<Vec<_>>().join(", ");
        let median = median(values);
        pass &= median <= budget;
        println!("| {name} | {list} | {median:.1} | {budget:.0} | {} |", verdict(median <= budget));
    }
    println!("{}", verdict(pass && release));
    if pass && release { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
