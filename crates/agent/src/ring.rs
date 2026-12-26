//! Fixed-size history rings: one file format for several kinds of record. A 64 byte header
//! holds the magic and a little-endian epoch followed by reserved space. Records are
//! little-endian in slot (time / STEP) % CAPACITY, with the time in the first eight bytes and
//! the FNV-1a sum of all the others in bytes 20 to 24. Validate the sum, the time and the slot
//! here and leave the fields to the record. A power loss can lose recent points.
//!
//! RKNAGNT1 is the monitor history. Its presence bits distinguish missing values from zero.
//!
//! Refuse symlinks. Reinitialize on wrong size or magic, never on read error. Write the zeros
//! to detect insufficient space immediately. Serialize writes, rewinds and snapshots with the
//! epoch lock shared with stop. Capture time and file contents together, then filter after
//! unlocking. Advance the epoch before wiping future records so a clock rollback cannot
//! resurrect old data. A read takes the slots of the asked time only, in one or two ranges.

use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rokan_collect::{Point, Summary};

#[cfg_attr(unix, path = "ring/unix.rs")]
#[cfg_attr(windows, path = "ring/windows.rs")]
mod disk;

pub const STEP: u64 = 10;
pub const CAPACITY: u64 = 8640;

const HEADER: u64 = 64;
const CHECK: usize = 20;

pub trait Record: Sized {
    const MAGIC: &'static [u8; 8];
    const STEP: u64;
    const CAPACITY: u64;
    const LENGTH: usize;
    fn at(&self) -> u64;
    fn encode(&self, bytes: &mut [u8]);
    fn decode(bytes: &[u8]) -> Option<Self>;
}

pub struct Ring<R = Point> {
    file: File,
    epoch: Mutex<u64>,
    record: PhantomData<R>,
    #[cfg(test)]
    reads: Mutex<Vec<(u64, usize)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot<R = Point> {
    pub epoch: u64,
    pub points: Vec<R>,
}

impl<R: Record> Ring<R> {
    const SIZE: u64 = HEADER + R::CAPACITY * R::LENGTH as u64;

    pub fn open(path: &Path, now: u64) -> io::Result<Self> {
        let file = disk::open(path)?;
        let mut header = [0; HEADER as usize];
        let sized = file.metadata()?.len() == Self::SIZE;
        if sized {
            disk::read_at(&file, &mut header, 0)?;
        }
        let epoch = if sized && header[..8] == *R::MAGIC {
            u64::from_le_bytes(field(&header, 8))
        } else {
            let mut content = vec![0; Self::SIZE as usize];
            content[..8].copy_from_slice(R::MAGIC);
            content[8..16].copy_from_slice(&now.to_le_bytes());
            file.set_len(0)?;
            disk::write_at(&file, &content, 0)?;
            now
        };
        let ring = Ring {
            file,
            epoch: Mutex::new(epoch),
            record: PhantomData,
            #[cfg(test)]
            reads: Mutex::default(),
        };
        let body = ring.slots(0, R::CAPACITY)?;
        if records::<R>(&body, 0).any(|record| record.at() > now) {
            ring.rewind(now)?;
        }
        Ok(ring)
    }

    pub fn epoch(&self) -> u64 {
        *self.lock()
    }

    pub fn write(&self, record: &R) -> io::Result<()> {
        let _lock = self.lock();
        disk::write_at(&self.file, &encode(record), offset::<R>(slot::<R>(record.at())))
    }

    pub fn holds(&self, at: u64) -> io::Result<bool> {
        let slot = slot::<R>(at);
        let record = {
            let _lock = self.lock();
            self.slots(slot, 1)?
        };
        Ok(decode::<R>(slot, &record).is_some_and(|record| record.at() == at))
    }

    pub fn rewind(&self, now: u64) -> io::Result<()> {
        let mut epoch = self.lock();
        let next = epoch.wrapping_add(1);
        disk::write_at(&self.file, &next.to_le_bytes(), 8)?;
        *epoch = next;
        let mut body = self.slots(0, R::CAPACITY)?;
        for (slot, bytes) in body.chunks_exact_mut(R::LENGTH).enumerate() {
            if decode::<R>(slot as u64, bytes).is_some_and(|record| record.at() > now) {
                bytes.fill(0);
            }
        }
        disk::write_at(&self.file, &body, HEADER)
    }

    pub fn read(&self, after: u64, clock: impl FnOnce() -> u64) -> io::Result<(u64, Snapshot<R>)> {
        let lock = self.lock();
        let (now, epoch) = (clock(), *lock);
        let after = after.clamp(now.saturating_sub(R::STEP * R::CAPACITY), now);
        let count = now / R::STEP - after / R::STEP;
        let first = slot::<R>(after + R::STEP);
        let ahead = count.min(R::CAPACITY - first);
        let bodies = [(first, self.slots(first, ahead)?), (0, self.slots(0, count - ahead)?)];
        drop(lock);
        let points = bodies
            .iter()
            .flat_map(|(first, body)| records::<R>(body, *first))
            .filter(|record| after < record.at() && record.at() <= now)
            .collect();
        Ok((now, Snapshot { epoch, points }))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, u64> {
        self.epoch.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slots(&self, first: u64, count: u64) -> io::Result<Vec<u8>> {
        let mut body = vec![0; count as usize * R::LENGTH];
        #[cfg(test)]
        self.reads.lock().unwrap().push((first, body.len()));
        disk::read_at(&self.file, &mut body, offset::<R>(first))?;
        Ok(body)
    }
}

fn slot<R: Record>(at: u64) -> u64 {
    (at / R::STEP) % R::CAPACITY
}

fn offset<R: Record>(slot: u64) -> u64 {
    HEADER + slot * R::LENGTH as u64
}

fn records<R: Record>(body: &[u8], first: u64) -> impl Iterator<Item = R> + '_ {
    body.chunks_exact(R::LENGTH).zip(first..).filter_map(|(bytes, slot)| decode(slot, bytes))
}

pub(crate) fn field<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    std::array::from_fn(|i| bytes[at + i])
}

fn check(record: &[u8]) -> u32 {
    record[..CHECK]
        .iter()
        .chain(&record[CHECK + 4..])
        .fold(0x811c_9dc5, |hash, &byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

fn encode<R: Record>(record: &R) -> Vec<u8> {
    let mut bytes = vec![0; R::LENGTH];
    bytes[..8].copy_from_slice(&record.at().to_le_bytes());
    record.encode(&mut bytes);
    let check = check(&bytes);
    bytes[CHECK..CHECK + 4].copy_from_slice(&check.to_le_bytes());
    bytes
}

fn decode<R: Record>(index: u64, bytes: &[u8]) -> Option<R> {
    let at = u64::from_le_bytes(field(bytes, 0));
    let valid = u32::from_le_bytes(field(bytes, CHECK)) == check(bytes) && at.is_multiple_of(R::STEP) && slot::<R>(at) == index;
    valid.then(|| R::decode(bytes)).flatten()
}

impl Record for Point {
    const MAGIC: &'static [u8; 8] = b"RKNAGNT1";
    const STEP: u64 = STEP;
    const CAPACITY: u64 = CAPACITY;
    const LENGTH: usize = 56;

    fn at(&self) -> u64 {
        self.at
    }

    fn encode(&self, record: &mut [u8]) {
        let s = &self.summary;
        let mut put = |at: usize, bytes: &[u8]| record[at..at + bytes.len()].copy_from_slice(bytes);
        put(8, &s.cpu.unwrap_or(0).to_le_bytes());
        put(10, &s.memory.unwrap_or(0).to_le_bytes());
        put(12, &s.swap.unwrap_or(0).to_le_bytes());
        let present = [
            s.cpu.is_some(),
            s.memory.is_some(),
            s.swap.is_some(),
            s.load.is_some(),
            s.rx.is_some(),
            s.tx.is_some(),
            s.read.is_some(),
            s.written.is_some(),
        ];
        put(14, &[present.iter().rev().fold(0, |bits, &here| bits << 1 | u8::from(here))]);
        put(16, &s.load.unwrap_or(0).to_le_bytes());
        for (at, value) in [(24, s.rx), (32, s.tx), (40, s.read), (48, s.written)] {
            put(at, &value.unwrap_or(0).to_le_bytes());
        }
    }

    fn decode(record: &[u8]) -> Option<Self> {
        let has = |bit: u8| record[14] & (1 << bit) != 0;
        let share = |bit, offset| has(bit).then(|| u16::from_le_bytes(field(record, offset)));
        let wide = |bit, offset| has(bit).then(|| u64::from_le_bytes(field(record, offset)));
        let summary = Summary {
            cpu: share(0, 8),
            memory: share(1, 10),
            swap: share(2, 12),
            load: has(3).then(|| u32::from_le_bytes(field(record, 16))),
            rx: wide(4, 24),
            tx: wide(5, 32),
            read: wide(6, 40),
            written: wide(7, 48),
        };
        let valid = [summary.cpu, summary.memory, summary.swap]
            .iter()
            .all(|share| share.is_none_or(|share| share <= 1000));
        valid.then_some(Point {
            at: u64::from_le_bytes(field(record, 0)),
            summary,
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::OpenOptions;
    use std::os::unix::fs::{FileExt, MetadataExt};

    use rokan_collect::Summary;

    use super::*;

    type Ring = super::Ring<Point>;

    const RECORD: usize = Point::LENGTH;
    const SIZE: u64 = Ring::SIZE;
    const T: u64 = 1_765_000_000;
    const DAY: u64 = 86_400;

    fn point(at: u64, cpu: u16) -> Point {
        Point {
            at,
            summary: Summary {
                cpu: Some(cpu),
                ..Summary::default()
            },
        }
    }

    fn widest(at: u64) -> Point {
        Point {
            at,
            summary: Summary {
                cpu: Some(1000),
                memory: Some(1000),
                swap: Some(1000),
                load: Some(u32::MAX),
                rx: Some(u64::MAX),
                tx: Some(u64::MAX),
                read: Some(u64::MAX),
                written: Some(u64::MAX),
            },
        }
    }

    fn points(ring: &Ring, after: u64, now: u64) -> Vec<Point> {
        ring.read(after, || now).unwrap().1.points
    }

    fn epoch(ring: &Ring, now: u64) -> u64 {
        ring.read(0, || now).unwrap().1.epoch
    }

    fn offset(at: u64) -> u64 {
        HEADER + (at / STEP) % CAPACITY * RECORD as u64
    }

    fn poke(path: &Path, at: u64, bytes: &[u8]) {
        OpenOptions::new().write(true).open(path).unwrap().write_all_at(bytes, at).unwrap();
    }

    #[test]
    fn a_point_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Ring::open(&dir.path().join("history"), T).unwrap();
        let empty = Point {
            at: T - 20,
            summary: Summary::default(),
        };
        let partial = Point {
            at: T - 10,
            summary: Summary {
                memory: Some(0),
                load: Some(0),
                written: Some(7),
                ..Summary::default()
            },
        };
        for point in [&empty, &partial, &widest(T)] {
            ring.write(point).unwrap();
        }
        assert_eq!(
            ring.read(0, || T + 5).unwrap(),
            (
                T + 5,
                Snapshot {
                    epoch: T,
                    points: vec![empty, partial, widest(T)]
                }
            )
        );
    }

    #[test]
    fn a_slot_is_reused_a_day_later() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Ring::open(&dir.path().join("history"), T).unwrap();
        ring.write(&point(T, 1)).unwrap();
        ring.write(&point(T + DAY, 2)).unwrap();
        assert_eq!(points(&ring, 0, T + DAY), vec![point(T + DAY, 2)]);
        assert!(ring.holds(T + DAY).unwrap());
        assert!(!ring.holds(T).unwrap());
    }

    #[test]
    fn the_last_day_ends_exactly_a_day_back() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Ring::open(&dir.path().join("history"), T).unwrap();
        ring.write(&point(T - DAY, 1)).unwrap();
        ring.write(&point(T - DAY + 10, 2)).unwrap();
        ring.write(&point(T - 10, 3)).unwrap();
        assert_eq!(points(&ring, 0, T), vec![point(T - DAY + 10, 2), point(T - 10, 3)]);
        assert_eq!(points(&ring, 0, T + 9), vec![point(T - DAY + 10, 2), point(T - 10, 3)]);
        assert_eq!(points(&ring, 0, T + 10), vec![point(T - 10, 3)]);
    }

    #[test]
    fn only_points_after_the_asked_time() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Ring::open(&dir.path().join("history"), T).unwrap();
        for (i, at) in [T, T + 10, T + 20, T + 30].into_iter().enumerate() {
            ring.write(&point(at, i as u16)).unwrap();
        }
        assert_eq!(points(&ring, T + 10, T + 25), vec![point(T + 20, 2)]);
        assert_eq!(points(&ring, T + 9, T + 30), vec![point(T + 10, 1), point(T + 20, 2), point(T + 30, 3)]);
        assert_eq!(points(&ring, T + 30, T + 40), vec![]);
    }

    #[test]
    fn a_clock_set_back_wipes_the_future_and_moves_the_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let ring = Ring::open(&path, T).unwrap();
        for (i, at) in [T, T + 10, T + 20].into_iter().enumerate() {
            ring.write(&point(at, i as u16)).unwrap();
        }
        ring.rewind(T + 5).unwrap();
        assert_eq!(epoch(&ring, T + 5), T + 1);
        assert_eq!(ring.epoch(), T + 1);
        assert_eq!(points(&ring, 0, T + 30), vec![point(T, 0)]);
        assert!(!ring.holds(T + 10).unwrap());

        ring.write(&point(T + 30, 3)).unwrap();
        drop(ring);
        let ring = Ring::open(&path, T + 29).unwrap();
        assert_eq!(epoch(&ring, T + 29), T + 2);
        assert_eq!(points(&ring, 0, T + 40), vec![point(T, 0)]);

        drop(ring);
        let ring = Ring::open(&path, T + 29).unwrap();
        assert_eq!(epoch(&ring, T + 29), T + 2);
    }

    #[test]
    fn a_record_with_a_wrong_check_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let ring = Ring::open(&path, T).unwrap();
        ring.write(&widest(T)).unwrap();
        ring.write(&point(T + 10, 500)).unwrap();
        poke(&path, offset(T) + 30, &[0x7f]);
        assert_eq!(points(&ring, 0, T + 10), vec![point(T + 10, 500)]);
        assert!(!ring.holds(T).unwrap());
    }

    #[test]
    fn a_record_in_the_wrong_slot_or_off_the_grid_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let ring = Ring::open(&path, T).unwrap();
        poke(&path, offset(T + 10), &encode(&point(T, 1)));
        poke(&path, offset(T + 20), &encode(&point(T + 25, 2)));
        poke(&path, offset(T + 30), &encode(&point(T + 30, 1001)));
        poke(&path, offset(T + 40), &encode(&point(T + 40, 1000)));
        assert_eq!(points(&ring, 0, T + 100), vec![point(T + 40, 1000)]);
        assert!(!ring.holds(T).unwrap());
        assert!(!ring.holds(T + 25).unwrap());
        assert!(!ring.holds(T + 30).unwrap());
    }

    #[test]
    fn a_foreign_short_or_long_file_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let ring = Ring::open(&path, T).unwrap();
        ring.write(&point(T, 1)).unwrap();
        drop(ring);
        let inode = std::fs::metadata(&path).unwrap().ino();
        let mut good = std::fs::read(&path).unwrap();
        assert_eq!(good.len() as u64, SIZE);

        let mut foreign = good.clone();
        foreign[..8].copy_from_slice(b"RKNAGNT2");
        let short = good[..good.len() - 1].to_vec();
        good.push(0);
        for (i, bytes) in [foreign, short, good].into_iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            let now = T + 100 + i as u64;
            let ring = Ring::open(&path, now).unwrap();
            assert_eq!(ring.read(0, || now).unwrap().1, Snapshot { epoch: now, points: vec![] });
            let written = std::fs::read(&path).unwrap();
            assert_eq!(written.len() as u64, SIZE);
            assert_eq!(&written[..8], b"RKNAGNT1");
            assert_eq!(written[8..16], now.to_le_bytes());
            assert!(written[16..].iter().all(|&b| b == 0));
            assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);
        }
    }

    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("target");
        std::fs::write(&target, b"someone else's bytes").unwrap();
        let path = dir.path().join("history");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(Ring::open(&path, T).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"someone else's bytes");
    }

    #[test]
    fn reopening_keeps_the_points_and_the_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history");
        let ring = Ring::open(&path, T).unwrap();
        ring.write(&point(T, 1)).unwrap();
        ring.write(&widest(T + 10)).unwrap();
        drop(ring);
        let ring = Ring::open(&path, T + 100).unwrap();
        assert_eq!(
            ring.read(0, || T + 100).unwrap().1,
            Snapshot {
                epoch: T,
                points: vec![point(T, 1), widest(T + 10)]
            }
        );
    }

    #[test]
    fn a_record_of_the_first_agents_stays_the_same() {
        let old = "4ac3336900000000f40100000300dd002a0000000127e23f0000000000010000000000000000000007000000000000000000000000000000";
        let point = Point {
            at: T + 10,
            summary: Summary {
                cpu: Some(500),
                memory: None,
                swap: Some(3),
                load: Some(42),
                rx: Some(1 << 40),
                tx: None,
                read: Some(7),
                written: Some(0),
            },
        };
        assert_eq!(hex::encode(encode(&point)), old);
        assert_eq!(decode(slot::<Point>(T + 10), &hex::decode(old).unwrap()), Some(point));
        assert_eq!((offset(T + 10), SIZE), (116_600, 483_904));
    }

    #[test]
    fn a_read_touches_only_the_asked_slots() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Ring::open(&dir.path().join("history"), T).unwrap();
        let newest = T + 5 * STEP;
        let all: Vec<_> = (0..CAPACITY).rev().map(|i| point(newest - i * STEP, (i % 1000) as u16)).collect();
        for point in &all {
            ring.write(point).unwrap();
        }
        let wrap = newest - slot::<Point>(newest) * STEP;
        for (after, now) in [
            (newest - 30, newest),
            (newest - 25, newest + 9),
            (wrap - 25, wrap + 9),
            (wrap - 10, wrap + 40),
            (newest, newest),
            (u64::MAX, newest),
            (0, newest),
            (0, newest + 3 * STEP),
            (0, newest + 2 * DAY),
        ] {
            let expected: Vec<_> = all.iter().filter(|p| after < p.at && p.at <= now && now - p.at < DAY).cloned().collect();
            ring.reads.lock().unwrap().clear();
            assert_eq!(points(&ring, after, now), expected, "{after} {now}");
            let reads = ring.reads.lock().unwrap();
            let slots = reads.iter().map(|read| read.1 / RECORD).sum::<usize>() as u64;
            assert!(
                reads.len() <= 2 && slots <= (now.saturating_sub(after) / STEP + 1).min(CAPACITY),
                "{after} {now}: {reads:?}"
            );
        }
    }
}
