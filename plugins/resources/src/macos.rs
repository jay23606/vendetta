//! macOS's figures, from Mach, `sysctl`, and `proc_pidinfo`: each call answers
//! from the kernel at once. It gives CPU time and memory only for processes of
//! this user, so another user's are left out.

use crate::sample::{Figures, Process, Ticks, Used};
use std::{ffi::CStr, mem, ptr, sync::OnceLock};

pub fn figures() -> Figures {
    let cores = cores();
    let all = (!cores.is_empty()).then(|| {
        cores.iter().fold(Ticks::default(), |all, core| Ticks {
            busy: all.busy + core.busy,
            total: all.total + core.total,
        })
    });
    Figures {
        cpu: all.map(|all| (all, cores)),
        load: load(),
        uptime: uptime(),
        memory: memory().map(|memory| (memory, swap().unwrap_or_default())),
        network: network(),
    }
}

/// This host's port. Each `mach_host_self` adds a reference, so it is asked once.
#[allow(deprecated)] // libc points to another crate for this one call.
fn host() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: takes nothing and returns a port right.
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

fn cores() -> Vec<Ticks> {
    let mut count = 0;
    let mut info: libc::processor_info_array_t = ptr::null_mut();
    let mut length = 0;
    // SAFETY: every out pointer is valid; on success the kernel maps `length`
    // integers at `info`, which are freed below.
    let result = unsafe {
        libc::host_processor_info(
            host(),
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut length,
        )
    };
    if result != libc::KERN_SUCCESS || info.is_null() {
        return Vec::new();
    }
    // SAFETY: as above, `info` holds `length` integers until it is freed.
    let ticks = unsafe { std::slice::from_raw_parts(info, length as usize) }
        .chunks_exact(libc::CPU_STATE_MAX as usize)
        .map(|states| {
            // Ticks are unsigned, in an array the kernel types as signed.
            let ticks = |n: usize| u64::from(states[n] as u32);
            let total = (0..states.len()).map(ticks).sum::<u64>();
            Ticks {
                busy: total - ticks(libc::CPU_STATE_IDLE as usize),
                total,
            }
        })
        .collect();
    // SAFETY: the kernel mapped exactly this for this process.
    #[allow(deprecated)]
    unsafe {
        libc::vm_deallocate(
            libc::mach_task_self(),
            info as libc::vm_address_t,
            length as usize * mem::size_of::<libc::integer_t>(),
        );
    }
    ticks
}

fn load() -> Option<[f64; 3]> {
    let mut load = [0.0; 3];
    // SAFETY: room for the three averages asked for.
    (unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3).then_some(load)
}

/// One fixed-size value of `sysctl`'s.
///
/// # Safety
/// `T` is the plain C type the kernel keeps under `name`.
unsafe fn sysctl<T>(name: &CStr) -> Option<T> {
    let mut value = mem::MaybeUninit::<T>::zeroed();
    let mut length = mem::size_of::<T>();
    // SAFETY: the kernel writes at most `length` bytes into `value`.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut length,
            ptr::null_mut(),
            0,
        )
    };
    // SAFETY: written whole, and `T` is plain data by this function's contract.
    (result == 0 && length == mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
}

fn uptime() -> Option<u64> {
    // SAFETY: `kern.boottime` is a timeval.
    let boot = unsafe { sysctl::<libc::timeval>(c"kern.boottime") }?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(now.as_secs().saturating_sub(boot.tv_sec as u64))
}

/// Memory in use as Activity Monitor counts it: what apps hold, wired, and
/// compressed. Cached files and purgeable memory are free for the taking.
fn memory() -> Option<Used> {
    // SAFETY: `hw.memsize` is a u64.
    let total = unsafe { sysctl::<u64>(c"hw.memsize") }?;
    // SAFETY: all-zero is a valid vm_statistics64.
    let mut stat: libc::vm_statistics64 = unsafe { mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: the kernel writes at most `count` integers into `stat`.
    let result = unsafe {
        libc::host_statistics64(
            host(),
            libc::HOST_VM_INFO64,
            (&mut stat as *mut libc::vm_statistics64).cast(),
            &mut count,
        )
    };
    if result != libc::KERN_SUCCESS {
        return None;
    }
    let apps = u64::from(stat.internal_page_count).saturating_sub(stat.purgeable_count.into());
    let pages = apps + u64::from(stat.wire_count) + u64::from(stat.compressor_page_count);
    // SAFETY: sysconf reads a constant of the system's.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    Some(Used {
        used: (pages * page).min(total),
        total,
    })
}

fn swap() -> Option<Used> {
    // SAFETY: `vm.swapusage` is an xsw_usage.
    let swap = unsafe { sysctl::<libc::xsw_usage>(c"vm.swapusage") }?;
    Some(Used {
        used: swap.xsu_used,
        total: swap.xsu_total,
    })
}

/// Bytes received and sent so far by the Ethernet and Wi-Fi interfaces.
fn network() -> Option<(u64, u64)> {
    let mut name = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut read = |buffer: *mut libc::c_void, length: &mut usize| {
        // SAFETY: the kernel writes at most `length` bytes into `buffer`, or
        // only the length needed when it is null.
        unsafe {
            libc::sysctl(
                name.as_mut_ptr(),
                name.len() as libc::c_uint,
                buffer,
                length,
                ptr::null_mut(),
                0,
            ) == 0
        }
    };
    let mut length = 0;
    if !read(ptr::null_mut(), &mut length) {
        return None;
    }
    // Room for an interface or address that appears meanwhile.
    length += 4096;
    let mut buffer = vec![0u8; length];
    if !read(buffer.as_mut_ptr().cast(), &mut length) {
        return None;
    }
    let mut rest = &buffer[..length.min(buffer.len())];
    let mut sum = (0, 0);
    // Each message starts with its length, a version, and its type.
    while let [low, high, _, kind, ..] = *rest {
        let size = usize::from(u16::from_ne_bytes([low, high]));
        if size < 4 || size > rest.len() {
            break;
        }
        if i32::from(kind) == libc::RTM_IFINFO2 && size >= mem::size_of::<libc::if_msghdr2>() {
            // SAFETY: the message holds a whole if_msghdr2, at any alignment.
            let message = unsafe { ptr::read_unaligned(rest.as_ptr().cast::<libc::if_msghdr2>()) };
            if interface(message.ifm_index.into()).is_some_and(|name| physical(&name)) {
                sum.0 += message.ifm_data.ifi_ibytes;
                sum.1 += message.ifm_data.ifi_obytes;
            }
        }
        rest = &rest[size..];
    }
    Some(sum)
}

fn interface(index: u32) -> Option<String> {
    let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
    // SAFETY: `name` has the IF_NAMESIZE bytes the call may write, NUL included.
    let found = unsafe { libc::if_indextoname(index, name.as_mut_ptr()) };
    // SAFETY: on success `name` is NUL-terminated.
    (!found.is_null()).then(|| {
        unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into()
    })
}

/// `en0`, `en1`: Ethernet, Wi-Fi, and Thunderbolt ports. Tunnels, bridges over
/// those ports, and AirDrop's own links have other names.
fn physical(name: &str) -> bool {
    name.strip_prefix("en")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn processes() -> Vec<Process> {
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    // Room for processes that start meanwhile.
    let mut pids = vec![0 as libc::c_int; count.max(0) as usize + 64];
    let bytes = mem::size_of_val(pids.as_slice()) as libc::c_int;
    // SAFETY: the kernel writes at most `bytes` into the vector.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter().filter_map(process).collect()
}

fn process(pid: libc::c_int) -> Option<Process> {
    // SAFETY: all-zero is a valid proc_taskallinfo.
    let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
    let size = mem::size_of::<libc::proc_taskallinfo>() as libc::c_int;
    // SAFETY: the kernel writes at most `size` bytes into `info`.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKALLINFO,
            0,
            (&mut info as *mut libc::proc_taskallinfo).cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    let name = [&info.pbsd.pbi_name[..], &info.pbsd.pbi_comm[..]]
        .into_iter()
        .map(|chars| {
            let bytes: Vec<u8> = chars
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8)
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        })
        .find(|name| !name.is_empty())?;
    Some(Process {
        pid: u32::try_from(pid).ok()?,
        parent: info.pbsd.pbi_ppid,
        name,
        cpu_ns: nanoseconds(info.ptinfo.pti_total_user + info.ptinfo.pti_total_system),
        memory: info.ptinfo.pti_resident_size,
    })
}

/// Mach's time units, 125/3 ns each on Apple silicon, as nanoseconds.
#[allow(deprecated)]
fn nanoseconds(time: u64) -> u64 {
    static BASE: OnceLock<(u32, u32)> = OnceLock::new();
    let (numer, denom) = *BASE.get_or_init(|| {
        let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: a valid out pointer.
        unsafe { libc::mach_timebase_info(&mut base) };
        (base.numer.max(1), base.denom.max(1))
    });
    (u128::from(time) * u128::from(numer) / u128::from(denom)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ports_count_as_physical() {
        assert!(physical("en0") && physical("en12"));
        for name in ["en", "lo0", "utun3", "bridge0", "awdl0", "llw0", "anpi0"] {
            assert!(!physical(name), "{name}");
        }
    }

    #[test]
    fn every_figure_is_read() {
        let figures = figures();
        let (all, cores) = figures.cpu.unwrap();
        assert!(all.busy > 0 && all.busy < all.total);
        assert_eq!(
            cores.len(),
            unsafe { sysctl::<i32>(c"hw.logicalcpu") }.unwrap() as usize
        );
        assert!(figures.load.is_some());
        assert!(figures.uptime.is_some_and(|s| s > 0));
        let (memory, _) = figures.memory.unwrap();
        assert!(memory.used > 0 && memory.used < memory.total);
        assert!(figures.network.is_some());
    }

    /// Mach units read as nanoseconds would come out 40 times too small.
    #[test]
    fn a_process_cpu_time_is_in_nanoseconds() {
        let used = || {
            let mut time: libc::timespec = unsafe { mem::zeroed() };
            unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
            time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
        };
        while used() < 50_000_000 {
            std::hint::black_box(0);
        }
        let before = used();
        let own = process(std::process::id() as i32).unwrap();
        let after = used();
        assert!(
            own.cpu_ns > before / 2 && own.cpu_ns < after * 2,
            "{before} {} {after}",
            own.cpu_ns
        );
        assert!(own.memory > 0);
        assert_eq!(own.parent, std::os::unix::process::parent_id());
    }
}
