use super::*;
use crate::backend::{DockerFuture, DockerStream};
use rokan_core::ssh::{DockerError, StreamEvent};

pub(crate) struct MockDocker {
    pub(super) hold: Option<crate::containers::ContainerStatus>,
    pub(crate) probe: Option<fixture::ProbeResult>,
    pub(crate) snapshot: rokan_core::ssh::Snapshot,
    pub(crate) images: Vec<fixture::Image>,
    pub(crate) volumes: Vec<fixture::Volume>,
    pub(crate) networks: Vec<fixture::Network>,
    pub(crate) logs: Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>>,
    pub(crate) pull: Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>>,
    #[cfg(test)]
    pub(crate) applications: usize,
    pub(crate) refreshes: usize,
    pub(crate) samples: usize,
    next: u64,
}

impl MockBackend {
    pub(crate) fn docker_fixture(&self, id: Uuid) -> Arc<Mutex<MockDocker>> {
        self.docker
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| Arc::new(Mutex::new(MockDocker::new())))
            .clone()
    }
}

impl DockerLink for Mutex<MockDocker> {
    fn probe(&self, _interactive: bool) -> DockerFuture<'_, Option<(fixture::ProbeResult, fixture::Prefix)>> {
        Box::pin(async {
            let data = self.lock().unwrap();
            if data.hold == Some(crate::containers::ContainerStatus::Connecting) {
                return Ok(None);
            }
            let probe = data
                .probe
                .clone()
                .ok_or_else(|| DockerError::Failed(crate::i18n::t("containers-unavailable")))?;
            Ok(Some((probe, fixture::Prefix::Docker)))
        })
    }

    fn refresh(&self) -> DockerFuture<'_, Option<rokan_core::ssh::Snapshot>> {
        Box::pin(async {
            tokio::task::yield_now().await;
            let mut data = self.lock().unwrap();
            if data.hold == Some(crate::containers::ContainerStatus::Loading) {
                return Ok(None);
            }
            data.refreshes += 1;
            Ok(Some(data.snapshot.clone()))
        })
    }

    fn panel(&self, _line: Line) -> DockerFuture<'_, Vec<fixture::Container>> {
        Box::pin(async {
            let mut data = self.lock().unwrap();
            data.samples += 1;
            Ok(data.snapshot.containers.clone())
        })
    }

    fn initial_activity(&self) -> &[(&str, &str)] {
        &[("app-worker", "containers-restart"), ("app-web", "containers-start")]
    }

    fn resource_counts(&self) -> DockerFuture<'_, Vec<u32>> {
        Box::pin(async {
            let data = self.lock().unwrap();
            Ok(vec![data.images.len() as u32, data.volumes.len() as u32, data.networks.len() as u32])
        })
    }

    fn references(&self, ids: Vec<String>) -> DockerFuture<'_, Vec<fixture::Details>> {
        Box::pin(async move {
            let data = self.lock().unwrap();
            ids.iter().map(|id| data.details(id)).collect()
        })
    }

    fn images(&self) -> DockerFuture<'_, Vec<fixture::Image>> {
        Box::pin(async { Ok(self.lock().unwrap().images.clone()) })
    }

    fn volumes(&self) -> DockerFuture<'_, Vec<fixture::Volume>> {
        Box::pin(async { Ok(self.lock().unwrap().volumes.clone()) })
    }

    fn networks(&self) -> DockerFuture<'_, Vec<fixture::Network>> {
        Box::pin(async { Ok(self.lock().unwrap().networks.clone()) })
    }

    fn details<'a>(&'a self, id: &'a str) -> DockerFuture<'a, fixture::Details> {
        Box::pin(async move { self.lock().unwrap().details(id) })
    }

    fn prune_estimate(&self) -> DockerFuture<'_, u64> {
        Box::pin(async {
            let data = self.lock().unwrap();
            Ok(data.images.iter().filter(|i| i.dangling).filter_map(|i| fixture::bytes(&i.size)).sum::<u64>() + 32_000_000)
        })
    }

    fn compose_file(&self, _paths: Vec<String>) -> DockerFuture<'_, String> {
        Box::pin(async {
            Ok("services:\n  web:\n    image: acme/app:2.4.1\n  worker:\n    image: acme/app:2.4.1\n  redis:\n    image: redis:7.4-alpine\n".into())
        })
    }

    fn exec_command<'a>(&'a self, id: &'a str) -> DockerFuture<'a, String> {
        Box::pin(async move { Ok(fixture::exec_command(fixture::Prefix::Docker, id)) })
    }

    fn apply(&self, op: Operation) -> DockerFuture<'_, String> {
        Box::pin(async move { self.lock().unwrap().apply(op) })
    }

    fn stream<'a>(&'a self, _target: &'a str, pull: bool) -> DockerFuture<'a, DockerStream> {
        Box::pin(async move { Ok(DockerStream::Mock(self.lock().unwrap().stream(pull))) })
    }
}

impl MockDocker {
    pub(super) fn new() -> Self {
        let images = [
            ("3f1c9e7a2b4d", "acme/app", "2.4.1", "412 MB", "11-23 09:02"),
            ("b81e04c6d9f2", "acme/app", "2.4.0", "388 MB", "11-09 17:40"),
            ("5e2b7c0f1a93", "redis", "7.4-alpine", "41 MB", "10-30 11:12"),
            ("c47d2a19e8b0", "node", "20-alpine", "135 MB", "10-28 08:30"),
            ("e7a13f58c204", "<none>", "<none>", "409 MB", "11-20 15:11"),
        ]
        .into_iter()
        .map(|(id, repository, tag, size, created_at)| fixture::Image {
            id: format!("sha256:{id:0<64}"),
            repository: repository.into(),
            tag: tag.into(),
            size: size.into(),
            created_at: created_at.into(),
            dangling: tag == "<none>",
            architecture: "linux/amd64".into(),
            layers: Some(9),
            command: if repository == "acme/app" { "node server.js".into() } else { String::new() },
            workdir: if repository == "acme/app" { "/app".into() } else { String::new() },
        })
        .collect();
        let containers = [
            (
                "app-web",
                "acme/app:2.4.1",
                "11.4%",
                "1.9 GB / 4.0 GB",
                "0.0.0.0:8080->80/tcp",
                "Up 6 days (healthy)",
            ),
            ("app-worker", "acme/app:2.4.1", "7%", "1.2 GB / 4.0 GB", "", "Up 6 days (healthy)"),
            ("app-redis", "redis:7.4-alpine", "2%", "410 MB / 4.0 GB", "6379/tcp", "Up 6 days"),
            ("db-migrate", "acme/app:2.4.0", "", "", "", "Exited (0) 6 days ago"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, image, cpu, memory, ports, status))| fixture::Container {
            id: format!("{:064x}", i + 1),
            name: name.into(),
            image: image.into(),
            cpu: (!cpu.is_empty()).then(|| cpu.into()),
            memory: (!memory.is_empty()).then(|| memory.into()),
            state: if i == 3 { "exited" } else { "running" }.into(),
            status: status.into(),
            ports: ports.into(),
            project: (i < 3).then(|| "app".into()),
        })
        .collect();
        let volumes = [
            ("app_cache", "local", "214 MB"),
            ("app_redis-data", "local", "1.2 GB"),
            ("8c1e0b5f3a72", "local", "36 MB"),
            ("old_uploads", "local", "1.4 GB"),
            ("backup_nfs", "nfs", ""),
        ]
        .into_iter()
        .map(|(name, driver, size)| {
            let name = if name == "8c1e0b5f3a72" { format!("{name:0<64}") } else { name.into() };
            fixture::Volume {
                created_at: "11-17 08:02".into(),
                driver: driver.into(),
                size: size.into(),
                project: name.starts_with("app_").then(|| "app".into()),
                mountpoint: format!("/var/lib/docker/volumes/{name}/_data"),
                name,
            }
        })
        .collect();
        let networks = [
            ("app_default", "bridge"),
            ("bridge", "bridge"),
            ("host", "host"),
            ("none", "null"),
            ("monitoring", "bridge"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, driver))| fixture::Network {
            subnet: if i == 0 { "172.18.0.0/16".into() } else { String::new() },
            gateway: if i == 0 { "172.18.0.1".into() } else { String::new() },
            id: format!("{:064x}", i + 100),
            name: name.into(),
            driver: driver.into(),
            scope: "local".into(),
            project: (i == 0).then(|| "app".into()),
        })
        .collect();
        let projects = vec![fixture::Project {
            name: "app".into(),
            status: "running(3)".into(),
            config_files: vec!["/opt/app/compose.yaml".into()],
        }];
        Self {
            hold: None,
            probe: Some(fixture::ProbeResult::Ready {
                version: "27.3".into(),
                compose: Some("2.29".into()),
            }),
            snapshot: rokan_core::ssh::Snapshot { containers, projects },
            images,
            volumes,
            networks,
            logs: None,
            pull: None,
            #[cfg(test)]
            applications: 0,
            refreshes: 0,
            samples: 0,
            next: 5,
        }
    }

    fn details(&self, id: &str) -> Result<fixture::Details, DockerError> {
        let c = self.snapshot.containers.iter().find(|c| c.id == id).ok_or(DockerError::Changed)?;
        let volume = |source: &str, destination: &str| fixture::Mount {
            kind: "volume".into(),
            source: source.into(),
            destination: destination.into(),
            read_only: false,
        };
        let mut env = vec![];
        let mut ports = vec![];
        let (mounts, net, ip) = match c.name.as_str() {
            "app-web" => {
                env = [
                    "NODE_ENV=production",
                    "PORT=80",
                    "TZ=UTC",
                    "HOST=0.0.0.0",
                    "LOG_LEVEL=info",
                    "REDIS_HOST=app-redis",
                    "REDIS_PORT=6379",
                    "DB_HOST=db",
                    "DB_PORT=5432",
                    "DB_NAME=app",
                    "WORKERS=2",
                    "UPLOAD_DIR=/app/uploads",
                ]
                .map(String::from)
                .to_vec();
                ports.push(fixture::Port {
                    container_port: "80/tcp".into(),
                    host_ip: "0.0.0.0".into(),
                    host_port: "8080".into(),
                });
                (
                    vec![
                        fixture::Mount {
                            kind: "bind".into(),
                            source: "/opt/app/uploads".into(),
                            destination: "/app/uploads".into(),
                            read_only: false,
                        },
                        volume("app_cache", "/app/.cache"),
                    ],
                    "app_default",
                    "172.18.0.3",
                )
            }
            "app-worker" => (vec![], "app_default", "172.18.0.4"),
            "app-redis" => (vec![volume("app_redis-data", "/data")], "app_default", "172.18.0.2"),
            "db-migrate" => (vec![volume(&format!("{:0<64}", "8c1e0b5f3a72"), "/tmp/migrate")], "bridge", ""),
            _ => (vec![], "bridge", ""),
        };
        let image_id = self
            .images
            .iter()
            .find(|i| format!("{}:{}", i.repository, i.tag) == c.image)
            .map(|i| i.id.clone())
            .unwrap_or_default();
        let healthy = c.status.contains("healthy");
        Ok(fixture::Details {
            image_created: self.images.iter().find(|i| i.id == image_id).map(|i| i.created_at.clone()).unwrap_or_default(),
            command: match c.name.as_str() {
                "app-web" => "node server.js",
                "app-worker" => "node worker.js",
                "app-redis" => "redis-server",
                _ => "",
            }
            .into(),
            id: id.into(),
            name: c.name.clone(),
            image: c.image.clone(),
            image_id,
            env,
            ports,
            mounts,
            networks: vec![(net.into(), ip.into())],
            restart: "unless-stopped".into(),
            restart_count: 0,
            health: healthy.then(|| "healthy".into()),
            health_interval_ns: healthy.then_some(30_000_000_000),
        })
    }

    fn apply(&mut self, op: Operation) -> Result<String, DockerError> {
        #[cfg(test)]
        {
            self.applications += 1;
        }
        let rows = &mut self.snapshot.containers;
        let set = |row: &mut fixture::Container, stop: bool| {
            row.state = if stop { "exited" } else { "running" }.into();
            row.status = if stop { "Exited (0) just now" } else { "Up 1 second" }.into();
            if stop {
                row.cpu = None;
                row.memory = None;
            }
        };
        match op {
            Operation::Container(c, a) => {
                let row = rows.iter_mut().find(|r| r.id == c.id && r.name == c.name).ok_or(DockerError::Changed)?;
                if let fixture::Action::Remove { volumes } = a {
                    rows.retain(|r| r.id != c.id);
                    if volumes && c.name == "db-migrate" {
                        self.volumes.retain(|v| !v.name.starts_with("8c1e0b5f3a72"));
                    }
                } else {
                    set(row, a == fixture::Action::Stop)
                }
            }
            Operation::Compose(p, a, members) => {
                if !self.snapshot.projects.iter().any(|v| v.name == p.name && v.config_files == p.config_files)
                    || fixture::project_members(rows.iter(), &p.name) != members
                {
                    return Err(DockerError::Changed);
                }
                if a == fixture::ComposeAction::Down {
                    rows.retain(|c| c.project.as_ref() != Some(&p.name));
                    self.snapshot.projects.retain(|v| v.name != p.name);
                    self.networks.retain(|v| v.project.as_ref() != Some(&p.name));
                } else {
                    for row in rows.iter_mut().filter(|r| r.project.as_ref() == Some(&p.name)) {
                        set(row, a == fixture::ComposeAction::Stop)
                    }
                }
            }
            Operation::Image(image) => {
                let i = self
                    .images
                    .iter()
                    .position(|v| v.id == image.id && v.repository == image.repository && v.tag == image.tag)
                    .ok_or(DockerError::Changed)?;
                self.images.remove(i);
            }
            Operation::Volume(name) => self.volumes.retain(|v| v.name != name),
            Operation::Network { id, .. } => self.networks.retain(|v| v.id != id),
            Operation::Prune => self.images.retain(|v| !v.dangling),
            Operation::CreateVolume(name, driver) => {
                if !self.volumes.iter().any(|v| v.name == name) {
                    self.volumes.push(fixture::Volume {
                        mountpoint: format!("/var/lib/docker/volumes/{name}/_data"),
                        name,
                        driver,
                        ..Default::default()
                    });
                }
            }
            Operation::CreateNetwork(name, driver, subnet) => {
                if self.networks.iter().any(|n| n.name == name) {
                    return Err(DockerError::Changed);
                }
                self.networks.push(fixture::Network {
                    id: format!("{:064x}", self.next + 100),
                    name,
                    driver,
                    subnet,
                    scope: "local".into(),
                    ..Default::default()
                });
                self.next += 1;
            }
            Operation::PruneSystem => {
                rows.retain(|c| !matches!(c.state.as_str(), "exited" | "created" | "dead"));
                self.images.retain(|i| !i.dangling);
                self.networks
                    .retain(|n| matches!(n.name.as_str(), "host" | "bridge" | "none") || n.project.is_some() && rows.iter().any(|c| c.project == n.project));
            }
            Operation::Run(spec) => {
                let id = format!("{:064x}", self.next);
                self.next += 1;
                rows.push(fixture::Container {
                    id: id.clone(),
                    name: spec.name,
                    image: spec.image,
                    state: "running".into(),
                    status: "Up 1 second".into(),
                    ports: spec.ports.join(", "),
                    cpu: None,
                    memory: None,
                    project: None,
                });
                return Ok(id);
            }
        }
        Ok(String::new())
    }

    fn stream(&mut self, pull: bool) -> tokio::sync::mpsc::UnboundedReceiver<StreamEvent> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let output = if pull {
            self.pull = Some(tx.clone());
            "a3ed95caeb02: Already exists\n5f70bf18a086: Pull complete\n9c1b6dd6c1e6: Downloading [====>] 61 MB/142 MB\ne2a8d0f31c55: Downloading [=>] 12 MB/96 MB\n4f4fb700ef54: Waiting\n1d2e7a90b6c3: Waiting\n"
        } else {
            self.logs = Some(tx.clone());
            "14:01:23 INFO GET /health 200 2ms\n14:01:27 INFO GET /api/users/9 200 11ms\n14:01:31 INFO GET /health 200 3ms\n14:01:34 INFO GET /api/orders 200 41ms\n14:01:35 WARN slow query 812ms orders.list\n14:01:39 INFO GET /health 200 2ms\n14:01:43 INFO POST /api/orders 201 67ms\n14:01:47 INFO GET /health 200 3ms\n14:01:51 INFO worker picked job 48213\n14:01:52 INFO job 48213 done 911ms\n14:01:55 INFO GET /api/orders/9912 200 18ms\n14:01:58 ERROR upstream timeout payment-gw 5000ms\n14:01:58 INFO retry 1/3 payment-gw\n14:01:59 INFO POST /api/pay 200 1204ms\n14:02:03 INFO GET /health 200 2ms\n14:02:06 INFO GET /api/orders 200 38ms\n14:02:07 INFO GET /health 200 3ms\n14:02:11 INFO worker picked job 48214\n14:02:12 INFO job 48214 done 644ms\n14:02:15 INFO GET /health 200 2ms\n14:02:19 INFO GET /api/users/12 200 9ms\n14:02:23 INFO GET /health 200 2ms\n14:02:27 INFO GET /health 200 3ms\n14:02:28 INFO worker picked job 48215\n14:02:29 INFO job 48215 done 702ms\n"
        };
        let _ = tx.send(StreamEvent::Stdout(output.as_bytes().to_vec().into()));
        rx
    }
}
