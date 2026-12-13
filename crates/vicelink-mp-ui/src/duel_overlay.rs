// SPDX-License-Identifier: GPL-3.0-or-later
//! 1v1 duel overlay (0.7.0), in the Vice Link look (night panels, neon pink for you, cyan for
//! them):
//! - the invite card (top centre) with key caps and a shrinking time bar;
//! - the score bar (top centre) with block-font scores and one pip per kill;
//! - big block-font text in the centre: 3, 2, 1, FIGHT (pops in, glows) and VICTORY / DEFEAT;
//! - the aim hint under the crosshair.
//!
//! The big text is drawn as lit tiles from a 5x7 font, slanted a little, never as scaled-up glyphs,
//! so it stays sharp at any size.

use crate::layout::QuadBuilder;
use crate::model::{DuelBig, DuelHud, DuelInviteCard, DuelScoreBar, DuelTone};
use crate::quad::Rgba;

const PANEL: Rgba = Rgba::new(14, 7, 26, 228);
const PINK: Rgba = Rgba::new(255, 120, 170, 255);
const CYAN: Rgba = Rgba::new(110, 230, 255, 255);
const GOLD: Rgba = Rgba::new(255, 210, 110, 255);
const RED: Rgba = Rgba::new(255, 82, 96, 255);
const TEXT: Rgba = Rgba::new(244, 238, 250, 255);
const MUTED: Rgba = Rgba::new(176, 160, 196, 235);
const PIP_OFF: Rgba = Rgba::new(255, 255, 255, 34);

fn fade(c: Rgba, a: u8) -> Rgba {
    Rgba::new(c.r, c.g, c.b, ((u16::from(c.a) * u16::from(a)) / 255) as u8)
}

fn tone(t: DuelTone) -> Rgba {
    match t {
        DuelTone::Pink => PINK,
        DuelTone::Cyan => CYAN,
        DuelTone::Good => GOLD,
        DuelTone::Bad => RED,
    }
}

/// 5x7 block glyphs, one string per row, `#` = lit.
fn glyph(c: char) -> Option<[&'static str; 7]> {
    Some(match c {
        '0' => [".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."],
        '1' => ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
        '2' => [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
        '3' => ["####.", "....#", "....#", ".###.", "....#", "....#", "####."],
        '4' => ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."],
        '5' => ["#####", "#....", "####.", "....#", "....#", "#...#", ".###."],
        '6' => ["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."],
        '7' => ["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."],
        '8' => [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
        '9' => [".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."],
        'A' => [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        'C' => [".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."],
        'D' => ["####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####."],
        'E' => ["#####", "#....", "#....", "####.", "#....", "#....", "#####"],
        'F' => ["#####", "#....", "#....", "####.", "#....", "#....", "#...."],
        'G' => [".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###."],
        'H' => ["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        'I' => [".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."],
        'O' => [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        'R' => ["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"],
        'S' => [".####", "#....", "#....", ".###.", "....#", "....#", "####."],
        'T' => ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."],
        'V' => ["#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#.."],
        'W' => ["#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#"],
        'Y' => ["#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#.."],
        ' ' => [".....", ".....", ".....", ".....", ".....", ".....", "....."],
        _ => return None,
    })
}

/// Width of `text` in block font with tile size `cell`.
pub(crate) fn block_width(text: &str, cell: f32) -> f32 {
    let n = text.chars().filter(|c| glyph(*c).is_some()).count() as f32;
    if n == 0.0 { 0.0 } else { n * 5.0 * cell + (n - 1.0) * 1.4 * cell }
}

/// Draws `text` in block font, top-left at `(x, y)`, tiles `cell` px. `glow` adds a soft halo.
pub(crate) fn block_text(b: &mut QuadBuilder<'_>, x: f32, y: f32, cell: f32, text: &str, color: Rgba, glow: bool) {
    let tile = (cell * 0.84).max(1.0);
    // Rows lean right as they go up: a sporty slant from axis-aligned tiles.
    let slant = cell * 0.22;
    let halo = cell * 0.55;
    let mut pen = x;
    for ch in text.chars() {
        let Some(rows) = glyph(ch) else { continue };
        for pass in [glow, false] {
            for (r, row) in rows.iter().enumerate() {
                let dx = (6 - r) as f32 * slant;
                for (c, on) in row.bytes().enumerate() {
                    if on != b'#' {
                        continue;
                    }
                    let (cx, cy) = (pen + c as f32 * cell + dx, y + r as f32 * cell);
                    if pass {
                        b.push_rect((cx - halo).round(), (cy - halo).round(), tile + halo * 2.0, tile + halo * 2.0, fade(color, 34));
                    } else {
                        b.push_rect(cx.round(), cy.round(), tile.round().max(1.0), tile.round().max(1.0), color);
                    }
                }
            }
            if !glow {
                break;
            }
        }
        pen += 6.4 * cell;
    }
}

pub(crate) fn draw(b: &mut QuadBuilder<'_>, d: &DuelHud, vw: f32, vh: f32, scale: f32) {
    if let Some(s) = &d.score {
        score_bar(b, s, d.warning.as_deref(), vw, scale);
    }
    if let Some(i) = &d.invite {
        invite(b, i, vw, scale);
    }
    if let Some(big) = &d.big {
        big_text(b, big, &d.reason, vw, vh, scale);
    }
}

fn centered(b: &mut QuadBuilder<'_>, cx: f32, y: f32, px: f32, text: &str, color: Rgba) {
    let w = b.atlas().measure_text(px, text).width;
    b.push_text((cx - w / 2.0).round(), y, px, text, color, true);
}

/// A key cap ("Y") followed by its label ("ACCEPT"); returns the width used.
fn key_chip(b: &mut QuadBuilder<'_>, x: f32, y: f32, scale: f32, key: &str, label: &str, color: Rgba) -> f32 {
    let px = (13.0 * scale).round();
    let pad = (7.0 * scale).round();
    let kw = b.atlas().measure_text(px, key).width.max(px * 0.7) + pad * 2.0;
    let h = px + pad * 1.3;
    b.push_rect(x, y, kw, h, fade(color, 235));
    b.push_rect(x, y + h - (2.0 * scale).round(), kw, (2.0 * scale).round(), Rgba::new(0, 0, 0, 90));
    let tw = b.atlas().measure_text(px, key).width;
    b.push_text((x + (kw - tw) / 2.0).round(), (y + pad * 0.55).round(), px, key, Rgba::new(26, 6, 30, 255), false);
    let lx = x + kw + (7.0 * scale).round();
    b.push_text(lx, (y + pad * 0.55).round(), px, label, TEXT, true);
    lx + b.atlas().measure_text(px, label).width - x
}

fn invite(b: &mut QuadBuilder<'_>, i: &DuelInviteCard, vw: f32, scale: f32) {
    let w = (440.0 * scale).round().min(vw - 32.0 * scale);
    let h = (118.0 * scale).round();
    let x = ((vw - w) / 2.0).round();
    let y = (96.0 * scale).round();
    let pad = (16.0 * scale).round();
    let edge = (3.0 * scale).round().max(2.0);
    b.push_rect(x, y, w, h, PANEL);
    b.push_rect(x, y, w * 0.5, edge, PINK);
    b.push_rect(x + w * 0.5, y, w * 0.5, edge, CYAN);
    // "1V1" in block font as the card's emblem.
    let cell = (4.0 * scale).round().max(2.0);
    let emblem = if i.teleport { "GO" } else { "1V1" };
    block_text(b, x + pad, y + pad + (2.0 * scale).round(), cell, emblem, if i.teleport { CYAN } else { PINK }, true);
    let tx = x + pad + block_width(emblem, cell) + (18.0 * scale).round();
    let small = (12.0 * scale).round();
    b.push_text(tx, y + pad, small, if i.teleport { "TELEPORT REQUEST" } else { "CHALLENGE" }, fade(CYAN, 235), false);
    let line_px = (16.0 * scale).round();
    let what = if i.teleport { format!("{} wants to come to you", i.from) } else { format!("{} challenges you", i.from) };
    let line = b.atlas().truncate_to_width(line_px, &what, x + w - pad - tx);
    b.push_text(tx, y + pad + small + (6.0 * scale).round(), line_px, &line, TEXT, true);
    let sub = if i.teleport { "They appear next to you".to_owned() } else { rules_line(i.first_to, i.minutes) };
    b.push_text(tx, y + pad + small + line_px + (12.0 * scale).round(), small, &sub, MUTED, false);
    // Keys.
    let ky = y + h - pad - (30.0 * scale).round();
    let used = key_chip(b, x + pad, ky, scale, &i.accept_key, "ACCEPT", CYAN);
    key_chip(b, x + pad + used + (22.0 * scale).round(), ky, scale, &i.decline_key, "DECLINE", PINK);
    let secs = format!("{}s", i.seconds_left);
    let sw = b.atlas().measure_text(small, &secs).width;
    b.push_text(x + w - pad - sw, ky + (5.0 * scale).round(), small, &secs, MUTED, false);
    // Time bar along the bottom: cyan, turning red in the last third.
    let left = f32::from(i.left_permille.min(1000)) / 1000.0;
    let bar_h = (3.0 * scale).round().max(2.0);
    b.push_rect(x, y + h - bar_h, w, bar_h, PIP_OFF);
    b.push_rect(x, y + h - bar_h, (w * left).round(), bar_h, if left < 0.33 { RED } else { CYAN });
}

fn score_bar(b: &mut QuadBuilder<'_>, s: &DuelScoreBar, warning: Option<&str>, vw: f32, scale: f32) {
    let w = (520.0 * scale).round().min(vw - 32.0 * scale);
    let h = (70.0 * scale).round();
    let x = ((vw - w) / 2.0).round();
    let y = (12.0 * scale).round();
    let pad = (14.0 * scale).round();
    let edge = (3.0 * scale).round().max(2.0);
    let cx = x + w / 2.0;
    b.push_rect(x, y, w, h, PANEL);
    b.push_rect(x, y, w * 0.5, edge, PINK);
    b.push_rect(cx, y, w * 0.5, edge, CYAN);
    let name_px = (15.0 * scale).round();
    let half = w / 2.0 - pad - (70.0 * scale).round();
    let me = b.atlas().truncate_to_width(name_px, &s.me, half);
    let them = b.atlas().truncate_to_width(name_px, &s.them, half);
    b.push_text(x + pad, y + pad, name_px, &me, TEXT, true);
    let tw = b.atlas().measure_text(name_px, &them).width;
    b.push_text(x + w - pad - tw, y + pad, name_px, &them, TEXT, true);
    // Scores in block font either side of the centre.
    let cell = (4.0 * scale).round().max(2.0);
    let gap = (22.0 * scale).round();
    let (ms, ts) = (s.my_kills.to_string(), s.their_kills.to_string());
    let sy = y + (14.0 * scale).round();
    block_text(b, cx - gap - block_width(&ms, cell), sy, cell, &ms, PINK, true);
    block_text(b, cx + gap, sy, cell, &ts, CYAN, true);
    let small = (11.0 * scale).round();
    centered(b, cx, sy + (8.0 * scale).round(), small, "VS", MUTED);
    // One pip per kill needed, filling from the centre outwards.
    let n = usize::from(s.first_to.clamp(1, 20));
    let pip = (6.0 * scale).round().max(3.0);
    let pgap = (3.0 * scale).round().max(2.0);
    let py = y + h - pad + (2.0 * scale).round();
    for k in 0..n {
        let off = gap + k as f32 * (pip + pgap);
        b.push_rect((cx - off - pip).round(), py, pip, pip, if k < usize::from(s.my_kills) { PINK } else { PIP_OFF });
        b.push_rect((cx + off).round(), py, pip, pip, if k < usize::from(s.their_kills) { CYAN } else { PIP_OFF });
    }
    let ry = py - small - (4.0 * scale).round();
    match s.secs_left {
        // The clock turns red in the last minute.
        Some(left) => centered(b, cx, ry, small, &format!("FIRST TO {}   {}:{:02}", s.first_to, left / 60, left % 60), if left <= 60 { RED } else { MUTED }),
        None => centered(b, cx, ry, small, &format!("FIRST TO {}", s.first_to), MUTED),
    }
    if let Some(warn) = warning {
        let px = (14.0 * scale).round();
        let ww = b.atlas().measure_text(px, warn).width + pad * 2.0;
        let wy = y + h + (8.0 * scale).round();
        b.push_rect((cx - ww / 2.0).round(), wy, ww, px + pad, fade(RED, 225));
        centered(b, cx, wy + (pad / 2.0).round(), px, warn, TEXT);
    }
}

fn big_text(b: &mut QuadBuilder<'_>, big: &DuelBig, reason: &str, vw: f32, vh: f32, scale: f32) {
    let p = f32::from(big.phase_permille.min(1000)) / 1000.0;
    let end_card = !big.sub.is_empty();
    // Pop: starts 35% bigger and settles in the first quarter; fades at the very end.
    let pop = 1.0 + 0.35 * (1.0 - (p * 4.0).min(1.0)).powi(2);
    let a = if end_card {
        ((p / 0.08).min(1.0) * ((1.0 - p) / 0.15).min(1.0) * 255.0) as u8
    } else {
        (((1.0 - p) / 0.25).min(1.0) * 255.0) as u8
    };
    let color = fade(tone(big.tone), a);
    let base = if end_card { 13.0 } else if big.text.len() > 1 { 16.0 } else { 24.0 };
    let cell = (base * scale * pop).round().max(3.0);
    let w = block_width(&big.text, cell);
    let cy = if end_card { vh * 0.30 } else { vh * 0.38 };
    let y = (cy - cell * 3.5).round();
    if end_card {
        // A dark band behind the end card so it reads over anything.
        let band = cell * 7.0 + (120.0 * scale).round();
        b.push_rect(0.0, (y - 40.0 * scale).round(), vw, band, fade(Rgba::new(8, 3, 16, 170), a));
        b.push_rect(0.0, (y - 40.0 * scale).round(), vw, (2.0 * scale).round(), fade(color, 200));
    }
    block_text(b, ((vw - w) / 2.0).round(), y, cell, &big.text, color, true);
    if end_card {
        let px = (18.0 * scale).round();
        let sy = y + cell * 7.0 + (22.0 * scale).round();
        centered(b, vw / 2.0, sy, px, &big.sub, fade(TEXT, a));
        if !reason.is_empty() {
            centered(b, vw / 2.0, sy + px + (10.0 * scale).round(), (13.0 * scale).round(), reason, fade(MUTED, a));
        }
    }
}

fn rules_line(first_to: u8, minutes: u16) -> String {
    if minutes == 0 { format!("First to {first_to} kills") } else { format!("First to {first_to} kills  ·  {minutes} min") }
}

/// The interact hint (0.13.0), bottom right like the game's own button hints: a small key cap,
/// then what it does. `text` is `"key\tlabel"`. It sits above the version badge in the corner.
pub(crate) fn prompt(b: &mut QuadBuilder<'_>, text: &str, vw: f32, vh: f32, scale: f32) {
    let (key, label) = text.split_once('\t').unwrap_or((text, ""));
    let key_px = (12.0 * scale).round();
    let label_px = (13.0 * scale).round();
    let pad = (5.0 * scale).round();
    let kw = b.atlas().measure_text(key_px, key).width;
    let lw = b.atlas().measure_text(label_px, label).width;
    let cap_w = (kw + pad * 2.0).max(key_px + pad * 2.0).round();
    let cap_h = (key_px + pad * 1.6).round();
    let gap = (8.0 * scale).round();
    let right = vw - (22.0 * scale).round();
    let y = (vh - (44.0 * scale).round() - cap_h).round();
    let lx = (right - lw).round();
    let cx = (lx - gap - cap_w).round();
    if cx < 0.0 || y < 0.0 {
        return;
    }
    let edge = (1.0 * scale).round().max(1.0);
    b.push_rect(cx - edge, y - edge, cap_w + edge * 2.0, cap_h + edge * 2.0, KEY_RIM);
    b.push_rect(cx, y, cap_w, cap_h, KEY_FACE);
    b.push_text((cx + (cap_w - kw) / 2.0).round(), y + ((cap_h - key_px) / 2.0).round(), key_px, key, KEY_TEXT, false);
    b.push_text(lx, y + ((cap_h - label_px) / 2.0).round(), label_px, label, TEXT, true);
}

/// Key cap: light face, dark letter, thin rim (the game's button-hint look).
const KEY_RIM: Rgba = Rgba::new(0, 0, 0, 120);
const KEY_FACE: Rgba = Rgba::new(236, 238, 242, 235);
const KEY_TEXT: Rgba = Rgba::new(16, 18, 24, 255);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_five_by_seven_and_the_texts_we_draw_exist() {
        for c in "0123456789ACDEFGHIORSTVWY ".chars() {
            let g = glyph(c).unwrap();
            assert!(g.iter().all(|r| r.len() == 5 && r.bytes().all(|b| b == b'#' || b == b'.')), "{c}");
        }
        for word in ["1V1", "GO", "FIGHT", "VICTORY", "DEFEAT", "DRAW", "3", "2", "1", "10"] {
            assert!(word.chars().all(|c| glyph(c).is_some()), "{word}");
        }
        assert_eq!(block_width("1", 10.0), 50.0);
        assert_eq!(block_width("11", 10.0), 114.0);
    }
}
