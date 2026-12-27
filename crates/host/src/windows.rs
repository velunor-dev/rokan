//! Use native counters because sysinfo reports CPU percentages and whole-second process
//! starts against a boot estimate that can shift by a second. Target needs milliseconds
//! relative to the same boot FILETIME. Windows has no general graceful process signal,
//! so both Term and Kill use TerminateProcess after checking the open process handle.
//! The SDK reserves the first 48 bytes of time-of-day data and three process time fields.
//! winternl.h places BootTime first and CreateTime, UserTime and KernelTime after three
//! reserved LARGE_INTEGERs. Reserved2 is the parent PID. FilterInterface is bit 1 of
//! the netioapi.h interface flags.
//! GetSystemTimes and the plain NtQuerySystemInformation cover only the processor group of the calling thread, which has at
//! most 64 processors. NtQuerySystemInformationEx takes the number of a group and answers for its active processors.
//! winternl.h does not declare it. Processors are numbered through all groups.
//! A stuck disk driver keeps DeviceIoControl waiting, and a domain controller out of reach LookupAccountSidW. Both have a
//! limit (limited.rs), as have the graphics cards (gpu.rs), and a reading or a list goes out without what is missing. A
//! name that was not found is asked for again after a while only: LookupAccountSidW says the same of an account that does
//! not exist and of a network timeout.
//! Accounts whose SID begins with 21 after the authority, those of a computer or a domain, come last, so that the
//! built-in ones do not wait for a domain controller.
//! shortcut: a renamed account keeps its old name until the program restarts, ask again after a while if that matters.
//! Ending a process Windows cannot run without stops the computer. An account with the rights to do so gets the
//! same refusal as one without, also when Windows does not say whether the process is one of them.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rokan_collect::{Cpu, CpuTimes, Virtualization};

use crate::Limited;

mod gpu;

const ASK_AGAIN: Duration = Duration::from_secs(600);
const NAMES_KEPT: usize = 256;

struct Accounts<K> {
    names: Arc<Mutex<Names<K>>>,
    lookup: Arc<Limited<()>>,
}

struct Names<K> {
    known: HashMap<K, (Option<String>, Instant)>,
    wanted: Vec<K>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<K: Clone + Eq + Hash + Send + 'static> Accounts<K> {
    fn new(find: impl Fn(&K) -> Option<String> + Send + Sync + 'static) -> Self {
        let names = Arc::new(Mutex::new(Names {
            known: HashMap::new(),
            wanted: Vec::new(),
        }));
        let shared = names.clone();
        let lookup = Limited::new(move || {
            loop {
                let Some(key) = lock(&shared).wanted.first().cloned() else { return };
                let name = find(&key);
                let mut names = lock(&shared);
                names.wanted.retain(|wanted| *wanted != key);
                names.known.insert(key, (name, Instant::now()));
            }
        });
        Self { names, lookup }
    }

    fn names(&self, keys: &[K], limit: Duration) -> Vec<Option<String>> {
        let mut names = lock(&self.names);
        if names.known.len() > NAMES_KEPT {
            names.known.retain(|key, _| keys.contains(key));
        }
        let settled = |(name, at): &(Option<String>, Instant)| name.is_some() || at.elapsed() < ASK_AGAIN;
        let missing: Vec<_> = keys.iter().filter(|key| !names.known.get(key).is_some_and(settled)).cloned().collect();
        if !missing.is_empty() {
            names.wanted = missing;
            drop(names);
            let _ = self.lookup.ask(limit);
            names = lock(&self.names);
        }
        keys.iter().map(|key| names.known.get(key).and_then(|(name, _)| name.clone())).collect()
    }
}

fn cpu_times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
    CpuTimes { idle, total: kernel + user }
}

fn all_groups(groups: Vec<Vec<CpuTimes>>) -> Option<Cpu> {
    let cores: Vec<_> = (0..).zip(groups.into_iter().flatten()).collect();
    let sum = |part: fn(&CpuTimes) -> u64| cores.iter().map(|(_, times)| part(times)).sum();
    let all = CpuTimes {
        idle: sum(|times| times.idle),
        total: sum(|times| times.total),
    };
    (!cores.is_empty()).then_some(Cpu { all, cores })
}

fn name(installation: &str, product: &str, release: &str, build: u32) -> String {
    if !matches!(installation, "" | "Client") && !product.is_empty() {
        return product.to_owned();
    }
    let generation = if build >= 22000 || product.contains("11") { 11 } else { 10 };
    format!("Windows {generation} {release}").trim_end().to_owned()
}

fn filetime_unix_secs(ft: u64) -> u64 {
    ft.saturating_sub(116_444_736_000_000_000) / 10_000_000
}

fn started_ms(create: u64, boot: u64) -> Option<u64> {
    Some(create.checked_sub(boot)? / 10_000)
}

fn virtualization(manufacturer: &str, product: &str) -> Virtualization {
    let maker = manufacturer.to_ascii_lowercase();
    let model = product.to_ascii_lowercase();
    if maker.contains("vmware") || model.contains("vmware") {
        Virtualization::VMware
    } else if maker.contains("qemu") || model.contains("kvm") || maker == "kvm" {
        Virtualization::Kvm
    } else if maker.contains("microsoft") && model == "virtual machine" {
        Virtualization::HyperV
    } else if maker.contains("xen") || model.contains("xen") {
        Virtualization::Xen
    } else if maker.is_empty() && model.is_empty() {
        Virtualization::Unknown
    } else {
        Virtualization::Physical
    }
}

fn listed_interface(flags: u8, kind: u32) -> bool {
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    flags & 2 == 0 && kind != IF_TYPE_SOFTWARE_LOOPBACK
}

const DRIVE_LIMIT: usize = 32;

fn present_drives<T>(read: impl FnMut(usize) -> Option<T>) -> Vec<T> {
    (0..DRIVE_LIMIT).filter_map(read).collect()
}

fn listed_drive(kind: u32, has_media: bool) -> bool {
    has_media && matches!(kind, 2..=4 | 6)
}

#[cfg(windows)]
pub(super) mod native {
    use super::*;
    use rokan_collect::{Disk, Filesystem, Gpu, Info, InfoDisk, Interface, Listing, Memory, Process, Reading, Signal, Signalled, System, Target};
    use rokan_winsec::{Sid, process_sid};
    use std::ffi::c_void;
    use std::mem::{size_of, size_of_val, zeroed};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::{null, null_mut};
    use std::sync::LazyLock;
    use windows_sys::Wdk::System::SystemInformation::*;
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, LookupAccountSidW};
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::*;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::System::SystemInformation::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::System::WindowsProgramming::{SYSTEM_PROCESS_INFORMATION, SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION};
    use windows_sys::core::{PCWSTR, w};

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtQuerySystemInformationEx(
            class: SYSTEM_INFORMATION_CLASS,
            input: *const c_void,
            input_len: u32,
            output: *mut c_void,
            output_len: u32,
            used: *mut u32,
        ) -> NTSTATUS;
    }

    pub(super) fn text(buf: &[u16]) -> String {
        String::from_utf16_lossy(buf.split(|&c| c == 0).next().unwrap_or_default())
    }

    fn ticks(ft: FILETIME) -> u64 {
        (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
    }

    fn boot() -> Option<u64> {
        let mut data = [0u64; 6];
        let status = unsafe { NtQuerySystemInformation(SystemTimeOfDayInformation, data.as_mut_ptr().cast(), size_of_val(&data) as u32, null_mut()) };
        (status >= 0 && data[0] != 0).then_some(data[0])
    }

    fn logical() -> u32 {
        unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }
    }

    fn group(number: u16) -> Option<Vec<CpuTimes>> {
        let mut data = [unsafe { zeroed::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>() }; 64];
        let mut len = 0;
        let status = unsafe {
            NtQuerySystemInformationEx(
                SystemProcessorPerformanceInformation,
                (&raw const number).cast(),
                size_of_val(&number) as u32,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut len,
            )
        };
        let count = len as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        let times = |c: &SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION| cpu_times(c.IdleTime as u64, c.KernelTime as u64, c.UserTime as u64);
        (status >= 0).then(|| data.iter().take(count).map(times).collect())
    }

    fn cpu() -> Option<Cpu> {
        all_groups((0..unsafe { GetActiveProcessorGroupCount() }).map(group).collect::<Option<_>>()?)
    }

    fn memory() -> Option<Memory> {
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..unsafe { zeroed() }
        };
        (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then(|| Memory {
            total: m.ullTotalPhys,
            available: m.ullAvailPhys,
            swap_total: m.ullTotalPageFile.saturating_sub(m.ullTotalPhys),
            swap_free: m.ullAvailPageFile.saturating_sub(m.ullAvailPhys),
        })
    }

    fn interfaces() -> Option<Vec<Interface>> {
        let mut table = null_mut();
        unsafe {
            if GetIfTable2Ex(MibIfTableNormal, &mut table) != 0 {
                return None;
            }
            let rows = std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IF_ROW2>(), (*table).NumEntries as usize);
            let net = rows
                .iter()
                .filter(|r| listed_interface(r.InterfaceAndOperStatusFlags._bitfield, r.Type))
                .map(|r| Interface {
                    name: text(&r.Alias),
                    received: r.InOctets,
                    sent: r.OutOctets,
                })
                .collect();
            FreeMibTable(table.cast());
            Some(net)
        }
    }

    fn drives<T>(access: u32, read: impl Fn(HANDLE, String) -> Option<T>) -> Vec<T> {
        present_drives(|i| {
            static PATHS: LazyLock<[Vec<u16>; DRIVE_LIMIT]> =
                LazyLock::new(|| std::array::from_fn(|i| format!(r"\\.\PhysicalDrive{i}").encode_utf16().chain([0]).collect()));
            let path = &PATHS[i];
            let open = |flags| unsafe { CreateFileW(path.as_ptr(), flags, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
            let mut handle = open(access);
            if handle == INVALID_HANDLE_VALUE && access != 0 {
                handle = open(0);
            }
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let disk = unsafe { OwnedHandle::from_raw_handle(handle) };
            read(disk.as_raw_handle(), format!("PhysicalDrive{i}"))
        })
    }

    fn ioctl(handle: HANDLE, code: u32, property: Option<STORAGE_PROPERTY_ID>, output: &mut [u8]) -> Option<usize> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: property.unwrap_or_default(),
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let (input, len) = if property.is_some() {
            ((&raw const query).cast(), size_of_val(&query) as u32)
        } else {
            (null(), 0)
        };
        let mut used = 0;
        let ok = unsafe { DeviceIoControl(handle, code, input, len, output.as_mut_ptr().cast(), output.len() as u32, &mut used, null_mut()) };
        (ok != 0).then_some(used as usize)
    }

    fn disk_io(handle: HANDLE, name: String) -> Option<Disk> {
        let mut data = [0u8; size_of::<DISK_PERFORMANCE>()];
        if ioctl(handle, IOCTL_DISK_PERFORMANCE, None, &mut data)? < data.len() {
            return None;
        }
        let perf = unsafe { data.as_ptr().cast::<DISK_PERFORMANCE>().read_unaligned() };
        Some(Disk {
            name,
            read: perf.BytesRead as u64,
            written: perf.BytesWritten as u64,
        })
    }

    fn disk_info(handle: HANDLE, name: String) -> Option<InfoDisk> {
        let mut buf = [0u8; 4096];
        let size = ioctl(handle, IOCTL_DISK_GET_LENGTH_INFO, None, &mut buf)
            .filter(|&len| len >= size_of::<GET_LENGTH_INFORMATION>())
            .map_or(0, |_| unsafe { buf.as_ptr().cast::<GET_LENGTH_INFORMATION>().read_unaligned().Length as u64 });
        let model = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(StorageDeviceProperty), &mut buf).and_then(|len| {
            if len < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
                return None;
            }
            let offset = unsafe { buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned().ProductIdOffset as usize };
            if offset == 0 {
                return None;
            }
            let bytes = buf.get(offset..len)?.split(|&b| b == 0).next()?;
            let product = std::str::from_utf8(bytes).ok()?.trim();
            (!product.is_empty()).then(|| product.to_owned())
        });
        let ssd = ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(StorageDeviceSeekPenaltyProperty), &mut buf)
            .filter(|&len| len >= size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>())
            .map(|_| unsafe { buf.as_ptr().cast::<DEVICE_SEEK_PENALTY_DESCRIPTOR>().read_unaligned().IncursSeekPenalty == 0 });
        Some(InfoDisk { name, model, size, ssd })
    }

    const IO_LIMIT: Duration = Duration::from_secs(2);
    const DISKS_LIMIT: Duration = Duration::from_secs(5);
    const NAMES_LIMIT: Duration = Duration::from_secs(3);

    static IO: LazyLock<Arc<Limited<Vec<Disk>>>> = LazyLock::new(|| Limited::new(|| drives(0, disk_io)));
    static DISKS: LazyLock<Arc<Limited<Vec<InfoDisk>>>> = LazyLock::new(|| Limited::new(|| drives(GENERIC_READ, disk_info)));
    static GPUS: LazyLock<Arc<Limited<Vec<Gpu>>>> = LazyLock::new(|| Limited::new(gpu::native::cards));
    static ACCOUNTS: LazyLock<Accounts<Sid>> = LazyLock::new(|| Accounts::new(account));

    pub fn reading() -> Reading {
        Reading {
            cpu: cpu(),
            memory: memory(),
            uptime: Some(unsafe { GetTickCount64() } / 10),
            net: interfaces(),
            io: IO.ask(IO_LIMIT).ok(),
            load: None,
            gpu: GPUS.ask(IO_LIMIT).ok().filter(|cards| !cards.is_empty()),
        }
    }

    pub fn filesystems() -> Vec<Filesystem> {
        let mut roots = [0u16; 26 * 4 + 1];
        let len = unsafe { GetLogicalDriveStringsW(roots.len() as u32, roots.as_mut_ptr()) } as usize;
        let Some(roots) = roots.get(..len) else { return Vec::new() };
        let mut old = 0;
        let changed = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old) } != 0;
        let result = roots
            .split_inclusive(|&c| c == 0)
            .filter_map(|root| {
                let path = root.as_ptr();
                let kind = unsafe { GetDriveTypeW(path) };
                let (mut available, mut total, mut free) = (0, 0, 0);
                if !listed_drive(kind, true) || unsafe { GetDiskFreeSpaceExW(path, &mut available, &mut total, &mut free) } == 0 || total == 0 {
                    return None;
                }
                let mut label = [0u16; 261];
                let ok = unsafe { GetVolumeInformationW(path, label.as_mut_ptr(), label.len() as u32, null_mut(), null_mut(), null_mut(), null_mut(), 0) };
                let display_name = (ok != 0 && label[0] != 0).then(|| text(&label));
                Some(Filesystem {
                    path: text(root),
                    display_name,
                    total,
                    used: total.saturating_sub(free),
                    available,
                })
            })
            .collect();
        if changed {
            unsafe {
                SetThreadErrorMode(old, null_mut());
            }
        }
        result
    }

    fn unicode(value: UNICODE_STRING, data: &[u64]) -> Option<String> {
        let offset = (value.Buffer as usize).checked_sub(data.as_ptr() as usize)?;
        let len = value.Length as usize;
        if len == 0 || !len.is_multiple_of(2) || !offset.is_multiple_of(2) || offset.checked_add(len)? > size_of_val(data) {
            return None;
        }
        let words = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u16>().add(offset / 2), len / 2) };
        Some(String::from_utf16_lossy(words))
    }

    fn process_data() -> Option<Vec<u64>> {
        let mut data = vec![0u64; 128 * 1024];
        loop {
            let mut len = 0;
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    data.as_mut_ptr().cast(),
                    size_of_val(&data[..]).try_into().ok()?,
                    &mut len,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                data.resize((len as usize).div_ceil(8) + 8192, 0);
            } else if status < 0 {
                return None;
            } else {
                data.truncate((len as usize).div_ceil(8));
                return Some(data);
            }
        }
    }

    fn command(handle: HANDLE, buf: &mut [u64]) -> Option<String> {
        let mut len = 0;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessCommandLineInformation,
                buf.as_mut_ptr().cast(),
                size_of_val(buf) as u32,
                &mut len,
            )
        };
        if status < 0 || (len as usize) < size_of::<UNICODE_STRING>() {
            return None;
        }
        unicode(unsafe { *buf.as_ptr().cast::<UNICODE_STRING>() }, buf.get(..(len as usize).div_ceil(8))?)
    }

    fn parts(sid: &Sid) -> &[u32] {
        let sid = sid.as_psid();
        unsafe { std::slice::from_raw_parts(GetSidSubAuthority(sid, 0), usize::from(*GetSidSubAuthorityCount(sid))) }
    }

    fn account(sid: &Sid) -> Option<String> {
        let mut name = [0u16; 257];
        let mut domain = [0u16; 257];
        let mut kind = 0;
        let found = unsafe {
            LookupAccountSidW(
                null(),
                sid.as_psid(),
                name.as_mut_ptr(),
                &mut (name.len() as u32),
                domain.as_mut_ptr(),
                &mut (domain.len() as u32),
                &mut kind,
            )
        };
        (found != 0).then(|| text(&name))
    }

    pub(in crate::windows) fn open_process(pid: u32, rights: u32) -> Result<OwnedHandle, Signalled> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, 0, pid) };
        if handle.is_null() {
            return Err(signal_error());
        }
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn created(handle: HANDLE) -> Option<u64> {
        let mut times = unsafe { zeroed::<[FILETIME; 4]>() };
        let ok = unsafe { GetProcessTimes(handle, &mut times[0], &mut times[1], &mut times[2], &mut times[3]) };
        (ok != 0).then(|| ticks(times[0]))
    }

    fn processes(boot: u64) -> Vec<Process> {
        let Some(data) = process_data() else { return Vec::new() };
        let mut args = vec![0u64; 8196];
        let mut owned: HashMap<Sid, Vec<usize>> = HashMap::new();
        let mut out = Vec::new();
        let mut rows = &data[..];
        while size_of_val(rows) >= size_of::<SYSTEM_PROCESS_INFORMATION>() {
            let row = unsafe { &*rows.as_ptr().cast::<SYSTEM_PROCESS_INFORMATION>() };
            let pid = row.UniqueProcessId as u32;
            let times = row.Reserved1.as_chunks::<8>().0;
            let create = u64::from_le_bytes(times[3]);
            if pid != 0
                && let Some(started_ms) = started_ms(create, boot)
            {
                let name = unicode(row.ImageName, &data).unwrap_or_default();
                let process = open_process(pid, 0).ok().filter(|p| created(p.as_raw_handle()) == Some(create));
                let sid = process.as_ref().and_then(|p| process_sid(p).ok());
                let uid = sid.as_ref().and_then(|sid| parts(sid).last().copied()).unwrap_or_default();
                if let Some(sid) = sid {
                    owned.entry(sid).or_default().push(out.len());
                }
                let command = process.and_then(|p| command(p.as_raw_handle(), &mut args)).unwrap_or_else(|| name.clone());
                out.push(Process {
                    pid,
                    parent: row.Reserved2 as u32,
                    uid,
                    user: None,
                    state: 'R',
                    threads: row.NumberOfThreads,
                    resident: row.WorkingSetSize as u64,
                    cpu_ms: (u64::from_le_bytes(times[4]) + u64::from_le_bytes(times[5])) / 10_000,
                    started_ms,
                    name,
                    command,
                });
            }
            let next = row.NextEntryOffset as usize;
            if next == 0 || !next.is_multiple_of(8) {
                break;
            }
            let Some(rest) = rows.get(next / 8..) else {
                break;
            };
            rows = rest;
        }
        let mut sids: Vec<_> = owned.keys().cloned().collect();
        sids.sort_by_key(|sid| parts(sid).first() == Some(&21));
        for (sid, name) in sids.iter().zip(ACCOUNTS.names(&sids, NAMES_LIMIT)) {
            for &row in &owned[sid] {
                out[row].user.clone_from(&name);
            }
        }
        out
    }

    pub fn listing() -> Listing {
        let boot = boot();
        Listing {
            boot: boot.map(|t| filetime_unix_secs(t).to_string()).unwrap_or_default(),
            uptime_ms: unsafe { GetTickCount64() },
            space: boot.map(|_| 0),
            processes: boot.map(processes).unwrap_or_default(),
        }
    }

    fn signal_error() -> Signalled {
        match unsafe { GetLastError() } {
            ERROR_INVALID_PARAMETER => Signalled::Gone,
            ERROR_ACCESS_DENIED => Signalled::Denied,
            _ => Signalled::Unknown,
        }
    }

    fn critical(process: &OwnedHandle) -> bool {
        let mut critical = 0;
        unsafe { IsProcessCritical(process.as_raw_handle(), &mut critical) == 0 || critical != 0 }
    }

    pub(in crate::windows) fn refusal(process: &OwnedHandle, target: &Target) -> Option<Signalled> {
        let Some(boot) = boot() else { return Some(Signalled::Unknown) };
        let Some(create) = created(process.as_raw_handle()) else {
            return Some(signal_error());
        };
        if !started_ms(create, boot).is_some_and(|ms| target.matches_local(&filetime_unix_secs(boot).to_string(), 0, ms)) {
            return Some(Signalled::Changed);
        }
        critical(process).then_some(Signalled::Denied)
    }

    pub fn signal(target: &Target, _: Signal) -> Signalled {
        let process = match open_process(target.pid(), PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) {
            Ok(p) => p,
            Err(reason) => return reason,
        };
        if let Some(reason) = refusal(&process, target) {
            return reason;
        }
        let handle = process.as_raw_handle();
        if unsafe { TerminateProcess(handle, 1) } != 0 {
            return Signalled::Sent;
        }
        let reason = signal_error();
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 => Signalled::Gone,
            _ => reason,
        }
    }

    fn reg(key: PCWSTR, name: PCWSTR) -> String {
        let mut data = [0u16; 512];
        let mut len = size_of_val(&data) as u32;
        if unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, null_mut(), data.as_mut_ptr().cast(), &mut len) } != 0 {
            return String::new();
        }
        text(&data).trim().to_owned()
    }

    pub fn system() -> System {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..unsafe { zeroed() }
        };
        let key = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let product = reg(key, w!("ProductName"));
        let release = reg(key, w!("DisplayVersion"));
        let kernel = if unsafe { RtlGetVersion(&mut version) } >= 0 {
            format!("{}.{}.{}", version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber)
        } else {
            String::new()
        };
        let os = name(&reg(key, w!("InstallationType")), &product, &release, version.dwBuildNumber);
        System {
            distro_id: "windows".into(),
            short: os.clone(),
            os,
            kernel,
        }
    }

    fn physical() -> Option<u32> {
        let mut len = 0;
        unsafe {
            GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut len);
        }
        let mut data = vec![0u64; (len as usize).div_ceil(8)];
        if len == 0 || unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, data.as_mut_ptr().cast(), &mut len) } == 0 {
            return None;
        }
        let mut count = 0;
        let mut offset = 0;
        while offset < len as usize {
            let size = (*data.get(offset / 8)? >> 32) as usize;
            if size == 0 || !size.is_multiple_of(8) {
                return None;
            }
            offset += size;
            count += 1;
        }
        Some(count)
    }

    pub fn info() -> Info {
        let system = system();
        let mem = memory();
        let cpu = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let bios = w!(r"HARDWARE\DESCRIPTION\System\BIOS");
        let mut mhz = 0u32;
        let mut len = size_of_val(&mhz) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                cpu,
                w!("~MHz"),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut mhz).cast(),
                &mut len,
            )
        };
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        let aes = std::is_x86_feature_detected!("aes");
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        let aes = false;
        Info {
            cpu_model: reg(cpu, w!("ProcessorNameString")),
            cores_physical: physical(),
            cores_logical: Some(logical()),
            base_mhz: (status == 0).then_some(mhz),
            aes,
            virt_ext: unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) } != 0,
            memory_total: mem.as_ref().map(|m| m.total),
            swap_total: mem.map(|m| m.swap_total),
            disks: DISKS.ask(DISKS_LIMIT).unwrap_or_default(),
            gpus: GPUS.ask(IO_LIMIT).unwrap_or_default(),
            os: system.os,
            kernel: system.kernel,
            arch: match std::env::consts::ARCH {
                "aarch64" => "arm64",
                arch => arch,
            }
            .into(),
            virtualization: virtualization(&reg(bios, w!("SystemManufacturer")), &reg(bios, w!("SystemProductName"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_collect::{CpuTimes, Virtualization::*};

    #[cfg(windows)]
    #[test]
    fn critical_processes_are_denied() {
        use rokan_collect::Signalled;

        let listing = native::listing();
        let refusal = |pid| native::refusal(&native::open_process(pid, 0).unwrap(), &listing.target(pid).unwrap());
        let csrss = listing.processes.iter().find(|process| process.name.eq_ignore_ascii_case("csrss.exe")).unwrap();
        assert_eq!(refusal(csrss.pid), Some(Signalled::Denied));
        assert_eq!(refusal(std::process::id()), None);
    }

    #[cfg(windows)]
    #[test]
    fn every_processor_is_read() {
        use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetActiveProcessorGroupCount, GetSystemTimes};

        let total = || {
            let mut times = [unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::FILETIME>() }; 3];
            let [idle, kernel, user] = &mut times;
            assert_ne!(unsafe { GetSystemTimes(idle, kernel, user) }, 0);
            let [_, kernel, user] = times.map(|time| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime));
            kernel + user
        };
        let before = total();
        let cpu = native::reading().cpu.unwrap();
        let after = total();
        let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        assert_eq!(cpu.cores.len() as u32, count);
        assert!(cpu.cores.iter().all(|(_, times)| times.idle > 0 && times.total >= times.idle));
        if unsafe { GetActiveProcessorGroupCount() } == 1 {
            assert!((before..=after).contains(&cpu.all.total), "{before} {} {after}", cpu.all.total);
        }
    }

    #[cfg(windows)]
    #[test]
    fn processes_have_their_users() {
        for _ in 0..2 {
            let listing = native::listing();
            let user = |pid| listing.processes.iter().find(|process| process.pid == pid).unwrap().user.clone();
            assert!(user(std::process::id()).unwrap().eq_ignore_ascii_case(&std::env::var("USERNAME").unwrap()));
            assert!(
                listing
                    .processes
                    .iter()
                    .any(|process| process.user.is_some() && process.user != user(std::process::id()))
            );
        }
    }

    #[test]
    fn names_are_looked_up_once_and_a_stuck_lookup_holds_nobody_up() {
        const LIMIT: Duration = Duration::from_millis(500);
        const WAIT: Duration = Duration::from_secs(10);
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (gate, asked) = (Mutex::new(gate), Arc::new(Mutex::new(Vec::new())));
        let log = asked.clone();
        let accounts = Accounts::new(move |key: &&str| {
            lock(&log).push(*key);
            if key.starts_with("domain") {
                let _ = lock(&gate).recv();
            }
            (*key != "nobody").then(|| key.to_uppercase())
        });
        let some = |name: &str| Some(name.to_owned());

        for _ in 0..2 {
            assert_eq!(accounts.names(&["system", "nobody"], WAIT), [some("SYSTEM"), None]);
        }
        assert_eq!(*lock(&asked), ["system", "nobody"]);

        assert_eq!(accounts.names(&["service", "domain", "ended"], LIMIT), [some("SERVICE"), None, None]);
        let list = ["system", "service", "domain", "late"];
        let started = Instant::now();
        assert_eq!(accounts.names(&list, WAIT), [some("SYSTEM"), some("SERVICE"), None, None]);
        assert!(started.elapsed() < WAIT / 2);

        drop(go);
        let named = [some("SYSTEM"), some("SERVICE"), some("DOMAIN"), some("LATE")];
        while accounts.names(&list, WAIT) != named {
            assert!(started.elapsed() < WAIT, "the names never came");
            std::thread::yield_now();
        }
        assert_eq!(*lock(&asked), ["system", "nobody", "service", "domain", "late"]);
    }

    #[test]
    fn a_name_not_found_is_asked_for_again_later() {
        let accounts = Accounts::new(|_: &u32| Some("found".to_owned()));
        let Some(long_ago) = Instant::now().checked_sub(ASK_AGAIN) else { return };
        lock(&accounts.names).known = HashMap::from([(1, (None, long_ago)), (2, (None, Instant::now()))]);
        assert_eq!(accounts.names(&[1, 2], Duration::from_secs(10)), [Some("found".to_owned()), None]);
    }

    #[test]
    fn windows_names() {
        for (installation, product, release, build, expected) in [
            ("Client", "Windows 10 Pro", "22H2", 19045, "Windows 10 22H2"),
            ("Client", "Windows 10 Pro", "", 17763, "Windows 10"),
            ("Client", "Windows 10 Pro", "24H2", 26100, "Windows 11 24H2"),
            ("Server", "Windows Server 2019 Standard", "", 17763, "Windows Server 2019 Standard"),
            ("Server", "Windows Server 2022 Datacenter", "21H2", 20348, "Windows Server 2022 Datacenter"),
            ("Server Core", "Windows Server 2022 Standard", "21H2", 20348, "Windows Server 2022 Standard"),
            ("", "", "", 19045, "Windows 10"),
        ] {
            assert_eq!(name(installation, product, release, build), expected);
        }
    }

    #[test]
    fn windows_interfaces() {
        for (flags, kind, listed) in [(0, 6, true), (2, 6, false), (0, 24, false), (1, 71, true)] {
            assert_eq!(listed_interface(flags, kind), listed);
        }
    }

    #[test]
    fn windows_processor_groups_add_up() {
        let times = |idle, total| CpuTimes { idle, total };
        let one = all_groups(vec![vec![times(1, 10), times(2, 20)]]).unwrap();
        assert_eq!((one.all, one.cores), (times(3, 30), vec![(0, times(1, 10)), (1, times(2, 20))]));
        let two = all_groups(vec![vec![times(1, 10); 64], vec![times(5, 6); 16]]).unwrap();
        assert_eq!(two.all, times(64 + 80, 640 + 96));
        assert_eq!(two.cores.len(), 80);
        assert_eq!(two.cores[63..65], [(63, times(1, 10)), (64, times(5, 6))]);
        assert_eq!(all_groups(Vec::new()), None);
    }

    #[test]
    fn windows_sparse_drives() {
        let disks = present_drives(|i| [0, 2, 31, 32].contains(&i).then_some(i));
        assert_eq!(disks, [0, 2, 31]);
    }

    #[test]
    fn windows_conversions() {
        assert_eq!(cpu_times(10, 30, 5), CpuTimes { idle: 10, total: 35 });
        assert_eq!(filetime_unix_secs(116444736000000000), 0);
        assert_eq!(filetime_unix_secs(116444736019999999), 1);
        assert_eq!(started_ms(10, 11), None);
        assert_eq!(started_ms(20009, 10), Some(1));
        for (maker, model, expected) in [
            ("VMware, Inc.", "", VMware),
            ("QEMU", "", Kvm),
            ("Microsoft Corporation", "Virtual Machine", HyperV),
            ("Xen", "", Xen),
            ("ASUS", "", Physical),
        ] {
            assert_eq!(virtualization(maker, model), expected);
        }
        for (kind, media, listed) in [
            (2, true, true),
            (3, true, true),
            (4, true, true),
            (6, true, true),
            (5, true, false),
            (5, false, false),
            (2, false, false),
        ] {
            assert_eq!(listed_drive(kind, media), listed);
        }
    }
}
