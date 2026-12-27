//! Reading uptime is in centiseconds. Process starts are milliseconds from the same boot,
//! and CPU time from libproc uses Mach absolute time units. A zero PID namespace denotes
//! the single local process space. As on Linux, a PID can be reused between the check and kill.
//! Other users' tasks can deny even PROC_PIDTBSDINFO. SHORTBSDINFO supplies public
//! fields and KERN_PROC_PID starts with kinfo_proc.kp_proc.p_starttime (timeval).
//! Zero threads, RSS and CPU together mean task statistics were unavailable.
//! NET_RT_IFLIST2 provides 64-bit byte counters. Routing records need not be aligned.
//! The sealed root snapshot represents the startup volume. Use cached network
//! capacities from MNT_NOWAIT so a disconnected share cannot block sampling.
//! Darwin free_count includes speculative pages.
//! KERN_PROCARGS2 has no explicit environment offset. Reject ambiguous padding, empty
//! argv[0] and assignment-like entries rather than displaying a possible environment value.
//! Darwin exposes individual features, not an architecture revision. Use paired features
//! as conservative hints for Apple silicon and fall back to ARM64 without a match.
//! The fixed-size sysctl calls below only read integers and plain C integer records.

use std::collections::HashMap;
use std::ffi::CStr;
use std::io;
use std::mem::{MaybeUninit, size_of, size_of_val};
use std::ptr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rokan_collect::{
    Cpu, CpuTimes, Filesystem, Info, Interface, Listing, Memory, Mount, Process, Reading, Signal, Signalled, Space, System, Target, Virtualization,
};

use crate::iokit;

unsafe extern "C" {
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> libc::kern_return_t;
}

fn sysctl<T: Copy>(name: &CStr) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut len = size_of::<T>();
    let result = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0) };
    (result == 0 && len == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

fn text(name: &CStr) -> String {
    let mut len = 0;
    if unsafe { libc::sysctlbyname(name.as_ptr(), ptr::null_mut(), &mut len, ptr::null_mut(), 0) } != 0 || len == 0 {
        return String::new();
    }
    let mut bytes = vec![0u8; len];
    if unsafe { libc::sysctlbyname(name.as_ptr(), bytes.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0) } != 0 {
        return String::new();
    }
    bytes.truncate(len);
    CStr::from_bytes_until_nul(&bytes)
        .map(|s| s.to_string_lossy().trim().to_owned())
        .unwrap_or_default()
}

fn boot() -> Option<Duration> {
    let time = sysctl::<libc::timeval>(c"kern.boottime")?;
    let seconds = Duration::from_secs(time.tv_sec.try_into().ok()?);
    seconds.checked_add(Duration::from_micros(time.tv_usec.try_into().ok()?))
}

fn uptime(boot: Duration) -> Option<u64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.checked_sub(boot)?;
    elapsed.as_millis().try_into().ok()
}

fn cpu(host: libc::host_t, task: libc::mach_port_t) -> Option<Cpu> {
    let (mut count, mut data, mut words) = (0, ptr::null_mut(), 0);
    let status = unsafe { libc::host_processor_info(host, libc::PROCESSOR_CPU_LOAD_INFO, &mut count, &mut data, &mut words) };
    if status != libc::KERN_SUCCESS || data.is_null() {
        return None;
    }
    let bytes = words as usize * size_of::<libc::integer_t>();
    let result = (count > 0 && bytes == count as usize * size_of::<libc::processor_cpu_load_info>()).then(|| {
        let loads = unsafe { std::slice::from_raw_parts(data.cast::<libc::processor_cpu_load_info>(), count as usize) };
        let mut all = CpuTimes { idle: 0, total: 0 };
        let cores = loads
            .iter()
            .enumerate()
            .map(|(i, load)| {
                let ticks = load.cpu_ticks.map(u64::from);
                let times = CpuTimes {
                    idle: ticks[libc::CPU_STATE_IDLE as usize],
                    total: ticks.iter().sum(),
                };
                all.idle += times.idle;
                all.total += times.total;
                (i as u32, times)
            })
            .collect();
        Cpu { all, cores }
    });
    if unsafe { libc::vm_deallocate(task, data as usize, bytes) } != libc::KERN_SUCCESS {
        return None;
    }
    result
}

fn available_pages(stats: &libc::vm_statistics64) -> u64 {
    [stats.free_count, stats.inactive_count, stats.purgeable_count].into_iter().map(u64::from).sum()
}

fn memory(host: libc::host_t) -> Option<Memory> {
    let mut stats = MaybeUninit::<libc::vm_statistics64>::uninit();
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let status = unsafe { libc::host_statistics64(host, libc::HOST_VM_INFO64, stats.as_mut_ptr().cast(), &mut count) };
    if status != libc::KERN_SUCCESS || count != libc::HOST_VM_INFO64_COUNT {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok().filter(|n| *n > 0)?;
    let pages = available_pages(&stats);
    let swap = sysctl::<libc::xsw_usage>(c"vm.swapusage")?;
    Some(Memory {
        total: sysctl(c"hw.memsize")?,
        available: pages.checked_mul(page)?,
        swap_total: swap.xsu_total,
        swap_free: swap.xsu_avail,
    })
}

#[allow(deprecated)]
fn mach() -> (Option<Cpu>, Option<Memory>) {
    let task = unsafe { libc::mach_task_self() };
    if task == 0 {
        return (None, None);
    }
    let host = unsafe { libc::mach_host_self() };
    if host == 0 {
        return (None, None);
    }
    let readings = (cpu(host, task), memory(host));
    if unsafe { mach_port_deallocate(task, host) } != libc::KERN_SUCCESS {
        return (None, None);
    }
    readings
}

fn interfaces() -> Option<Vec<Interface>> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut len = 0;
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 6, ptr::null_mut(), &mut len, ptr::null_mut(), 0) } != 0 {
        return None;
    }
    let mut bytes = vec![0u8; len];
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 6, bytes.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0) } != 0 {
        return None;
    }
    route_interfaces(bytes.get(..len)?, |index| {
        let mut name = [0; libc::IF_NAMESIZE];
        if unsafe { libc::if_indextoname(index, name.as_mut_ptr()) }.is_null() {
            return None;
        }
        Some(c_str(&name)?.to_string_lossy().into_owned())
    })
}

fn route_interfaces(mut bytes: &[u8], mut name: impl FnMut(u32) -> Option<String>) -> Option<Vec<Interface>> {
    let mut net = Vec::new();
    while !bytes.is_empty() {
        let [lo, hi, version, kind] = *bytes.first_chunk()?;
        let len = usize::from(u16::from_ne_bytes([lo, hi]));
        if len < 4 || version != libc::RTM_VERSION as u8 {
            return None;
        }
        let (record, rest) = bytes.split_at_checked(len)?;
        bytes = rest;
        if kind != libc::RTM_IFINFO2 as u8 {
            continue;
        }
        let header = record.first_chunk::<{ size_of::<libc::if_msghdr2>() }>()?;
        let msg = unsafe { header.as_ptr().cast::<libc::if_msghdr2>().read_unaligned() };
        if let Some(name) = name(msg.ifm_index.into()) {
            net.push(Interface {
                name,
                received: msg.ifm_data.ifi_ibytes,
                sent: msg.ifm_data.ifi_obytes,
            });
        }
    }
    Some(net)
}

pub fn reading() -> Reading {
    let (cpu, memory) = mach();
    let mut load = [0.0; 3];
    let load = (unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3).then(|| load.map(|n| n as f32));
    let mut gpus = iokit::gpus();
    gpus.retain(|gpu| gpu.busy.is_some());
    Reading {
        cpu,
        memory,
        load,
        uptime: boot().and_then(uptime).map(|ms| ms / 10),
        net: interfaces(),
        io: iokit::io(),
        gpu: (!gpus.is_empty()).then_some(gpus),
    }
}

fn c_str(bytes: &[libc::c_char]) -> Option<&CStr> {
    CStr::from_bytes_until_nul(unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }).ok()
}

fn startup_volume_name() -> Option<String> {
    use core_foundation::{
        base::TCFType,
        string::{CFString, CFStringRef},
        url::{CFURL, CFURLRef, kCFURLVolumeNameKey},
    };
    unsafe extern "C" {
        fn CFURLCopyResourcePropertyForKey(url: CFURLRef, key: CFStringRef, value: *mut CFStringRef, error: *mut libc::c_void) -> u8;
    }
    let url = CFURL::from_path("/", true)?;
    let mut name = ptr::null();
    let ok = unsafe { CFURLCopyResourcePropertyForKey(url.as_concrete_TypeRef(), kCFURLVolumeNameKey, &mut name, ptr::null_mut()) };
    (ok != 0 && !name.is_null()).then(|| unsafe { CFString::wrap_under_create_rule(name) }.to_string())
}

fn visible_volume(mount: &libc::statfs) -> Option<&CStr> {
    let path = c_str(&mount.f_mntonname)?;
    let name = path.to_str().ok()?;
    if mount.f_flags & libc::MNT_DONTBROWSE as u32 != 0
        || matches!(
            c_str(&mount.f_fstypename)?.to_bytes(),
            b"devfs" | b"autofs" | b"nullfs" | b"tmpfs" | b"fdesc" | b"volfs"
        )
        || (name != "/" && (!name.starts_with("/Volumes/") || name == "/Volumes/Recovery" || mount.f_flags & libc::MNT_SNAPSHOT as u32 != 0))
    {
        return None;
    }
    Some(path)
}

fn volume(mount: &libc::statfs) -> Option<(Mount, Space)> {
    let path = visible_volume(mount)?;
    let mut local = MaybeUninit::zeroed();
    let stat = if mount.f_flags & libc::MNT_LOCAL as u32 != 0 {
        if unsafe { libc::statfs(path.as_ptr(), local.as_mut_ptr()) } != 0 {
            return None;
        }
        unsafe { local.assume_init_ref() }
    } else {
        mount
    };
    Some((
        Mount {
            path: path.to_str().ok()?.to_owned(),
            btrfs_device: None,
        },
        Space {
            fragment: stat.f_bsize.into(),
            blocks: stat.f_blocks,
            free: stat.f_bfree,
            available: stat.f_bavail,
            id: unsafe { std::mem::transmute::<libc::fsid_t, u64>(stat.f_fsid) },
        },
    ))
}

pub fn filesystems() -> Vec<Filesystem> {
    let count = unsafe { libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return Vec::new();
    }
    let Some(bytes) = count.checked_mul(size_of::<libc::statfs>() as i32) else {
        return Vec::new();
    };
    let mut mounts = vec![MaybeUninit::<libc::statfs>::zeroed(); count as usize];
    let found = unsafe { libc::getfsstat(mounts.as_mut_ptr().cast(), bytes, libc::MNT_NOWAIT) };
    if found <= 0 || found > count {
        return Vec::new();
    }
    let mut volumes = rokan_collect::filesystems(
        mounts
            .iter()
            .take(found as usize)
            .filter_map(|m| volume(unsafe { m.assume_init_ref() }))
            .collect(),
    );
    for fs in &mut volumes {
        fs.display_name = if fs.path == "/" {
            startup_volume_name()
        } else {
            fs.path.strip_prefix("/Volumes/").map(str::to_owned)
        };
    }
    volumes
}

fn task(pid: i32) -> Result<libc::proc_taskallinfo, Signalled> {
    let mut task = MaybeUninit::<libc::proc_taskallinfo>::zeroed();
    let size = size_of_val(&task) as i32;
    let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, task.as_mut_ptr().cast(), size) };
    if read != size {
        return Err(if read <= 0 { signal_error() } else { Signalled::Unknown });
    }
    Ok(unsafe { task.assume_init() })
}

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut short = MaybeUninit::<libc::proc_bsdshortinfo>::zeroed();
    let size = size_of_val(&short) as i32;
    if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, short.as_mut_ptr().cast(), size) } != size {
        return None;
    }
    let short = unsafe { short.assume_init() };
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut record = [0u8; 1024];
    let mut len = record.len();
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 4, record.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0) } != 0 || len < size_of::<libc::timeval>() {
        return None;
    }
    let start = unsafe { record.as_ptr().cast::<libc::timeval>().read_unaligned() };
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    info.pbi_pid = short.pbsi_pid;
    info.pbi_ppid = short.pbsi_ppid;
    info.pbi_status = short.pbsi_status;
    info.pbi_uid = short.pbsi_uid;
    info.pbi_comm = short.pbsi_comm;
    info.pbi_start_tvsec = start.tv_sec.try_into().ok()?;
    info.pbi_start_tvusec = start.tv_usec.try_into().ok()?;
    Some(info)
}

fn started(info: &libc::proc_bsdinfo, boot: Duration) -> Option<u64> {
    let start = Duration::from_secs(info.pbi_start_tvsec).checked_add(Duration::from_micros(info.pbi_start_tvusec))?;
    start.checked_sub(boot)?.as_millis().try_into().ok()
}

fn username(uid: u32) -> Option<String> {
    let mut buf = vec![0; 1024];
    loop {
        let mut entry = MaybeUninit::uninit();
        let mut result = ptr::null_mut();
        let status = unsafe { libc::getpwuid_r(uid, entry.as_mut_ptr(), buf.as_mut_ptr(), buf.len(), &mut result) };
        if status == libc::ERANGE {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        let name = unsafe { (*result).pw_name };
        return (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned());
    }
}

fn command(pid: i32, buf: &mut [u8]) -> Option<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut len = buf.len();
    if len == 0 || unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, ptr::null_mut(), 0) } != 0 {
        return None;
    }
    parse_command(buf.get(..len)?)
}

fn parse_command(buf: &[u8]) -> Option<String> {
    let (count, bytes) = buf.split_first_chunk()?;
    let argc = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path = CStr::from_bytes_until_nul(bytes).ok()?;
    let end = path.to_bytes_with_nul().len();
    let start = end.next_multiple_of(size_of::<usize>());
    if path.is_empty() || bytes.get(end..start)?.iter().any(|&b| b != 0) {
        return None;
    }
    let mut argv = bytes.get(start..)?;
    if argc == 0 || argc > argv.len() || argv.first() == Some(&0) {
        return None;
    }
    let mut command = String::new();
    for index in 0..argc {
        let arg = CStr::from_bytes_until_nul(argv).ok()?;
        let value = arg.to_bytes();
        if !value.starts_with(b"-") && value.contains(&b'=') {
            return None;
        }
        if index != 0 {
            command.push(' ');
        }
        command.push_str(&arg.to_string_lossy());
        argv = &argv[value.len() + 1..];
    }
    Some(command)
}

#[allow(deprecated)]
fn processes(boot: Duration) -> Option<Vec<Process>> {
    let mut scale = libc::mach_timebase_info { numer: 0, denom: 0 };
    if unsafe { libc::mach_timebase_info(&mut scale) } != libc::KERN_SUCCESS || scale.denom == 0 || scale.numer == 0 {
        return None;
    }
    let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    if count <= 0 {
        return None;
    }
    let bytes = count.checked_mul(size_of::<i32>() as i32)?;
    let mut pids = vec![0i32; count as usize];
    let found = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if found <= 0 || found > count {
        return None;
    }
    pids.truncate(found as usize);
    pids.sort_unstable();
    let mut users = HashMap::new();
    let mut args = vec![0; sysctl::<u32>(c"kern.argmax").unwrap_or_default() as usize];
    Some(
        pids.into_iter()
            .filter_map(|pid| {
                let (bsd, stats) = match task(pid) {
                    Ok(task) => (task.pbsd, task.ptinfo),
                    Err(Signalled::Denied) => (bsd_info(pid)?, unsafe { std::mem::zeroed() }),
                    Err(_) => return None,
                };
                let ticks = u128::from(stats.pti_total_user) + u128::from(stats.pti_total_system);
                let cpu_ms = ticks * u128::from(scale.numer) / u128::from(scale.denom) / 1_000_000;
                let name = c_str(&bsd.pbi_name).filter(|s| !s.is_empty()).or_else(|| c_str(&bsd.pbi_comm))?;
                let name = name.to_string_lossy().into_owned();
                Some(Process {
                    pid: bsd.pbi_pid,
                    parent: bsd.pbi_ppid,
                    uid: bsd.pbi_uid,
                    user: users.entry(bsd.pbi_uid).or_insert_with(|| username(bsd.pbi_uid)).clone(),
                    state: match bsd.pbi_status {
                        libc::SIDL => 'I',
                        libc::SRUN => 'R',
                        libc::SSLEEP => 'S',
                        libc::SSTOP => 'T',
                        libc::SZOMB => 'Z',
                        _ => '?',
                    },
                    threads: stats.pti_threadnum.try_into().ok()?,
                    resident: stats.pti_resident_size,
                    cpu_ms: cpu_ms.try_into().ok()?,
                    started_ms: started(&bsd, boot)?,
                    command: if stats.pti_threadnum == 0 {
                        name.clone()
                    } else {
                        command(pid, &mut args).unwrap_or_else(|| name.clone())
                    },
                    name,
                })
            })
            .collect(),
    )
}

pub fn listing() -> Listing {
    let Some(boot) = boot() else {
        return Listing {
            boot: String::new(),
            uptime_ms: 0,
            space: None,
            processes: Vec::new(),
        };
    };
    Listing {
        boot: boot.as_secs().to_string(),
        uptime_ms: uptime(boot).unwrap_or_default(),
        space: Some(0),
        processes: processes(boot).unwrap_or_default(),
    }
}

fn signal_error() -> Signalled {
    match io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => Signalled::Gone,
        Some(libc::EPERM | libc::EACCES) => Signalled::Denied,
        _ => Signalled::Unknown,
    }
}

pub fn signal(target: &Target, signal: Signal) -> Signalled {
    let Some(boot) = boot() else { return Signalled::Unknown };
    let pid = target.pid() as i32;
    let task = match task(pid) {
        Ok(task) => task,
        Err(reason) => return reason,
    };
    let Some(start) = started(&task.pbsd, boot) else { return Signalled::Changed };
    if task.pbsd.pbi_pid != target.pid() || !target.matches_local(&boot.as_secs().to_string(), 0, start) {
        return Signalled::Changed;
    }
    let signal = match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    if unsafe { libc::kill(pid, signal) } == 0 {
        Signalled::Sent
    } else {
        signal_error()
    }
}

pub fn system() -> System {
    let version = text(c"kern.osproductversion");
    let os = format!("macOS {version}").trim_end().to_owned();
    System {
        distro_id: "macos".into(),
        kernel: text(c"kern.osrelease"),
        short: os.clone(),
        os,
    }
}

pub fn arm_cpu() -> crate::ArmCpu {
    arm_cpu_from(sysctl)
}

fn arm_cpu_from(read: impl Fn(&CStr) -> Option<u32>) -> crate::ArmCpu {
    let version = if read(c"hw.optional.arm.FEAT_I8MM") == Some(1) && read(c"hw.optional.arm.FEAT_BF16") == Some(1) {
        "ARMv8.6"
    } else if read(c"hw.optional.arm.FEAT_FlagM2") == Some(1) && read(c"hw.optional.arm.FEAT_FRINTTS") == Some(1) {
        "ARMv8.5"
    } else {
        "ARM64"
    };
    let cores = read(c"hw.perflevel0.physicalcpu").zip(read(c"hw.perflevel1.physicalcpu"));
    crate::ArmCpu { version, cores }
}

pub fn info() -> Info {
    let system = system();
    let features = text(c"machdep.cpu.features");
    Info {
        cpu_model: text(c"machdep.cpu.brand_string"),
        cores_physical: sysctl(c"hw.physicalcpu"),
        cores_logical: sysctl(c"hw.logicalcpu"),
        base_mhz: sysctl::<u64>(c"hw.cpufrequency").and_then(|hz| (hz / 1_000_000).try_into().ok()),
        aes: sysctl::<u32>(c"hw.optional.arm.FEAT_AES") == Some(1) || features.split_whitespace().any(|s| s == "AES"),
        virt_ext: sysctl::<u32>(c"kern.hv_support") == Some(1) || features.split_whitespace().any(|s| s == "VMX"),
        memory_total: sysctl(c"hw.memsize"),
        swap_total: sysctl::<libc::xsw_usage>(c"vm.swapusage").map(|swap| swap.xsu_total),
        disks: iokit::disks(),
        gpus: iokit::gpus(),
        os: system.os,
        kernel: system.kernel,
        arch: text(c"hw.machine"),
        virtualization: if sysctl::<u32>(c"kern.hv_vmm_present") == Some(1) {
            Virtualization::Other("macOS VM".into())
        } else {
            Virtualization::Physical
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn argv_stops_before_environment() {
        let parse = |n: i32, args: &[u8]| {
            let mut buf = n.to_ne_bytes().to_vec();
            buf.extend_from_slice(b"/bin/sh\0");
            buf.extend_from_slice(args);
            parse_command(&buf)
        };
        assert_eq!(parse(4, b"sh\0\0\0-x\0DEMO=value\0").as_deref(), Some("sh   -x"));
        assert_eq!(parse(2, b"sh\0\0DEMO=value\0").as_deref(), Some("sh "));
        for args in [
            b"\0arg\0DEMO=value\0".as_slice(),
            b"\0\0DEMO=value\0OTHER=x\0",
            b"sh\0DEMO=value\0",
            b"sh\0truncated",
            b"sh\0",
        ] {
            assert_eq!(parse(2, args), None);
        }
        for n in [0, -1, i32::MAX] {
            assert_eq!(parse(n, b"sh\0DEMO=value\0"), None);
        }
        assert_eq!(parse_command(b"\x02\0\0\0/tool\0\0\0tool\0-z\0DEMO=value\0").as_deref(), Some("tool -z"));
        assert_eq!(parse_command(b"\x02\0\0\0/tool\0\0\0\0arg\0DEMO=value\0"), None);
        assert_eq!(parse_command(b"\x02\0\0\0/tool\0tool\0-z\0DEMO=value\0"), None);
        assert_eq!(parse_command(&[1, 0, 0]), None);
        assert_eq!(parse_command(b"\x01\0\0\0/bin/sh"), None);
    }

    #[test]
    fn speculative_pages_are_already_free() {
        let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        stats.free_count = 50;
        stats.inactive_count = 30;
        stats.purgeable_count = 10;
        for n in [0, 25, 50] {
            stats.speculative_count = n;
            assert_eq!(available_pages(&stats), 90);
        }
    }

    #[test]
    fn visible_volumes_include_network_images_and_user_apfs() {
        let mut mount: libc::statfs = unsafe { std::mem::zeroed() };
        for (path, kind, flags, expected) in [
            ("/", "apfs", libc::MNT_RDONLY | libc::MNT_LOCAL, true),
            ("/Volumes/Shared", "smbfs", 0, true),
            ("/Volumes/Team", "nfs", 0, true),
            ("/Volumes/Work", "apfs", libc::MNT_LOCAL, true),
            ("/Volumes/Installer", "hfs", libc::MNT_RDONLY, true),
            ("/Volumes/Backup", "exfat", libc::MNT_LOCAL, true),
            ("/Volumes/Recovery", "apfs", libc::MNT_LOCAL, false),
            ("/Volumes/Snapshot", "apfs", libc::MNT_RDONLY | libc::MNT_SNAPSHOT, false),
            ("/Volumes/Hidden", "apfs", libc::MNT_DONTBROWSE, false),
            ("/Volumes/net", "autofs", 0, false),
            ("/Volumes/dev", "devfs", 0, false),
            ("/System/Volumes/Data", "apfs", libc::MNT_LOCAL, false),
            ("/System/Volumes/Preboot", "apfs", libc::MNT_LOCAL, false),
            ("/private/var/run/aux", "apfs", libc::MNT_RDONLY, false),
            ("/Library/Developer/CoreSimulator/Volumes/iOS", "apfs", libc::MNT_LOCAL, false),
        ] {
            for (field, value) in [(&mut mount.f_mntonname[..], path), (&mut mount.f_fstypename[..], kind)] {
                field.fill(0);
                for (target, byte) in field.iter_mut().zip(value.bytes()) {
                    *target = byte as _;
                }
            }
            mount.f_flags = flags as _;
            assert_eq!(visible_volume(&mount).is_some(), expected, "{path}");
        }
    }

    #[test]
    fn interface_rates_cross_four_gib() {
        use std::mem::offset_of;
        let route = |rx: u64, tx: u64| {
            let mut buf = vec![0u8; size_of::<libc::if_msghdr2>()];
            let len = buf.len() as u16;
            buf[..2].copy_from_slice(&len.to_ne_bytes());
            buf[2] = libc::RTM_VERSION as u8;
            buf[3] = libc::RTM_IFINFO2 as u8;
            let data = offset_of!(libc::if_msghdr2, ifm_data);
            for (offset, value) in [(offset_of!(libc::if_data64, ifi_ibytes), rx), (offset_of!(libc::if_data64, ifi_obytes), tx)] {
                buf[data + offset..data + offset + 8].copy_from_slice(&value.to_ne_bytes());
            }
            buf
        };
        let boundary = 1u64 << 32;
        let buf = route(boundary - 10, boundary * 2 - 30);
        let mut first = reading();
        first.uptime = Some(100);
        first.net = route_interfaces(&buf, |_| Some("en0".into()));
        let mut next = first.clone();
        next.uptime = Some(200);
        next.net = route_interfaces(&route(boundary + 40, boundary * 2 + 50), |_| Some("en0".into()));
        let rates = rokan_collect::sample(Some(&first), &next).net.unwrap();
        assert_eq!((rates[0].received, rates[0].sent), (50, 80));
        for sample in [&mut first, &mut next] {
            let interface = &mut sample.net.as_mut().unwrap()[0];
            interface.received &= u64::from(u32::MAX);
            interface.sent &= u64::from(u32::MAX);
        }
        assert!(rokan_collect::sample(Some(&first), &next).net.is_none());
        assert!(route_interfaces(&buf[..buf.len() - 1], |_| None).is_none());
        assert!(route_interfaces(&[0; 4], |_| None).is_none());
        assert!(interfaces().unwrap().iter().any(|i| i.name == "lo0"));
    }

    #[test]
    fn reading_has_cpu_memory_and_uptime() {
        let now = reading();
        assert_eq!(now.cpu.unwrap().cores.len(), sysctl::<u32>(c"hw.logicalcpu").unwrap() as usize);
        assert_eq!(now.memory.unwrap().total, sysctl::<u64>(c"hw.memsize").unwrap());
        assert!(now.uptime.unwrap() > 0);
    }

    #[test]
    fn cpu_ticks_grow_between_readings() {
        let first = reading();
        let start = Instant::now();
        let next = loop {
            std::thread::sleep(Duration::from_millis(10));
            let late = start.elapsed() >= Duration::from_millis(200);
            let next = reading();
            if next.cpu.as_ref().unwrap().all.total > first.cpu.as_ref().unwrap().all.total {
                break next;
            }
            assert!(!late, "CPU ticks did not advance");
        };
        assert!((0.0..=1.0).contains(&rokan_collect::sample(Some(&first), &next).cpu.unwrap()));
    }

    #[test]
    fn unprivileged_listing_includes_launchd() {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let list = listing();
        let process = list.processes.iter().find(|p| p.pid == 1).expect("missing PID 1");
        assert_eq!(process.name, "launchd");
        assert_eq!(process.uid, 0);
        assert!(process.started_ms <= list.uptime_ms);
    }

    #[test]
    fn listing_contains_this_process() {
        let list = listing();
        let process = list.processes.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(!process.name.is_empty());
        assert!(process.resident > 0);
        assert!(process.started_ms <= list.uptime_ms);
        assert_eq!(list.boot, sysctl::<libc::timeval>(c"kern.boottime").unwrap().tv_sec.to_string());
        assert!(process.user.as_deref() == Some(std::env::var("USER").unwrap().as_str()));
        assert!(process.command.contains(std::env::current_exe().unwrap().to_str().unwrap()));
    }

    #[test]
    fn signal_refuses_a_reused_pid() {
        let mut list = listing();
        let pid = std::process::id();
        let boot = list.boot.parse::<u64>().unwrap();
        let original = list.target(pid).unwrap();
        let process = list.processes.iter_mut().find(|p| p.pid == pid).unwrap();
        assert!(original.matches_local(&list.boot, 0, process.started_ms));
        assert!(!original.matches_local(&list.boot, 1, process.started_ms));
        assert!(!original.matches_local(&(boot + 1).to_string(), 0, process.started_ms));
        process.started_ms = u64::MAX;
        let target = list.target(pid).unwrap();
        assert_eq!(signal(&target, Signal::Term), Signalled::Changed);
        list.space = Some(1);
        assert!(list.target(pid).is_none());
        list.space = Some(0);
        list.boot.push(';');
        assert!(list.target(pid).is_none());
    }

    #[test]
    fn external_volume_keeps_its_mount_path() {
        let mut mount: libc::statfs = unsafe { std::mem::zeroed() };
        for (slot, byte) in mount.f_mntonname.iter_mut().zip(b"/Volumes/Work") {
            *slot = *byte as _;
        }
        assert_eq!(volume(&mount).unwrap().0.path, "/Volumes/Work");
    }

    #[test]
    fn benchmark_info_uses_physical_drives() {
        let disks = info().disks;
        assert!(disks.iter().all(|d| d.name.starts_with("disk") && d.size > 0));
        assert!(!disks.is_empty());
    }

    #[test]
    fn filesystems_include_the_root_volume() {
        let name = startup_volume_name().unwrap();
        assert!(!name.is_empty() && name != "/");
        assert!(
            filesystems()
                .iter()
                .any(|fs| fs.path == "/" && fs.display_name.as_ref() == Some(&name) && fs.total > 0)
        );
    }

    #[test]
    fn arm64_features_and_core_levels() {
        let cpu = arm_cpu_from(|key| match key.to_bytes() {
            b"hw.optional.arm.FEAT_I8MM" | b"hw.optional.arm.FEAT_BF16" => Some(1),
            b"hw.perflevel0.physicalcpu" => Some(4),
            b"hw.perflevel1.physicalcpu" => Some(6),
            _ => None,
        });
        assert_eq!(cpu.version, "ARMv8.6");
        assert_eq!(cpu.cores, Some((4, 6)));
        let earlier = arm_cpu_from(|key| match key.to_bytes() {
            b"hw.optional.arm.FEAT_FlagM2" | b"hw.optional.arm.FEAT_FRINTTS" => Some(1),
            _ => None,
        });
        assert_eq!(earlier.version, "ARMv8.5");
        let unknown = arm_cpu_from(|_| None);
        assert_eq!(unknown.version, "ARM64");
        assert_eq!(unknown.cores, None);
    }

    #[test]
    fn info_matches_sysctl() {
        let config = info();
        assert_eq!(config.cores_logical.unwrap(), sysctl::<u32>(c"hw.logicalcpu").unwrap());
        assert_eq!(config.memory_total.unwrap(), sysctl::<u64>(c"hw.memsize").unwrap());
        assert!(!config.cpu_model.is_empty());
        assert!(matches!(config.arch.as_str(), "arm64" | "x86_64"));
    }
}
