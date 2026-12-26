//! Scripted SSH interaction for integration tests. Unspecified hops accept any host key unless
//! explicitly rejected. Inject the agent socket here to avoid reading the process environment.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rokan_ssh::auth::{AuthError, AuthKind, KbdRequest};
use rokan_ssh::channel::{ChannelEvent, SessionChannel};
use rokan_ssh::transport::{ConnectSpec, HopSpec, Timeouts};
use rokan_ssh::{BoxFuture, Endpoint, Interaction};
use russh::keys::{PrivateKey, PublicKey};
use tokio::sync::mpsc;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Log {
    pub known_lookups: usize,
    pub verified: Vec<(usize, PublicKey)>,
    pub passwords: usize,
    pub proxy_passwords: usize,
    pub private_keys: Vec<Uuid>,
    pub kbd: Vec<KbdRequest>,
    pub banners: Vec<String>,
    pub verify_dropped: usize,
    pub signature_checks: usize,
    pub accepted: Vec<(usize, PublicKey, bool)>,
}

struct Unfinished<'a>(&'a Mutex<Log>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().verify_dropped += 1;
    }
}

pub struct Script {
    pub interactive: bool,
    pub reject_hops: Vec<usize>,
    pub trusted: Vec<PublicKey>,
    pub host_delay: Duration,
    pub password: Result<Option<String>, AuthError>,
    pub proxy_password: Result<Option<String>, AuthError>,
    pub keys: Vec<(Uuid, Result<Arc<PrivateKey>, AuthError>)>,
    pub kbd: Mutex<VecDeque<Result<Option<Vec<String>>, AuthError>>>,
    pub signatures: Mutex<VecDeque<Result<(), AuthError>>>,
    pub ssh_auth_sock: Mutex<Option<PathBuf>>,
    pub log: Mutex<Log>,
}

impl Default for Script {
    fn default() -> Self {
        Script {
            interactive: true,
            reject_hops: Vec::new(),
            trusted: Vec::new(),
            host_delay: Duration::ZERO,
            password: Ok(Some("secret".to_owned())),
            proxy_password: Ok(None),
            keys: Vec::new(),
            kbd: Mutex::new(VecDeque::new()),
            signatures: Mutex::new(VecDeque::new()),
            ssh_auth_sock: Mutex::new(None),
            log: Mutex::new(Log::default()),
        }
    }
}

impl Script {
    pub fn kbd_answers(answers: Vec<Result<Option<Vec<String>>, AuthError>>) -> Mutex<VecDeque<Result<Option<Vec<String>>, AuthError>>> {
        Mutex::new(answers.into())
    }

    pub fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap()
    }
}

impl Interaction for Script {
    fn interactive(&self) -> bool {
        self.interactive
    }

    fn known_host_keys(&self, hop: usize, _endpoint: &Endpoint) -> Vec<PublicKey> {
        self.log().known_lookups += 1;
        self.trusted.get(hop).into_iter().cloned().collect()
    }

    fn verify_host_key<'a>(&'a self, hop: usize, _endpoint: &'a Endpoint, key: &'a PublicKey) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            self.log().verified.push((hop, key.clone()));
            let unfinished = Unfinished(&self.log);
            tokio::time::sleep(self.host_delay).await;
            std::mem::forget(unfinished);
            !self.reject_hops.contains(&hop) && self.trusted.get(hop).is_none_or(|t| t.key_data() == key.key_data())
        })
    }

    fn password<'a>(&'a self, _hop: usize, _endpoint: &'a Endpoint, _user: &'a str) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
        Box::pin(async move {
            self.log().passwords += 1;
            self.password.clone().map(|p| p.map(Zeroizing::new))
        })
    }

    fn private_key<'a>(&'a self, _hop: usize, key: Uuid) -> BoxFuture<'a, Result<Arc<PrivateKey>, AuthError>> {
        Box::pin(async move {
            self.log().private_keys.push(key);
            let found = self.keys.iter().find(|(id, _)| *id == key);
            found.map_or(Err(AuthError::Credential("unknown key".to_owned())), |(_, k)| k.clone())
        })
    }

    fn keyboard_interactive<'a>(&'a self, _hop: usize, request: &'a KbdRequest) -> BoxFuture<'a, Result<Option<Vec<Zeroizing<String>>>, AuthError>> {
        Box::pin(async move {
            self.log().kbd.push(request.clone());
            let answer = self.kbd.lock().unwrap().pop_front().unwrap_or(Ok(None));
            answer.map(|a| a.map(|a| a.into_iter().map(Zeroizing::new).collect()))
        })
    }

    fn proxy_password<'a>(&'a self) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
        Box::pin(async move {
            self.log().proxy_passwords += 1;
            self.proxy_password.clone().map(|p| p.map(Zeroizing::new))
        })
    }

    fn authorize_signature<'a>(&'a self, _hop: usize) -> BoxFuture<'a, Result<(), AuthError>> {
        Box::pin(async move {
            self.log().signature_checks += 1;
            self.signatures.lock().unwrap().pop_front().unwrap_or(Ok(()))
        })
    }

    fn banner(&self, _hop: usize, text: &str) {
        self.log().banners.push(text.to_owned());
    }

    fn ssh_auth_sock(&self) -> Option<PathBuf> {
        self.ssh_auth_sock.lock().unwrap().clone()
    }

    fn key_accepted(&self, hop: usize, key: &PublicKey, partial: bool) {
        self.log().accepted.push((hop, key.clone(), partial));
    }
}

pub fn hop(host: &str, port: u16, user: &str, auth: Vec<AuthKind>) -> HopSpec {
    HopSpec {
        endpoint: Endpoint { host: host.to_owned(), port },
        user: user.to_owned(),
        auth,
    }
}

pub fn spec(host: &str, port: u16, user: &str, auth: Vec<AuthKind>) -> ConnectSpec {
    route(vec![hop(host, port, user, auth)])
}

pub fn route(hops: Vec<HopSpec>) -> ConnectSpec {
    ConnectSpec {
        hops,
        proxy: None,
        agent: None,
        timeouts: Timeouts {
            connect: Duration::from_secs(5),
            handshake: Duration::from_secs(5),
            ..Timeouts::default()
        },
    }
}

pub fn local(port: u16, auth: Vec<AuthKind>) -> ConnectSpec {
    spec("127.0.0.1", port, "alice", auth)
}

pub fn id(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

pub async fn echo(channel: &SessionChannel, events: &mut mpsc::UnboundedReceiver<ChannelEvent>) -> Duration {
    let started = Instant::now();
    channel.write(b"ping").await.unwrap();
    let mut got = Vec::new();
    while got.len() < 4 {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap() {
            ChannelEvent::Data(data) => got.extend_from_slice(&data),
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(got, b"ping");
    started.elapsed()
}
