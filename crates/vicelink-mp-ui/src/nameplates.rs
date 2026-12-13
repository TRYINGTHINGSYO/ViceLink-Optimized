// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal floating player nameplates for GotTwoApples MP.
//!
//! Renders each visible remote player's name (white, friends green) with the
//! shader's built-in 1 px dark drop-shadow above their head, and a thin health
//! bar under it when the player's health is known (PvP sessions).
//!
//! Communication from the game thread (`MainTick`) to the D3D12 `Present`
//! thread uses a small fixed-cap buffer protected by an atomic count +
//! `try_lock` reader so `Present` never blocks and does zero work when no
//! nameplates are visible.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Instant;

use crate::font::FontAtlas;
use crate::layout::{QuadBuilder, resolution_scale};
use crate::quad::{QuadInstance, Rgba};

/// Maximum number of player nameplates stored and drawn per frame.
pub const MAX_NAMEPLATES: usize = 32;

/// Maximum UTF-8 characters shown in a single floating nameplate.
pub const MAX_NAMEPLATE_LABEL_CHARS: usize = 24;

/// Maximum glyph quads dedicated to world nameplates so HUD and menu always
/// retain ample headroom within `MAX_QUADS` (2048).
pub const MAX_NAMEPLATE_QUADS: usize = 160;

/// Milliseconds without a `MainTick` publish before cached nameplates auto-hide
/// (e.g. while the game is paused or showing the pause map).
pub const NAMEPLATE_STALE_MS: u64 = 250;

/// Small plain white text color for floating nameplates.
pub const COLOR_NAMEPLATE: Rgba = Rgba::new(255, 255, 255, 240);

/// Base logical font size at 1080p for floating nameplates.
pub const NAMEPLATE_FONT_BASE_PX: f32 = 13.0;

/// One projected remote player nameplate published from `MainTick`.
#[derive(Clone, Debug, PartialEq)]
pub struct NameplateEntry {
    /// Sanitized, truncated player name.
    pub label: String,
    /// Horizontal normalized coordinate multiplied by viewport aspect (`ndc_x * aspect`).
    pub x_by_aspect: f32,
    /// Vertical NDC coordinate in `[-1.0, 1.0]` (`+1` = top, `-1` = bottom).
    pub ndc_y: f32,
    /// 3D distance from camera in meters (used for closest-first priority).
    pub dist_m: f32,
    /// Health `0..=100` for the bar under the name (`None` = no bar).
    pub health_pct: Option<u8>,
    /// Friend: the name is drawn green.
    pub friend: bool,
}

/// Friend name color (matches the menu's signal green).
pub const COLOR_NAMEPLATE_FRIEND: Rgba = Rgba::new(120, 230, 150, 245);
const BAR_BG: Rgba = Rgba::new(8, 10, 14, 170);
const BAR_GREEN: Rgba = Rgba::new(91, 214, 138, 240);
const BAR_AMBER: Rgba = Rgba::new(242, 184, 75, 240);
const BAR_RED: Rgba = Rgba::new(242, 109, 109, 240);

/// Fill color of a health bar at `pct`.
pub fn health_bar_color(pct: u8) -> Rgba {
    match pct {
        51..=u8::MAX => BAR_GREEN,
        26..=50 => BAR_AMBER,
        _ => BAR_RED,
    }
}

/// Sanitizes and truncates a player name for a floating nameplate.
///
/// Strips control characters and NUL bytes, trims surrounding whitespace,
/// limits to [`MAX_NAMEPLATE_LABEL_CHARS`] Unicode scalar values (appending
/// `"..."` when truncated), and returns an empty string if nothing printable
/// remains.
pub fn truncate_nameplate_label(raw: &str) -> String {
    truncate_nameplate_label_to(raw, MAX_NAMEPLATE_LABEL_CHARS)
}

/// Same as [`truncate_nameplate_label`] with an explicit character cap.
pub fn truncate_nameplate_label_to(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\0' && !c.is_control())
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_owned();
    }
    if max_chars <= 3 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 3).collect();
    let trimmed_len = out.trim_end().len();
    out.truncate(trimmed_len);
    out.push_str("...");
    out
}

/// Emits plain shadowed white text quads for `entries` onto a `viewport_w × viewport_h` canvas.
///
/// Pure and deterministic (no D3D/OS/global state). Entries outside the screen
/// frustum (`|ndc_x| > 1.0` or `|ndc_y| > 1.0`) or with empty labels are skipped.
pub fn build_nameplate_quads(
    entries: &[NameplateEntry],
    atlas: &FontAtlas,
    viewport_w: u32,
    viewport_h: u32,
    max_quads: usize,
) -> Vec<QuadInstance> {
    if entries.is_empty() || viewport_w == 0 || viewport_h == 0 || max_quads == 0 {
        return Vec::new();
    }

    let vw = viewport_w as f32;
    let vh = viewport_h as f32;
    let aspect = vw / vh;
    if !aspect.is_finite() || aspect <= 0.1 {
        return Vec::new();
    }

    let scale = resolution_scale(viewport_h);
    let font_px = (NAMEPLATE_FONT_BASE_PX * scale).round();
    let cap = max_quads.min(crate::quad::MAX_QUADS);
    let mut builder = QuadBuilder::with_limit(atlas, cap);

    for entry in entries.iter().take(MAX_NAMEPLATES) {
        if builder.len() >= cap {
            break;
        }
        if entry.label.is_empty()
            || !entry.x_by_aspect.is_finite()
            || !entry.ndc_y.is_finite()
            || entry.ndc_y.abs() > 1.0
        {
            continue;
        }
        let ndc_x = entry.x_by_aspect / aspect;
        if !ndc_x.is_finite() || ndc_x.abs() > 1.0 {
            continue;
        }

        let anchor_x = (ndc_x * 0.5 + 0.5) * vw;
        let anchor_y = (0.5 - entry.ndc_y * 0.5) * vh;
        let ext = atlas.measure_text(font_px, &entry.label);
        if ext.width <= 0.0 || ext.height <= 0.0 {
            continue;
        }

        let tx = (anchor_x - ext.width * 0.5).round();
        let ty = (anchor_y - ext.height).round();
        // Skip if text falls completely outside the viewport.
        if tx + ext.width <= 0.0 || tx >= vw || ty + ext.height <= 0.0 || ty >= vh {
            continue;
        }

        let color = if entry.friend { COLOR_NAMEPLATE_FRIEND } else { COLOR_NAMEPLATE };
        if let Some(pct) = entry.health_pct {
            let bw = (46.0 * scale).round().max(ext.width.min(80.0 * scale)).round();
            let bh = (4.0 * scale).round().max(2.0);
            let bx = (anchor_x - bw * 0.5).round();
            // Name sits above the bar so the bar stays at the head anchor.
            let by = (anchor_y - bh).round();
            let ty = (by - ext.height - (2.0 * scale).round()).round();
            // 0.15.0: a rounded track with a rounded fill.
            builder.push_round_rect(bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0, (bh + 2.0) * 0.5, BAR_BG);
            let fill = (bw * f32::from(pct.min(100)) / 100.0).round();
            if fill > 0.0 {
                builder.push_round_rect(bx, by, fill.max(bh), bh, bh * 0.5, health_bar_color(pct));
            }
            builder.push_text(tx, ty, font_px, &entry.label, color, true);
        } else {
            builder.push_text(tx, ty, font_px, &entry.label, color, true);
        }
    }

    builder.finish()
}

// ---------------------------------------------------------------------------
// Process-wide non-blocking MainTick -> Present nameplate channel
// ---------------------------------------------------------------------------

pub(crate) struct RendererWake {
    pub wants_draw: AtomicBool,
    pub has_ui_quads: AtomicBool,
}

struct NameplateSlot {
    entries: Vec<NameplateEntry>,
    generation: u64,
}

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
static NAMEPLATE_COUNT: AtomicU32 = AtomicU32::new(0);
static LAST_PUBLISH_MS: AtomicU64 = AtomicU64::new(0);
static LAST_VIEWPORT_W: AtomicU32 = AtomicU32::new(1920);
static LAST_VIEWPORT_H: AtomicU32 = AtomicU32::new(1080);

static NAMEPLATE_SLOT: LazyLock<Mutex<NameplateSlot>> = LazyLock::new(|| {
    Mutex::new(NameplateSlot {
        entries: Vec::with_capacity(MAX_NAMEPLATES),
        generation: 0,
    })
});

static WAKE_LIST: LazyLock<Mutex<Vec<Weak<RendererWake>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

#[inline]
fn monotonic_ms() -> u64 {
    EPOCH.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

pub(crate) fn register_renderer_wake(wake: &Arc<RendererWake>) {
    if let Ok(mut list) = WAKE_LIST.lock() {
        list.retain(|w| w.strong_count() > 0);
        list.push(Arc::downgrade(wake));
    }
}

fn notify_renderers(has_nameplates: bool) {
    if let Ok(mut list) = WAKE_LIST.try_lock() {
        list.retain(|w| {
            let Some(target) = w.upgrade() else {
                return false;
            };
            let draw = has_nameplates || target.has_ui_quads.load(Ordering::Acquire);
            target.wants_draw.store(draw, Ordering::Release);
            true
        });
    }
}

/// Records the swapchain's latest `(width, height)` from `OverlayRenderer::record`
/// so `MainTick` can perform aspect-accurate horizontal culling.
#[inline]
pub(crate) fn record_viewport_size(width: u32, height: u32) {
    if width > 0 && height > 0 {
        LAST_VIEWPORT_W.store(width, Ordering::Relaxed);
        LAST_VIEWPORT_H.store(height, Ordering::Relaxed);
    }
}

/// Returns the most recently observed swapchain `(width, height)` (defaults to `1920×1080`).
#[inline]
pub fn last_viewport_size() -> (u32, u32) {
    (
        LAST_VIEWPORT_W.load(Ordering::Relaxed).max(1),
        LAST_VIEWPORT_H.load(Ordering::Relaxed).max(1),
    )
}

/// Lock-free count of currently published nameplates (`0` when idle / no peers).
#[inline]
pub fn active_nameplate_count() -> u32 {
    NAMEPLATE_COUNT.load(Ordering::Acquire)
}

/// Publishes the current frame's visible nameplates from the game thread (`MainTick`).
///
/// Bounded to [`MAX_NAMEPLATES`]. Updates `OverlayRenderer::wants_draw` so idle
/// frames stay strictly 0.000 ms while visible nameplates render immediately.
pub fn publish_nameplates(entries: &[NameplateEntry]) {
    let clamped_len = entries.len().min(MAX_NAMEPLATES);
    if clamped_len == 0 {
        clear_nameplates();
        return;
    }

    let now_ms = monotonic_ms();
    {
        let mut slot = NAMEPLATE_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.entries.clear();
        slot.entries.extend_from_slice(&entries[..clamped_len]);
        slot.generation = slot.generation.wrapping_add(1).max(1);
    }
    LAST_PUBLISH_MS.store(now_ms, Ordering::Release);
    NAMEPLATE_COUNT.store(clamped_len as u32, Ordering::Release);
    notify_renderers(true);
}

/// Clears all published nameplates (call on session end, disable, or when no peers are visible).
pub fn clear_nameplates() {
    let prev = NAMEPLATE_COUNT.swap(0, Ordering::AcqRel);
    if prev != 0 {
        let mut slot = NAMEPLATE_SLOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.entries.clear();
        slot.generation = slot.generation.wrapping_add(1).max(1);
    }
    notify_renderers(false);
}

/// Non-blocking snapshot read for the D3D12 `Present` thread.
///
/// - Fast path: if `active_nameplate_count() == 0`, clears `out` and returns `Some(0)` with zero locks.
/// - Auto-hides stale snapshots older than [`NAMEPLATE_STALE_MS`] (e.g. pause menu open).
/// - Uses `try_lock()` so `Present` never blocks on the game thread; returns `None` if contended.
pub(crate) fn try_read_nameplates_into(out: &mut Vec<NameplateEntry>) -> Option<u64> {
    if NAMEPLATE_COUNT.load(Ordering::Acquire) == 0 {
        out.clear();
        return Some(0);
    }
    let last_ms = LAST_PUBLISH_MS.load(Ordering::Acquire);
    let now_ms = monotonic_ms();
    if now_ms.saturating_sub(last_ms) > NAMEPLATE_STALE_MS {
        out.clear();
        return Some(0);
    }
    let slot = NAMEPLATE_SLOT.try_lock().ok()?;
    out.clear();
    out.extend_from_slice(&slot.entries);
    Some(slot.generation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_nameplate_label_handles_whitespace_control_chars_and_unicode() {
        assert_eq!(truncate_nameplate_label("  Tide \n\0 "), "Tide");
        assert_eq!(truncate_nameplate_label("   \t\r\n\0 "), "");
        assert_eq!(truncate_nameplate_label("Short"), "Short");

        let long = "PlayerWithAnExtremelyLongDisplayNameForTesting";
        let truncated = truncate_nameplate_label(long);
        assert!(truncated.ends_with("..."), "got {truncated:?}");
        assert!(truncated.chars().count() <= MAX_NAMEPLATE_LABEL_CHARS);

        let unicode = "Élodie·Ángel·José·María·François";
        let u_trunc = truncate_nameplate_label_to(unicode, 12);
        assert!(u_trunc.ends_with("..."), "got {u_trunc:?}");
        assert!(u_trunc.chars().count() <= 12);

        assert_eq!(truncate_nameplate_label_to("Abcdef", 3), "Abc");
        assert_eq!(truncate_nameplate_label_to("Abcdef", 0), "");
    }

    #[test]
    fn build_nameplate_quads_emits_only_shadowed_white_text_and_culls_offscreen() {
        let atlas = FontAtlas::builtin();
        let entries = vec![
            NameplateEntry {
                label: "Lucia".into(),
                x_by_aspect: 0.0,
                ndc_y: 0.0,
                dist_m: 12.0,
                health_pct: None,
                friend: false,
            },
            // Off-screen right (aspect 16/9 = 1.777, x_by_aspect 3.0 -> ndc_x > 1.0).
            NameplateEntry {
                label: "OffscreenRight".into(),
                x_by_aspect: 3.0,
                ndc_y: 0.0,
                dist_m: 15.0,
                health_pct: None,
                friend: false,
            },
            // Off-screen top (ndc_y > 1.0).
            NameplateEntry {
                label: "OffscreenTop".into(),
                x_by_aspect: 0.0,
                ndc_y: 1.2,
                dist_m: 20.0,
                health_pct: None,
                friend: false,
            },
        ];

        let quads = build_nameplate_quads(&entries, &atlas, 1920, 1080, MAX_NAMEPLATE_QUADS);
        // "Lucia" has 5 visible characters; zero boxes, pills, icons, or background rects!
        assert_eq!(quads.len(), 5, "expected exactly 5 text quads for 'Lucia'");
        assert!(
            quads.iter().all(QuadInstance::is_shadowed_text),
            "nameplates must emit ONLY shadowed text quads (no boxes/pills)"
        );
        assert!(
            quads.iter().all(|q| q.rgba == COLOR_NAMEPLATE.to_u32()),
            "nameplates must be plain white text"
        );

        // Centered horizontally around 960 px and placed above vertical center 540 px.
        let min_x = quads.iter().map(|q| q.pos_px[0]).fold(f32::INFINITY, f32::min);
        let max_x = quads
            .iter()
            .map(|q| q.pos_px[0] + q.size_px[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let mid_x = (min_x + max_x) * 0.5;
        assert!((mid_x - 960.0).abs() <= 4.0, "expected centered x~960, got {mid_x}");
        assert!(
            quads.iter().all(|q| q.pos_px[1] < 540.0),
            "nameplate must sit above the head anchor y=540"
        );
    }

    #[test]
    fn health_bar_draws_background_and_colored_fill() {
        let atlas = FontAtlas::builtin();
        let e = |pct: Option<u8>| NameplateEntry {
            label: "Ali".into(),
            x_by_aspect: 0.0,
            ndc_y: 0.0,
            dist_m: 5.0,
            health_pct: pct,
            friend: false,
        };
        let plain = build_nameplate_quads(&[e(None)], &atlas, 1920, 1080, 160).len();
        let full = build_nameplate_quads(&[e(Some(80))], &atlas, 1920, 1080, 160);
        assert_eq!(full.len(), plain + 2, "background + fill");
        let empty = build_nameplate_quads(&[e(Some(0))], &atlas, 1920, 1080, 160).len();
        assert_eq!(empty, plain + 1, "no fill at 0%");
        assert_eq!(health_bar_color(80), BAR_GREEN);
        assert_eq!(health_bar_color(40), BAR_AMBER);
        assert_eq!(health_bar_color(10), BAR_RED);
    }

    #[test]
    fn publish_and_clear_nameplates_updates_count_and_nonblocking_read() {
        clear_nameplates();
        assert_eq!(active_nameplate_count(), 0);

        let mut buf = Vec::new();
        assert_eq!(try_read_nameplates_into(&mut buf), Some(0));
        assert!(buf.is_empty());

        let sample = vec![NameplateEntry {
            label: "Jason".into(),
            x_by_aspect: 0.1,
            ndc_y: 0.2,
            dist_m: 8.5,
            health_pct: None,
                friend: false,
        }];
        publish_nameplates(&sample);
        assert_eq!(active_nameplate_count(), 1);

        let generation = try_read_nameplates_into(&mut buf).expect("read should succeed");
        assert!(generation > 0);
        assert_eq!(buf, sample);

        clear_nameplates();
        assert_eq!(active_nameplate_count(), 0);
        assert_eq!(try_read_nameplates_into(&mut buf), Some(0));
        assert!(buf.is_empty());
    }
}
