use super::connections::{edited, endpoint_of, profile_error};
use super::*;
use rokan_core::connections::{Found, ServerCheck};
use rokan_core::ssh::{DeployTarget, Revocable};

pub(super) fn tagged(key: &KeyInfo, id: Uuid) -> Option<String> {
    let body: Vec<&str> = key.public_openssh.split(' ').take(2).collect();
    Some(format!("{} rokan-{:08x}", body.join(" "), id.as_u128() as u32))
}

fn pinned(d: &Deployment, key: &KeyInfo) -> bool {
    d.key == key.id && d.fingerprint == key.fingerprint
}

fn written(d: &Deployment) -> bool {
    matches!(
        d.write,
        WriteStatus::Written | WriteStatus::AlreadyPresent | WriteStatus::AlreadyPresentRestricted
    )
}

impl MockBackend {
    pub fn set_recheck(&self, recheck: MockRecheck) {
        self.lock().recheck = recheck;
    }

    pub fn set_alternative(&self, alternative: MockAlternative) {
        self.lock().alternative = alternative;
    }

    pub fn set_revoke_result(&self, status: RevokeStatus) {
        self.lock().revoke_result = Some(status);
    }

    pub fn clear_revoke_result(&self) {
        self.lock().revoke_result = None;
    }

    pub fn add_deployment(&self, deployment: Deployment) {
        let deployments = &mut self.lock().deployments;
        deployments.retain(|stored| stored.id != deployment.id);
        deployments.push(deployment);
    }
}

impl State {
    pub(super) fn add_key(&mut self, name: String) -> KeyInfo {
        let id = self.next_id();
        let key = KeyInfo {
            id,
            name,
            algorithm: "ssh-ed25519".into(),
            public_openssh: format!("ssh-ed25519 AAAAmock{} rokan", self.serial),
            fingerprint: format!("SHA256:mock{}", self.serial),
            created_at: NOW,
            updated_at: NOW,
        };
        self.keys.push(key.clone());
        key
    }

    pub(super) fn deploy(&mut self, connection: Uuid, key: Uuid, request: DeployRequest) -> BResult<Deployment> {
        self.ready()?;
        let profile = self.connections.iter().find(|profile| profile.id == connection).cloned();
        let info = self.keys.iter().find(|stored| stored.id == key).cloned();
        let (Some(profile), Some(info)) = (profile, info) else {
            return Err(profile_error(ConnectionError::NotFound));
        };
        let current = DeployTarget {
            endpoint: Endpoint {
                host: profile.host.clone(),
                port: profile.port,
            },
            user: profile.user.clone(),
        };
        let changed = BackendError::Manager(ManagerError::DeploymentChanged);
        let (expected, resumed) = match &request {
            DeployRequest::Resume { id, expected } => (expected, Some((*id, true))),
            DeployRequest::Verify { id, expected } => (expected, Some((*id, false))),
            DeployRequest::New { expected } => (expected, None),
        };
        if *expected != current {
            return Err(changed);
        }
        let mut deployment = match resumed {
            Some((id, write)) => {
                let stored = self
                    .deployments
                    .iter()
                    .find(|d| {
                        d.id == id
                            && d.connection == connection
                            && pinned(d, &info)
                            && d.target == current.endpoint
                            && d.user == current.user
                            && d.revoke.is_none()
                    })
                    .cloned();
                match stored {
                    Some(d) if write && d.write == WriteStatus::Pending && d.line.is_some() => Deployment {
                        revision: profile.revision,
                        write: WriteStatus::Written,
                        ..d
                    },
                    Some(d) if !write && written(&d) && d.verify == VerifyStatus::Pending => d,
                    _ => return Err(changed),
                }
            }
            None => {
                let id = self.next_id();
                Deployment {
                    id,
                    connection,
                    key,
                    line: tagged(&info, id),
                    fingerprint: info.fingerprint,
                    target: current.endpoint,
                    user: current.user,
                    revision: profile.revision,
                    write: WriteStatus::Written,
                    verify: VerifyStatus::NotRun,
                    updated_at: NOW,
                    revoke: None,
                }
            }
        };
        deployment.verify = VerifyStatus::Verified;
        self.store_verification(deployment)
    }

    pub(super) fn recheck(&mut self, connection: Uuid, id: Uuid, expected: Deployment) -> BResult<Deployment> {
        self.unlocked()?;
        let profile = self.connections.iter().find(|profile| profile.id == connection);
        let key = self.keys.iter().find(|key| key.id == expected.key);
        let current = profile.zip(key).is_some_and(|(profile, key)| {
            pinned(&expected, key) && (expected.revision, &expected.target, &expected.user) == (profile.revision, &endpoint_of(profile), &profile.user)
        });
        let stored = self.deployments.iter().find(|d| d.id == id && d.connection == connection);
        if !current || stored != Some(&expected) || !written(&expected) || expected.verify != VerifyStatus::Pending || expected.revoke.is_some() {
            return Err(BackendError::Manager(ManagerError::DeploymentChanged));
        }
        let verify = match self.recheck {
            MockRecheck::Keep => return Err(BackendError::Unavailable),
            MockRecheck::Reject => VerifyStatus::Rejected,
            MockRecheck::Pass => VerifyStatus::Verified,
        };
        self.store_verification(Deployment { verify, ..expected })
    }

    pub(super) fn revoke(&mut self, connection: Uuid, id: Uuid, expected: Deployment, manual: bool, deploying: bool) -> BResult<Deployment> {
        self.unlocked()?;
        if deploying {
            return Err(BackendError::Manager(ManagerError::Deploying));
        }
        let profile = self.connections.iter().find(|profile| profile.id == connection).cloned();
        let profile = profile.ok_or_else(|| profile_error(ConnectionError::NotFound))?;
        let stored = self.deployments.iter().find(|d| d.id == id);
        let current = deployments::current(&expected, &profile);
        let (Revocable::Line(line), true) = (
            Revocable::of(&expected, current),
            stored == Some(&expected) && expected.connection == connection,
        ) else {
            return Err(BackendError::Manager(ManagerError::DeploymentChanged));
        };
        let same = self.same_keys(&expected);
        let others = self.users(&expected, connection, &profile);
        if !others.is_empty() {
            return Err(BackendError::Manager(ManagerError::InUseElsewhere(others)));
        }
        if manual {
            if self.confirmations.remove(&id) != Some(profile.revision) {
                return Err(BackendError::Manager(ManagerError::DeploymentChanged));
            }
        } else {
            self.confirmations.remove(&id);
            if profile.auth.iter().all(|auth| matches!(auth, AuthRef::Key(key) if same.contains(key))) {
                return Err(BackendError::Manager(ManagerError::NoAlternative));
            }
            match self.alternative {
                MockAlternative::Pass => {}
                MockAlternative::Confirm => {
                    self.confirmations.insert(id, profile.revision);
                    return Err(BackendError::Manager(ManagerError::AlternativeNeedsConfirmation));
                }
                MockAlternative::Reject => return Err(BackendError::Manager(ManagerError::AlternativeRejected)),
            }
        }
        let present = self.keys.iter().any(|key| pinned(&expected, key));
        let status = self.revoke_result.unwrap_or(RevokeStatus::Revoked {
            found: Found::Line,
            manual,
            server: if present { ServerCheck::Refused } else { ServerCheck::Unchecked },
        });
        let revoked = matches!(status, RevokeStatus::Revoked { .. });
        for d in &mut self.deployments {
            let sibling =
                revoked && d.connection == connection && d.line.as_deref() == Some(&line) && (&d.target, &d.user) == (&expected.target, &expected.user);
            if d.id == id || sibling {
                (d.revoke, d.updated_at) = (Some(status), NOW);
            }
        }
        Ok(Deployment {
            revoke: Some(status),
            updated_at: NOW,
            ..expected
        })
    }

    fn same_keys(&self, d: &Deployment) -> Vec<Uuid> {
        let same = self.keys.iter().filter(|key| key.fingerprint == d.fingerprint).map(|key| key.id);
        same.chain(Some(d.key)).collect()
    }

    fn users(&self, d: &Deployment, connection: Uuid, profile: &ConnectionProfile) -> Vec<Uuid> {
        let same = self.same_keys(d);
        let uses = |profile: &ConnectionProfile| profile.auth.iter().any(|auth| matches!(auth, AuthRef::Key(key) if same.contains(key)));
        let here = |other: &ConnectionProfile| other.id != connection && other.host == profile.host && other.user == profile.user;
        self.connections
            .iter()
            .filter(|other| here(other) && uses(other))
            .map(|other| other.id)
            .collect()
    }

    pub(super) fn hops(&self, profile: &ConnectionProfile) -> Vec<ConnectionProfile> {
        let jumps = profile.jump.iter().filter_map(|id| self.connections.iter().find(|p| p.id == *id));
        jumps.chain([profile]).cloned().collect()
    }

    fn store_verification(&mut self, mut deployment: Deployment) -> BResult<Deployment> {
        deployment.updated_at = NOW;
        match self.deployments.iter_mut().find(|d| d.id == deployment.id) {
            Some(stored) => *stored = deployment.clone(),
            None => self.deployments.push(deployment.clone()),
        }
        let key = AuthRef::Key(deployment.key);
        let promoted = self.connections.iter_mut().find(|p| {
            p.id == deployment.connection && deployment.verify == VerifyStatus::Verified && p.revision == deployment.revision && p.auth.first() != Some(&key)
        });
        if let Some(profile) = promoted {
            edited(profile, |profile| {
                profile.auth.retain(|auth| *auth != key);
                profile.auth.insert(0, key);
                profile.revision += 1;
            });
        }
        Ok(deployment)
    }
}
