//! Mirrors RokanKit/ContainersStore.swift. Stage all changed blocks before publishing a revision.
//! The console owns the stream lifetime. Idle polls leave the entity untouched.
use super::*;
use crate::bridge::Pulse;
type Rows = Vec<(String, ResourceRow)>;
pub struct ContainersStore {
    pub model: Arc<Containers>,
    pub snapshot: ContainersSnapshot,
    pub containers: Rows,
    resources: Rows,
    pub image_users: Vec<String>,
    pub sample_hosts: HashMap<String, String>,
    pub sample_run: bool,
    pub logs: LogsSnapshot,
    pub pull: PullState,
    cursor: (u64, u64),
    pub revealed: HashMap<String, String>,
    visible: bool,
    pub mounted: bool,
    timer: Option<gpui_kit::Task<()>>,
}
pub fn new(core: Arc<rokan_app::app::App>, pulse: Entity<Pulse>, cx: &mut App) -> Entity<ContainersStore> {
    let model = core.containers();
    model.set_visible(false);
    cx.new(|cx| {
        cx.observe(&pulse, |s: &mut ContainersStore, _, cx| s.refresh(cx)).detach();
        let mut s = ContainersStore {
            model,
            snapshot: Default::default(),
            containers: vec![],
            resources: vec![],
            image_users: vec![],
            sample_hosts: HashMap::new(),
            sample_run: false,
            logs: Default::default(),
            pull: Default::default(),
            cursor: (0, 0),
            revealed: HashMap::new(),
            visible: false,
            mounted: false,
            timer: None,
        };
        s.refresh(cx);
        s
    })
}
impl ContainersStore {
    pub fn rows(&self) -> &Rows {
        if self.snapshot.tab == Tab::Containers {
            &self.containers
        } else {
            &self.resources
        }
    }
    pub fn selected(&self) -> Option<&ResourceRow> {
        let id = self.snapshot.row_selection.as_ref()?;
        self.rows().iter().find(|r| &r.0 == id).map(|r| &r.1)
    }
    fn update_rows(&mut self, n: &ContainersSnapshot) -> bool {
        let mut pages = vec![];
        for (tab, new, old) in [
            (Tab::Containers, &n.container_table, &self.snapshot.container_table),
            (n.tab, &n.resource_table, &self.snapshot.resource_table),
        ] {
            for (i, stamp) in new.blocks.iter().enumerate() {
                if (tab == Tab::Containers || tab == self.snapshot.tab) && old.blocks.get(i) == Some(stamp) {
                    continue;
                }
                let offset = i as u32 * new.block_size;
                let page = self.model.resource_rows(tab, offset, new.block_size);
                if page.version != n.rows_version {
                    return false;
                }
                pages.push((tab, offset as usize, page))
            }
        }
        for (tab, offset, page) in pages {
            let rows = if tab == Tab::Containers { &mut self.containers } else { &mut self.resources };
            rows.splice(offset..(offset + page.rows.len()).min(rows.len()), page.ids.into_iter().zip(page.rows));
        }
        self.containers.truncate(n.container_table.count as usize);
        self.resources.truncate(n.resource_table.count as usize);
        true
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let v = self.model.versions();
        if v.pull_version != self.cursor.0 {
            let delta = self.model.pull_delta(self.cursor.0, self.cursor.1);
            self.cursor = (delta.version, delta.next);
            let mut data = delta.data;
            if !delta.reset {
                for (i, layer) in delta.indices.into_iter().zip(data.layers) {
                    let i = i as usize;
                    if i == self.pull.layers.len() {
                        self.pull.layers.push(layer)
                    } else {
                        self.pull.layers[i] = layer
                    }
                }
                data.layers = std::mem::take(&mut self.pull.layers);
                self.pull.other.drain(..delta.drop_front as usize);
                self.pull.other.append(&mut data.other);
                data.other = std::mem::take(&mut self.pull.other);
            }
            self.pull = data;
            cx.notify()
        }
        if v.revision == self.snapshot.revision {
            return;
        }
        let next = self.model.state();
        let rows = next.rows_version != self.snapshot.rows_version || next.tab != self.snapshot.tab;
        if rows && !self.update_rows(&next) {
            let weak = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |s, cx| s.refresh(cx));
            });
            return;
        }
        if next.disclosure_version != self.snapshot.disclosure_version {
            self.revealed.clear();
            self.logs = Default::default()
        }
        let selection = rows || next.row_selection != self.snapshot.row_selection;
        self.snapshot = next;
        if selection {
            self.image_users = match self.selected() {
                Some(ResourceRow::Image(i)) => self.model.image_users(i.image.id.clone()),
                _ => vec![],
            }
        }
        self.stream(cx);
        cx.notify()
    }
    pub fn visibility(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.model.set_visible(visible);
        self.stream(cx);
    }
    pub fn polling(&self) -> bool {
        self.timer.is_some()
    }
    pub fn stream(&mut self, cx: &mut Context<Self>) {
        let shown = self.visible && self.mounted && self.snapshot.selected_row.is_some();
        if !shown && !self.revealed.is_empty() {
            self.revealed.clear();
            cx.notify()
        }
        let logs = shown && self.snapshot.console == ContainerConsole::Logs;
        if logs == self.polling() {
            return;
        }
        self.model.set_logging(logs);
        if logs {
            self.read_logs(cx);
            self.timer = Some(cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                    if weak.update(cx, |s, cx| s.read_logs(cx)).is_err() {
                        break;
                    }
                }
            }))
        } else {
            self.timer = None;
            self.logs = Default::default()
        }
    }
    pub fn read_logs(&mut self, cx: &mut Context<Self>) {
        let old = &mut self.logs;
        let d = self.model.log_delta(old.stream, old.id.clone(), old.first, old.next);
        let mut data = d.data;
        if !d.reset {
            if d.drop_front == 0 && data.lines.is_empty() && old.following == data.following && old.ended == data.ended && old.next == data.next {
                return;
            }
            old.lines.drain(..d.drop_front as usize);
            old.lines.append(&mut data.lines);
            data.lines = std::mem::take(&mut old.lines)
        }
        *old = data;
        cx.notify()
    }
    pub fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.visible || self.snapshot.console != ContainerConsole::Environment {
            return;
        }
        if self.revealed.remove(key).is_none()
            && let Some(id) = &self.snapshot.selected
            && let Some(value) = self.model.reveal_env(id.clone(), key.into())
        {
            self.revealed.insert(key.into(), value);
        }
        cx.notify()
    }
}
