//! Environment-gated frame draw timing diagnostics (`CCR_GPUI_FRAME_DIAGNOSTICS`).
//!
//! 默认关闭且无每帧分配/记录开销；开启后在 `Shell::render` 到根元素绘制结束之间
//! 采样帧耗时，按时间窗或样本上限向 stderr 周期性输出 p50 / p95 / max 与样本数，
//! 永不输出会话正文、路径或凭据。

use gpui_kit::{Canvas, Styled, canvas};
use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Environment variable that enables periodic native frame timing diagnostics.
pub const ENV_VAR: &str = "CCR_GPUI_FRAME_DIAGNOSTICS";

/// Environment variable that selectively disables attribution layers while
/// [`ENV_VAR`] is enabled (`chrome`, `heatmap`, `insights`, `material`).
pub const DIAG_DISABLE_ENV_VAR: &str = "CCR_GPUI_DIAG_DISABLE";

/// Attribution switches for native A/B measurements; all flags remain `false`
/// unless frame diagnostics are explicitly enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiagOverrides {
    pub skip_chrome: bool,
    pub skip_heatmap: bool,
    pub skip_insights: bool,
    pub skip_material: bool,
}

/// Parses [`DIAG_DISABLE_ENV_VAR`]. Always returns all-`false` when
/// `diagnostics_enabled` is `false` so default appearance and behavior never change.
pub fn parse_diag_overrides(diagnostics_enabled: bool, value: Option<&OsStr>) -> DiagOverrides {
    if !diagnostics_enabled {
        return DiagOverrides::default();
    }
    let Some(value) = value else {
        return DiagOverrides::default();
    };
    let text = value.to_string_lossy();
    let mut out = DiagOverrides::default();
    for raw in text.split(',') {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chrome" => out.skip_chrome = true,
            "heatmap" => out.skip_heatmap = true,
            "insights" => out.skip_insights = true,
            "material" => out.skip_material = true,
            _ => {}
        }
    }
    out
}

/// Default reporting cadence when frame diagnostics are enabled.
pub const DEFAULT_REPORT_INTERVAL: Duration = Duration::from_secs(1);

/// Upper bound on buffered frame samples per reporting window.
pub const DEFAULT_MAX_SAMPLES: usize = 512;

static ENABLED: OnceLock<bool> = OnceLock::new();
static OVERRIDES: OnceLock<DiagOverrides> = OnceLock::new();
static RECORDER: OnceLock<Mutex<FrameTimingRecorder>> = OnceLock::new();

/// Snapshot emitted for one completed diagnostic reporting window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTimingReport {
    pub samples: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl FrameTimingReport {
    /// Formats a single privacy-safe stderr diagnostic line containing only
    /// sample count and millisecond percentiles.
    pub fn format_line(self) -> String {
        format!(
            "CCR native frame timing: samples={} p50={:.2}ms p95={:.2}ms max={:.2}ms",
            self.samples, self.p50_ms, self.p95_ms, self.max_ms
        )
    }
}

/// Bounded per-window frame duration accumulator with nearest-rank percentiles.
pub struct FrameTimingRecorder {
    enabled: bool,
    report_interval: Duration,
    max_samples: usize,
    window_started_at: Option<Instant>,
    samples_ns: Vec<u64>,
}

impl FrameTimingRecorder {
    /// Creates a new recorder. Disabled recorders allocate no sample buffer.
    pub fn new(enabled: bool, report_interval: Duration, max_samples: usize) -> Self {
        Self {
            enabled,
            report_interval,
            max_samples: max_samples.max(1),
            window_started_at: None,
            samples_ns: Vec::new(),
        }
    }

    /// Returns whether this recorder is active.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns the number of currently buffered samples.
    pub fn buffered_len(&self) -> usize {
        self.samples_ns.len()
    }

    /// Returns the currently allocated sample buffer capacity.
    pub fn buffer_capacity(&self) -> usize {
        self.samples_ns.capacity()
    }

    /// Records one completed frame duration at `now`, returning a report if the
    /// reporting window elapsed or reached capacity.
    pub fn record_at(&mut self, duration: Duration, now: Instant) -> Option<FrameTimingReport> {
        if !self.enabled {
            return None;
        }
        if self.samples_ns.is_empty() {
            self.window_started_at = Some(now);
        }
        let nanos = duration.as_nanos().min(u64::MAX as u128) as u64;
        self.samples_ns.push(nanos);
        let elapsed = self.window_started_at.map_or(Duration::ZERO, |started| {
            now.saturating_duration_since(started)
        });
        if self.samples_ns.len() >= self.max_samples || elapsed >= self.report_interval {
            return self.flush();
        }
        None
    }

    /// Flushes any buffered samples into a report and resets the window.
    pub fn flush(&mut self) -> Option<FrameTimingReport> {
        if !self.enabled || self.samples_ns.is_empty() {
            return None;
        }
        let report = summarize_samples_ns(&mut self.samples_ns);
        self.samples_ns.clear();
        self.window_started_at = None;
        report
    }
}

/// Computes nearest-rank p50, p95, and max in milliseconds from nanosecond samples.
pub fn summarize_samples_ns(samples_ns: &mut [u64]) -> Option<FrameTimingReport> {
    if samples_ns.is_empty() {
        return None;
    }
    samples_ns.sort_unstable();
    let count = samples_ns.len();
    let p50 = nearest_rank(samples_ns, 50)?;
    let p95 = nearest_rank(samples_ns, 95)?;
    let max = *samples_ns.last()?;
    Some(FrameTimingReport {
        samples: count,
        p50_ms: ns_to_ms(p50),
        p95_ms: ns_to_ms(p95),
        max_ms: ns_to_ms(max),
    })
}

fn nearest_rank(sorted: &[u64], percentile: usize) -> Option<u64> {
    let rank = (sorted.len().saturating_mul(percentile)).div_ceil(100);
    rank.checked_sub(1)
        .and_then(|index| sorted.get(index).copied())
}

fn ns_to_ms(nanos: u64) -> f64 {
    nanos as f64 / 1_000_000.0
}

/// Parses `CCR_GPUI_FRAME_DIAGNOSTICS` matching opt-in flag conventions.
pub fn parse_enabled(value: Option<&OsStr>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let text = value.to_string_lossy();
    let trimmed = text.trim();
    !trimmed.is_empty()
        && trimmed != "0"
        && !trimmed.eq_ignore_ascii_case("false")
        && !trimmed.eq_ignore_ascii_case("off")
}

/// Cached check for `CCR_GPUI_FRAME_DIAGNOSTICS`. Default is `false`.
#[inline]
pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| parse_enabled(std::env::var_os(ENV_VAR).as_deref()))
}

/// Cached attribution overrides. Short-circuits with zero env lookup when
/// frame diagnostics are disabled.
#[inline]
pub fn overrides() -> DiagOverrides {
    if !enabled() {
        return DiagOverrides::default();
    }
    *OVERRIDES.get_or_init(|| {
        parse_diag_overrides(true, std::env::var_os(DIAG_DISABLE_ENV_VAR).as_deref())
    })
}

/// Diagnostic A/B toggle: skip shell chrome (sidebar, status bar, lens bar).
#[inline]
pub fn skip_chrome() -> bool {
    overrides().skip_chrome
}

/// Diagnostic A/B toggle: skip overview activity heatmap rendering.
#[inline]
pub fn skip_heatmap() -> bool {
    overrides().skip_heatmap
}

/// Diagnostic A/B toggle: skip overview insights row rendering.
#[inline]
pub fn skip_insights() -> bool {
    overrides().skip_insights
}

/// Diagnostic A/B toggle: force the opaque material plan (solid `window-bg`
/// root and the pre-composited token chain).
#[inline]
pub fn skip_material() -> bool {
    overrides().skip_material
}

/// Marks the start of a root frame draw. Returns `None` with zero allocation
/// or clock calls when frame diagnostics are disabled.
#[inline]
pub fn begin_frame() -> Option<Instant> {
    enabled().then(Instant::now)
}

/// Appends a zero-size non-interactive tail canvas that records total CPU draw
/// duration (`Shell::render` + layout + prepaint + paint) once the frame's
/// preceding siblings have painted.
pub fn end_frame_marker(started_at: Instant) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |_, (), _, _| {
            record_frame(started_at.elapsed());
        },
    )
    .absolute()
    .size_0()
}

/// Records a completed frame duration into the process-global recorder when enabled.
pub fn record_frame(duration: Duration) {
    if !enabled() {
        return;
    }
    let recorder = RECORDER.get_or_init(|| {
        Mutex::new(FrameTimingRecorder::new(
            true,
            DEFAULT_REPORT_INTERVAL,
            DEFAULT_MAX_SAMPLES,
        ))
    });
    let report = {
        let mut guard = recorder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.record_at(duration, Instant::now())
    };
    if let Some(report) = report {
        eprintln!("{}", report.format_line());
    }
}

/// Emits any remaining buffered frame samples on shutdown when diagnostics are enabled.
pub fn flush() {
    if !enabled() {
        return;
    }
    let Some(recorder) = RECORDER.get() else {
        return;
    };
    let report = {
        let mut guard = recorder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.flush()
    };
    if let Some(report) = report {
        eprintln!("{}", report.format_line());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn env_flag_defaults_off_and_accepts_explicit_truthy_values() {
        assert!(!parse_enabled(None));
        for disabled in ["", "   ", "0", "false", "FALSE", "off", "Off"] {
            let value = OsString::from(disabled);
            assert!(
                !parse_enabled(Some(value.as_os_str())),
                "expected {disabled:?} to be disabled"
            );
        }
        for enabled in ["1", "true", "TRUE", "yes", "on", "stderr"] {
            let value = OsString::from(enabled);
            assert!(
                parse_enabled(Some(value.as_os_str())),
                "expected {enabled:?} to be enabled"
            );
        }
    }

    #[test]
    fn disabled_recorder_records_and_allocates_nothing() {
        let mut recorder = FrameTimingRecorder::new(false, Duration::from_secs(1), 64);
        let start = Instant::now();
        for step in 0..200 {
            let now = start + Duration::from_millis(step * 20);
            assert_eq!(recorder.record_at(Duration::from_millis(12), now), None);
        }
        assert!(!recorder.is_enabled());
        assert_eq!(recorder.buffered_len(), 0);
        assert_eq!(recorder.buffer_capacity(), 0);
        assert_eq!(recorder.flush(), None);
    }

    #[test]
    fn percentiles_follow_nearest_rank_and_handle_unsorted_inputs() {
        let mut single = [12_500_000_u64];
        assert_eq!(
            summarize_samples_ns(&mut single),
            Some(FrameTimingReport {
                samples: 1,
                p50_ms: 12.5,
                p95_ms: 12.5,
                max_ms: 12.5,
            })
        );

        let mut twenty: Vec<u64> = (1..=20).rev().map(|ms| ms * 1_000_000).collect();
        assert_eq!(
            summarize_samples_ns(&mut twenty),
            Some(FrameTimingReport {
                samples: 20,
                p50_ms: 10.0,
                p95_ms: 19.0,
                max_ms: 20.0,
            })
        );

        let mut hundred: Vec<u64> = (1..=100).map(|ms| ms * 1_000_000).collect();
        // Reverse order to prove sorting before percentile selection.
        hundred.reverse();
        assert_eq!(
            summarize_samples_ns(&mut hundred),
            Some(FrameTimingReport {
                samples: 100,
                p50_ms: 50.0,
                p95_ms: 95.0,
                max_ms: 100.0,
            })
        );
    }

    #[test]
    fn periodic_reports_flush_on_interval_or_capacity_and_reset_window() {
        let mut recorder = FrameTimingRecorder::new(true, Duration::from_secs(1), 4);
        let t0 = Instant::now();

        assert_eq!(recorder.record_at(Duration::from_millis(10), t0), None);
        assert_eq!(
            recorder.record_at(Duration::from_millis(20), t0 + Duration::from_millis(300)),
            None
        );
        assert_eq!(recorder.buffered_len(), 2);

        // Elapsed >= 1s triggers a periodic report and clears the buffer.
        let report = recorder.record_at(Duration::from_millis(30), t0 + Duration::from_secs(1));
        assert_eq!(
            report,
            Some(FrameTimingReport {
                samples: 3,
                p50_ms: 20.0,
                p95_ms: 30.0,
                max_ms: 30.0,
            })
        );
        assert_eq!(recorder.buffered_len(), 0);
        assert_eq!(recorder.flush(), None);

        // Reaching max_samples flushes even before the interval elapses.
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(recorder.record_at(Duration::from_millis(5), t1), None);
        assert_eq!(
            recorder.record_at(Duration::from_millis(15), t1 + Duration::from_millis(10)),
            None
        );
        assert_eq!(
            recorder.record_at(Duration::from_millis(25), t1 + Duration::from_millis(20)),
            None
        );
        let cap_report =
            recorder.record_at(Duration::from_millis(35), t1 + Duration::from_millis(30));
        assert_eq!(
            cap_report,
            Some(FrameTimingReport {
                samples: 4,
                p50_ms: 15.0,
                p95_ms: 35.0,
                max_ms: 35.0,
            })
        );
        assert_eq!(recorder.buffered_len(), 0);
    }

    #[test]
    fn formatted_report_contains_only_timing_stats_and_sample_count() {
        let line = FrameTimingReport {
            samples: 42,
            p50_ms: 14.25,
            p95_ms: 88.5,
            max_ms: 112.0,
        }
        .format_line();
        assert_eq!(
            line,
            "CCR native frame timing: samples=42 p50=14.25ms p95=88.50ms max=112.00ms"
        );
        // Only the fixed ASCII timing summary tokens are emitted.
        assert!(line.is_ascii());
        assert!(!line.contains('\\'));
        assert!(!line.contains('/'));
    }

    #[test]
    fn diag_overrides_require_diagnostics_enabled_and_parse_known_layers() {
        let all = OsString::from("chrome,heatmap,insights,material");
        assert_eq!(
            parse_diag_overrides(false, Some(all.as_os_str())),
            DiagOverrides::default(),
            "disable env must be ignored when frame diagnostics are off"
        );
        assert_eq!(
            parse_diag_overrides(true, None),
            DiagOverrides::default(),
            "absent disable env keeps all layers enabled"
        );
        let mixed = OsString::from(" chrome , HEATMAP , unknown , insights ");
        assert_eq!(
            parse_diag_overrides(true, Some(mixed.as_os_str())),
            DiagOverrides {
                skip_chrome: true,
                skip_heatmap: true,
                skip_insights: true,
                skip_material: false,
            }
        );
        let mat = OsString::from("material");
        assert_eq!(
            parse_diag_overrides(true, Some(mat.as_os_str())),
            DiagOverrides {
                skip_chrome: false,
                skip_heatmap: false,
                skip_insights: false,
                skip_material: true,
            }
        );
    }
}
