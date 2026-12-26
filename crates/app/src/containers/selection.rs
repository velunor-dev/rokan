//! Only the active resource tab and the grouped container list are published. Block
//! revisions survive selection, progress and detail changes. A destination can precede
//! the refresh that first includes the newly created resource.

use super::*;

pub(super) const BLOCK: usize = 200;

impl ResourceTable {
    pub(crate) fn replace<T: PartialEq>(&mut self, version: &mut u64, old: &mut Vec<T>, next: Vec<T>) {
        if *old == next {
            return;
        }
        *version += 1;
        self.blocks = next
            .chunks(BLOCK)
            .enumerate()
            .map(|(i, chunk)| {
                let start = i * BLOCK;
                if old.get(start..(start + BLOCK).min(old.len())) == Some(chunk) {
                    self.blocks[i]
                } else {
                    *version
                }
            })
            .collect();
        self.block_size = BLOCK as u32;
        self.count = next.len() as u32;
        *old = next;
    }
}

impl State {
    pub(super) fn set_containers(&mut self, containers: &[Container]) {
        let mut groups = Vec::<(Option<String>, Vec<ContainerRow>)>::new();
        let mut indexes = HashMap::new();
        for row in containers {
            let i = *indexes.entry(&row.project).or_insert_with(|| {
                groups.push((row.project.clone(), vec![]));
                groups.len() - 1
            });
            groups[i].1.push(ContainerRow::new(row, self.lang));
        }
        groups.sort_by_key(|g| g.0.is_none());
        let mut rows = Vec::with_capacity(containers.len());
        self.view.groups = groups
            .into_iter()
            .map(|(project, members)| {
                let offset = rows.len() as u32;
                let count = members.len() as u32;
                rows.extend(members);
                ContainerGroup { project, offset, count }
            })
            .collect();
        self.view.container_table.replace(&mut self.view.rows_version, &mut self.rows.containers, rows);
    }

    pub(super) fn set_resources(&mut self, result: Result<Resources, DockerError>) {
        self.view.message.clear();
        let rows = result.unwrap_or_else(|e| {
            self.say(e.into());
            match self.view.tab {
                Tab::Images => Resources::Images(vec![], HashMap::new()),
                Tab::Volumes => Resources::Volumes(vec![]),
                _ => Resources::Networks(vec![]),
            }
        });
        let table = &mut self.view.resource_table;
        let version = &mut self.view.rows_version;
        match rows {
            Resources::Images(next, users) => {
                let old = *version;
                table.replace(version, &mut self.rows.images, next);
                if old == *version && self.rows.image_users != users {
                    *version += 1;
                }
                self.rows.image_users = users;
            }
            Resources::Volumes(next) => table.replace(version, &mut self.rows.volumes, next),
            Resources::Networks(next) => table.replace(version, &mut self.rows.networks, next),
        }
    }

    pub(super) fn localize(&mut self) {
        let lang = i18n::current_tag();
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.view.revision += 1;
        if let Some(said) = self.message.as_ref().filter(|_| !self.view.message.is_empty()) {
            self.view.message = said.render(lang);
        }
        if let Some(said) = self.logs_ended.as_ref().filter(|_| self.logs.ended.is_some()) {
            self.logs.ended = Some(said.render(lang));
        }
        if !self.pull.summary.is_empty() {
            let (count, total) = self.pull.totals();
            self.summarize_pull(count, total);
            self.pull.failure = self.pull.failure.is_some().then(|| self.pull.explain(lang));
            if let Some(said) = self.pull_ended.as_ref().filter(|_| self.pull.ended.is_some()) {
                self.pull.ended = Some(said.render(lang));
            }
            self.view.pull_version += 1;
        }
        if !self.selectable() {
            return;
        }
        let containers = self.containers().to_vec();
        self.set_containers(&containers);
        self.view.selected_row = self.view.selected_row.take().and_then(|row| self.row(&row.id).cloned());
        self.show_details();
        self.update_compose_issues();
        self.view.compose_issue = self.compose_issue(self.view.selected_row.as_ref().and_then(|r| r.project.as_deref()));
        if self.view.resource_table.count > 0 {
            self.rows.localize(lang);
            self.view.rows_version += 1;
            self.view.resource_table.blocks.fill(self.view.rows_version);
        }
    }

    pub(super) fn selectable(&self) -> bool {
        matches!(self.view.status, ContainerStatus::Ready | ContainerStatus::Empty)
    }

    fn row(&self, id: &str) -> Option<&ContainerRow> {
        self.rows.containers.iter().find(|row| row.id == id)
    }

    fn row_id(&self, requested: Option<&str>) -> Option<&str> {
        if !self.selectable() {
            return None;
        }
        fn find<'a>(mut ids: impl Iterator<Item = &'a str>, requested: Option<&str>) -> Option<&'a str> {
            ids.find(|&id| requested.is_none_or(|want| want == id))
        }
        match self.view.tab {
            Tab::Containers => find(self.rows.containers.iter().map(|c| c.id.as_str()), requested),
            Tab::Images => find(self.rows.images.iter().map(|r| r.row_id.as_str()), requested),
            Tab::Volumes => find(self.rows.volumes.iter().map(|r| r.volume.name.as_str()), requested),
            Tab::Networks => find(self.rows.networks.iter().map(|r| r.network.id.as_str()), requested),
        }
    }

    pub(super) fn update_compose_issues(&mut self) {
        let view = &mut self.view;
        let available: std::collections::HashSet<_> = view
            .projects
            .iter()
            .filter(|p| view.compose.is_some() && !p.config_files.is_empty())
            .map(|p| p.name.as_str())
            .collect();
        let issue = t(if view.compose.is_none() {
            "containers-no-compose"
        } else {
            "ui-container-no-config"
        });
        view.compose_issues.clear();
        for name in view
            .projects
            .iter()
            .map(|p| &p.name)
            .chain(view.groups.iter().filter_map(|g| g.project.as_ref()))
        {
            if !available.contains(name.as_str()) {
                view.compose_issues.insert(name.clone(), issue.clone());
            }
        }
    }

    fn compose_issue(&self, name: Option<&str>) -> Option<String> {
        if self.view.compose.is_none() {
            Some(t("containers-no-compose"))
        } else if name.is_none_or(|p| self.project(p).is_err()) {
            Some(t("ui-container-no-config"))
        } else {
            None
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.ticket += 1;
        self.view.pending = None;
        self.view.estimating = false;
        self.view.sheet = None;
        self.view.image.clear();
        self.view.error = None;
        self.destination = None;
        self.enter_after_run = false;
        self.view.enter_ready = false;
    }

    pub(super) fn change_tab(&mut self, tab: Tab) {
        self.invalidate();
        self.clear_selection();
        self.close_logs();
        self.view.row_selection = None;
        self.view.selected_row = None;
        self.view.console = ContainerConsole::Logs;
        if self.view.resource_table.count != 0 {
            self.view.rows_version += 1;
            self.view.resource_table = Default::default();
            self.rows.images.clear();
            self.rows.image_users.clear();
            self.rows.volumes.clear();
            self.rows.networks.clear();
        }
        if self.selectable() {
            self.view.message.clear();
        }
        self.view.tab = tab;
        self.view.loading_resources = tab != Tab::Containers;
        if self.selectable() {
            self.refresh.notify_one();
        }
    }
}

impl Inner {
    pub(super) fn reconcile(self: &Arc<Self>, state: &mut State) {
        let destination = state.destination.as_deref().and_then(|id| {
            if state.view.tab == Tab::Networks && state.selectable() {
                state.rows.networks.iter().find(|r| r.network.name == id).map(|r| r.network.id.as_str())
            } else {
                state.row_id(Some(id))
            }
        });
        let arrived = destination.is_some();
        let selection = destination
            .or_else(|| state.row_id(state.view.row_selection.as_deref()))
            .or_else(|| state.row_id(None))
            .map(str::to_owned);
        if arrived {
            state.destination = None;
            state.view.enter_ready = std::mem::take(&mut state.enter_after_run);
        }
        self.choose(state, selection, arrived);
    }
    fn choose(self: &Arc<Self>, state: &mut State, selection: Option<String>, arrived: bool) {
        let row = if state.view.tab == Tab::Containers {
            selection.as_deref().and_then(|id| state.row(id)).cloned()
        } else {
            None
        };
        if state.view.row_selection != selection {
            state.view.error = None;
            if state.view.tab == Tab::Containers && state.selectable() {
                state.view.message.clear();
            }
            if !state.logs.id.is_empty() && state.container(&state.logs.id).is_none() {
                state.end_logs("containers-changed");
                state.view.error = state.logs.ended.clone();
            }
            state.close_logs();
            state.view.row_selection = selection;
            if !arrived {
                state.view.enter_ready = false;
            }
        }
        if state.view.selected_row.as_ref().map(|c| (&c.id, &c.name, &c.state)) != row.as_ref().map(|c| (&c.id, &c.name, &c.state)) {
            state.clear_selection();
            if let Some(c) = &row {
                self.inspect(state, c.id.clone());
                if state.logging_enabled && !state.paused && state.logs.id != c.id {
                    self.start_stream(state, c.id.clone(), false);
                }
            }
        }
        state.view.compose_issue = state.compose_issue(row.as_ref().and_then(|r| r.project.as_deref()));
        if state.view.compose_issue.is_some() && state.view.console == ContainerConsole::Compose {
            state.view.console = ContainerConsole::Logs;
        }
        state.view.selected_row = row;
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn image_users(&self, id: String) -> Vec<String> {
        self.inner.core.snapshot(
            || {
                let state = self.inner.state.lock().unwrap();
                if state.view.tab != Tab::Images
                    || !state
                        .rows
                        .images
                        .iter()
                        .any(|r| r.image.id == id && Some(&r.row_id) == state.view.row_selection.as_ref())
                {
                    return vec![];
                }
                state.rows.image_users.get(&id).cloned().unwrap_or_default()
            },
            Vec::clear,
        )
    }

    pub fn resource_rows(&self, tab: Tab, offset: u32, limit: u32) -> ResourcePage {
        self.inner.core.snapshot(
            || {
                let mut state = self.inner.state.lock().unwrap();
                state.localize();
                let mut page = ResourcePage {
                    version: state.view.rows_version,
                    ..Default::default()
                };
                if !state.selectable() {
                    return page;
                }
                let rows = &state.rows;
                let start = offset as usize;
                let count = (limit as usize).min(BLOCK);
                macro_rules! page_rows {
                ($list:expr, $variant:ident, $($field:ident).+) => {
                    for row in $list.get(start..).unwrap_or_default().iter().take(count) {
                        page.ids.push(row.$($field).+.clone());
                        page.rows.push(ResourceRow::$variant(row.clone()));
                    }
                }
            }
                match tab {
                    Tab::Containers => page_rows!(rows.containers, Container, id),
                    Tab::Images => page_rows!(rows.images, Image, row_id),
                    Tab::Volumes => page_rows!(rows.volumes, Volume, volume.name),
                    Tab::Networks => page_rows!(rows.networks, Network, network.id),
                }
                page
            },
            |page| *page = Default::default(),
        )
    }

    pub fn show(&self, connection: String, id: String) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.connection != connection {
            drop(state);
            self.watch_target(connection, Some(id), true);
            return;
        }
        if state.view.tab == Tab::Containers
            && state.view.selected.as_ref() == Some(&id)
            && state.view.error.is_none()
            && !state.view.enter_ready
            && state.view.pending.is_none()
            && state.view.sheet.is_none()
            && !state.view.estimating
        {
            state.invalidate();
            return;
        }
        if state.view.tab != Tab::Containers {
            state.change_tab(Tab::Containers);
        } else {
            state.invalidate();
        }
        state.destination = Some(id);
        self.inner.reconcile(&mut state);
        drop(state);
        self.inner.notify();
    }

    pub fn set_tab(&self, tab: Tab) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.tab == tab {
            return;
        }
        state.change_tab(tab);
        self.inner.reconcile(&mut state);
        drop(state);
        self.inner.notify();
    }

    pub fn select_row(&self, id: String) {
        let mut state = self.inner.state.lock().unwrap();
        if state.row_id(Some(&id)).is_none() {
            return;
        }
        state.destination = None;
        state.enter_after_run = false;
        if state.view.row_selection.as_ref() == Some(&id) {
            return;
        }
        self.inner.choose(&mut state, Some(id), false);
        drop(state);
        self.inner.notify();
    }

    pub fn set_console(&self, console: ContainerConsole) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.console == console || (console == ContainerConsole::Compose && state.view.compose_issue.is_some()) {
            return;
        }
        state.view.console = console;
        state.view.disclosure_version += 1;
        drop(state);
        self.inner.notify();
    }

    pub fn present(&self, sheet: Option<ContainerSheet>, image: String) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.sheet == sheet && state.view.image == image {
            return;
        }
        if sheet.is_some() && !state.selectable() {
            return;
        }
        state.invalidate();
        state.view.sheet = sheet;
        state.view.image = image;
        drop(state);
        self.inner.notify();
    }

    pub fn set_visible(&self, on: bool) {
        let mut state = self.inner.state.lock().unwrap();
        if state.paused != on {
            return;
        }
        state.paused = !on;
        if on {
            state.refresh.notify_one();
        }
        let enabled = state.logging_enabled;
        self.inner.logging(&mut state, enabled);
    }

    pub fn set_logging(&self, on: bool) {
        self.inner.logging(&mut self.inner.state.lock().unwrap(), on);
    }
}
