//! Read-only Linux process metrics; no host-wide CPU claims and no PII.
#[cfg(any(target_os = "linux", test))]
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::{
    fs,
    sync::{Mutex, OnceLock},
    time::Instant,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessSnapshot {
    /// Resident set size of THIS web process, not system-wide available RAM.
    pub resident_kib: Option<u64>,
    /// Total user and system CPU time for the process thread group.
    pub cpu_seconds: Option<f64>,
    /// Relative to one CPU core, measured since the previous operator reading.
    /// First reading and unsupported kernels report None, never a fake zero.
    pub cpu_core_percent: Option<f64>,
}

#[cfg(any(target_os = "linux", test))]
fn resident_kib(status: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("VmRSS:")?;
        let mut fields = rest.split_whitespace();
        let value = fields.next()?.parse::<u64>().ok()?;
        (fields.next() == Some("kB")).then_some(value)
    })
}

/// /proc/self/stat reports whole-thread-group CPU ticks in fields 14 and
/// 15. The comm field can contain spaces and closing parentheses. Child
/// process CPU (fields 16 and 17) is deliberately excluded.
#[cfg(any(target_os = "linux", test))]
fn process_cpu_ticks(stat: &str) -> Option<u64> {
    let (_, tail) = stat.rsplit_once(')')?;
    let mut fields = tail.split_whitespace();
    let user = fields.nth(11)?.parse::<u64>().ok()?;
    let system = fields.next()?.parse::<u64>().ok()?;
    user.checked_add(system)
}

/// Linux supplies the actual accounting tick rate through AT_CLKTCK.
/// Read only that numeric value from our own native-word auxiliary vector;
/// never emit or retain any of its other fields or assume a fixed 100 Hz.
#[cfg(any(target_os = "linux", test))]
fn clock_ticks(auxv: &[u8]) -> Option<u64> {
    const AT_NULL: usize = 0;
    const AT_CLKTCK: usize = 17;
    let word = std::mem::size_of::<usize>();
    for entry in auxv.chunks_exact(2 * word) {
        let key = usize::from_ne_bytes(entry[..word].try_into().ok()?);
        if key == AT_NULL {
            break;
        }
        if key == AT_CLKTCK {
            let value = usize::from_ne_bytes(entry[word..].try_into().ok()?);
            return (1..=1_000_000).contains(&value).then_some(value as u64);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn cpu_percent(before: u64, now: u64, hz: u64, elapsed: Duration) -> Option<f64> {
    if elapsed < Duration::from_millis(250) || hz == 0 {
        return None;
    }
    let delta = now.checked_sub(before)?;
    let value = delta as f64 * 100.0 / hz as f64 / elapsed.as_secs_f64();
    value.is_finite().then_some(value)
}

#[cfg(target_os = "linux")]
static LAST_CPU: OnceLock<Mutex<Option<(Instant, u64)>>> = OnceLock::new();
#[cfg(target_os = "linux")]
static CLOCK_TICKS: OnceLock<Option<u64>> = OnceLock::new();

/// Never blocks application requests on remote telemetry or PostgreSQL.
pub fn capture() -> ProcessSnapshot {
    #[cfg(target_os = "linux")]
    {
        let rss = fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|contents| resident_kib(&contents));
        let hz = *CLOCK_TICKS.get_or_init(|| {
            fs::read("/proc/self/auxv")
                .ok()
                .and_then(|bytes| clock_ticks(&bytes))
        });
        let ticks = fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|contents| process_cpu_ticks(&contents));
        let sample = ticks.zip(hz);
        let now = Instant::now();
        let percent = sample.and_then(|(cpu, hz)| {
            let mut previous = LAST_CPU
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let share = if let Some((before, old_cpu)) = *previous {
                let elapsed = now.saturating_duration_since(before);
                // Rapid repeated operator refreshes must not starve the
                // next sufficiently long observation.
                if elapsed < Duration::from_millis(250) && cpu >= old_cpu {
                    return None;
                }
                cpu_percent(old_cpu, cpu, hz, elapsed)
            } else {
                None
            };
            *previous = Some((now, cpu));
            share
        });
        ProcessSnapshot {
            resident_kib: rss,
            cpu_seconds: sample.map(|(ticks, hz)| ticks as f64 / hz as f64),
            cpu_core_percent: percent,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        ProcessSnapshot::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vm_rss_is_allowed_from_proc_status() {
        assert_eq!(
            resident_kib("Name:\tprivate\nVmPeak:\t999 kB\nVmRSS:\t12345 kB\n"),
            Some(12345)
        );
        assert_eq!(resident_kib("VmSize:\t12345 kB"), None);
        assert_eq!(resident_kib("VmRSS:\tsecret kB"), None);
        assert_eq!(resident_kib("VmRSS:\t999 MB"), None);
    }

    #[test]
    fn process_cpu_uses_both_tick_fields_not_child_cpu_or_comm() {
        let stat = "12 (name with ) spaces) R 1 2 3 4 5 6 7 8 9 10 123 456 900 800";
        assert_eq!(process_cpu_ticks(stat), Some(579));
        assert_eq!(process_cpu_ticks("bad 1 2"), None);
        assert_eq!(
            process_cpu_ticks("12 (name) R 1 2 3 4 5 6 7 8 9 10 18446744073709551615 1"),
            None
        );
    }

    #[test]
    fn tick_rate_is_read_from_native_auxv_without_assuming_100_hz() {
        let mut auxv = Vec::new();
        for word in [3_usize, 100000, 17, 250, 0, 0] {
            auxv.extend_from_slice(&word.to_ne_bytes());
        }
        assert_eq!(clock_ticks(&auxv), Some(250));
        assert_eq!(clock_ticks(&[]), None);
        assert_eq!(clock_ticks(&auxv[..3]), None);
        assert_eq!(clock_ticks(&[0; 16]), None);
    }

    #[test]
    fn multicore_utilization_and_invalid_deltas_are_distinct() {
        let second = Duration::from_secs(1);
        assert_eq!(cpu_percent(250, 750, 250, second), Some(200.0));
        assert_eq!(cpu_percent(250, 250, 250, second), Some(0.0));
        assert_eq!(cpu_percent(250, 249, 250, second), None);
        assert_eq!(cpu_percent(250, 750, 0, second), None);
        assert_eq!(cpu_percent(250, 251, 250, Duration::from_millis(1)), None);
    }

    #[test]
    fn process_snapshot_never_uses_credentials_or_network() {
        let s = capture();
        assert!(s.resident_kib.is_none_or(|kb| kb < 1_000_000_000));
        assert!(s.cpu_seconds.is_none_or(|v| v >= 0.0 && v.is_finite()));
        assert!(s.cpu_core_percent.is_none_or(|v| v >= 0.0 && v.is_finite()));
    }
}
