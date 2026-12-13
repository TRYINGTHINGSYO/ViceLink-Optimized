// SPDX-License-Identifier: GPL-3.0-or-later
//! Vice Link design system (0.15.0): one calm dark-glass look for every panel the mod draws.
//!
//! - Surfaces: neutral dark glass (`#0F1218` ~88%) with a soft shadow and a 1 px light hairline,
//!   corners 12 px (panels) / 8 px (cards, rows, buttons) / 6 px (chips) / round (pills).
//! - One accent (Vice rose `#FF6FA3`) for the selection and the main key; cyan only as the second
//!   side in duels and for information. Green / amber / red / blue each mean one thing.
//! - Selection is a 15% rose tint plus a 3 px rose bar, never an inverted row.
//! - Type (1080p px, times `resolution_scale`): 26 semibold titles, 18, 14 body, 12 captions,
//!   11 micro caps; countdown numbers 40 semibold.
//! - 4 px spacing grid; panel padding 20.

use crate::layout::QuadBuilder;
use crate::quad::Rgba;

pub(crate) const SURFACE: Rgba = Rgba::new(15, 18, 24, 224);
/// Dialogs and cards that sit on top of other panels.
pub(crate) const SURFACE_SOLID: Rgba = Rgba::new(18, 21, 28, 244);
pub(crate) const RAISED: Rgba = Rgba::new(255, 255, 255, 11);
pub(crate) const RAISED_HI: Rgba = Rgba::new(255, 255, 255, 22);
pub(crate) const HAIRLINE: Rgba = Rgba::new(255, 255, 255, 22);
pub(crate) const DIVIDER: Rgba = Rgba::new(255, 255, 255, 14);
pub(crate) const SHADOW: Rgba = Rgba::new(0, 0, 0, 120);

pub(crate) const TEXT: Rgba = Rgba::new(242, 244, 248, 255);
pub(crate) const TEXT2: Rgba = Rgba::new(194, 200, 210, 255);
pub(crate) const MUTED: Rgba = Rgba::new(140, 149, 164, 255);
pub(crate) const DISABLED: Rgba = Rgba::new(92, 100, 114, 255);

pub(crate) const ACCENT: Rgba = Rgba::new(255, 111, 163, 255);
pub(crate) const ACCENT_SOFT: Rgba = Rgba::new(255, 111, 163, 38);
pub(crate) const ACCENT_LINE: Rgba = Rgba::new(255, 111, 163, 150);
pub(crate) const ON_ACCENT: Rgba = Rgba::new(34, 10, 22, 255);
pub(crate) const CYAN: Rgba = Rgba::new(98, 210, 232, 255);

pub(crate) const GOOD: Rgba = Rgba::new(91, 214, 138, 255);
pub(crate) const WARN: Rgba = Rgba::new(242, 184, 75, 255);
pub(crate) const BAD: Rgba = Rgba::new(242, 109, 109, 255);
pub(crate) const INFO: Rgba = Rgba::new(111, 168, 240, 255);
pub(crate) const BAR_OFF: Rgba = Rgba::new(255, 255, 255, 34);

/// Panel / card / chip corner radii at 1080p.
pub(crate) const R_PANEL: f32 = 12.0;
pub(crate) const R_CARD: f32 = 8.0;
pub(crate) const R_CHIP: f32 = 6.0;

/// `c` with its alpha scaled by `a / 255`.
pub(crate) fn fade(c: Rgba, a: u8) -> Rgba {
    Rgba::new(c.r, c.g, c.b, ((u16::from(c.a) * u16::from(a)) / 255) as u8)
}

/// `c` with alpha `a`.
pub(crate) const fn alpha(c: Rgba, a: u8) -> Rgba {
    Rgba::new(c.r, c.g, c.b, a)
}

/// Signal color for a round trip (green / amber / red).
pub(crate) fn ping_color(ms: u32) -> Rgba {
    match crate::model::ping_bars(ms) {
        4 | 3 => GOOD,
        2 => WARN,
        _ => BAD,
    }
}

/// A glass panel: soft shadow, fill, light hairline. `a` fades all of it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn panel(b: &mut QuadBuilder<'_>, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Rgba, scale: f32, a: u8) {
    let r = (radius * scale).round();
    b.push_shadow(x, y, w, h, r, (22.0 * scale).round(), (6.0 * scale).round(), fade(SHADOW, a));
    b.push_round_rect(x, y, w, h, r, fade(fill, a));
    b.push_outline(x, y, w, h, r, scale.max(1.0), fade(HAIRLINE, a));
}

/// A small rounded label (`"HOST"`, `"v0.15.0"`): tinted fill, colored text. Returns its width.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chip(b: &mut QuadBuilder<'_>, x: f32, y: f32, h: f32, px: f32, text: &str, color: Rgba, scale: f32) -> f32 {
    let pad = (7.0 * scale).round();
    let ext = b.atlas().measure_text(px, text);
    let w = (ext.width + pad * 2.0).round();
    b.push_round_rect(x, y, w, h, (R_CHIP * scale).round(), alpha(color, ((u16::from(color.a) * 40) / 255) as u8));
    b.push_text(x + pad, (y + (h - ext.height) * 0.5).round(), px, text, color, false);
    w
}

/// Width of [`chip`].
pub(crate) fn chip_width(b: &QuadBuilder<'_>, px: f32, text: &str, scale: f32) -> f32 {
    (b.atlas().measure_text(px, text).width + (14.0 * scale).round()).round()
}

/// A key cap (`"Enter"`, `"F11"`) and what it does. `primary` = rose cap. Returns the width used.
#[allow(clippy::too_many_arguments)]
pub(crate) fn key_hint(b: &mut QuadBuilder<'_>, x: f32, y: f32, h: f32, px: f32, key: &str, label: &str, primary: bool, scale: f32, a: u8) -> f32 {
    let kw = key_cap(b, x, y, h, px, key, primary, scale, a);
    if label.is_empty() {
        return kw;
    }
    let lx = x + kw + (7.0 * scale).round();
    let ext = b.atlas().measure_text(px, label);
    b.push_text(lx, (y + (h - ext.height) * 0.5).round(), px, label, fade(if primary { TEXT } else { TEXT2 }, a), true);
    lx + ext.width - x
}

/// Just the cap. Returns its width.
#[allow(clippy::too_many_arguments)]
pub(crate) fn key_cap(b: &mut QuadBuilder<'_>, x: f32, y: f32, h: f32, px: f32, key: &str, primary: bool, scale: f32, a: u8) -> f32 {
    let ext = b.atlas().measure_text(px, key);
    let w = (ext.width + (14.0 * scale).round()).max(h).round();
    let r = (5.0 * scale).round();
    if primary {
        b.push_round_rect(x, y, w, h, r, fade(ACCENT, a));
    } else {
        b.push_round_rect(x, y, w, h, r, fade(Rgba::new(255, 255, 255, 26), a));
        b.push_outline(x, y, w, h, r, scale.max(1.0), fade(Rgba::new(255, 255, 255, 40), a));
    }
    let col = if primary { ON_ACCENT } else { TEXT };
    b.push_text((x + (w - ext.width) * 0.5).round(), (y + (h - ext.height) * 0.5).round(), px, key, fade(col, a), false);
    w
}

/// A switch: rounded track, round knob (right + colored when on).
pub(crate) fn switch(b: &mut QuadBuilder<'_>, x: f32, y: f32, on: bool, scale: f32) -> f32 {
    let (w, h) = ((30.0 * scale).round(), (16.0 * scale).round());
    b.push_round_rect(x, y, w, h, h * 0.5, if on { GOOD } else { Rgba::new(255, 255, 255, 40) });
    let k = h - (4.0 * scale).round().max(2.0);
    let kx = if on { x + w - k - (2.0 * scale).round() } else { x + (2.0 * scale).round() };
    b.push_round_rect(kx, y + ((h - k) * 0.5).round(), k, k, k * 0.5, if on { TEXT } else { Rgba::new(220, 224, 232, 255) });
    w
}

/// Four rising signal bars lit up to `lit` in `color`; returns their width.
#[allow(clippy::too_many_arguments)]
pub(crate) fn signal_bars(b: &mut QuadBuilder<'_>, x: f32, bottom: f32, full_h: f32, lit: u8, color: Rgba, scale: f32) -> f32 {
    let bar_w = (3.0 * scale).round().max(2.0);
    let gap = (2.0 * scale).round().max(1.0);
    for i in 0..4u8 {
        let bh = (full_h * f32::from(i + 1) / 4.0).round().max(2.0);
        b.push_round_rect(x + f32::from(i) * (bar_w + gap), bottom - bh, bar_w, bh, bar_w * 0.5, if i < lit { color } else { BAR_OFF });
    }
    4.0 * bar_w + 3.0 * gap
}
