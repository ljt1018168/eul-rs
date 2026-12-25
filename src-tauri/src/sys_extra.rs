//! Extra macOS system statistics via Mach FFI (through the `libc` crate):
//! - CPU usage split into user/system/nice (host_processor_info ticks delta)
//! - Memory breakdown (host_statistics64 vm_statistics64)

use serde_json::{json, Value};

const HOST_VM_INFO64: i32 = 4;
const PROCESSOR_CPU_LOAD_INFO: libc::c_int = 2;
const CPU_STATE_USER: usize = 0;
const CPU_STATE_SYSTEM: usize = 1;
const CPU_STATE_IDLE: usize = 2;
const CPU_STATE_NICE: usize = 3;

/// Rolling CPU tick sampler producing user/system/nice percentages.
pub struct CpuSplit {
    prev: Option<(u64, u64, u64, u64)>, // user, system, idle, nice totals
}

impl CpuSplit {
    pub fn new() -> Self {
        Self { prev: None }
    }

    /// Sample aggregated CPU ticks and return (user, system, nice, idle) percents.
    pub fn sample(&mut self) -> Option<(f64, f64, f64, f64)> {
        let ticks = read_total_ticks()?;
        let (u, s, i, n) = ticks;
        let out = match self.prev {
            Some((pu, ps, pi, pn)) => {
                let du = u.saturating_sub(pu) as f64;
                let ds = s.saturating_sub(ps) as f64;
                let di = i.saturating_sub(pi) as f64;
                let dn = n.saturating_sub(pn) as f64;
                let total = du + ds + di + dn;
                if total <= 0.0 {
                    None
                } else {
                    Some((du / total * 100.0, ds / total * 100.0, dn / total * 100.0, di / total * 100.0))
                }
            }
            None => None,
        };
        self.prev = Some(ticks);
        out
    }
}

fn read_total_ticks() -> Option<(u64, u64, u64, u64)> {
    unsafe {
        let mut count: libc::natural_t = 0;
        let mut info: libc::processor_info_array_t = std::ptr::null_mut();
        let mut info_count: libc::mach_msg_type_number_t = 0;
        let kr = libc::host_processor_info(
            libc::mach_host_self(),
            PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut info_count,
        );
        if kr != libc::KERN_SUCCESS || info.is_null() {
            return None;
        }
        // Each CPU has 4 int32 ticks: user, system, idle, nice.
        let stride = 4;
        let mut totals = [0u64; 4];
        for cpu in 0..count as usize {
            for (ti, state) in [CPU_STATE_USER, CPU_STATE_SYSTEM, CPU_STATE_IDLE, CPU_STATE_NICE]
                .into_iter()
                .enumerate()
            {
                let v = *info.add(cpu * stride + state);
                if v >= 0 {
                    totals[ti] += v as u64;
                }
            }
        }
        let ok = info_count >= (count as usize * stride) as libc::mach_msg_type_number_t;
        libc::vm_deallocate(
            libc::mach_task_self(),
            info as libc::vm_address_t,
            (info_count as usize) * std::mem::size_of::<libc::integer_t>() as libc::vm_size_t,
        );
        if !ok {
            return None;
        }
        Some((totals[0], totals[1], totals[2], totals[3]))
    }
}

/// Memory breakdown from vm_statistics64, in bytes.
/// Mapping mirrors Activity Monitor / eul:
///   app = active, wired = wire, compressed = compressor, cached = speculative + inactive
pub fn vm_memory_breakdown() -> Option<Value> {
    unsafe {
        let mut vm: libc::vm_statistics64 = std::mem::zeroed();
        let mut count: libc::mach_msg_type_number_t = libc::HOST_VM_INFO64_COUNT;
        let kr = libc::host_statistics64(
            libc::mach_host_self(),
            HOST_VM_INFO64,
            &mut vm as *mut libc::vm_statistics64 as libc::host_info64_t,
            &mut count,
        );
        if kr != libc::KERN_SUCCESS {
            return None;
        }
        let page = page_size()? as u64;
        let app = vm.active_count as u64 * page;
        let wired = vm.wire_count as u64 * page;
        let compressed = vm.compressor_page_count as u64 * page;
        let cached = (vm.speculative_count as u64 + vm.inactive_count as u64) * page;
        let free = vm.free_count as u64 * page;
        Some(json!({
            "app": app,
            "wired": wired,
            "compressed": compressed,
            "cached": cached,
            "free": free,
        }))
    }
}

fn page_size() -> Option<libc::vm_size_t> {
    unsafe {
        let size = libc::vm_page_size;
        if size > 0 { Some(size) } else { None }
    }
}

/// Kill a process owned by the current user (SIGKILL).
pub fn kill_pid(pid: u32) -> Result<(), String> {
    let r = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    if r == 0 {
        Ok(())
    } else {
        Err(format!(
            "kill({}) failed: {}",
            pid,
            std::io::Error::last_os_error()
        ))
    }
}
