use crate::costs::CostText;
use crate::settings::SortState;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Scope {
    #[default]
    All,
    Favorites,
    Recent,
    Group {
        id: String,
    },
    Tag {
        tag: String,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostStatusFilter {
    #[default]
    All,
    Connected,
    Disconnected,
    Alerting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TagCount {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostsSnapshot {
    pub revision: u64,
    pub total: u32,
    pub shown: u32,
    pub display_count: u32,
    pub desktops: u32,
    pub desktops_collapsed: bool,
    pub selected: Option<HostRow>,
    pub connected: u32,
    pub alerting: u32,
    pub favorites: u32,
    pub query: String,
    pub scope: Scope,
    pub status_filter: HostStatusFilter,
    pub sort: SortState,
    pub grouped: bool,
    pub sections: Vec<Section>,
    pub columns: Vec<ColumnDef>,
    pub groups: Vec<GroupNode>,
    pub ungrouped: u32,
    pub tags: Vec<String>,
    pub tag_counts: Vec<TagCount>,
    pub loading: bool,
    pub refresh_error: Option<String>,
    pub title: String,
    pub filters: Vec<HostFilter>,
    pub content: HostsContent,
    pub no_match_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostFilter {
    pub filter: HostStatusFilter,
    pub title: String,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostsContent {
    Loading,
    Empty,
    NoMatch,
    Table,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum GroupLine {
    Group { group: GroupNode, depth: u32, open: bool },
    Ungrouped { open: bool },
    Hosts { group: Option<String>, count: u32, depth: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailLine {
    pub id: String,
    pub title: String,
    pub value: String,
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Section {
    pub header: u32,
    pub collapsed: bool,
    pub group: Option<String>,
    pub title: String,
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ColumnDef {
    pub id: String,
    pub title: String,
    pub default_width: u32,
    pub min_width: u32,
    pub priority: u32,
    pub default_visible: bool,
    pub sortable: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ScopeCounts {
    pub all: u32,
    pub running: u32,
    pub stopped: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GroupNode {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub count: u32,
    pub members: u32,
    pub matching: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RowsPage {
    pub revision: u64,
    pub rows: Vec<HostRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GroupHostsPage {
    pub revision: u64,
    pub hosts: Vec<GroupHost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GroupHost {
    pub id: String,
    pub name: String,
    pub status: HostStatus,
    pub status_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostRow {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub group: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub last_used: String,
    pub auth: String,
    pub jump: String,
    pub status: HostStatus,
    pub status_text: String,
    pub expires: Option<CostText>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostStatus {
    Idle,
    Connected {
        sessions: u32,
    },
    Connecting {
        session: String,
    },
    Reconnecting {
        session: String,
        attempt: u32,
        in_secs: u64,
    },
    LoginFailed {
        reason: String,
    },
    Failed {
        session: String,
    },
    HostKey {
        session: String,
        changed: bool,
    },
    /// Not connected in the background. Without a reason it is on its way. `terminal`: only a terminal can go on.
    Background {
        reason: Option<String>,
        terminal: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SearchKind {
    Host,
    QuickCommand,
    Command,
    File,
    Folder,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SearchResult {
    pub kind: SearchKind,
    pub id: String,
    pub name: String,
    pub detail: String,
    pub current: bool,
    pub connected: bool,
    pub latency: Option<u32>,
    pub last_used: String,
    pub size: String,
}
