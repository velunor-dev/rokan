use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsRange {
    Today,
    Yesterday,
    Last7,
    Last30,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteStatsQuery {
    pub site: Option<String>,
    pub range: StatsRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteStats {
    pub from: String,
    pub to: String,
    pub hourly: bool,
    pub totals: StatsTotals,
    pub series: Vec<StatsPoint>,
    pub countries: Vec<CountryRow>,
    pub geo: GeoState,
    pub paths: Vec<StatsRow>,
    pub referrers: Vec<StatsRow>,
    pub ips: Vec<StatsRow>,
    pub clients: Vec<StatsRow>,
    pub spiders: Vec<StatsRow>,
    pub statuses: Vec<StatsRow>,
    pub slow: Vec<SlowRow>,
    pub dropped: u64,
    pub earliest: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsTotals {
    pub requests: u64,
    pub pv: u64,
    pub uv: u64,
    pub ips: u64,
    pub bytes_out: u64,
    pub bytes_in: u64,
    pub s2xx: u64,
    pub s3xx: u64,
    pub s4xx: u64,
    pub s5xx: u64,
    pub spiders: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsPoint {
    pub label: String,
    pub requests: u64,
    pub pv: u64,
    pub uv: u64,
    pub ips: u64,
    pub bytes_out: u64,
    pub errors: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsRow {
    pub key: StatsKey,
    pub count: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsKey {
    Value { text: String },
    Direct,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountryRow {
    pub code: Option<String>,
    pub visitors: u64,
    pub pv: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoState {
    Ready { month: String },
    Pending,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlowRow {
    pub path: String,
    pub count: u64,
    pub avg_ms: u32,
    pub max_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsError {
    pub at_ms: i64,
    pub ip: String,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub ua: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatsSettings {
    pub retention_days: u16,
}
