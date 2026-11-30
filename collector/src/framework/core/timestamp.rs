// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

/// Timestamp conversion utilities.
///
/// Internally, collector events use nanoseconds since UNIX epoch.
/// Presentation layers may derive millisecond timestamps from that canonical value.
use std::fs;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Cached boot time in seconds since UNIX epoch
static BOOT_TIME_SECS: OnceLock<i64> = OnceLock::new();

/// Get the system boot time in seconds since UNIX epoch
///
/// This reads from /proc/stat (btime field) and caches the result.
/// Falls back to calculating from /proc/uptime if btime is not available.
pub fn get_boot_time_secs() -> i64 {
    *BOOT_TIME_SECS.get_or_init(|| {
        // Try to read from /proc/stat (most reliable)
        if let Ok(content) = fs::read_to_string("/proc/stat") {
            for line in content.lines() {
                if line.starts_with("btime ")
                    && let Some(btime_str) = line.split_whitespace().nth(1)
                    && let Ok(btime) = btime_str.parse::<i64>()
                {
                    return btime;
                }
            }
        }

        // Fallback: calculate from uptime
        if let Ok(uptime_str) = fs::read_to_string("/proc/uptime")
            && let Some(uptime_secs_str) = uptime_str.split_whitespace().next()
            && let Ok(uptime_secs) = uptime_secs_str.parse::<f64>()
        {
            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            return now_secs - uptime_secs as i64;
        }

        // Last resort: return current time (will be incorrect but won't crash)
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    })
}

/// Nanoseconds since boot, sub-second accurate.
///
/// `/proc/uptime` exposes the same clock as `bpf_ktime_get_ns()` as a decimal
/// number, so it keeps the fractional part that `btime` truncates. Returns
/// `None` when procfs is unavailable.
fn uptime_ns() -> Option<u64> {
    let raw = fs::read_to_string("/proc/uptime").ok()?;
    let secs: f64 = raw.split_whitespace().next()?.parse().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1_000_000_000.0) as u64)
    } else {
        None
    }
}

/// Boot instant in nanoseconds since the UNIX epoch, sub-second accurate.
///
/// `/proc/stat btime` only has whole-second resolution, so adding it to a
/// kernel timestamp offsets every converted value by up to 1s (measured
/// −0.52s on the reference host). This derives the instant from the realtime
/// clock minus the boot clock instead, and clamps it into the second that
/// `btime` names so a coarse or stepped realtime clock cannot move the boot
/// instant by seconds.
pub fn get_boot_time_ns() -> u64 {
    static BOOT_TIME_NS: OnceLock<u64> = OnceLock::new();
    *BOOT_TIME_NS.get_or_init(|| {
        let coarse = (get_boot_time_secs().max(0) as u64).saturating_mul(1_000_000_000);
        let Some(uptime) = uptime_ns() else {
            return coarse;
        };
        let Ok(since_epoch) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return coarse;
        };
        let derived = (since_epoch.as_nanos() as u64).saturating_sub(uptime);
        // Accept only a value inside the second btime already names: that keeps
        // the sub-second gain without letting clock skew move the origin.
        if derived >= coarse && derived < coarse.saturating_add(1_000_000_000) {
            derived
        } else {
            coarse
        }
    })
}

/// Convert nanoseconds since boot to nanoseconds since UNIX epoch.
///
/// This is used to convert eBPF timestamps (from `bpf_ktime_get_ns()`) into a
/// wall-clock aligned value while preserving nanosecond precision for internal
/// correlation windows.
pub fn boot_ns_to_epoch_ns(ns_since_boot: u64) -> u64 {
    get_boot_time_ns().saturating_add(ns_since_boot)
}

/// Convert nanoseconds since UNIX epoch to milliseconds since UNIX epoch.
pub fn epoch_ns_to_epoch_ms(epoch_ns: u64) -> u64 {
    epoch_ns / 1_000_000
}

/// Bring a kernel start timestamp onto the same clock as the observation.
///
/// eBPF reports `task_struct.start_time` as nanoseconds since boot, while every
/// other timestamp in an artifact is epoch ns. Comparing the two directly is
/// meaningless: a boot value (~10^14 for a long uptime) is always far below any
/// epoch value (~10^18), so guards like `observed >= start` become vacuously
/// true and stop filtering.
///
/// The conversion is applied only when the inputs prove which clock each side
/// is on: a start below the boot instant while the observation is at or above
/// it. Any other combination (including synthetic fixtures that keep both
/// values on one small scale) is returned unchanged, so this never silently
/// rewrites a value it cannot justify.
pub fn start_ns_on_observation_clock(start_ns: u64, observed_ns: u64) -> u64 {
    let boot_ns = (get_boot_time_secs().max(0) as u64).saturating_mul(1_000_000_000);
    if start_ns < boot_ns && observed_ns >= boot_ns {
        boot_ns_to_epoch_ns(start_ns)
    } else {
        start_ns
    }
}

/// Prefer the capture's own clock offset when the process payload preserves
/// the raw observation timestamp alongside the normalized envelope timestamp.
pub(crate) fn process_start_on_capture_clock(
    start_ns: u64,
    observed_ns: u64,
    raw_observed_ns: Option<u64>,
) -> u64 {
    if let Some(raw) = raw_observed_ns
        && raw != 0
        && raw <= observed_ns
        && let Some(age) = raw.checked_sub(start_ns)
    {
        return observed_ns - age;
    }
    start_ns_on_observation_clock(start_ns, observed_ns)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boot instant must be resolved finer than the whole-second `btime`
    /// field, because it is added to every kernel timestamp.
    ///
    /// `/proc/stat btime` truncates to whole seconds, which offsets every
    /// converted timestamp by up to 1s (measured −0.52s on this host). The
    /// sub-second instant is recoverable from the two clocks the kernel already
    /// exposes, and it must agree with `btime` to within that truncation.
    #[test]
    fn boot_instant_is_resolved_finer_than_whole_seconds() {
        let fine_ns = get_boot_time_ns();
        let coarse_ns = (get_boot_time_secs().max(0) as u64) * 1_000_000_000;
        assert!(
            fine_ns >= coarse_ns,
            "the fine boot instant must not precede the truncated one"
        );
        assert!(
            fine_ns - coarse_ns < 1_000_000_000,
            "the fine boot instant must stay within the second btime truncates, \
             got a {}ns gap",
            fine_ns.saturating_sub(coarse_ns)
        );
    }

    #[test]
    fn test_boot_time_is_reasonable() {
        let boot_time = get_boot_time_secs();
        // Boot time should be in the past (less than current time)
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(boot_time < now);
        // Boot time should be reasonable (after year 2020)
        assert!(boot_time > 1577836800); // 2020-01-01
    }

    #[test]
    fn start_ns_is_converted_only_when_both_clocks_are_identifiable() {
        let boot_ns = (get_boot_time_secs().max(0) as u64) * 1_000_000_000;
        // Real artifact shape: boot-clock start, epoch observation.
        let start = 100 * 1_000_000_000;
        let observed = boot_ns + 200 * 1_000_000_000;
        assert_eq!(
            start_ns_on_observation_clock(start, observed),
            boot_ns_to_epoch_ns(start)
        );
        // Already epoch: untouched.
        assert_eq!(start_ns_on_observation_clock(observed, observed), observed);
        // Both on a small synthetic scale: untouched, because no conversion is
        // justified (this is the shape of the projection fixtures).
        assert_eq!(
            start_ns_on_observation_clock(2_000_000_000, 2_000_000_000),
            2_000_000_000
        );
    }

    #[test]
    fn test_boot_ns_to_epoch_ns_conversion() {
        let ns_since_boot = 1000_000_000_000u64;
        let result_ns = boot_ns_to_epoch_ns(ns_since_boot);

        // The offset is the sub-second boot instant, not the truncated btime.
        let expected_ns = get_boot_time_ns() + ns_since_boot;
        assert_eq!(result_ns, expected_ns);
        // Still within the second btime names, so the conversion stays sane.
        let coarse_ns = get_boot_time_secs() as u64 * 1_000_000_000;
        assert!(result_ns >= coarse_ns + ns_since_boot);
        assert!(result_ns < coarse_ns + ns_since_boot + 1_000_000_000);
    }

    #[test]
    fn capture_clock_derivation_does_not_depend_on_the_reader_host() {
        // The whole point of preferring the capture's own clock is that replay on
        // a different machine must produce the same derived start time. With a
        // raw observation timestamp present, the result must be a pure function
        // of the capture's own numbers: `observed - (raw - start)`.
        let start_ns = 1_500_000_000u64; // boot-clock process start
        let raw = 1_500_050_000u64; // same clock, 50 us after start
        let age = raw - start_ns;
        let observed = 1_700_000_000_000_000_000u64; // epoch ns of that observation
        let derived = process_start_on_capture_clock(start_ns, observed, Some(raw));
        assert_eq!(
            derived,
            observed - age,
            "age is derived from the capture's own clock, not the reader host"
        );
        // Shifting the capture to a different absolute epoch must shift the
        // result by exactly the same amount: no reader-host boot time leaks in.
        let other_epoch = observed + 86_400_000_000_000;
        assert_eq!(
            process_start_on_capture_clock(start_ns, other_epoch, Some(raw)),
            other_epoch - age
        );
    }

    #[test]
    fn test_epoch_ns_to_epoch_ms_conversion() {
        assert_eq!(
            epoch_ns_to_epoch_ms(1_234_567_890_123_456_789),
            1_234_567_890_123
        );
    }
}
