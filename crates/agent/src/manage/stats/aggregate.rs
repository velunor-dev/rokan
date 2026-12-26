//! Daily admission survives delta swaps. Path counts and latency share a key.
//! Large unions keep the most frequent keys at each cut, so ranks are approximate.
use super::*;
use hll::Hll;
use receive::Entry;
use std::collections::HashSet;

#[derive(Default, Clone)]
pub(super) struct Bucket {
    totals: StatsTotals,
    visitors: Hll<12>,
    addresses: Hll<12>,
}
type SavedBucket = (StatsTotals, String, String);
impl Bucket {
    fn add(&mut self, e: &Entry, pv: bool, visitor: Option<(u64, u64)>) {
        let t = &mut self.totals;
        t.requests += 1;
        t.bytes_out = t.bytes_out.saturating_add(e.sent);
        t.bytes_in = t.bytes_in.saturating_add(e.received);
        t.pv += u64::from(pv);
        match e.status / 100 {
            2 => t.s2xx += 1,
            3 => t.s3xx += 1,
            4 => t.s4xx += 1,
            5 => t.s5xx += 1,
            _ => {}
        }
        if let Some((uv, ip)) = visitor {
            self.visitors.insert(uv);
            self.addresses.insert(ip);
        } else {
            t.spiders += 1;
        }
    }
    pub fn merge(&mut self, other: &Self) {
        self.visitors.merge(&other.visitors);
        self.addresses.merge(&other.addresses);
        let t = &mut self.totals;
        let o = &other.totals;
        t.requests += o.requests;
        t.pv += o.pv;
        t.spiders += o.spiders;
        t.bytes_out = t.bytes_out.saturating_add(o.bytes_out);
        t.bytes_in = t.bytes_in.saturating_add(o.bytes_in);
        t.s2xx += o.s2xx;
        t.s3xx += o.s3xx;
        t.s4xx += o.s4xx;
        t.s5xx += o.s5xx;
    }
    pub fn counts(&self) -> StatsTotals {
        StatsTotals {
            uv: self.visitors.count(),
            ips: self.addresses.count(),
            ..self.totals
        }
    }
    pub fn point(&self, label: String) -> StatsPoint {
        let t = self.counts();
        StatsPoint {
            label,
            requests: t.requests,
            pv: t.pv,
            uv: t.uv,
            ips: t.ips,
            bytes_out: t.bytes_out,
            errors: t.s4xx + t.s5xx,
        }
    }
    fn encode(&self) -> SavedBucket {
        (self.counts(), self.visitors.encode(), self.addresses.encode())
    }
    fn decode((totals, v, a): SavedBucket) -> io::Result<Self> {
        Ok(Self {
            totals,
            visitors: Hll::decode(&v)?,
            addresses: Hll::decode(&a)?,
        })
    }
}

type Metrics = (u64, u64, u64, u32);
type Table = HashMap<StatsKey, Metrics>;
#[derive(Default)]
pub(super) struct Keys {
    paths: HashSet<StatsKey>,
    referrers: HashSet<StatsKey>,
    ips: HashSet<StatsKey>,
    clients: HashSet<StatsKey>,
    spiders: HashSet<StatsKey>,
    statuses: HashSet<StatsKey>,
}
fn bounded(mut key: StatsKey) -> StatsKey {
    if let StatsKey::Value { text } = &mut key
        && text.len() > 512
    {
        text.truncate(text.floor_char_boundary(512));
        text.shrink_to_fit();
    }
    key
}
fn record(table: &mut Table, keys: &mut HashSet<StatsKey>, key: StatsKey, metrics: Metrics) {
    let key = bounded(key);
    if !keys.contains(&key) {
        if keys.len() >= 2000 {
            return add(table, StatsKey::Other, metrics);
        }
        keys.insert(key.clone());
    }
    add(table, key, metrics);
}
fn add(table: &mut Table, key: StatsKey, (n, bytes, time, max): Metrics) {
    let entry = table.entry(key).or_default();
    entry.0 += n;
    entry.1 = entry.1.saturating_add(bytes);
    entry.2 += time;
    entry.3 = entry.3.max(max);
}
fn rows(table: Table) -> Vec<StatsRow> {
    let mut rows: Vec<_> = table.into_iter().map(|(key, (count, bytes, _, _))| StatsRow { key, count, bytes }).collect();
    rows.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
    rows.truncate(100);
    rows
}

#[derive(Default, Clone)]
pub(super) struct Day {
    pub hours: [Bucket; 24],
    pub total: Bucket,
    pub paths: Table,
    referrers: Table,
    ips: Table,
    clients: Table,
    spiders: Table,
    statuses: Table,
    countries: HashMap<Option<[u8; 2]>, (Hll<8>, u64)>,
}
impl Day {
    pub fn keys(self) -> Keys {
        let keys = |table: Table| table.into_keys().filter(|k| *k != StatsKey::Other).collect();
        Keys {
            paths: keys(self.paths),
            referrers: keys(self.referrers),
            ips: keys(self.ips),
            clients: keys(self.clients),
            spiders: keys(self.spiders),
            statuses: keys(self.statuses),
        }
    }
    pub fn add(&mut self, keys: &mut Keys, hour: usize, e: &Entry, domains: &[String], country: impl FnOnce() -> Option<[u8; 2]>) {
        let ua = e.ua.to_ascii_lowercase();
        let ip = e.ip.to_string();
        let spider = classify::spider(&ua);
        let pv = spider.is_none() && e.status < 400 && classify::page(&e.path, &e.ct);
        let visitor = spider.is_none().then(|| (hll::hash(&ip, &e.ua), hll::hash(&ip, "")));
        self.total.add(e, pv, visitor);
        self.hours[hour].add(e, pv, visitor);
        let hit = (1, e.sent, 0, 0);
        let value = |text| StatsKey::Value { text };
        record(&mut self.paths, &mut keys.paths, value(e.path.clone()), (1, e.sent, u64::from(e.ms), e.ms));
        record(&mut self.statuses, &mut keys.statuses, value(e.status.to_string()), hit);
        if let Some(name) = spider {
            record(&mut self.spiders, &mut keys.spiders, value(name.into()), hit);
        } else if let Some((hash, _)) = visitor {
            let (visitors, pages) = self.countries.entry(country()).or_default();
            visitors.insert(hash);
            *pages += u64::from(pv);
            record(&mut self.ips, &mut keys.ips, value(ip), hit);
            record(&mut self.clients, &mut keys.clients, value(classify::client(&ua)), hit);
            if let Some(key) = classify::referrer(&e.referer, domains) {
                record(&mut self.referrers, &mut keys.referrers, key, hit);
            }
        }
    }
    pub fn merge(&mut self, other: Self) {
        self.total.merge(&other.total);
        for (code, (hll, pv)) in other.countries {
            let (visitors, pages) = self.countries.entry(code).or_default();
            visitors.merge(&hll);
            *pages += pv;
        }
        for (hour, src) in self.hours.iter_mut().zip(&other.hours) {
            hour.merge(src);
        }
        for (table, source) in [
            (&mut self.paths, other.paths),
            (&mut self.referrers, other.referrers),
            (&mut self.ips, other.ips),
            (&mut self.clients, other.clients),
            (&mut self.spiders, other.spiders),
            (&mut self.statuses, other.statuses),
        ] {
            for (key, m) in source {
                add(table, key, m);
                if table.len() > 50_000 {
                    let mut rows: Vec<_> = table.drain().collect();
                    rows.select_nth_unstable_by(10_000, |(a, x), (b, y)| y.0.cmp(&x.0).then_with(|| a.cmp(b)));
                    table.extend(rows.into_iter().take(10_000));
                }
            }
        }
    }
    pub fn report(self, from: String, to: String, series: Vec<StatsPoint>, dropped: u64, earliest: Option<String>) -> SiteStats {
        let mut slow = Vec::new();
        for (key, &(count, _, time, max_ms)) in &self.paths {
            if let StatsKey::Value { text } = key
                && count >= 5
            {
                slow.push(SlowRow {
                    path: text.clone(),
                    count,
                    avg_ms: (time / count) as u32,
                    max_ms,
                });
            }
        }
        slow.sort_unstable_by(|a, b| b.avg_ms.cmp(&a.avg_ms).then_with(|| a.path.cmp(&b.path)));
        slow.truncate(100);
        let mut countries: Vec<_> = self
            .countries
            .into_iter()
            .map(|(code, (hll, pv))| CountryRow {
                code: code.map(|v| String::from_utf8_lossy(&v).into_owned()),
                visitors: hll.count(),
                pv,
            })
            .collect();
        countries.sort_unstable_by(|a, b| b.visitors.cmp(&a.visitors).then_with(|| a.code.cmp(&b.code)));
        countries.truncate(100);
        SiteStats {
            hourly: from == to,
            from,
            to,
            totals: self.total.counts(),
            series,
            countries,
            geo: GeoState::Pending,
            paths: rows(self.paths),
            referrers: rows(self.referrers),
            ips: rows(self.ips),
            clients: rows(self.clients),
            spiders: rows(self.spiders),
            statuses: rows(self.statuses),
            slow,
            dropped,
            earliest,
        }
    }
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let table = |t: &Table| t.iter().map(|(k, m)| (k.clone(), *m)).collect::<Vec<_>>();
        let countries: Vec<_> = self.countries.iter().map(|(code, (visitors, pv))| (code, visitors.encode(), pv)).collect();
        let hours = self.hours.each_ref().map(Bucket::encode);
        Ok(serde_json::to_vec(&serde_json::json!({
            "countries":countries,"hours":hours,"total":self.total.encode(),"paths":table(&self.paths),"referrers":table(&self.referrers),
            "ips":table(&self.ips),"clients":table(&self.clients),"spiders":table(&self.spiders),"statuses":table(&self.statuses)
        }))?)
    }
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut data: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(bytes)?;
        let countries: Vec<(Option<[u8; 2]>, String, u64)> = data.remove("countries").map(serde_json::from_value).transpose()?.unwrap_or_default();
        let mut field = |name: &str| data.remove(name).ok_or(io::ErrorKind::InvalidData);
        let mut day = Self {
            total: Bucket::decode(serde_json::from_value(field("total")?)?)?,
            ..Self::default()
        };
        for (code, hll, pv) in countries {
            day.countries.insert(code, (Hll::decode(&hll)?, pv));
        }
        let hours: [SavedBucket; 24] = serde_json::from_value(field("hours")?)?;
        for (hour, saved) in day.hours.iter_mut().zip(hours) {
            *hour = Bucket::decode(saved)?;
        }
        for (name, table) in [
            ("paths", &mut day.paths),
            ("referrers", &mut day.referrers),
            ("ips", &mut day.ips),
            ("clients", &mut day.clients),
            ("spiders", &mut day.spiders),
            ("statuses", &mut day.statuses),
        ] {
            for (key, metrics) in serde_json::from_value::<Vec<_>>(field(name)?)? {
                add(table, bounded(key), metrics);
            }
        }
        Ok(day)
    }
}
