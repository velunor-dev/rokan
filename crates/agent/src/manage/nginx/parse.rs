//! Includes inherit the surrounding block and resolve from the main configuration directory.
//! A failed file unwinds its own blocks only. Site rows require a closed HTTP server.
//! Keep explicit certificate references separately for the certificate page and renewal:
//! they include global and multiple certificates, and require a complete scan.
//! HTTP defaults may follow the server. Explicit off and variable directives
//! suppress inheritance even when there is no usable literal path.
//! Only literal paths are usable. Never open keys or expand nginx variables.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};

use super::Manager;
use crate::manage::certs::read_file;
use rokan_collect::manage::{CertProblem, NginxProblem as Problem, NginxRead, Site};

const FILES: usize = 500;

#[derive(Default)]
pub(crate) struct Server {
    pub file: PathBuf,
    pub line: u32,
    pub names: Vec<String>,
    pub listen: Vec<String>,
    pub certificate: Option<PathBuf>,
    pub key: Option<PathBuf>,
    pub root: Option<String>,
    pub proxy: Option<String>,
    pub access_log: Option<PathBuf>,
    pub error_log: Option<PathBuf>,
    pub explicit_tls: bool,
    explicit_access: bool,
    explicit_error: bool,
}

pub(crate) struct Scan {
    pub http_close: Option<usize>,
    pub(super) build: std::cell::OnceCell<Result<super::Build, rokan_collect::manage::ManageError>>,
    pub(in crate::manage) main_digest: String,
    pub servers: Vec<Server>,
    pub files: Vec<PathBuf>,
    pub roots: Vec<String>,
    pub ports: BTreeSet<u16>,
    pub includes: Vec<PathBuf>,
    pub user: Option<String>,
    pub group: Option<String>,
    pub read: NginxRead,
    pub certificates: Vec<(Site, Vec<PathBuf>)>,
    pub tls_paths: Vec<(Option<usize>, PathBuf)>,
    pub dynamic_tls: bool,
    pub origins: Vec<PathBuf>,
}

pub(crate) fn scan(manager: &Manager) -> Scan {
    let root = manager.etc.join("nginx");
    let path = root.join("nginx.conf");
    let mut parser = Parser {
        root,
        count: 0,
        remaining: 8 * 1024 * 1024,
        blocks: Vec::new(),
        server: None,
        defaults: Server::default(),
        scan: Scan {
            http_close: None,
            build: Default::default(),
            main_digest: String::new(),
            servers: Vec::new(),
            files: Vec::new(),
            roots: Vec::new(),
            ports: BTreeSet::new(),
            includes: Vec::new(),
            user: None,
            group: None,
            read: NginxRead::Read,
            certificates: Vec::new(),
            tls_paths: Vec::new(),
            dynamic_tls: false,
            origins: Vec::new(),
        },
    };
    if matches!(path.try_exists(), Ok(false)) {
        parser.scan.read = NginxRead::Absent;
    } else {
        parser.file(&path, 0);
    }
    let defaults = parser.defaults;
    for server in &mut parser.scan.servers {
        if !server.explicit_tls {
            server.certificate.clone_from(&defaults.certificate);
            server.key.clone_from(&defaults.key);
        }
        if server.root.is_none() {
            server.root.clone_from(&defaults.root);
        }
        if !server.explicit_access {
            server.access_log.clone_from(&defaults.access_log);
        }
        if !server.explicit_error {
            server.error_log.clone_from(&defaults.error_log);
        }
    }
    parser.scan
}

struct Parser {
    root: PathBuf,
    count: usize,
    remaining: usize,
    blocks: Vec<Option<usize>>,
    server: Option<Server>,
    defaults: Server,
    scan: Scan,
}

impl Parser {
    fn http(&self) -> bool {
        matches!(self.blocks.first(), Some(Some(i)) if self.scan.certificates[*i].0.global)
    }

    fn fail(&mut self, error: NginxRead) {
        if self.scan.read == NginxRead::Read {
            self.scan.read = error;
        }
        self.server = None;
    }

    fn file(&mut self, path: &Path, depth: usize) {
        let base = self.blocks.len();
        if let Err(error) = self.parse(path, depth, base) {
            self.blocks.truncate(base);
            self.fail(error);
        }
    }

    fn parse(&mut self, path: &Path, depth: usize, base: usize) -> Result<(), NginxRead> {
        let fail = |line, problem| NginxRead::Failed {
            file: path.display().to_string(),
            line,
            problem,
        };
        if depth > 8 {
            return Err(fail(1, Problem::TooDeep));
        }
        self.count += 1;
        if self.count > FILES {
            return Err(fail(1, Problem::TooManyFiles));
        }
        let file = path.canonicalize().map_err(|_| fail(1, Problem::Unreadable))?;
        if !self.scan.files.contains(&file) {
            self.scan.files.push(file.clone());
        }
        let data = read_file(&file, self.remaining).map_err(|p| fail(1, if p == CertProblem::TooLarge { Problem::TooLarge } else { Problem::Unreadable }))?;
        self.remaining -= data.len();
        if depth == 0 {
            self.scan.main_digest = crate::manage::sites::apply::digest(&data);
        }
        let text = std::str::from_utf8(&data).map_err(|e| fail(1 + data[..e.valid_up_to()].iter().filter(|&&b| b == b'\n').count() as u32, Problem::Syntax))?;
        let line = directives(
            text,
            |line| fail(line, Problem::Syntax),
            |line, ch, words, offset| {
                let syntax = || fail(line, Problem::Syntax);
                if ch == '}' && words.is_empty() && self.blocks.len() > base {
                    if depth == 0 && self.blocks.len() == 1 && self.http() {
                        self.scan.http_close = Some(offset);
                    }
                    if self.blocks.len() == 2
                        && let Some(mut server) = self.server.take()
                    {
                        let (site, _) = &self.scan.certificates[self.blocks[1].unwrap()];
                        server.names.clone_from(&site.names);
                        server.listen.clone_from(&site.listen);
                        if server.listen.is_empty() {
                            server.listen.push("80".into());
                            self.scan.ports.insert(80);
                        }
                        self.scan.servers.push(server);
                    }
                    self.blocks.pop();
                    return Ok(());
                }
                let Some((name, args)) = words.split_first() else { return Err(syntax()) };
                let direct = self.http() && self.blocks.len() == 1;
                match ch {
                    '{' => {
                        let index = match name.as_str() {
                            "http" | "server" if args.is_empty() => {
                                if direct && name == "server" {
                                    self.server = Some(Server {
                                        file: file.clone(),
                                        line,
                                        ..Server::default()
                                    });
                                }
                                let site = Site {
                                    names: Vec::new(),
                                    listen: Vec::new(),
                                    global: name == "http",
                                };
                                self.scan.origins.push(file.clone());
                                self.scan.certificates.push((site, Vec::new()));
                                Some(self.scan.certificates.len() - 1)
                            }
                            "http" | "server" | "include" | "ssl_certificate" | "listen" | "server_name" => return Err(syntax()),
                            _ => None,
                        };
                        self.blocks.push(index);
                    }
                    ';' if name == "include" => {
                        let [pattern] = args else { return Err(syntax()) };
                        if pattern.is_empty() {
                            return Err(syntax());
                        }
                        if self.count > FILES {
                            return Ok(());
                        }
                        let pattern = self.root.join(pattern.strip_prefix("/etc/nginx/").unwrap_or(pattern));
                        if direct {
                            self.scan.includes.push(pattern.clone());
                        }
                        match expand(&pattern) {
                            Ok(paths) => {
                                for child in paths {
                                    self.file(&child, depth + 1);
                                    if self.count > FILES {
                                        break;
                                    }
                                }
                            }
                            Err(p) => self.fail(fail(line, p)),
                        }
                    }
                    ';' => self.directive(name, args, direct).map_err(|_| syntax())?,
                    _ => return Err(syntax()),
                }
                Ok(())
            },
        )?;
        if self.blocks.len() != base {
            return Err(fail(line, Problem::Syntax));
        }
        Ok(())
    }

    fn directive(&mut self, name: &str, args: &[String], direct: bool) -> Result<(), ()> {
        if name.ends_with("_certificate") || name.ends_with("_certificate_key") {
            let [value] = args else { return Err(()) };
            if value.contains('$') || value.is_empty() {
                self.scan.dynamic_tls = true;
            } else if !value.starts_with("data:") {
                let site = self.blocks.iter().rev().find_map(|i| *i);
                self.scan.tls_paths.push((site, self.root.join(value)));
            }
        }
        match name {
            "root" | "alias" => {
                let [path] = args else { return Err(()) };
                self.scan.roots.push(path.clone());
            }
            "listen" if !args.iter().any(|arg| matches!(arg.as_str(), "udp" | "quic")) => {
                if let Some(port) = args.first().and_then(|s| tcp_port(s)) {
                    self.scan.ports.insert(port);
                }
            }
            _ => {}
        }
        if self.blocks.is_empty() && name == "user" {
            self.scan.user = args.first().cloned();
            self.scan.group = args.get(1).cloned();
        }
        if name == "proxy_pass"
            && let Some(server) = &mut self.server
            && server.proxy.is_none()
        {
            server.proxy = args.first().cloned();
        }
        let Some(Some(index)) = self.blocks.last() else { return Ok(()) };
        let (site, paths) = &mut self.scan.certificates[*index];
        let literal = |v: &str| !v.contains('$') && !v.starts_with("data:");
        match name {
            "ssl_certificate" => {
                let [value] = args else { return Err(()) };
                if value.is_empty() {
                    return Err(());
                }
                if literal(value) {
                    paths.push(self.root.join(value));
                }
            }
            "listen" | "server_name" if args.is_empty() => return Err(()),
            "listen" if !site.global => site.listen.push(args.join(" ")),
            "server_name" if !site.global => site.names.extend_from_slice(args),
            _ => {}
        }
        let server = if direct {
            &mut self.defaults
        } else if let Some(s) = &mut self.server {
            s
        } else {
            return Ok(());
        };
        let Some(value) = args.first() else { return Ok(()) };
        match name {
            "root" => server.root = Some(value.clone()),
            "ssl_certificate" => {
                server.explicit_tls = true;
                server.certificate = paths.first().cloned();
            }
            "ssl_certificate_key" => {
                server.explicit_tls = true;
                if literal(value) && server.key.is_none() {
                    server.key = Some(self.root.join(value));
                }
            }
            "access_log" if !server.explicit_access => {
                server.explicit_access = true;
                server.access_log = (literal(value) && value != "off").then(|| self.root.join(value));
            }
            "error_log" if !server.explicit_error => {
                server.explicit_error = true;
                server.error_log = literal(value).then(|| self.root.join(value));
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn tcp_port(listen: &str) -> Option<u16> {
    let addr = listen.split_ascii_whitespace().next()?;
    if addr.starts_with("unix:") {
        return None;
    }
    Some(addr.rsplit(':').next()?.parse().unwrap_or(80))
}

fn directives(
    text: &str,
    syntax: impl Fn(u32) -> NginxRead,
    mut visit: impl FnMut(u32, char, &[String], usize) -> Result<(), NginxRead>,
) -> Result<u32, NginxRead> {
    let mut line = 1;
    let mut start = 1;
    let mut words = Vec::<String>::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = text.char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        if !started && words.is_empty() && !ch.is_ascii_whitespace() {
            start = line;
        }
        if ch == '\n' {
            line += 1;
        }
        if ch == '\\' {
            let (_, next) = chars.next().ok_or_else(|| syntax(line))?;
            line += u32::from(next == '\n');
            word.push(next);
            started = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                word.push(ch);
            }
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            started = true;
        } else if ch == '#' && !started {
            while chars.next_if(|&(_, c)| c != '\n').is_some() {}
        } else if ch == '{' && word.ends_with('$') {
            word.push(ch);
            loop {
                let (_, c) = chars.next().ok_or_else(|| syntax(line))?;
                if c.is_whitespace() {
                    return Err(syntax(line));
                }
                word.push(c);
                if c == '}' {
                    break;
                }
            }
        } else if ch.is_ascii_whitespace() || matches!(ch, ';' | '{' | '}') {
            if started {
                words.push(std::mem::take(&mut word));
                started = false;
            }
            if ch.is_ascii_whitespace() {
                continue;
            }
            visit(if ch == '}' { line } else { start }, ch, &words, offset)?;
            words.clear();
        } else {
            word.push(ch);
            started = true;
        }
    }
    if quote.is_some() || started || !words.is_empty() {
        return Err(syntax(line));
    }
    Ok(line)
}

fn expand(pattern: &Path) -> Result<Vec<PathBuf>, Problem> {
    let wildcard = |s: &std::ffi::OsStr| s.as_encoded_bytes().iter().any(|b| matches!(b, b'*' | b'?' | b'['));
    if !wildcard(pattern.as_os_str()) {
        return Ok(vec![pattern.to_owned()]);
    }
    let mut dirs = vec![PathBuf::new()];
    for part in pattern.iter() {
        if !wildcard(part) {
            for dir in &mut dirs {
                dir.push(part);
            }
            continue;
        }
        let mask = CString::new(part.as_encoded_bytes()).map_err(|_| Problem::Syntax)?;
        let mut matches = Vec::new();
        for dir in dirs {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => continue,
                Err(_) => return Err(Problem::Unreadable),
            };
            for entry in entries {
                let entry = entry.map_err(|_| Problem::Unreadable)?;
                let name = CString::new(entry.file_name().as_encoded_bytes()).map_err(|_| Problem::Syntax)?;
                if unsafe { libc::fnmatch(mask.as_ptr(), name.as_ptr(), libc::FNM_PERIOD) } == 0 {
                    matches.push(entry.path());
                    if matches.len() > FILES {
                        return Err(Problem::TooManyFiles);
                    }
                }
            }
        }
        dirs = matches;
    }
    dirs.retain(|p| !matches!(p.try_exists(), Ok(false)));
    dirs.sort_unstable();
    Ok(dirs)
}
