//! The disk worker takes the pending maps in one swap. Keep only unpublished
//! deltas for retries. Rename commits a delta. The valid site name settings.json
//! uses a leading dot on disk to avoid colliding with the settings file.
use super::super::files;
use super::*;
use std::io::Write;

#[derive(Default)]
pub(super) struct Disk {
    pub retry: Pending,
    cleaned: Option<String>,
}

impl Pending {
    pub fn remove(&mut self, name: &str) {
        self.days.retain(|(site, _), _| site != name);
        self.errors.remove(name);
    }
    fn append(&mut self, other: Pending) {
        for (key, day) in other.days {
            match self.days.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut e) => e.get_mut().merge(day),
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(day);
                }
            }
        }
        for (site, errors) in other.errors {
            merge_errors(self.errors.entry(site).or_default(), errors);
        }
        for (day, n) in other.dropped {
            *self.dropped.entry(day).or_default() += n;
        }
    }
}
fn merge_errors(rows: &mut Vec<StatsError>, other: Vec<StatsError>) {
    rows.extend(other);
    rows.sort_by_key(|r| std::cmp::Reverse(r.at_ms));
    rows.truncate(500);
}
pub(super) fn site_dir(root: &Path, name: &str) -> PathBuf {
    root.join(if name == "settings.json" { ".settings.json" } else { name })
}
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
pub(super) fn settings(root: &Path) -> io::Result<StatsSettings> {
    let Some(bytes) = read(&root.join("settings.json"))? else {
        return Ok(StatsSettings { retention_days: 30 });
    };
    let s: StatsSettings = serde_json::from_slice(&bytes)?;
    if !(1..=365).contains(&s.retention_days) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(s)
}
fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(tmp, path)
}
pub(super) fn read_day(path: &Path) -> io::Result<Day> {
    match read(path)? {
        Some(bytes) => Day::decode(&bytes),
        None => Ok(Day::default()),
    }
}
fn read_errors(path: &Path) -> io::Result<Vec<StatsError>> {
    read(path)?
        .unwrap_or_default()
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| Ok(serde_json::from_slice(line)?))
        .collect()
}
fn drops(path: &Path) -> io::Result<u64> {
    match read(path)? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(0),
    }
}
fn entries(dir: &Path) -> io::Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    match fs::read_dir(dir) {
        Ok(it) => Ok(Some(it).into_iter().flatten()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None.into_iter().flatten()),
        Err(e) => Err(e),
    }
}
fn days(dir: &Path) -> io::Result<Vec<String>> {
    let mut dates = Vec::new();
    for entry in entries(dir)? {
        let name = entry?.file_name();
        if let Some(s) = name.to_str().and_then(|n| n.strip_suffix(".json"))
            && s.len() == 10
            && s.bytes()
                .enumerate()
                .all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
        {
            dates.push(s.to_owned());
        }
    }
    Ok(dates)
}
fn cleanup(root: &Path, cut: &str) -> io::Result<()> {
    for entry in entries(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || entry.file_name().to_string_lossy().starts_with(".deleted-") {
            continue;
        }
        let dir = entry.path();
        for day in days(&dir)? {
            if day.as_str() < cut {
                fs::remove_file(dir.join(format!("{day}.json")))?;
            }
        }
        let path = dir.join("errors.jsonl");
        let mut rows = read_errors(&path)?;
        let len = rows.len();
        rows.retain(|r| label(&local(r.at_ms / 1000)).as_str() >= cut);
        if rows.len() != len {
            write_errors(&path, &rows)?;
        }
    }
    Ok(())
}
fn write_errors(path: &Path, rows: &[StatsError]) -> io::Result<()> {
    let mut bytes = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut bytes, row)?;
        bytes.push(b'\n');
    }
    publish(path, &bytes)
}
fn persist<K, V>(map: &mut HashMap<K, V>, write: impl Fn(&K, &V) -> io::Result<()>, result: &mut io::Result<()>) {
    map.retain(|k, v| match write(k, v) {
        Ok(()) => false,
        Err(e) => {
            *result = Err(e);
            true
        }
    });
}
impl State {
    pub(super) fn save(&self, root: &Path, s: StatsSettings) -> Result<(), ManageError> {
        if !(1..=365).contains(&s.retention_days) {
            return Err(ManageError::Invalid);
        }
        let mut disk = lock(&self.io);
        fs::create_dir_all(root).map_err(file_error)?;
        files::write_mode(
            &root.join("settings.json"),
            &serde_json::to_vec(&s).map_err(|_| ManageError::Invalid)?,
            0o600,
            None,
        )
        .map_err(file_error)?;
        *lock(&self.retention) = Some(s.retention_days);
        disk.cleaned = None;
        Ok(())
    }
    fn snapshot(&self) -> std::sync::MutexGuard<'_, Disk> {
        let mut disk = lock(&self.io);
        let batch = std::mem::take(&mut *lock(&self.pending));
        disk.retry.append(batch);
        disk
    }
    pub(super) fn flush(&self, root: &Path, now: i64) -> io::Result<()> {
        let mut disk = self.snapshot();
        let cut = date(now, i32::from(self.retention()) - 1);
        let mut result = Ok(());
        if disk.cleaned.as_ref() != Some(&cut) {
            match cleanup(root, &cut) {
                Ok(()) => disk.cleaned = Some(cut.clone()),
                Err(e) => result = Err(e),
            }
        }
        let pending = &mut disk.retry;
        lock(&self.keys).retain(|(_, day), _| day >= &cut);
        pending.days.retain(|(_, day), _| day >= &cut);
        pending.dropped.retain(|day, _| day >= &cut);
        persist(
            &mut pending.days,
            |(site, day), delta| {
                let path = site_dir(root, site).join(format!("{day}.json"));
                let mut data = read_day(&path)?;
                data.merge(delta.clone());
                publish(&path, &data.encode()?)
            },
            &mut result,
        );
        persist(
            &mut pending.errors,
            |site, delta| {
                let path = site_dir(root, site).join("errors.jsonl");
                let mut rows = read_errors(&path)?;
                merge_errors(&mut rows, delta.clone());
                rows.retain(|r| label(&local(r.at_ms / 1000)) >= cut);
                write_errors(&path, &rows)
            },
            &mut result,
        );
        persist(
            &mut pending.dropped,
            |day, n| {
                let path = root.join(".dropped").join(format!("{day}.json"));
                publish(&path, (drops(&path)? + n).to_string().as_bytes())
            },
            &mut result,
        );
        result
    }
    fn names(&self, site: Option<&str>) -> Result<Vec<String>, ManageError> {
        let sites = lock(&self.sites);
        match site {
            Some(name) if !valid_name(name) => Err(ManageError::Invalid),
            Some(name) if !sites.contains_key(name) => Err(ManageError::NotFound),
            Some(name) => Ok(vec![name.into()]),
            None => Ok(sites.keys().cloned().collect()),
        }
    }
    pub(super) fn errors(&self, root: &Path, site: Option<&str>, limit: u32) -> Result<Vec<StatsError>, ManageError> {
        let disk = self.snapshot();
        let mut rows = vec![];
        for name in self.names(site)? {
            merge_errors(&mut rows, read_errors(&site_dir(root, &name).join("errors.jsonl")).map_err(file_error)?);
            if let Some(delta) = disk.retry.errors.get(&name) {
                merge_errors(&mut rows, delta.clone());
            }
        }
        rows.truncate(limit as usize);
        Ok(rows)
    }
    pub(super) fn query(&self, root: &Path, site: Option<&str>, range: StatsRange, now: i64) -> Result<SiteStats, ManageError> {
        let (first, last) = match range {
            StatsRange::Today => (0, 0),
            StatsRange::Yesterday => (1, 1),
            StatsRange::Last7 => (6, 0),
            StatsRange::Last30 => (29, 0),
        };
        let disk = self.snapshot();
        let names = self.names(site)?;
        let pending = &disk.retry;
        let mut earliest = None;
        for name in &names {
            let stored = days(&site_dir(root, name)).map_err(file_error)?;
            let live = pending.days.keys().filter(|(s, _)| s == name).map(|(_, d)| d.clone());
            earliest = stored.into_iter().chain(live).chain(earliest).min();
        }
        let mut all = Day::default();
        let mut series = Vec::new();
        let mut dropped = 0;
        for ago in (last..=first).rev() {
            let day = date(now, ago);
            let file = format!("{day}.json");
            dropped += drops(&root.join(".dropped").join(&file)).map_err(file_error)? + pending.dropped.get(&day).copied().unwrap_or(0);
            let mut total = aggregate::Bucket::default();
            for name in &names {
                let mut data = read_day(&site_dir(root, name).join(&file)).map_err(file_error)?;
                if let Some(delta) = pending.days.get(&(name.clone(), day.clone())) {
                    data.merge(delta.clone());
                }
                total.merge(&data.total);
                all.merge(data);
            }
            if first == last {
                series = all.hours.iter().enumerate().map(|(h, b)| b.point(format!("{h:02}"))).collect();
            } else {
                series.push(total.point(day));
            }
        }
        drop(disk);
        let mut report = all.report(date(now, first), date(now, last), series, dropped, earliest);
        report.geo = self.geo.status();
        Ok(report)
    }
}
