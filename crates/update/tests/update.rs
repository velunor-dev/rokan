//! The test-only seed signed sample and appcast.xml via Sparkle sign_update --ed-key-file.
//! Sparkle rewrites XML before signing. Preserve its output byte for byte.

#[path = "../../https/src/server.rs"]
mod server;

use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use rokan_https::Client;
use rokan_update::*;
use std::{cell::Cell, fs, path::Path, time::Duration};

const SAMPLE: &[u8] = include_bytes!("fixtures/sample");
const SIGNED: &[u8] = include_bytes!("fixtures/appcast.xml");
const SIGNATURE: &str = include_str!("fixtures/sample.signature");

fn seed() -> [u8; 32] {
    BASE64
        .decode(include_str!("fixtures/test.seed").lines().last().unwrap())
        .unwrap()
        .try_into()
        .unwrap()
}

fn key() -> [u8; 32] {
    BASE64.decode(public_key(&seed())).unwrap().try_into().unwrap()
}

fn item() -> FeedItem {
    parse_feed(verify_feed(SIGNED, &key()).unwrap()).unwrap().remove(0)
}

#[test]
fn sign_file_matches_sparkle() {
    assert_eq!(sign_file(&seed(), SAMPLE), SIGNATURE.trim_end());
}

#[test]
fn verify_feed_accepts_sparkle_signed_feed() {
    let content = verify_feed(SIGNED, &key()).unwrap();
    assert!(content.ends_with(b"</rss>"));
    assert_eq!(sign_feed(&seed(), content), SIGNED);
}

#[test]
fn verify_feed_rejects_tampered_content() {
    let mut bytes = SIGNED.to_vec();
    bytes[0] ^= 1;
    assert!(matches!(verify_feed(&bytes, &key()), Err(UpdateError::Signature)));
}

#[test]
fn verify_feed_rejects_wrong_length() {
    let mut bytes = SIGNED.to_vec();
    let last = bytes.len() - 6;
    bytes[last] = b'0';
    assert!(matches!(verify_feed(&bytes, &key()), Err(UpdateError::Length)));
}

#[test]
fn verify_feed_rejects_a_signature_that_needs_no_secret() {
    let mut signature = [0; 64];
    signature[0] = 1;
    let signature = BASE64.encode(signature);
    for n in 10..42 {
        let signed = format!("{n}<!-- sparkle-signatures:\nedSignature: {signature}\nlength: 2\n-->\n");
        assert!(matches!(verify_feed(signed.as_bytes(), &[0; 32]), Err(UpdateError::Signature)));
    }
}

#[test]
fn verify_feed_rejects_missing_block() {
    assert!(verify_feed(b"<rss/>", &key()).is_err());
}

#[test]
fn sign_then_verify_roundtrip() {
    let xml = b"<rss/>\n";
    let signed = sign_feed(&seed(), xml);
    assert_eq!(verify_feed(&signed, &key()).unwrap(), xml);
    assert!(verify_feed(&[signed, vec![b' ']].concat(), &key()).is_err());
}

#[test]
fn parse_feed_reads_package_sh_item() {
    let it = item();
    assert_eq!(it.version.to_string(), "0.1.1");
    assert_eq!(it.minimum_system.as_deref(), Some("10.0.17763"));
    assert_eq!(it.published.as_deref(), Some("Sun, 20 Dec 2026 00:00:00 +0000"));
    assert_eq!(
        it.notes,
        [("zh-Hans".into(), "修复 & 更新".into()), ("en".into(), "# Notes\n- Fix <test>".into())]
    );
    assert!(it.url.ends_with("/Rokan-0.1.1-setup.exe"));
    assert_eq!(it.length, 21);
    assert!(SIGNATURE.contains(&BASE64.encode(it.signature)));
}

#[test]
fn newest_skips_older_equal_and_too_new_system() {
    let mut it = item();
    let items = [
        ("1.0.0", "10.0"),
        ("1.2.0", "10.0.9999"),
        ("1.11.0", "10.0.17763"),
        ("2.0.0", "10.0.100000"),
        ("1.9.0", "9.1"),
    ]
    .map(|(v, min)| {
        it.version = v.parse().unwrap();
        it.minimum_system = Some(min.into());
        it.clone()
    });
    let current = "1.2.0".parse().unwrap();
    assert!(newest(&items[..2], &current, "10.0.17763", None).is_none());
    assert_eq!(newest(&items, &current, "10.0.17763", None).unwrap().version.to_string(), "1.11.0");
}

#[test]
fn version_rejects_non_triplet() {
    for bad in ["1.2", "1.2.3-beta", "01.2.3", "1.2.3.4", "+1.2.3", "1..3"] {
        assert!(bad.parse::<Version>().is_err(), "{bad}");
    }
}

fn installer(count: usize, reply: impl FnMut(&str, &str, &[u8]) -> String + Send + 'static) -> (Client, tempfile::TempDir, FeedItem) {
    let (base, roots) = server::serve(count, reply);
    let client = Client::new(roots, Duration::from_secs(5));
    let dir = tempfile::tempdir().unwrap();
    let mut it = item();
    it.url = format!("{base}/setup.exe");
    (client, dir, it)
}

fn fetch(
    count: usize,
    reply: impl FnMut(&str, &str, &[u8]) -> String + Send + 'static,
    alter: impl FnOnce(&mut FeedItem),
    cancel_after_chunk: bool,
) -> Result<(), UpdateError> {
    let (client, dir, mut it) = installer(count, reply);
    alter(&mut it);
    let cancel = Cancel::default();
    let done = Cell::new(0);
    let progress = |n, total| {
        assert_eq!(total, it.length);
        assert!(n > done.get() && n <= total);
        done.set(n);
        if cancel_after_chunk {
            cancel.abort();
        }
    };
    let result = download(&client, &it, &key(), dir.path(), &progress, &cancel);
    assert!(!dir.path().join("setup.exe.part").exists());
    if result.is_err() {
        assert!(!dir.path().join("setup.exe").exists());
    }
    let path = result?;
    assert_eq!(path, dir.path().join("setup.exe"));
    assert_eq!(done.get(), it.length);
    assert_eq!(fs::read(path).unwrap(), SAMPLE);
    Ok(())
}

fn ok(_: &str, _: &str, _: &[u8]) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Length: 21\r\n\r\n{}", str::from_utf8(SAMPLE).unwrap())
}

#[test]
fn download_verifies_and_renames() {
    fetch(1, ok, |_| {}, false).unwrap();
}

#[test]
fn download_rejects_bad_signature_and_removes_part() {
    assert!(matches!(fetch(1, ok, |it| it.signature[0] ^= 1, false), Err(UpdateError::Signature)));
}

#[test]
fn download_aborts_over_length() {
    for length in [20, 22] {
        assert!(matches!(fetch(1, ok, |it| it.length = length, false), Err(UpdateError::Length)));
    }
}

#[test]
fn download_follows_https_redirect_only() {
    for (scheme, hops, success) in [("http", 1, false), ("https", 5, true), ("https", 6, false)] {
        let mut left = hops;
        let result = fetch(
            (hops + 1).min(6),
            move |base, path, body| {
                if left == 0 {
                    return ok(base, path, body);
                }
                left -= 1;
                let base = base.replace("https", scheme);
                format!("HTTP/1.1 302 Found\r\nLocation: {base}/next\r\n\r\n")
            },
            |_| {},
            false,
        );
        assert_eq!(result.is_ok(), success, "{scheme} {hops}");
    }
}

#[test]
fn download_cancel_removes_part() {
    assert!(matches!(fetch(1, ok, |_| {}, true), Err(UpdateError::Cancelled)));
}

fn release(args: &[&str]) -> Vec<u8> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_rokan-release")).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    output.stdout
}

/// Writes the notes and the seed, and gives the options every feed needs.
fn feed_options(path: &Path) -> Vec<String> {
    fs::write(path.join("seed"), BASE64.encode(seed())).unwrap();
    fs::write(path.join("0.1.1.en.md"), "# Changes\n\n- <one> & two\n").unwrap();
    fs::write(path.join("0.1.1.zh-Hans.md"), "更新\n").unwrap();
    let path = path.to_str().unwrap();
    [
        "appcast",
        "--version",
        "0.1.1",
        "--notes-dir",
        path,
        "--minimum-system",
        "2.35",
        "--seed",
        &format!("{path}/seed"),
    ]
    .map(String::from)
    .into()
}

#[test]
fn release_cli_appcast_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let url = "https://example.com/setup.exe?a=1&b=2";
    let options = feed_options(path);
    let seed_path = options.last().unwrap();
    let args: Vec<_> = options.iter().map(String::as_str).collect();
    let signed = release(&[&args[..], &["--url", url, "--file", "tests/fixtures/sample"]].concat());
    let xml = verify_feed(&signed, &key()).unwrap();
    let items = parse_feed(xml).unwrap();
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it.version.to_string(), "0.1.1");
    assert_eq!(it.os, None);
    assert_eq!(it.minimum_system.as_deref(), Some("2.35"));
    assert_eq!(it.url, url);
    assert_eq!(
        it.notes,
        [("zh-Hans".into(), "更新".into()), ("en".into(), "# Changes\n\n- <one> & two".into())]
    );
    assert_eq!(it.signature, item().signature);
    let published = it.published.as_ref().unwrap();
    assert!(published.ends_with(" +0000"));
    let expected = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Rokan</title>
    <item>
      <title>Rokan 0.1.1</title>
      <pubDate>{published}</pubDate>
      <sparkle:version>0.1.1</sparkle:version>
      <sparkle:minimumSystemVersion>2.35</sparkle:minimumSystemVersion>
      <description sparkle:format="markdown" xml:lang="zh-Hans">更新</description>
      <description sparkle:format="markdown" xml:lang="en"># Changes

- &lt;one&gt; &amp; two</description>
      <enclosure url="https://example.com/setup.exe?a=1&amp;b=2" type="application/octet-stream" {}/>
    </item>
  </channel>
</rss>
"#,
        SIGNATURE.trim_end()
    );
    assert_eq!(str::from_utf8(xml).unwrap(), expected);
    assert_eq!(release(&["public-key", seed_path]), format!("{}\n", public_key(&seed())).as_bytes());
    assert_eq!(release(&["sign-file", seed_path, "tests/fixtures/sample"]), SIGNATURE.as_bytes());
    let feed = path.join("appcast.xml");
    fs::write(&feed, xml).unwrap();
    release(&["sign-feed", seed_path, feed.to_str().unwrap()]);
    assert_eq!(fs::read(feed).unwrap(), signed);
}

#[test]
fn each_architecture_finds_its_own_item() {
    let dir = tempfile::tempdir().unwrap();
    let options = feed_options(dir.path());
    let other = dir.path().join("other");
    fs::write(&other, "another package").unwrap();
    let other = other.to_str().unwrap();
    let args: Vec<_> = options.iter().map(String::as_str).collect();
    let (x86, arm) = ("https://example.com/x86_64.tar.gz", "https://example.com/aarch64.tar.gz");
    let first = ["--url", x86, "--file", "tests/fixtures/sample", "--os", "linux-x86_64"];
    let second = ["--url", arm, "--file", other, "--os", "linux-aarch64"];
    let signed = release(&[&args[..], &first, &second].concat());
    let items = parse_feed(verify_feed(&signed, &key()).unwrap()).unwrap();
    let find = |system, os| newest(&items, &"0.1.0".parse().unwrap(), system, os).map(|it| (it.url.as_str(), it.length));
    assert_eq!(find("2.35", Some("linux-x86_64")), Some((x86, 21)));
    assert_eq!(find("2.39", Some("linux-aarch64")), Some((arm, 15)));
    assert_eq!(find("2.34", Some("linux-aarch64")), None);
    assert_eq!(find("2.39", Some("linux-riscv64")), None);
    assert_eq!(find("2.39", None), None);
    for wrong in [
        [&first[..4], &second].concat(),
        [&first[..], &second[..4]].concat(),
        [&first[..], &["--os", "extra"]].concat(),
        vec![],
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_rokan-release"))
            .args([&args[..], &wrong].concat())
            .output()
            .unwrap();
        assert!(!output.status.success() && output.stdout.is_empty(), "{wrong:?}");
    }
}

#[test]
fn download_retries_after_interruption_without_replacing_a_good_installer_on_failure() {
    let (client, dir, mut it) = installer(1, ok);
    it.signature[0] ^= 1;
    let part = dir.path().join("setup.exe.part");
    let previous = dir.path().join("setup.exe");
    fs::write(&part, b"interrupted").unwrap();
    fs::write(&previous, b"previous").unwrap();
    let result = download(&client, &it, &key(), dir.path(), &|_, _| {}, &Cancel::default());
    assert_eq!(result, Err(UpdateError::Signature));
    assert!(!part.exists());
    assert_eq!(fs::read(previous).unwrap(), b"previous");
}
