//! The preview and the submitted container form share validation errors.

use super::*;
use tokio::task::JoinHandle;

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Invalid { message } = self;
        f.write_str(message)
    }
}
impl std::error::Error for RunError {}

pub(super) fn run_error(error: docker::RunError) -> &'static str {
    match error {
        docker::RunError::InvalidEnv => "containers-invalid-env",
        docker::RunError::InvalidImage => "containers-invalid-image",
        docker::RunError::Newline => "containers-newline",
        docker::RunError::Nul => "containers-nul",
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ContainerJob {
    inner: Arc<Inner>,
    epoch: u64,
    task: Mutex<Option<JoinHandle<Result<String, ContainersError>>>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ContainerJob {
    pub async fn finish(&self) -> Result<String, ContainersError> {
        let task = self.task.lock().unwrap().take().ok_or_else(changed)?;
        let result = task.await.map_err(|_| changed())?;
        if self.inner.state.lock().unwrap().epoch != self.epoch || self.inner.core.admit_unlocked().is_err() {
            return Err(changed());
        }
        result
    }
}

impl Inner {
    fn job(self: &Arc<Self>, epoch: u64, work: impl Future<Output = Result<String, ContainersError>> + Send + 'static) -> Arc<ContainerJob> {
        Arc::new(ContainerJob {
            inner: self.clone(),
            epoch,
            task: Mutex::new(Some(self.core.spawn(work))),
        })
    }

    fn submit(self: &Arc<Self>, target: String, op: Operation, enter: bool) -> Result<Arc<ContainerJob>, ContainersError> {
        let (sheet, tab, label) = match &op {
            Operation::CreateVolume(..) => (ContainerSheet::Volume, Tab::Volumes, "containers-create-volume"),
            Operation::CreateNetwork(..) => (ContainerSheet::Network, Tab::Networks, "containers-create-network"),
            _ => (ContainerSheet::Run, Tab::Containers, "containers-run"),
        };
        let mut state = self.state.lock().unwrap();
        if state.view.sheet != Some(sheet) {
            return Err(changed());
        }
        state.ticket += 1;
        let session = state.session()?;
        let ticket = session.ticket;
        let inner = self.clone();
        Ok(self.job(session.epoch, async move {
            let result = inner.execute(session, target.clone(), label, op).await?;
            let mut state = inner.state.lock().unwrap();
            if state.ticket != ticket || inner.core.admit_unlocked().is_err() {
                return Err(changed());
            }
            if state.view.tab == tab {
                state.invalidate();
            } else {
                state.change_tab(tab);
            }
            state.destination = Some(if tab == Tab::Containers { result.clone() } else { target });
            state.enter_after_run = enter;
            inner.reconcile(&mut state);
            drop(state);
            inner.notify();
            Ok(result)
        }))
    }

    fn enter(self: &Arc<Self>, state: &State, id: String) -> Result<Arc<ContainerJob>, ContainersError> {
        let Session { host, epoch, link, ticket } = state.session()?;
        let row = state.container(&id).ok_or_else(changed)?;
        let (name, image) = (row.name.clone(), row.image.clone());
        let inner = self.clone();
        Ok(self.job(epoch, async move {
            let result = match link.details(&id).await {
                Ok(details) if details.name == name => link.exec_command(&id).await,
                Ok(_) => Err(DockerError::Changed),
                Err(e) => Err(e),
            };
            let state = inner.state.lock().unwrap();
            if state.ticket != ticket || !state.container(&id).is_some_and(|c| c.name == name) || inner.core.admit_unlocked().is_err() {
                return Err(changed());
            }
            drop(state);
            let result = result.map_err(ContainersError::from).and_then(|command| {
                let session = inner.sessions.open_ssh(
                    host,
                    Some(command),
                    Some(format!("{name} @ {}", inner.hosts.name(host))),
                    Some(crate::sessions::ContainerShell { name, image }),
                );
                if session.is_empty() { Err(changed()) } else { Ok(session) }
            });
            if let Err(e) = &result {
                let mut state = inner.state.lock().unwrap();
                if state.ticket != ticket {
                    return Err(changed());
                }
                state.refresh.notify_one();
                state.view.error = Some(e.to_string());
                drop(state);
                inner.notify();
            }
            result
        }))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn create_volume(&self, name: String, driver: String) -> Result<Arc<ContainerJob>, ContainersError> {
        let driver = if driver.is_empty() { "local".into() } else { driver };
        docker::create_volume(&name, &driver).ok_or_else(|| failed("containers-invalid-resource"))?;
        self.inner.submit(name.clone(), Operation::CreateVolume(name, driver), false)
    }

    pub fn create_network(&self, name: String, driver: String, subnet: String) -> Result<Arc<ContainerJob>, ContainersError> {
        let driver = if driver.is_empty() { "bridge".into() } else { driver };
        docker::create_network(&name, &driver, &subnet).ok_or_else(|| failed("containers-invalid-resource"))?;
        self.inner.submit(name.clone(), Operation::CreateNetwork(name, driver, subnet), false)
    }

    pub fn run_selected(&self, spec: RunSpec, enter: bool) -> Result<Arc<ContainerJob>, ContainersError> {
        docker::run_args(&spec).map_err(|e| failed(run_error(e)))?;
        let target = if spec.name.is_empty() { spec.image.clone() } else { spec.name.clone() };
        self.inner.submit(target, Operation::Run(spec), enter)
    }

    pub fn enter(&self, id: String) -> Result<Arc<ContainerJob>, ContainersError> {
        self.inner.enter(&self.inner.state.lock().unwrap(), id)
    }

    pub fn take_enter(&self) -> Option<Arc<ContainerJob>> {
        let mut state = self.inner.state.lock().unwrap();
        if !std::mem::take(&mut state.view.enter_ready) {
            return None;
        }
        let job = self.inner.enter(&state, state.view.selected.clone()?).ok();
        drop(state);
        self.inner.notify();
        job
    }
}
