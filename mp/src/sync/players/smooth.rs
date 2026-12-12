// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-remote-player smoothness counters written to the main log every [`SMOOTH_LOG_INTERVAL`],
//! so a shared log shows *why* a player looked jerky: missing updates (network), large position
//! error (prediction), or snaps (teleports).

use std::time::{Duration, Instant};

/// How often each remote player's smoothness line is written.
pub const SMOOTH_LOG_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default)]
pub struct SmoothStats {
    states: u32,
    last_rx: Option<Instant>,
    max_gap: Duration,
    /// Gaps over 250 ms (≥ 7 missed updates at 30 Hz): visible stutter.
    long_gaps: u32,
    teleports: u32,
    err_sum: f32,
    err_max: f32,
    err_n: u32,
    window_start: Option<Instant>,
}

impl SmoothStats {
    /// A new state arrived from this player.
    pub fn on_state(&mut self, now: Instant) {
        self.window_start.get_or_insert(now);
        if let Some(prev) = self.last_rx {
            let gap = now.saturating_duration_since(prev);
            self.max_gap = self.max_gap.max(gap);
            if gap > Duration::from_millis(250) {
                self.long_gaps += 1;
            }
        }
        self.last_rx = Some(now);
        self.states += 1;
    }

    /// Distance between the copy and where the player really is, this frame.
    pub fn on_error(&mut self, err_m: f32) {
        if err_m.is_finite() {
            self.err_sum += err_m;
            self.err_max = self.err_max.max(err_m);
            self.err_n += 1;
        }
    }

    pub fn on_teleport(&mut self) {
        self.teleports += 1;
    }

    /// The summary line when the window is over (then starts a new window).
    pub fn line_due(&mut self, now: Instant, who: impl FnOnce() -> String, buffer_delay_ms: f64) -> Option<String> {
        let start = self.window_start?;
        let secs = now.saturating_duration_since(start).as_secs_f32();
        if secs < SMOOTH_LOG_INTERVAL.as_secs_f32() {
            return None;
        }
        let avg_err = if self.err_n > 0 { self.err_sum / self.err_n as f32 } else { 0.0 };
        let line = format!(
            "[smooth] {}: {:.1} updates/s, longest gap {} ms, stutters(>250ms) {}, copy error avg {avg_err:.2} m max {:.2} m, teleports {}, buffer delay {buffer_delay_ms:.0} ms",
            who(),
            self.states as f32 / secs.max(0.001),
            self.max_gap.as_millis(),
            self.long_gaps,
            self.err_max,
            self.teleports,
        );
        *self = Self { last_rx: self.last_rx, window_start: Some(now), ..Self::default() };
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_reports_rate_gaps_error_and_resets() {
        let t0 = Instant::now();
        let mut s = SmoothStats::default();
        assert!(s.line_due(t0, || "sam".to_owned(), 120.0).is_none(), "no window before the first state");
        for i in 0..30u64 {
            s.on_state(t0 + Duration::from_millis(i * 33));
        }
        s.on_state(t0 + Duration::from_millis(29 * 33 + 400)); // one stutter
        s.on_error(0.5);
        s.on_error(1.5);
        s.on_teleport();
        assert!(s.line_due(t0 + Duration::from_secs(10), || "sam".to_owned(), 120.0).is_none());
        let line = s.line_due(t0 + SMOOTH_LOG_INTERVAL, || "sam".to_owned(), 120.0).expect("due");
        assert!(line.contains("longest gap 400 ms"), "{line}");
        assert!(line.contains("stutters(>250ms) 1"), "{line}");
        assert!(line.contains("avg 1.00 m max 1.50 m, teleports 1, buffer delay 120 ms"), "{line}");
        assert!(s.line_due(t0 + SMOOTH_LOG_INTERVAL + Duration::from_secs(1), || "sam".to_owned(), 120.0).is_none(), "reset");
    }
}
