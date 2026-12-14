//! Load and memory samples for the restore scheduler's gates (R1).
//!
//! Linux reads `/proc/loadavg` and `/proc/meminfo`; macOS runs `sysctl -n vm.loadavg` and
//! `vm_stat`; other platforms report nothing (the gates stay open). The parsers are pure and
//! table-tested; [`sample`] is the only function that touches the system.

/// One reading. `None` = unknown on this platform (the gate stays open).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SysSample {
    /// 1-minute load average divided by the core count.
    pub load_per_core: Option<f64>,
    /// Available memory in MiB.
    pub mem_available_mb: Option<u64>,
}

/// First field of `/proc/loadavg` (`0.52 0.58 0.59 1/467 12345`).
pub fn parse_loadavg(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

/// `{ 1.23 0.90 0.80 }` from `sysctl -n vm.loadavg`.
pub fn parse_sysctl_loadavg(text: &str) -> Option<f64> {
    text.trim().trim_start_matches('{').split_whitespace().next()?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

/// `MemAvailable` of `/proc/meminfo`, in MiB.
pub fn parse_meminfo(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kb = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(kb / 1024)
}

/// Free + inactive + speculative pages of `vm_stat`, in MiB.
pub fn parse_vm_stat(text: &str) -> Option<u64> {
    let page = text
        .lines()
        .next()
        .and_then(|l| l.split("page size of ").nth(1))
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(4096);
    let pages = |key: &str| -> u64 {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split(':').nth(1))
            .and_then(|v| v.trim().trim_end_matches('.').parse::<u64>().ok())
            .unwrap_or(0)
    };
    let total = pages("Pages free") + pages("Pages inactive") + pages("Pages speculative");
    (total > 0).then(|| total * page / (1024 * 1024))
}

/// First field of `/proc/uptime` (`12345.67 98765.43`), whole seconds.
pub fn parse_uptime(text: &str) -> Option<u64> {
    let secs = text.split_whitespace().next()?.parse::<f64>().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

/// Boot time (Unix seconds) of `sysctl -n kern.boottime` (`{ sec = 170, usec = 0 } ...`).
pub fn parse_boottime(text: &str) -> Option<u64> {
    text.split("sec = ").nth(1)?.split([',', ' ', '}']).next()?.parse().ok()
}

/// Seconds since the machine booted; `None` where unknown.
pub fn uptime_secs() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/uptime").ok().and_then(|t| parse_uptime(&t))
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("sysctl").args(["-n", "kern.boottime"]).output().ok()?;
        let boot = parse_boottime(&String::from_utf8_lossy(&out.stdout))?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some(now.saturating_sub(boot))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

fn cores() -> f64 {
    std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64)
}

struct ProbeCache {
    sample: SysSample,
    uptime: Option<u64>,
    btime: Option<u64>,
}

fn probe_slot() -> std::sync::Arc<std::sync::Mutex<ProbeCache>> {
    static SLOT: std::sync::OnceLock<std::sync::Arc<std::sync::Mutex<ProbeCache>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| {
        let slot = std::sync::Arc::new(std::sync::Mutex::new(ProbeCache { sample: SysSample::default(), uptime: None, btime: None }));
        let bg = std::sync::Arc::clone(&slot);
        let _ = std::thread::Builder::new().name("restore-probe".into()).spawn(move || {
            loop {
                let next = ProbeCache { sample: sample(), uptime: uptime_secs(), btime: read_btime() };
                if let Ok(mut g) = bg.lock() {
                    *g = next;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        });
        slot
    })
    .clone()
}

/// Boot time (Unix seconds) from `/proc/stat`, published by the probe thread.
#[cfg(target_os = "linux")]
fn read_btime() -> Option<u64> {
    use std::io::Read;
    let mut stat = String::new();
    std::fs::File::open("/proc/stat").ok()?.take(1 << 20).read_to_string(&mut stat).ok()?;
    stat.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()
}

#[cfg(not(target_os = "linux"))]
fn read_btime() -> Option<u64> {
    None
}

/// Last load and memory sample. The first read can be empty (the gates stay open) until the
/// probe thread has published; the UI tick never calls [`sample`] itself.
pub fn cached_sample() -> SysSample {
    probe_slot().lock().map(|g| g.sample).unwrap_or_default()
}

/// Last uptime sample, in seconds.
pub fn cached_uptime() -> Option<u64> {
    probe_slot().lock().ok().and_then(|g| g.uptime)
}

/// Last `btime` (Unix seconds), Linux only.
pub fn cached_btime() -> Option<u64> {
    probe_slot().lock().ok().and_then(|g| g.btime)
}

/// Reads the current load and available memory.
pub fn sample() -> SysSample {
    #[cfg(target_os = "linux")]
    {
        let load = std::fs::read_to_string("/proc/loadavg").ok().and_then(|t| parse_loadavg(&t));
        let mem = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| parse_meminfo(&t));
        SysSample { load_per_core: load.map(|l| l / cores()), mem_available_mb: mem }
    }
    #[cfg(target_os = "macos")]
    {
        let run = |prog: &str, args: &[&str]| {
            std::process::Command::new(prog)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        let load = run("sysctl", &["-n", "vm.loadavg"]).and_then(|t| parse_sysctl_loadavg(&t));
        let mem = run("vm_stat", &[]).and_then(|t| parse_vm_stat(&t));
        SysSample { load_per_core: load.map(|l| l / cores()), mem_available_mb: mem }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        SysSample::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_and_macos_samples() {
        assert_eq!(parse_loadavg("0.52 0.58 0.59 1/467 12345\n"), Some(0.52));
        assert_eq!(parse_loadavg("nan 1 2"), None);
        assert_eq!(parse_loadavg(""), None);
        assert_eq!(parse_uptime("42.90 100.00\n"), Some(42));
        assert_eq!(parse_uptime("x"), None);
        assert_eq!(parse_boottime("{ sec = 1700000000, usec = 5 } Tue"), Some(1_700_000_000));
        assert_eq!(parse_sysctl_loadavg("{ 1.23 0.90 0.80 }\n"), Some(1.23));
        assert_eq!(parse_meminfo("MemTotal: 100 kB\nMemAvailable:   2097152 kB\n"), Some(2048));
        assert_eq!(parse_meminfo("MemTotal: 100 kB\n"), None);
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:   1000.\nPages inactive:   2000.\nPages speculative:  24.\n";
        assert_eq!(parse_vm_stat(vm), Some(3024 * 16384 / (1024 * 1024)));
        assert_eq!(parse_vm_stat("garbage"), None);
    }

    #[test]
    fn live_sample_does_not_panic() {
        let s = sample();
        if cfg!(target_os = "linux") {
            assert!(s.load_per_core.is_some() && s.mem_available_mb.is_some());
        }
    }
}
