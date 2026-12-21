// SPDX-License-Identifier: Apache-2.0
//! How much memory this process holds: now, and at the most so far. Routing a large board takes
//! a great deal of it (the router keeps a grid of a tenth of a millimetre over every layer), and a
//! machine that runs short does not say so: it swaps, and its fan comes on.
//!
//! On macOS the figure is the physical footprint, what Activity Monitor shows as Memory: what the
//! process holds in RAM, compressed or swapped out. On Linux it is the resident set. Elsewhere
//! there is no figure, and the functions say None.

#[cfg(target_os = "macos")]
mod sys {
    use std::os::raw::{c_int, c_void};

    #[repr(C)]
    struct RusageInfoV4 {
        uuid: [u8; 16],
        // user_time, system_time, pkg_idle_wkups, interrupt_wkups, pageins, wired_size,
        // resident_size, phys_footprint, proc_start_abstime, proc_exit_abstime,
        // child_user_time, child_system_time, child_pkg_idle_wkups, child_interrupt_wkups,
        // child_pageins, child_elapsed_abstime, diskio_bytesread, diskio_byteswritten,
        // cpu_time_qos (7), billed_system_time, serviced_system_time, logical_writes,
        // lifetime_max_phys_footprint, instructions, cycles, billed_energy, serviced_energy,
        // interval_max_phys_footprint, runnable_time
        v: [u64; 35],
    }
    const PHYS_FOOTPRINT: usize = 7;
    const LIFETIME_MAX: usize = 28;
    const RUSAGE_INFO_V4: c_int = 4;

    extern "C" {
        fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    }

    fn info() -> Option<RusageInfoV4> {
        let mut r = RusageInfoV4 { uuid: [0; 16], v: [0; 35] };
        // SAFETY: the buffer is a rusage_info_v4 as the system lays it out, and lives through the call.
        let ok = unsafe { proc_pid_rusage(std::process::id() as c_int, RUSAGE_INFO_V4, &mut r as *mut RusageInfoV4 as *mut c_void) };
        (ok == 0).then_some(r)
    }

    pub fn now() -> Option<u64> {
        info().map(|r| r.v[PHYS_FOOTPRINT])
    }

    pub fn peak() -> Option<u64> {
        info().map(|r| r.v[LIFETIME_MAX].max(r.v[PHYS_FOOTPRINT]))
    }
}

#[cfg(target_os = "linux")]
mod sys {
    fn field(name: &str) -> Option<u64> {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = s.lines().find(|l| l.starts_with(name))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
    }

    pub fn now() -> Option<u64> {
        field("VmRSS:")
    }

    /// The kernel brings its high-water mark up to the resident set only now and then: never
    /// less than that.
    pub fn peak() -> Option<u64> {
        Some(field("VmHWM:")?.max(field("VmRSS:")?))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod sys {
    pub fn now() -> Option<u64> {
        None
    }
    pub fn peak() -> Option<u64> {
        None
    }
}

/// Bytes the process holds now.
pub fn now() -> Option<u64> {
    sys::now()
}

/// The most it has held since it started.
pub fn peak() -> Option<u64> {
    sys::peak()
}

/// Bytes in the unit a person reads them in: 312 MB, 1.8 GB.
pub fn text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// Memory of the machine, bytes, where the system says.
pub fn installed() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = s.lines().find(|l| l.starts_with("MemTotal:"))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_figures_move_with_what_is_held() {
        assert_eq!(super::text(312 * 1_048_576), "312 MB");
        assert_eq!(super::text(1932735283), "1.8 GB");
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let before = super::now().expect("a figure on this system");
            // Written to, page by page, and kept in sight of the optimiser: memory really held.
            let mut held = vec![0u8; 64 << 20];
            for i in (0..held.len()).step_by(4096) {
                held[i] = 1;
            }
            let held = std::hint::black_box(held);
            let during = super::now().unwrap();
            assert!(during >= before + (48 << 20), "{} → {}", before, during);
            assert!(super::peak().unwrap() >= during);
            drop(held);
        }
    }
}
