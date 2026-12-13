// SPDX-License-Identifier: GPL-3.0-or-later
//! 0.5.0 HUD overlays: notifications (top right), the death screen (dim + card at the bottom
//! centre with a countdown ring) and the scoreboard (centre, while its key is held).
//!
//! Same look as the menu: dark glass panels (~80% opaque), a thin light accent, one color per
//! meaning (green good, red danger, amber warning, blue private), 4 px grid, nothing in the
//! middle of the screen except the scoreboard the player asked for.

use crate::layout::QuadBuilder;
use crate::model::{DeathCard, Hud, PlayerBanner, Scoreboard, Toast, ToastTone, VoiceRow};
use crate::quad::Rgba;

const PANEL: Rgba = Rgba::new(10, 12, 16, 214);
const HAIR: Rgba = Rgba::new(255, 255, 255, 26);
const TEXT: Rgba = Rgba::new(240, 243, 248, 255);
const MUTED: Rgba = Rgba::new(160, 168, 180, 235);
const GOOD: Rgba = Rgba::new(72, 206, 118, 255);
const BAD: Rgba = Rgba::new(224, 82, 82, 255);
const WARN: Rgba = Rgba::new(234, 179, 58, 255);
const BLUE: Rgba = Rgba::new(118, 176, 238, 255);
const NEUTRAL: Rgba = Rgba::new(220, 226, 236, 255);
const RING_OFF: Rgba = Rgba::new(255, 255, 255, 40);

/// Most notifications shown at once.
pub const MAX_TOASTS: usize = 4;

fn fade(c: Rgba, alpha: u8) -> Rgba {
    Rgba::new(c.r, c.g, c.b, ((u16::from(c.a) * u16::from(alpha)) / 255) as u8)
}

fn tone_color(t: ToastTone) -> Rgba {
    match t {
        ToastTone::Neutral => NEUTRAL,
        ToastTone::Good => GOOD,
        ToastTone::Bad => BAD,
        ToastTone::Warn => WARN,
        ToastTone::Whisper => BLUE,
    }
}

pub(crate) fn draw(b: &mut QuadBuilder<'_>, hud: &Hud, vw: f32, vh: f32, scale: f32) {
    if let Some(d) = &hud.death {
        death(b, d, vw, vh, scale);
    }
    if let Some(d) = &hud.duel {
        crate::duel_overlay::draw(b, d, vw, vh, scale);
    }
    if let Some(p) = &hud.prompt {
        crate::duel_overlay::prompt(b, p, vw, vh, scale);
    }
    toasts(b, &hud.toasts, vw, scale);
    voice(b, &hud.voice, vw, vh, scale);
    if let Some(p) = &hud.banner {
        banner(b, p, vw, scale);
    }
    if let Some(sb) = &hud.scoreboard {
        scoreboard(b, sb, vw, vh, scale);
    }
}

fn toasts(b: &mut QuadBuilder<'_>, list: &[Toast], vw: f32, scale: f32) {
    let px = (14.0 * scale).round();
    let pad_x = (12.0 * scale).round();
    let pad_y = (8.0 * scale).round();
    let accent = (3.0 * scale).round().max(2.0);
    let gap = (6.0 * scale).round();
    let margin = (14.0 * scale).round();
    // Below the corner: the version badge sits bottom right, the status top left.
    let mut y = (44.0 * scale).round();
    let max_w = (vw * 0.32).max(240.0 * scale);
    for t in list.iter().rev().take(MAX_TOASTS).rev() {
        let text = b.atlas().truncate_to_width(px, &t.text, max_w);
        let tw = b.measure_with_icons(px, &text);
        let h = (px + pad_y * 2.0).round();
        let w = (tw + pad_x * 2.0 + accent).round();
        let slide = (f32::from(t.slide) / 255.0 * (w * 0.35 + margin)).round();
        let x = (vw - margin - w + slide).round();
        let a = t.alpha;
        b.push_rect(x, y, w, h, fade(PANEL, a));
        b.push_rect(x, y, accent, h, fade(tone_color(t.tone), a));
        b.push_rect(x + accent, y + h - 1.0, w - accent, 1.0, fade(HAIR, a));
        b.push_text_with_icons(x + accent + pad_x, y + pad_y, px, &text, fade(TEXT, a));
        y += h + gap;
    }
}

const PINK: Rgba = Rgba::new(255, 120, 170, 255);
const CYAN: Rgba = Rgba::new(90, 220, 240, 255);
const SHADOW: Rgba = Rgba::new(0, 0, 0, 170);

/// Who is talking: right edge, a bit above the middle, no panel. Headset icon + name, each with
/// a soft shadow so it reads on any background; you in pink, others in cyan.
fn voice(b: &mut QuadBuilder<'_>, rows: &[VoiceRow], vw: f32, vh: f32, scale: f32) {
    if rows.is_empty() {
        return;
    }
    let px = (15.0 * scale).round();
    let icon_h = (px * 1.3).round();
    let gap = (8.0 * scale).round();
    let line = (icon_h + gap).round();
    let margin = (22.0 * scale).round();
    let max_w = (220.0 * scale).round();
    let shown = rows.len().min(6);
    let mut y = (vh * 0.42 - line * shown as f32 / 2.0).round();
    let sh = (1.0 * scale).round().max(1.0);
    for r in rows.iter().take(shown) {
        let name = b.atlas().truncate_to_width(px, &r.name, max_w);
        let tw = b.atlas().measure_text(px, &name).width;
        let col = if r.me { PINK } else { CYAN };
        let tx = (vw - margin - tw).round();
        let ty = (y + (icon_h - px) / 2.0).round();
        b.push_text(tx + sh, ty + sh, px, &name, SHADOW, true);
        b.push_text(tx, ty, px, &name, TEXT, true);
        let ix = tx - icon_h - (6.0 * scale).round();
        if b.push_icon_tinted(ix + sh, y + sh, icon_h, u32::from(crate::icons::ui::HEADSET_ON), SHADOW) > 0.0 {
            b.push_icon_tinted(ix, y, icon_h, u32::from(crate::icons::ui::HEADSET_ON), col);
        } else {
            // No icons file: a small pulse dot instead.
            let d = (8.0 * scale).round();
            b.push_rect(tx - d - (8.0 * scale).round(), y + (icon_h - d) / 2.0, d, d, col);
        }
        y += line;
    }
}

/// "Name joined" card: top centre, slides down and fades; cyan for a join, grey for a leave.
fn banner(b: &mut QuadBuilder<'_>, p: &PlayerBanner, vw: f32, scale: f32) {
    let a = p.alpha;
    let name_px = (19.0 * scale).round();
    let small = (12.0 * scale).round();
    let pad = (14.0 * scale).round();
    let icon_h = (30.0 * scale).round();
    let col = if p.joined { CYAN } else { MUTED };
    let name = b.atlas().truncate_to_width(name_px, &p.name, 360.0 * scale);
    let nw = b.atlas().measure_text(name_px, &name).width;
    let what = p.what.to_uppercase();
    let ww = b.atlas().measure_text(small, &what).width;
    let w = (pad * 3.0 + icon_h + nw.max(ww)).round();
    let h = (name_px + small + pad * 2.0 + 4.0 * scale).round();
    let x = ((vw - w) / 2.0).round();
    // Under the server status pill at the top centre (0.13.0).
    let y = ((50.0 - f32::from(p.slide) / 255.0 * 18.0) * scale).round();
    b.push_rect(x, y, w, h, fade(PANEL, a));
    let edge = (3.0 * scale).round().max(2.0);
    b.push_rect(x, y + h - edge, w, edge, fade(col, a));
    let key = if p.joined { crate::icons::ui::GANGS } else { crate::icons::ui::QUIT };
    let iy = y + ((h - icon_h) / 2.0).round();
    if b.push_icon_tinted(x + pad, iy, icon_h, u32::from(key), fade(col, a)) <= 0.0 {
        b.push_text(x + pad, iy, icon_h * 0.8, if p.joined { "+" } else { "-" }, fade(col, a), true);
    }
    let tx = x + pad * 2.0 + icon_h;
    b.push_text(tx, y + pad, small, &what, fade(col, a), false);
    b.push_text(tx, y + pad + small + (4.0 * scale).round(), name_px, &name, fade(TEXT, a), true);
}

fn centered(b: &mut QuadBuilder<'_>, cx: f32, y: f32, px: f32, text: &str, color: Rgba) {
    let w = b.measure_with_icons(px, text);
    b.push_text_with_icons((cx - w / 2.0).round(), y, px, text, color);
}

fn death(b: &mut QuadBuilder<'_>, d: &DeathCard, vw: f32, vh: f32, scale: f32) {
    let a = d.alpha;
    // A light dim of the whole screen, darker at the bottom where the card sits.
    b.push_rect(0.0, 0.0, vw, vh, fade(Rgba::new(0, 0, 0, 70), a));
    b.push_rect(0.0, vh * 0.62, vw, vh * 0.38, fade(Rgba::new(0, 0, 0, 60), a));
    let cx = (vw / 2.0).round();
    let head_px = (26.0 * scale).round();
    let body_px = (15.0 * scale).round();
    let small_px = (13.0 * scale).round();
    let ring_r = (24.0 * scale).round();
    let mut y = (vh * 0.70).round();
    // Thin rule above the headline: red for a death, blue while teleporting.
    let rule_w = (64.0 * scale).round();
    let accent = if d.calm { BLUE } else { BAD };
    b.push_rect(cx - rule_w / 2.0, y - (12.0 * scale).round(), rule_w, (2.0 * scale).round().max(2.0), fade(accent, a));
    centered(b, cx, y, head_px, &d.headline, fade(TEXT, a));
    y += head_px + (10.0 * scale).round();
    if !d.weapon.is_empty() {
        centered(b, cx, y, body_px, &d.weapon, fade(MUTED, a));
        y += body_px + (12.0 * scale).round();
    }
    if let Some(done) = d.progress_permille {
        let cy = y + ring_r;
        ring(b, cx, cy, ring_r, scale, f32::from(done.min(1000)) / 1000.0, a);
        let n = d.seconds_left.to_string();
        let nw = b.atlas().measure_text(body_px, &n).width;
        b.push_text((cx - nw / 2.0).round(), (cy - body_px * 0.55).round(), body_px, &n, fade(TEXT, a), true);
        y = cy + ring_r + (10.0 * scale).round();
    }
    if !d.footer.is_empty() {
        centered(b, cx, y, small_px, &d.footer, fade(MUTED, a));
    }
}

/// A ring of 48 dots, lit clockwise from the top as the countdown runs.
fn ring(b: &mut QuadBuilder<'_>, cx: f32, cy: f32, r: f32, scale: f32, done: f32, a: u8) {
    const DOTS: usize = 48;
    let dot = (3.0 * scale).round().max(2.0);
    let lit = (done * DOTS as f32).round() as usize;
    for i in 0..DOTS {
        let ang = -core::f32::consts::FRAC_PI_2 + i as f32 / DOTS as f32 * core::f32::consts::TAU;
        let (x, y) = (cx + r * ang.cos() - dot / 2.0, cy + r * ang.sin() - dot / 2.0);
        b.push_rect(x.round(), y.round(), dot, dot, fade(if i < lit { TEXT } else { RING_OFF }, a));
    }
}

fn scoreboard(b: &mut QuadBuilder<'_>, sb: &Scoreboard, vw: f32, vh: f32, scale: f32) {
    let px = (15.0 * scale).round();
    let title_px = (18.0 * scale).round();
    let row_h = (30.0 * scale).round();
    let pad = (16.0 * scale).round();
    let w = (560.0 * scale).round().min(vw - 2.0 * pad);
    let rows = sb.rows.len().max(1);
    let h = (pad * 2.0 + title_px + (14.0 * scale).round() + row_h * (rows as f32 + 1.0)).round();
    let x = ((vw - w) / 2.0).round();
    let y = ((vh - h) / 2.5).round().max(pad);
    b.push_rect(x, y, w, h, PANEL);
    b.push_rect(x, y, w, (2.0 * scale).round().max(2.0), Rgba::new(240, 243, 248, 215));
    b.push_text(x + pad, y + pad, title_px, &sb.title, TEXT, true);
    let col_k = x + w - pad - (200.0 * scale).round();
    let col_d = x + w - pad - (130.0 * scale).round();
    let col_p = x + w - pad - (60.0 * scale).round();
    let mut ry = y + pad + title_px + (14.0 * scale).round();
    // Header.
    let hy = ry + ((row_h - px) / 2.0).round();
    b.push_text(x + pad, hy, px, "Player", MUTED, true);
    b.push_text(col_k, hy, px, "Kills", MUTED, true);
    b.push_text(col_d, hy, px, "Deaths", MUTED, true);
    b.push_text(col_p, hy, px, "Ping", MUTED, true);
    b.push_rect(x + pad, ry + row_h - 1.0, w - pad * 2.0, 1.0, HAIR);
    ry += row_h;
    if sb.rows.is_empty() {
        b.push_text(x + pad, ry + ((row_h - px) / 2.0).round(), px, "Nobody here yet", MUTED, true);
    }
    for (i, r) in sb.rows.iter().enumerate() {
        if r.is_local {
            b.push_rect(x + pad, ry, w - pad * 2.0, row_h, Rgba::new(72, 206, 118, 34));
            b.push_rect(x + pad, ry, (3.0 * scale).round().max(2.0), row_h, GOOD);
        } else if i % 2 == 1 {
            b.push_rect(x + pad, ry, w - pad * 2.0, row_h, Rgba::new(255, 255, 255, 10));
        }
        let ty = ry + ((row_h - px) / 2.0).round();
        let name_w = col_k - (x + pad) - (16.0 * scale).round();
        let mut name = b.atlas().truncate_to_width(px, &r.name, name_w);
        if r.is_host {
            name = b.atlas().truncate_to_width(px, &format!("{} (host)", r.name), name_w);
        }
        b.push_text(x + pad + (10.0 * scale).round(), ty, px, &name, TEXT, true);
        b.push_text(col_k, ty, px, &r.kills.to_string(), TEXT, true);
        b.push_text(col_d, ty, px, &r.deaths.to_string(), TEXT, true);
        match r.ping_ms {
            Some(ms) => {
                let color = match crate::model::ping_bars(ms) {
                    4 | 3 => GOOD,
                    2 => WARN,
                    _ => BAD,
                };
                b.push_text(col_p, ty, px, &format!("{ms}"), color, true);
            }
            None => b.push_text(col_p, ty, px, "-", MUTED, true),
        }
        ry += row_h;
    }
}

#[cfg(test)]
mod tests {
    use crate::layout::build_layout;
    use crate::model::{DeathCard, Hud, ScoreRow, Scoreboard, Toast, ToastTone, UiState};

    fn atlas() -> crate::font::FontAtlas {
        crate::font::FontAtlas::builtin()
    }

    #[test]
    fn overlays_draw_on_screen_and_scale() {
        let a = atlas();
        let mut st = UiState::new();
        let hud = Hud::default().with_overlays(
            vec![Toast { tone: ToastTone::Good, text: "Alex joined".into(), alpha: 255, slide: 0 }],
            Some(DeathCard {
                headline: "Killed by Alex".into(),
                weapon: "Girardi ES9".into(),
                footer: "Back as Street Vendor".into(),
                progress_permille: Some(400),
                seconds_left: 2,
                alpha: 255,
                calm: false,
            }),
            Some(Scoreboard {
                title: "Players 2/8".into(),
                rows: vec![
                    ScoreRow { name: "You".into(), kills: 1, deaths: 0, ping_ms: Some(30), is_local: true, is_host: true },
                    ScoreRow { name: "Alex".into(), kills: 0, deaths: 1, ping_ms: None, is_local: false, is_host: false },
                ],
            }),
        );
        assert!(!hud.is_empty());
        st.set_hud(hud);
        for (w, h) in [(1920, 1080), (3840, 2160), (1280, 720)] {
            let out = build_layout(&st, &a, w, h);
            assert!(out.quads.len() > 100, "{w}x{h}: {}", out.quads.len());
            for q in &out.quads {
                assert!(q.pos_px[0] >= -1.0 && q.pos_px[1] >= -1.0, "on screen");
                assert!(q.pos_px[0] + q.size_px[0] <= w as f32 + 1.0 && q.pos_px[1] + q.size_px[1] <= h as f32 + 1.0, "on screen");
            }
        }
        // The duel overlay: invite, score bar with a warning, and the biggest texts.
        for (text, sub, phase) in [("3", "", 0u16), ("FIGHT", "", 100), ("VICTORY", "You  10 - 7  Alex", 0), ("DEFEAT", "You  2 - 10  Alex", 500)] {
            let mut st = UiState::new();
            let duel = crate::model::DuelHud {
                invite: Some(crate::model::DuelInviteCard { from: "Alexandria The Great".into(), first_to: 10, minutes: 30, teleport: false, accept_key: "Y".into(), decline_key: "X".into(), left_permille: 250, seconds_left: 5 }),
                score: Some(crate::model::DuelScoreBar { me: "You".into(), them: "Alex".into(), my_kills: 10, their_kills: 7, first_to: 20, secs_left: Some(59) }),
                big: Some(crate::model::DuelBig { text: text.into(), sub: sub.into(), tone: crate::model::DuelTone::Good, phase_permille: phase }),
                reason: "first to 10".into(),
                warning: Some("RETURN TO THE ARENA  7".into()),
            };
            st.set_hud(Hud::default().with_duel(Some(duel), Some("[G]  Alex".into())));
            for (w, h) in [(1920, 1080), (3840, 2160), (1280, 720)] {
                let out = build_layout(&st, &a, w, h);
                assert!(out.quads.len() > 150 && out.quads.len() < crate::quad::MAX_QUADS, "{text} {w}x{h}: {}", out.quads.len());
                for q in &out.quads {
                    assert!(q.pos_px[0] >= -1.0 && q.pos_px[1] >= -1.0, "{text} {w}x{h} on screen {:?}", q.pos_px);
                    assert!(q.pos_px[0] + q.size_px[0] <= w as f32 + 1.0 && q.pos_px[1] + q.size_px[1] <= h as f32 + 1.0, "{text} {w}x{h} on screen");
                }
            }
        }
        // A faded-out toast draws nothing.
        let mut st = UiState::new();
        st.set_hud(Hud::default().with_overlays(vec![Toast { tone: ToastTone::Bad, text: "x".into(), alpha: 0, slide: 255 }], None, None));
        assert!(build_layout(&st, &a, 1920, 1080).quads.is_empty());
    }
}
