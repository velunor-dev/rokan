//! Only remove the file created by this run and a directory we created ourselves.
//! shortcut: cancellation and progress are cooperative between I/O calls, a hard deadline
//! on stalled filesystems would require interruptible I/O.

#[cfg(unix)]
use unix as platform;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
use windows as platform;
#[cfg(windows)]
mod windows;

pub use platform::clean;
use platform::transfer;
use std::fs::File;
use std::path::Path;
use std::time::Instant;

use crate::{Disk, Runner, Scale, Skip, Stage};

const BLOCK: usize = 4096;
const CHUNK: usize = 256 << 10;
const PREFIX: &str = ".rokan-bench-";

#[repr(align(4096))]
struct Buffer([u8; CHUNK]);

fn check_space(free: u64, disk_bytes: u64) -> Result<(), Skip> {
    if free / 2 < disk_bytes { Err(Skip::NoSpace) } else { Ok(()) }
}

fn sequential(runner: &mut Runner, stage: Stage, file: &File, buffer: &mut [u8], size: u64) -> Result<f64, Skip> {
    let write = stage == Stage::DiskWrite;
    runner.report(stage, 0.0);
    let start = Instant::now();
    let mut offset = 0;
    while offset < size {
        if runner.cancelled() {
            return Ok(0.0);
        }
        let len = (size - offset).min(buffer.len() as u64) as usize;
        transfer(file, &mut buffer[..len], offset, write)?;
        offset += len as u64;
        if offset < size {
            runner.report(stage, offset as f32 / size as f32);
        }
    }
    if write && !runner.cancelled() {
        platform::sync(file)?;
    }
    let elapsed = start.elapsed();
    runner.report(stage, 1.0);
    Ok(size as f64 / elapsed.as_secs_f64() / 1e6)
}

pub(super) fn measure(runner: &mut Runner, dir: &Path, scale: &Scale) -> Result<Disk, Skip> {
    if scale.disk_bytes < BLOCK as u64 {
        return Ok(Disk::NotRun);
    }
    platform::with_file(dir, scale.disk_bytes, |file| measure_file(runner, file, scale))
}

fn measure_file(runner: &mut Runner, file: &File, scale: &Scale) -> Result<Disk, Skip> {
    let mut buffers = Vec::new();
    buffers.try_reserve_exact(1).map_err(|_| Skip::Unwritable)?;
    buffers.push(Buffer([0; CHUNK]));
    let buffer = &mut buffers[0];
    let mut seed = 0x9e3779b97f4a7c15u64;
    for bytes in buffer.0.as_chunks_mut::<8>().0 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        *bytes = seed.to_ne_bytes();
    }
    let size = scale.disk_bytes;
    let write_mbps = sequential(runner, Stage::DiskWrite, file, &mut buffer.0, size)?;
    if runner.cancelled() {
        return Ok(Disk::NotRun);
    }
    let read_mbps = sequential(runner, Stage::DiskRead, file, &mut buffer.0, size)?;
    if runner.cancelled() {
        return Ok(Disk::NotRun);
    }
    runner.report(Stage::DiskRandom, 0.0);
    let start = Instant::now();
    let blocks = size / BLOCK as u64;
    let mut reads = 0u64;
    loop {
        if runner.cancelled() {
            return Ok(Disk::NotRun);
        }
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let offset = (seed >> 32) % blocks * BLOCK as u64;
        transfer(file, &mut buffer.0[..BLOCK], offset, false)?;
        reads += 1;
        let elapsed = start.elapsed();
        if elapsed >= scale.random {
            let random_iops = reads as f64 / elapsed.as_secs_f64();
            runner.report(Stage::DiskRandom, 1.0);
            return Ok(Disk::Measured {
                write_mbps,
                read_mbps,
                random_iops,
            });
        }
        runner.report(Stage::DiskRandom, elapsed.div_duration_f32(scale.random));
    }
}
