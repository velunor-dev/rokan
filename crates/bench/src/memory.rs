//! Copy in chunks to keep cancellation responsive even on slow hosts. Count each byte once.

use std::hint::black_box;
use std::time::{Duration, Instant};

use crate::{Runner, Stage};

const SIZE: usize = 64 << 20;
const CHUNK: usize = 4 << 20;

pub(super) fn measure(runner: &mut Runner, duration: Duration) -> Option<f64> {
    runner.report(Stage::Memory, 0.0);
    let buffer = || {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(SIZE).ok()?;
        bytes.resize(SIZE, 0u8);
        Some(bytes)
    };
    let mut source = buffer()?;
    let mut target = buffer()?;
    for chunk in source.chunks_mut(CHUNK) {
        if runner.cancelled() {
            return None;
        }
        chunk.fill(0xa5);
    }
    let start = Instant::now();
    let mut bytes = 0u64;
    loop {
        for (from, to) in source.chunks(CHUNK).zip(target.chunks_mut(CHUNK)) {
            if runner.cancelled() {
                return None;
            }
            to.copy_from_slice(from);
            black_box(&*to);
            bytes += to.len() as u64;
            let elapsed = start.elapsed();
            if elapsed >= duration {
                runner.report(Stage::Memory, 1.0);
                return Some(bytes as f64 / elapsed.as_secs_f64() / 1e9);
            }
            runner.report(Stage::Memory, elapsed.div_duration_f32(duration));
        }
        std::mem::swap(&mut source, &mut target);
    }
}
