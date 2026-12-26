//! Four equal wall-clock windows. The caller is one worker and reports progress.
//! Workers prepare inputs before the last arrival opens the window. A zero remaining
//! count without a start time releases waiters after cancellation or a failed spawn.
//! Each baseline is the median of five consecutive 750 ms single-thread release samples, in
//! rounds per second.
//! SHA-256 uses scalar operations on a fixed length message, including its padding block.

use std::hint::black_box;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Runner, Stage};

const BASELINE: [f64; 4] = [341817.333333, 7441.333333, 27733.333333, 36174.666667];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CpuScore {
    pub integer: u64,
    pub deflate: u64,
    pub sha256: u64,
    pub matrix: u64,
    pub total: u64,
}

impl CpuScore {
    fn from_rates(rates: [f64; 4]) -> Self {
        let scores: [f64; 4] = std::array::from_fn(|i| rates[i] * 1000.0 / BASELINE[i]);
        let total = scores.iter().product::<f64>().sqrt().sqrt().round() as u64;
        let [integer, deflate, sha256, matrix] = scores.map(|n| n.round() as u64);
        Self {
            integer,
            deflate,
            sha256,
            matrix,
            total,
        }
    }
}

fn sha256(input: &[u8; 16384]) -> [u32; 8] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut state: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut padding = [0; 64];
    padding[0] = 0x80;
    padding[56..].copy_from_slice(&(input.len() as u64 * 8).to_be_bytes());
    for block in input.as_chunks::<64>().0.iter().chain([&padding]) {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let x = w[i - 15];
            let y = w[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(sum1).wrapping_add(choice).wrapping_add(K[i]).wrapping_add(w[i]);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = sum0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            [a, b, c, d, e, f, g, h] = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (word, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(value);
        }
    }
    state
}

#[derive(Clone, Copy, Debug)]
enum Section {
    Integer,
    Deflate,
    Sha256,
    Matrix,
}

const SECTIONS: [Section; 4] = [Section::Integer, Section::Deflate, Section::Sha256, Section::Matrix];

fn rounds(section: Section, begin: impl FnOnce() -> Option<Instant>, duration: Duration, cancel: &AtomicBool, mut progress: impl FnMut(f32)) -> u64 {
    let run = |round: &mut dyn FnMut()| {
        let Some(start) = begin() else { return 0 };
        let mut count = 0;
        while !cancel.load(Ordering::Relaxed) && start.elapsed() < duration {
            round();
            let elapsed = start.elapsed();
            if elapsed > duration {
                break;
            }
            count += 1;
            progress(elapsed.div_duration_f32(duration));
        }
        count
    };
    match section {
        Section::Integer => {
            let mut words = [0u64; 2048];
            let mut x = 0x9e3779b97f4a7c15u64;
            run(&mut || {
                for word in &mut words {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    *word = word.wrapping_add(x).wrapping_mul(0xd6e8feb86659fd93).rotate_left(23);
                }
                black_box(&words);
            })
        }
        Section::Deflate => {
            let data: [u8; 65536] = std::array::from_fn(|i| ((i % 251) ^ (i / 1024)) as u8);
            run(&mut || {
                let compressed = miniz_oxide::deflate::compress_to_vec(black_box(&data), 6);
                black_box(miniz_oxide::inflate::decompress_to_vec(&compressed).unwrap());
            })
        }
        Section::Sha256 => {
            let data = std::array::from_fn(|i| i as u8);
            run(&mut || {
                black_box(sha256(black_box(&data)));
            })
        }
        Section::Matrix => {
            let matrix: [[f64; 64]; 64] = std::array::from_fn(|i| std::array::from_fn(|j| (i * 64 + j) as f64 / 4096.0));
            run(&mut || {
                let a = black_box(&matrix);
                let b = black_box(&matrix);
                let mut out = [[0.0; 64]; 64];
                for i in 0..64 {
                    for k in 0..64 {
                        for j in 0..64 {
                            out[i][j] += a[i][k] * b[k][j];
                        }
                    }
                }
                black_box(&out);
            })
        }
    }
}

fn rate(section: Section, cancel: &AtomicBool, duration: Duration, threads: u32, progress: impl FnMut(f32)) -> Option<f64> {
    let gate = Mutex::new((threads, None));
    let ready = Condvar::new();
    let begin = || {
        let mut state = gate.lock().unwrap();
        if state.0 == 0 {
            return None;
        }
        state.0 -= 1;
        if state.0 == 0 || cancel.load(Ordering::Relaxed) {
            state.0 = 0;
            state.1 = (!cancel.load(Ordering::Relaxed)).then(Instant::now);
            ready.notify_all();
        }
        ready.wait_while(state, |s| s.0 != 0).unwrap().1
    };
    let total = thread::scope(|scope| {
        let mut workers = Vec::new();
        workers.try_reserve_exact(threads.saturating_sub(1) as usize).ok()?;
        for _ in 1..threads {
            let worker = if cancel.load(Ordering::Relaxed) {
                None
            } else {
                thread::Builder::new()
                    .spawn_scoped(scope, || rounds(section, begin, duration, cancel, |_| {}))
                    .ok()
            };
            let Some(worker) = worker else {
                gate.lock().unwrap().0 = 0;
                ready.notify_all();
                return None;
            };
            workers.push(worker);
        }
        let own = rounds(section, begin, duration, cancel, progress);
        workers.into_iter().try_fold(own, |sum, worker| Some(sum + worker.join().ok()?))
    })?;
    Some(total as f64 / duration.as_secs_f64())
}

pub(super) fn measure(runner: &mut Runner, stage: Stage, duration: Duration, threads: u32) -> Option<CpuScore> {
    runner.report(stage, 0.0);
    let mut rates = [0.0; 4];
    for (i, section) in SECTIONS.into_iter().enumerate() {
        rates[i] = rate(section, runner.cancel, duration / 4, threads, |fraction| {
            runner.report(stage, (i as f32 + fraction) / 4.0)
        })?;
        if runner.cancelled() {
            return None;
        }
    }
    runner.report(stage, 1.0);
    Some(CpuScore::from_rates(rates))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_windows_never_count_a_round() {
        let start = Instant::now() - Duration::from_secs(1);
        for section in SECTIONS {
            assert_eq!(rounds(section, || Some(start), Duration::from_millis(1), &AtomicBool::new(false), |_| {}), 0);
        }
    }

    #[test]
    fn normalized_sections_and_geometric_mean() {
        let [i, d, s, m] = BASELINE;
        let score = CpuScore::from_rates([i / 2.0, d, s * 2.0, m * 4.0]);
        assert_eq!(
            [score.integer, score.deflate, score.sha256, score.matrix, score.total],
            [500, 1000, 2000, 4000, 1414]
        );
        assert_eq!(CpuScore::from_rates(BASELINE).total, 1000);
        let first = CpuScore::from_rates([327996.000000, 7492.000000, 27561.333333, 36193.333333]);
        assert_eq!(
            [first.integer, first.deflate, first.sha256, first.matrix, first.total],
            [960, 1007, 994, 1001, 990]
        );
    }

    #[test]
    fn software_sha256_hashes_all_16_kib() {
        let digest = sha256(&std::array::from_fn(|i| i as u8));
        let hex = digest.iter().map(|x| format!("{x:08x}")).collect::<String>();
        assert_eq!(hex, "a1f259d4365ed4320c377ce26f5c8c56dcdc9a89e7b641bfd8eabfbbeac86654");
    }
}
