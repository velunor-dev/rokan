use super::*;
use crate::testing::{test_connection, vault};
use crate::vault::kdf::RootKey;
use rokan_https::Client;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};
use uuid::Uuid;

fn local(listener: &TcpListener) -> Api {
    Api::new(
        Client::plain_local(listener.local_addr().unwrap().port()),
        "http://127.0.0.1",
        client(),
        Uuid::nil(),
    )
}

fn request_headers(listener: TcpListener) -> (std::net::TcpStream, Vec<String>) {
    let stream = listener.accept().unwrap().0;
    let lines: Vec<_> = BufReader::new(&stream).lines().map(Result::unwrap).take_while(|l| !l.is_empty()).collect();
    (stream, lines)
}

#[test]
fn api_maps_status_codes() {
    for (status, expected) in [
        (401, CloudError::Unauthorized),
        (413, CloudError::Server(413)),
        (429, CloudError::RateLimited { retry_after: 42 }),
        (404, CloudError::NotFound),
        (500, CloudError::Server(500)),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api = local(&listener);
        let server = std::thread::spawn(move || {
            let (mut stream, lines) = request_headers(listener);
            assert_eq!(lines[0], "GET /api/me HTTP/1.1");
            assert!(lines.iter().any(|s| s == "Authorization: Bearer session"));
            let body = serde_json::json!({"type":"about:blank","status":status,"title":"Error","code":if status==429{"rate_limited"}else{"unknown"},"retry_after_seconds":42}).to_string();
            // In one write: the client hangs up on an error status without reading the body.
            let reply = format!("HTTP/1.1 {status} error\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            stream.write_all(reply.as_bytes()).unwrap();
        });
        assert_eq!(api.me("session").unwrap_err(), expected);
        server.join().unwrap();
    }
}

#[test]
fn upload_rejects_over_64_mib_before_sending() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = local(&listener);
    assert!(matches!(api.upload("t", "p", "mac", &vec![0; (64 << 20) + 1]), Err(CloudError::TooLarge)));
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn pair_round_trip_rejects_changed_ciphertext_and_wrong_secret() {
    let root = RootKey::generate().unwrap();
    let id = Uuid::from_u128(42);
    let (s, mut blob) = pair::seal(&root, id);
    let (got, key) = pair::open(&s, &blob).unwrap();
    assert_eq!(got, id);
    assert!(key.as_bytes() == root.as_bytes());
    blob[1] ^= 1;
    assert!(pair::open(&s, &blob).is_err());

    let (mut s, blob) = pair::seal(&RootKey::generate().unwrap(), Uuid::nil());
    s[0] ^= 1;
    assert!(pair::open(&s, &blob).is_err());
}

#[test]
fn pair_code_format_and_parse_round_trip() {
    let bytes = std::array::from_fn(|n| n as u8);
    let code = pair::format_code("01234567", &bytes);
    assert_eq!(code, "01234-567AA-AQEAY-EAUDA-OCAJB-IFQYD-IOB4");
    assert_eq!(
        pair::parse_code(&format!(" {} ", code.to_lowercase().replace('-', " - "))).unwrap(),
        ("01234567".into(), bytes)
    );
    for invalid in [&code[1..], &code.replace("012", "abc"), &code.replace("B4", "B5")] {
        assert!(pair::parse_code(invalid).is_err());
    }
}

#[test]
fn fingerprint_tracks_user_edits_but_not_volatile_data_or_usage() {
    use crate::platform_secrets::{Platform, SecretDraft};

    let (_tmp, mut v) = vault();
    let hash = || v.content_fingerprint(b"{}").unwrap();
    let before = hash();
    v.store
        .conn
        .execute_batch(
            "INSERT INTO recent_paths VALUES(1,'p','local',0,1,x'01');
        INSERT INTO host_info VALUES('local',x'01',1);
        INSERT INTO bench_results VALUES(1,'local',1,1,x'01');
        INSERT INTO tool_calls(id,at,tool,result,duration_ms,out_bytes) VALUES('a',1,'test','completed',0,0);",
        )
        .unwrap();
    assert_eq!(before, hash());
    test_connection(&v, 22);
    assert_ne!(before, hash());
    assert_ne!(hash(), v.content_fingerprint(br#"{"x":1}"#).unwrap());
    let mut draft = SecretDraft {
        name: "test".into(),
        platform: Platform::Cloudflare,
        note: String::new(),
        vars: vec![("TOKEN".into(), Zeroizing::new("a".into()))],
    };
    let id = v.create_platform_secret(&draft).unwrap().id;
    let first = hash();
    v.touch_platform_secret(id, 123).unwrap();
    assert_eq!(first, hash());
    draft.name = "renamed".into();
    v.update_platform_secret(id, &draft).unwrap();
    let second = hash();
    assert_ne!(first, second);
    draft.vars[0].1 = Zeroizing::new("b".into());
    v.update_platform_secret(id, &draft).unwrap();
    assert_ne!(second, hash());
    assert_eq!(v.content_fingerprint(b"abc").unwrap(), v.content_fingerprint(b"abc").unwrap());
    v.clear_key();
    assert!(v.content_fingerprint(b"abc").is_err());
}

#[test]
fn cloud_url_override_only_in_debug() {
    assert_eq!(CLOUD_URL, "https://rokan.dev");
    let local = "http://127.0.0.1:1234";
    if std::env::var("ROKAN_CLOUD_URL").as_deref() == Ok(local) {
        assert_eq!(base_url(), local);
        return;
    }
    assert!(
        std::process::Command::new(std::env::current_exe().unwrap())
            .env("ROKAN_CLOUD_URL", local)
            .arg("cloud_url_override_only_in_debug")
            .status()
            .unwrap()
            .success()
    );
}

fn reply(status: u16, body: String) -> Api {
    use std::io::Read;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = local(&listener);
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        let mut reader = BufReader::new(&stream);
        let lines: Vec<_> = reader.by_ref().lines().map(Result::unwrap).take_while(|s| !s.is_empty()).collect();
        let size = lines.iter().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
        reader.read_exact(&mut vec![0; size]).unwrap();
        if body.len() == 3 << 20 {
            assert_eq!(lines[0], "GET /api/spaces/p/backups/b1 HTTP/1.1");
        }
        if lines[0].starts_with("POST ") && lines[0].contains("/backups") {
            assert_eq!(lines[0], "POST /api/spaces/p/backups HTTP/1.1");
            assert!(!lines.iter().any(|l| l.starts_with("X-Rokan-Device:")));
            assert!(lines.iter().any(|l| l == "Content-Type: application/octet-stream"));
            assert!(lines.iter().any(|l| l == "Rokan-Device-Name: Mac%20%2B%20%E6%B5%8B"));
        }
        write!(
            stream,
            "HTTP/1.1 {status} reply\r\nContent-Length: {}\r\nRetry-After: {}\r\n\r\n",
            body.len(),
            if status == 403 { 120 } else { 7200 }
        )
        .unwrap();
        let _ = stream.write_all(body.as_bytes());
    });
    api
}

fn file() -> Vec<u8> {
    use crate::vault::backup::{Header, seal};
    seal(
        &[7; 32],
        &Header {
            vault_id: Uuid::nil(),
            root_key_id: [9; 16],
            created: 5,
        },
        b"{}",
        b"db",
    )
    .unwrap()
}

#[test]
fn upload_requires_matching_snapshot() {
    use serde_json::json;
    let file = file();
    let record = json!({"backup":{"id":"ok","kind":"snapshot","vault_id":Uuid::nil(),"root_key_id":hex::encode([9;16]),"device":"Mac","created":5,"uploaded":6,"size":file.len()}});
    let upload = |status, body: serde_json::Value| reply(status, body.to_string()).upload("t", "p", "Mac + 测", &file);
    assert!(upload(201, record.clone()).is_ok());
    for (field, value) in [
        ("kind", json!("wrong")),
        ("id", json!("")),
        ("id", json!("../")),
        ("vault_id", json!(Uuid::from_u128(1))),
        ("root_key_id", json!(hex::encode([1; 16]))),
        ("created", json!(6)),
        ("size", json!(1)),
    ] {
        let mut wrong = record.clone();
        wrong["backup"][field] = value;
        assert!(matches!(upload(201, wrong), Err(CloudError::Format)), "{field}");
    }
    assert!(matches!(upload(202, record), Err(CloudError::Format)));
}

#[test]
fn rejects_unexpected_success_status() {
    use CloudError::Format;
    assert_eq!(reply(202, "".into()).delete_backup("t", "p", "id"), Err(Format));
    assert_eq!(reply(200, "".into()).logout("t"), Err(Format));
    assert_eq!(reply(201, "".into()).download("t", "p", "id"), Err(Format));
    assert!(matches!(reply(202, "[]".into()).list_backups("t", "p"), Err(Format)));
    assert!(matches!(
        reply(201, r#"{"id":"1","email":"a@example.org","created":"2026-01-01T00:00:00Z"}"#.into()).me("t"),
        Err(Format)
    ));
    assert_eq!(reply(201, r#"{"token":"t"}"#.into()).desktop_token("c", "v", "Mac"), Err(Format));
    assert!(matches!(
        reply(201, r#"{"id":"00000001","expires":"2026-01-01T00:00:00Z"}"#.into()).create_pairing("t", b""),
        Err(Format)
    ));
    assert_eq!(reply(201, r#"{"ciphertext":"YQ=="}"#.into()).claim_pairing("t", "00000001"), Err(Format));
}

#[test]
fn oversized_responses_do_not_stop_upload_retries_or_hide_unauthorized() {
    let large = || "a".repeat(rokan_https::Limits::DEFAULT.response + 1);
    for status in [201, 500] {
        assert!(matches!(
            reply(status, large()).upload("t", "p", "Mac + 测", &file()),
            Err(CloudError::Network(rokan_https::HttpError::TooLarge))
        ));
    }
    assert!(matches!(
        reply(500, large()).download("t", "p", "id"),
        Err(CloudError::Network(rokan_https::HttpError::TooLarge))
    ));
    assert!(matches!(reply(401, large()).me("t"), Err(CloudError::Unauthorized)));
    assert!(matches!(reply(413, large()).upload("t", "p", "Mac + 测", &file()), Err(CloudError::TooLarge)));
}

#[test]
fn problem_codes_are_specific_and_do_not_echo_server_details() {
    for (status, code) in [
        (503, "transfer_busy"),
        (400, "invalid_code"),
        (502, "corrupt_backup"),
        (400, "invalid_backup"),
        (400, "invalid_device"),
        (400, "invalid_header"),
        (400, "invalid_ciphertext"),
        (415, "unsupported_media_type"),
        (422, "bad_request"),
        (500, "internal"),
        (409, "unknown"),
        (503, "unknown"),
    ] {
        let problem = serde_json::json!({"type":"about:blank","status":status,"title":"Error","code":code,"detail":"DO_NOT_DISPLAY"});
        let err = reply(status, problem.to_string()).me("t").unwrap_err();
        assert!(!format!("{err:?}").contains("DO_NOT_DISPLAY"));
        use CloudError::*;
        let expected = match code {
            "transfer_busy" => TransferBusy { retry_after: 7200 },
            "invalid_code" => InvalidCode,
            "corrupt_backup" => CorruptBackup,
            "invalid_backup" | "invalid_header" => InvalidBackup,
            "invalid_device" => InvalidDevice,
            "invalid_ciphertext" => InvalidCiphertext,
            "unsupported_media_type" | "bad_request" => BadRequest,
            _ if status == 503 => Unavailable { retry_after: 7200 },
            _ => Server(status),
        };
        assert_eq!(err, expected);
    }
}

#[test]
fn sends_client_and_device_headers() {
    set_client("macos", "0.1.0");
    set_client("linux", "0.2.0");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = local(&listener);
    let server = std::thread::spawn(move || {
        let (mut stream, lines) = request_headers(listener);
        assert!(lines.contains(&"Rokan-Client: macos/0.1.0".to_owned()));
        assert!(lines.contains(&format!("Rokan-Device-Id: {}", Uuid::nil())));
        write!(stream, "HTTP/1.1 401 error\r\nContent-Length: 0\r\n\r\n").unwrap();
    });
    assert_eq!(api.me("t").unwrap_err(), CloudError::Unauthorized);
    server.join().unwrap();
    assert!(matches!(
        reply(401, String::new()).upload("t", "p", "Mac + 测", &file()),
        Err(CloudError::Unauthorized)
    ));
}

#[test]
fn components_are_public_text() {
    let long = "MIT License\n".repeat(200_000);
    for (status, body, expected) in [
        (200, long.clone(), Ok(long)),
        (200, "x".repeat((4 << 20) + 1), Err(CloudError::Network(rokan_https::HttpError::TooLarge))),
        (404, "{}".into(), Err(CloudError::NotFound)),
        (500, "{}".into(), Err(CloudError::Server(500))),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = Client::plain_local(listener.local_addr().unwrap().port());
        let server = std::thread::spawn(move || {
            let (mut stream, lines) = request_headers(listener);
            assert_eq!(lines[0], "GET /api/releases/macos/0.1.0/notices HTTP/1.1");
            assert!(!lines.iter().any(|line| line.starts_with("Rokan-") || line.starts_with("Authorization")));
            let _ = write!(stream, "HTTP/1.1 {status} x\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        });
        assert_eq!(components(&client, "http://127.0.0.1", "macos", "0.1.0"), expected);
        server.join().unwrap();
    }
}

#[test]
fn device_id_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let id = device_id(dir.path()).unwrap();
    assert_eq!(device_id(dir.path()).unwrap(), id);
    std::fs::remove_file(dir.path().join("device-id")).unwrap();
    assert_ne!(device_id(dir.path()).unwrap(), id);
    let path = dir.path().join("device-id");
    for contents in [b"".as_slice(), b"not-a-uuid", &[255]] {
        fs::write(&path, contents).unwrap();
        let fixed = device_id(dir.path()).unwrap();
        assert_eq!(device_id(dir.path()).unwrap(), fixed);
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(device_id(dir.path()).is_err());
}

#[test]
fn picks_single_personal_space() {
    for (fields, expected) in [
        (r#","spaces":[{"kind":"team"},{"kind":"personal","id":"p","extra":42}]"#, Some("p")),
        (r#","spaces":[{"kind":"personal","id":"p"},{"kind":"personal","id":"q"}]"#, None),
        ("", None),
    ] {
        let account = reply(200, format!(r#"{{"id":"A","email":"a","unknown":1{fields}}}"#)).me("t").unwrap();
        assert_eq!(personal_space(&account), expected);
    }
}

#[test]
fn maps_new_problem_codes() {
    use CloudError::*;
    for (status, code, err) in [
        (426, "upgrade_required", UpgradeRequired),
        (402, "plan_required", PlanRequired),
        (403, "quota_exceeded", QuotaExceeded { retry_after: Some(120) }),
    ] {
        assert_eq!(reply(status, serde_json::json!({"code":code}).to_string()).me("t").unwrap_err(), err);
    }
}

#[test]
fn download_large_backup_on_space_path() {
    let data = "a".repeat(3 << 20);
    assert_eq!(reply(200, data.clone()).download("t", "p", "b1").unwrap(), data.as_bytes());
}
