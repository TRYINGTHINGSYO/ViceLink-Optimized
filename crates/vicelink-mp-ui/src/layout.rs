// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure-Rust resolution-scaled layout pass turning [`UiState`] + [`FontAtlas`]
//! into GPU-ready [`QuadInstance`]s (no D3D or OS dependencies).

use crate::font::FontAtlas;
use crate::model::{
    ConfirmDialog, Menu, MenuAnchor, MenuItem, MenuItemKind, MenuPage, MenuPlacement,
    PillState, ServerEntry, StatusPill, TextInputField, UiState,
};
use crate::quad::{MAX_QUADS, QuadInstance, Rgba};

/// Plain axis-aligned screen rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    #[inline]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
}

/// Output of [`build_layout`]: GPU quad list plus logical bounding boxes for inspection/tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutOutput {
    pub quads: Vec<QuadInstance>,
    pub scale: f32,
    pub hud_top_left: Option<Rect>,
    pub hud_bottom_right: Option<Rect>,
    pub menu_panel: Option<Rect>,
    pub confirm_panel: Option<Rect>,
}

// HUD colors (plain shadowed text, zero background rects).
const COLOR_HUD_TOP_LEFT: Rgba = Rgba::new(235, 240, 245, 235);
/// Server status pill: the menu's dark glass, a little lighter on the eye.
const HUD_PILL: Rgba = Rgba::new(10, 12, 16, 178);
const COLOR_HUD_BOTTOM_RIGHT: Rgba = Rgba::new(210, 215, 222, 165);
const COLOR_CHAT: Rgba = Rgba::new(245, 245, 245, 240);
/// Chat name colors (light enough to read on any scene); `PvP` lines are red.
const CHAT_NAME_COLORS: [Rgba; 8] = [
    Rgba::new(118, 196, 255, 245),
    Rgba::new(255, 196, 92, 245),
    Rgba::new(150, 232, 140, 245),
    Rgba::new(236, 140, 220, 245),
    Rgba::new(120, 226, 214, 245),
    Rgba::new(255, 156, 120, 245),
    Rgba::new(196, 170, 255, 245),
    Rgba::new(230, 226, 120, 245),
];

/// Same name, same color, on every screen (FNV-1a of the name).
pub fn chat_name_color(name: &str) -> Rgba {
    if name == "PvP" {
        return REV_SIGNAL_RED;
    }
    let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    CHAT_NAME_COLORS[(h % CHAT_NAME_COLORS.len() as u32) as usize]
}

// Clean AAA menu palette.
const REV_PANEL_BG: Rgba = Rgba::new(14, 7, 26, 232);
const REV_PANEL_BORDER: Rgba = Rgba::new(255, 140, 200, 42);
const REV_TOP_ACCENT: Rgba = Rgba::new(255, 120, 170, 235);
const REV_ACCENT_COOL: Rgba = Rgba::new(110, 230, 255, 235);
const REV_DIVIDER: Rgba = Rgba::new(255, 150, 210, 60);
const REV_HAIRLINE: Rgba = Rgba::new(255, 255, 255, 18);
const REV_ROW_SELECTED: Rgba = Rgba::new(255, 132, 182, 250);
const REV_ROW_SELECTED_DIV: Rgba = Rgba::new(14, 17, 22, 44);
const REV_SUBTLE_FILL: Rgba = Rgba::new(255, 255, 255, 12);
const REV_INPUT_BG: Rgba = Rgba::new(255, 255, 255, 16);
const REV_INPUT_BG_ON_SEL: Rgba = Rgba::new(255, 196, 222, 255);
const REV_DARK_TEXT: Rgba = Rgba::new(26, 6, 30, 255);
const REV_DARK_MUTED: Rgba = Rgba::new(92, 30, 70, 255);
const REV_TEXT_PRIMARY: Rgba = Rgba::new(240, 243, 248, 255);
const REV_TEXT_SECONDARY: Rgba = Rgba::new(212, 218, 228, 245);
const REV_TEXT_MUTED: Rgba = Rgba::new(176, 160, 196, 230);
const REV_TEXT_DISABLED: Rgba = Rgba::new(110, 116, 126, 190);
const REV_SIGNAL_GREEN: Rgba = Rgba::new(72, 206, 118, 255);
const REV_SIGNAL_GREEN_DARK: Rgba = Rgba::new(28, 138, 70, 255);
const REV_SIGNAL_AMBER: Rgba = Rgba::new(234, 179, 58, 255);
const REV_SIGNAL_AMBER_DARK: Rgba = Rgba::new(176, 118, 16, 255);
const REV_SIGNAL_RED: Rgba = Rgba::new(224, 82, 82, 255);
const REV_SIGNAL_RED_DARK: Rgba = Rgba::new(184, 46, 46, 255);
const REV_TUNNEL_BLUE: Rgba = Rgba::new(118, 176, 238, 255);
const REV_TUNNEL_BLUE_DARK: Rgba = Rgba::new(38, 96, 168, 255);
const REV_DIRECT_STRIPE: Rgba = Rgba::new(188, 196, 208, 150);
const REV_BAR_OFF: Rgba = Rgba::new(255, 255, 255, 34);
const REV_BAR_OFF_DARK: Rgba = Rgba::new(14, 17, 22, 45);
const REV_SCROLL_TRACK: Rgba = Rgba::new(255, 255, 255, 22);
const REV_SCROLL_THUMB: Rgba = Rgba::new(110, 230, 255, 170);

const MAX_REVAMP_BROWSER_ROWS: usize = 8;

/// Computes the resolution scale factor relative to 1080p (`1.0` at 1080p, `1.333` at 1440p, `2.0` at 4K).
#[inline]
pub fn resolution_scale(viewport_h: u32) -> f32 {
    if viewport_h == 0 {
        return 1.0;
    }
    (viewport_h as f32 / 1080.0).clamp(0.5, 4.0)
}

/// Resolves the screen-space `(x, y)` origin for a menu panel given its [`MenuPlacement`],
/// clamped strictly within safe viewport margins.
pub fn resolve_panel_origin(
    placement: MenuPlacement,
    panel_w: f32,
    panel_h: f32,
    vw: f32,
    vh: f32,
    scale: f32,
) -> (f32, f32) {
    let margin = (24.0 * scale).round();
    let top_margin = (56.0 * scale).round();
    let safe_margin = (12.0 * scale).round();

    let base_x = match placement.anchor {
        MenuAnchor::TopLeft | MenuAnchor::Left | MenuAnchor::BottomLeft => margin,
        MenuAnchor::TopCenter | MenuAnchor::Center | MenuAnchor::BottomCenter => {
            ((vw - panel_w) * 0.5).round()
        }
        MenuAnchor::TopRight | MenuAnchor::Right | MenuAnchor::BottomRight => {
            (vw - panel_w - margin).round()
        }
    };

    let base_y = match placement.anchor {
        MenuAnchor::TopLeft | MenuAnchor::TopCenter | MenuAnchor::TopRight => top_margin,
        MenuAnchor::Left | MenuAnchor::Center | MenuAnchor::Right => {
            ((vh - panel_h) * 0.5).round()
        }
        MenuAnchor::BottomLeft | MenuAnchor::BottomCenter | MenuAnchor::BottomRight => {
            (vh - panel_h - margin).round()
        }
    };

    let dx = (f32::from(placement.offset_x_pct) / 100.0) * vw;
    let dy = (f32::from(placement.offset_y_pct) / 100.0) * vh;

    let max_x = (vw - panel_w - safe_margin).max(safe_margin);
    let max_y = (vh - panel_h - safe_margin).max(safe_margin);

    let x = (base_x + dx).round().clamp(safe_margin, max_x);
    let y = (base_y + dy).round().clamp(safe_margin, max_y);
    (x, y)
}

/// Converts the current [`UiState`] into screen-space [`QuadInstance`]s for `(viewport_w, viewport_h)`.
///
/// Returns zero quads when nothing is visible (or viewport is zero-sized).
pub fn build_layout(
    state: &UiState,
    atlas: &FontAtlas,
    viewport_w: u32,
    viewport_h: u32,
) -> LayoutOutput {
    let mut out = LayoutOutput {
        quads: Vec::new(),
        scale: resolution_scale(viewport_h),
        hud_top_left: None,
        hud_bottom_right: None,
        menu_panel: None,
        confirm_panel: None,
    };

    if viewport_w == 0 || viewport_h == 0 || !state.is_visible() {
        return out;
    }

    let vw = viewport_w as f32;
    let vh = viewport_h as f32;
    let scale = out.scale;
    let mut builder = QuadBuilder::new(atlas);

    // 1. Server status (0.13.0): a small glass pill at the top centre, like the menu panels:
    // signal bars, then "ms · players · host"; its thin bottom line takes the signal colour.
    // A 1v1 score bar owns the top centre, so the pill steps aside while one is shown.
    if state.hud_visible {
        if let Some(st) = state.hud.status.as_ref().filter(|_| state.hud.duel.is_none()) {
            out.hud_top_left = Some(draw_status_pill(&mut builder, st, &state.hud, vw, scale));
        } else if !state.hud.top_left.is_empty() && state.hud.duel.is_none() {
            let font_px = (13.0 * scale).round();
            let pad_x = (12.0 * scale).round();
            let pad_y = (6.0 * scale).round();
            let ext = atlas.measure_text(font_px, &state.hud.top_left);
            let bar_w = (3.0 * scale).round().max(2.0);
            let gap = (2.0 * scale).round().max(1.0);
            let bars_w = if state.hud.ping_ms.is_some() { 4.0 * (bar_w + gap) + (6.0 * scale).round() } else { 0.0 };
            let w = (pad_x * 2.0 + bars_w + ext.width).round();
            let h = (pad_y * 2.0 + ext.height).round();
            let x0 = ((vw - w) / 2.0).round().max(0.0);
            let y0 = (8.0 * scale).round();
            let lit = state.hud.ping_ms.map(crate::model::ping_bars);
            let signal = match lit {
                Some(4 | 3) => REV_SIGNAL_GREEN,
                Some(2) => REV_SIGNAL_AMBER,
                Some(_) => REV_SIGNAL_RED,
                None => REV_BAR_OFF,
            };
            builder.push_rect(x0, y0, w, h, HUD_PILL);
            let edge = (2.0 * scale).round().max(1.0);
            builder.push_rect(x0, y0 + h - edge, w, edge, Rgba::new(signal.r, signal.g, signal.b, 170));
            let mut x = x0 + pad_x;
            let y = y0 + pad_y;
            if let Some(lit) = lit {
                let full_h = ext.height.max(8.0).round();
                let bottom = y + full_h;
                for i in 0..4u8 {
                    let bh = (full_h * f32::from(i + 1) / 4.0).round();
                    let c = if i < lit { signal } else { REV_BAR_OFF };
                    builder.push_rect(x, bottom - bh, bar_w, bh, c);
                    x += bar_w + gap;
                }
                x += (6.0 * scale).round();
            }
            builder.push_text(x, y, font_px, &state.hud.top_left, COLOR_HUD_TOP_LEFT, true);
            out.hud_top_left = Some(Rect::new(x0, y0, w, h));
        }
        if !state.hud.bottom_right.is_empty() {
            let font_px = (12.0 * scale).round();
            let margin_x = (14.0 * scale).round();
            let margin_y = (8.0 * scale).round();
            let ext = atlas.measure_text(font_px, &state.hud.bottom_right);
            let x = (vw - ext.width - margin_x).floor().max(0.0);
            let y = (vh - ext.height - margin_y).floor().max(0.0);
            builder.push_text(
                x,
                y,
                font_px,
                &state.hud.bottom_right,
                COLOR_HUD_BOTTOM_RIGHT,
                true,
            );
            out.hud_bottom_right = Some(Rect::new(x, y, ext.width, ext.height));
        }
    }

    // 1b. Death screen, notifications, scoreboard (0.5.0), under the menu.
    if state.hud_visible {
        crate::overlays::draw(&mut builder, &state.hud, vw, vh, scale);
    }

    // 2. MP menu.
    if state.menu.open {
        if let Some(page) = state.menu.current_page() {
            out.menu_panel = Some(layout_menu_page_revamp(
                &mut builder,
                &state.menu,
                page,
                vw,
                vh,
                scale,
            ));
        }
        if let Some(dlg) = &state.menu.confirm_dialog {
            out.confirm_panel = Some(layout_confirm_dialog_revamp(
                &mut builder,
                dlg,
                vw,
                vh,
                scale,
            ));
        }
    }

    // 3. Chat lines: beside the menu when space allows, otherwise on the opposite/safe side so
    //    right-anchored or centered menus never push chat off-screen.
    if state.hud_visible && !state.hud.chat.is_empty() {
        let font_px = (14.0 * scale).round();
        let line_h = (19.0 * scale).round();
        let gap = (14.0 * scale).round();
        let chat_min_w = (260.0 * scale).round();
        let chat_h = (state.hud.chat.len() as f32 * line_h).max(line_h);
        let (x, mut y) = match out.menu_panel {
            Some(p) => {
                let right_x = p.x + p.w + gap;
                if right_x + chat_min_w <= vw - gap {
                    (right_x, p.y.min((vh - chat_h - gap).max(gap)))
                } else if p.x - gap >= chat_min_w + gap {
                    (
                        gap,
                        (vh * 0.30).round().min((vh - chat_h - gap).max(gap)),
                    )
                } else if p.y >= chat_h + gap * 2.0 {
                    (gap, (p.y - chat_h - gap).max(gap))
                } else {
                    (gap, (p.bottom() + gap).min((vh - chat_h - gap).max(gap)))
                }
            }
            None => (gap, (vh * 0.30).round()),
        };
        let max_line_w = (vw - x - gap).max(80.0);
        for line in &state.hud.chat {
            let fitted = atlas.truncate_to_width(font_px, line, max_line_w);
            // "Name: message": the name gets its own stable color, the message stays white.
            match fitted.split_once(": ") {
                Some((name, msg)) if !name.is_empty() && name.chars().count() <= 32 => {
                    let head = format!("{name}:");
                    builder.push_text(x, y, font_px, &head, chat_name_color(name), true);
                    let space = atlas.measure_text(font_px, &format!("{head} ")).width;
                    builder.push_text_with_icons(x + space, y, font_px, msg, COLOR_CHAT);
                }
                _ => builder.push_text(x, y, font_px, &fitted, COLOR_CHAT, true),
            }
            y += line_h;
        }
    }

    out.quads = builder.finish();
    out
}

fn visible_tail_for_input(atlas: &FontAtlas, px: f32, value: &str, max_w: f32) -> String {
    if atlas.measure_text(px, value).width <= max_w {
        return value.to_string();
    }
    // Keep the trailing end visible while typing long links/addresses.
    let chars: Vec<char> = value.chars().collect();
    let mut start = chars.len();
    let mut acc = String::new();
    while start > 0 {
        let cand: String = chars[start - 1..].iter().collect();
        if atlas.measure_text(px, &cand).width > max_w {
            break;
        }
        acc = cand;
        start -= 1;
    }
    acc
}

/// Height of the Vice Link banner on a panel `panel_w` wide (0 without the image).
fn banner_height(panel_w: f32, scale: f32) -> f32 {
    if crate::icons::icon_atlas().is_some_and(|a| a.uv(crate::icons::BANNER_KEY).is_some()) {
        (panel_w / 4.0).min(120.0 * scale).round()
    } else {
        0.0
    }
}

/// Draws the banner over the top `h` px of `panel`; returns the part of the panel below it.
fn draw_revamp_banner(b: &mut QuadBuilder<'_>, panel: Rect, h: f32, scale: f32) -> Rect {
    if h <= 0.0 {
        return panel;
    }
    b.push_image_cover(panel.x, panel.y, panel.w, h, crate::icons::BANNER_KEY);
    let accent_h = (2.0 * scale).round().max(2.0);
    b.push_rect(panel.x, panel.y + h - accent_h, panel.w * 0.5, accent_h, REV_TOP_ACCENT);
    b.push_rect(panel.x + panel.w * 0.5, panel.y + h - accent_h, panel.w * 0.5, accent_h, REV_ACCENT_COOL);
    Rect::new(panel.x, panel.y + h, panel.w, panel.h - h)
}

fn draw_revamp_panel_frame(b: &mut QuadBuilder<'_>, panel: Rect, scale: f32) {
    let sep_h = (1.0 * scale).round().max(1.0);
    let accent_h = (2.0 * scale).round().max(2.0);
    b.push_rect(panel.x, panel.y, panel.w, panel.h, REV_PANEL_BG);
    // Crisp top accent rule + subtle 1 px outer perimeter.
    b.push_rect(panel.x, panel.y, panel.w, accent_h, REV_TOP_ACCENT);
    b.push_rect(
        panel.x,
        panel.bottom() - sep_h,
        panel.w,
        sep_h,
        REV_PANEL_BORDER,
    );
    b.push_rect(panel.x, panel.y, sep_h, panel.h, REV_PANEL_BORDER);
    b.push_rect(
        panel.right() - sep_h,
        panel.y,
        sep_h,
        panel.h,
        REV_PANEL_BORDER,
    );
}

fn draw_revamp_header(
    b: &mut QuadBuilder<'_>,
    panel: Rect,
    pad_x: f32,
    header_h: f32,
    page: &MenuPage,
    right_readout: &str,
    scale: f32,
) {
    let title_px = (18.0 * scale).round();
    let crumb_px = (12.0 * scale).round();
    let inner_w = (panel.w - pad_x * 2.0).max(80.0);

    let title_upper = page.title.to_uppercase();
    let title_text = b.atlas.truncate_to_width(title_px, &title_upper, inner_w);
    let title_y = panel.y + (11.0 * scale).round();
    b.push_text(
        panel.x + pad_x,
        title_y,
        title_px,
        &title_text,
        REV_TEXT_PRIMARY,
        false,
    );

    let crumb = if page.id == "root" {
        "VICE LINK / MULTIPLAYER".to_owned()
    } else {
        format!("VICE LINK / {}", title_upper)
    };
    let right_w = if right_readout.is_empty() {
        0.0
    } else {
        b.atlas.measure_text(crumb_px, right_readout).width + (12.0 * scale).round()
    };
    let crumb_max_w = (inner_w - right_w).max(40.0);
    let crumb_text = b.atlas.truncate_to_width(crumb_px, &crumb, crumb_max_w);
    let crumb_y = panel.y + (34.0 * scale).round();
    b.push_text(
        panel.x + pad_x,
        crumb_y,
        crumb_px,
        &crumb_text,
        REV_TEXT_MUTED,
        false,
    );

    if !right_readout.is_empty() {
        let fitted = b
            .atlas
            .truncate_to_width(crumb_px, right_readout, (inner_w * 0.5).max(40.0));
        let ext = b.atlas.measure_text(crumb_px, &fitted);
        let rx = (panel.right() - pad_x - ext.width).floor().max(panel.x + pad_x);
        b.push_text(rx, crumb_y, crumb_px, &fitted, REV_TEXT_MUTED, false);
    }

    let sep_h = (1.0 * scale).round().max(1.0);
    b.push_rect(panel.x, panel.y + header_h, panel.w, sep_h, REV_DIVIDER);
}

const PILL_FILL: Rgba = Rgba::new(10, 12, 16, 200);
const PILL_FILL_ENDED: Rgba = Rgba::new(46, 12, 14, 215);
const PILL_SEP: Rgba = Rgba::new(255, 255, 255, 36);
const PILL_MUTED: Rgba = Rgba::new(154, 161, 173, 235);
const PILL_HOST: Rgba = Rgba::new(127, 227, 168, 255);
const PILL_PLAYER: Rgba = Rgba::new(169, 193, 255, 255);

/// One pass over the pill's contents from `x`: measures (`draw = false`) or draws. Returns the
/// x after the last item.
#[allow(clippy::too_many_arguments)]
fn status_pill_items(b: &mut QuadBuilder<'_>, st: &StatusPill, ping: Option<u32>, mut x: f32, y: f32, line_h: f32, scale: f32, draw: bool) -> f32 {
    let px = (13.0 * scale).round();
    let tag_px = (10.5 * scale).round();
    let gap = (10.0 * scale).round();
    let text_y = y + ((line_h - b.atlas().measure_text(px, "Ag").height) * 0.5).floor();
    let (dot_col, title_col) = match st.state {
        PillState::Live => (REV_SIGNAL_GREEN, REV_TEXT_PRIMARY),
        PillState::Connecting => (REV_SIGNAL_AMBER, REV_TEXT_PRIMARY),
        PillState::Ended => (REV_SIGNAL_RED, Rgba::new(255, 214, 214, 255)),
    };
    let dot = (7.0 * scale).round().max(4.0);
    if draw {
        b.push_round_rect(x, y + ((line_h - dot) * 0.5).round(), dot, dot, dot * 0.5, dot_col);
    }
    x += dot + (8.0 * scale).round();
    let title = b.atlas().truncate_to_width(px, &st.title, 320.0 * scale);
    if draw {
        b.push_text(x, text_y, px, &title, title_col, true);
    }
    x += b.atlas().measure_text(px, &title).width;
    if st.state != PillState::Live {
        return x;
    }
    let sep = |b: &mut QuadBuilder<'_>, x: &mut f32| {
        *x += gap;
        if draw {
            let sh = (14.0 * scale).round();
            b.push_rect(*x, y + ((line_h - sh) * 0.5).round(), 1.0f32.max(scale.round()), sh, PILL_SEP);
        }
        *x += gap;
    };
    let text = |b: &mut QuadBuilder<'_>, x: &mut f32, s: &str, col: Rgba| {
        if draw {
            b.push_text(*x, text_y, px, s, col, true);
        }
        *x += b.atlas().measure_text(px, s).width;
    };
    if let Some((n, max)) = st.players {
        sep(b, &mut x);
        let ih = (px * 1.15).round();
        let iy = y + ((line_h - ih) * 0.5).round();
        let key = u32::from(crate::icons::ui::PERSON);
        let iw = if draw { b.push_icon_tinted(x, iy, ih, key, PILL_MUTED) } else { crate::icons::icon_atlas().filter(|a| a.uv(key).is_some()).map_or(0.0, |a| (ih * a.aspect(key)).round()) };
        if iw > 0.0 {
            x += iw + (5.0 * scale).round();
        }
        text(b, &mut x, &format!("{n}/{max}"), REV_TEXT_PRIMARY);
    }
    sep(b, &mut x);
    let lit = ping.map(crate::model::ping_bars);
    let signal = match lit {
        Some(4 | 3) => REV_SIGNAL_GREEN,
        Some(2) => REV_SIGNAL_AMBER,
        Some(_) => REV_SIGNAL_RED,
        None => REV_BAR_OFF,
    };
    let bar_w = (3.0 * scale).round().max(2.0);
    let full_h = (12.0 * scale).round();
    let bottom = y + ((line_h + full_h) * 0.5).round();
    for i in 0..4u8 {
        if draw {
            let bh = (full_h * f32::from(i + 1) / 4.0).round();
            b.push_rect(x, bottom - bh, bar_w, bh, if lit.is_some_and(|l| i < l) { signal } else { REV_BAR_OFF });
        }
        x += bar_w + (2.0 * scale).round().max(1.0);
    }
    x += (4.0 * scale).round();
    text(b, &mut x, &ping.map_or_else(|| "\u{2014} ms".to_owned(), |p| format!("{p} ms")), REV_TEXT_PRIMARY);
    if st.hosting.is_some() || st.elapsed_s.is_some() {
        sep(b, &mut x);
    }
    if let Some(hosting) = st.hosting {
        let (label, col) = if hosting { ("HOST", PILL_HOST) } else { ("PLAYER", PILL_PLAYER) };
        let tw = b.atlas().measure_text(tag_px, label).width;
        let tp = (6.0 * scale).round();
        let th = (tag_px + 5.0 * scale).round();
        if draw {
            let ty = y + ((line_h - th) * 0.5).round();
            b.push_round_rect(x, ty, tw + tp * 2.0, th, (4.0 * scale).round(), Rgba::new(col.r, col.g, col.b, 42));
            let ext_h = b.atlas().measure_text(tag_px, label).height;
            b.push_text(x + tp, ty + ((th - ext_h) * 0.5).floor(), tag_px, label, col, false);
        }
        x += tw + tp * 2.0 + (8.0 * scale).round();
    }
    if let Some(s) = st.elapsed_s {
        text(b, &mut x, &crate::model::format_elapsed(s), PILL_MUTED);
    }
    x
}

/// The server status pill at the top centre (0.14.0) and its event line; returns the pill rect.
fn draw_status_pill(b: &mut QuadBuilder<'_>, st: &StatusPill, hud: &crate::model::Hud, vw: f32, scale: f32) -> Rect {
    let pad_x = (12.0 * scale).round();
    let pad_y = (6.0 * scale).round();
    let line_h = (17.0 * scale).round();
    let inner = status_pill_items(b, st, hud.ping_ms, 0.0, 0.0, line_h, scale, false);
    let w = (inner + pad_x * 2.0).round();
    let h = line_h + pad_y * 2.0;
    let x0 = ((vw - w) / 2.0).round().max(0.0);
    let y0 = (8.0 * scale).round();
    let fill = if st.state == PillState::Ended { PILL_FILL_ENDED } else { PILL_FILL };
    b.push_round_rect(x0, y0, w, h, (9.0 * scale).round(), fill);
    status_pill_items(b, st, hud.ping_ms, x0 + pad_x, y0 + pad_y, line_h, scale, true);
    // The join / leave card already sits under the pill; other events get a small line.
    if let Some(ev) = st.event.as_deref().filter(|e| !e.is_empty() && hud.banner.is_none()) {
        let px = (12.0 * scale).round();
        let ev = b.atlas().truncate_to_width(px, ev, 420.0 * scale);
        let ext = b.atlas().measure_text(px, &ev);
        let ep = (10.0 * scale).round();
        let eh = (ext.height + 6.0 * scale).round();
        let ex = ((vw - ext.width - ep * 2.0) / 2.0).round();
        let ey = y0 + h + (6.0 * scale).round();
        b.push_round_rect(ex, ey, ext.width + ep * 2.0, eh, (7.0 * scale).round(), Rgba::new(10, 12, 16, 166));
        b.push_text(ex + ep, ey + ((eh - ext.height) * 0.5).floor(), px, &ev, Rgba::new(207, 211, 218, 255), true);
    }
    Rect::new(x0, y0, w, h)
}

/// The key bar: (key, what it does) pairs for the page and the selected row. Arrow keys that only
/// move the selection are not listed (0.14.0).
fn revamp_footer_keys(menu: &Menu, page: &MenuPage) -> Vec<(&'static str, String)> {
    let back = if menu.page_stack.len() > 1 { "Back" } else { "Close" }.to_owned();
    if menu.is_editing_text() {
        return vec![("Enter", "Done".into()), ("Ctrl+V", "Paste".into()), ("Esc", "Cancel".into())];
    }
    let enter = match page.selected_item().map(|i| &i.kind) {
        Some(MenuItemKind::Choice { .. }) => return vec![("\u{2190} \u{2192}", "Change".into()), ("Esc", back)],
        Some(MenuItemKind::Toggle { .. }) => "Switch".to_owned(),
        Some(MenuItemKind::ServerRow(_)) => "Join".to_owned(),
        Some(MenuItemKind::Submenu { .. }) => "Open".to_owned(),
        Some(MenuItemKind::TextInput(_)) => "Type".to_owned(),
        _ => "Select".to_owned(),
    };
    let enter = page.enter_hint.clone().unwrap_or(enter);
    vec![("Enter", enter), ("Esc", back)]
}

#[allow(clippy::too_many_arguments)]
fn draw_revamp_footer(
    b: &mut QuadBuilder<'_>,
    panel: Rect,
    pad_x: f32,
    y: f32,
    footer_h: f32,
    menu: &Menu,
    page: &MenuPage,
    scale: f32,
) {
    let sep_h = (1.0 * scale).round().max(1.0);
    b.push_rect(panel.x, y, panel.w, sep_h, REV_DIVIDER);
    let px = (11.5 * scale).round();
    let cap_pad = (5.0 * scale).round();
    let cap_h = (px + 6.0 * scale).round();
    let cap_y = y + sep_h + ((footer_h - cap_h) * 0.5).floor();
    let mut x = panel.x + pad_x;
    let right = panel.right() - pad_x;
    for (i, (key, what)) in revamp_footer_keys(menu, page).iter().enumerate() {
        let kw = b.atlas.measure_text(px, key).width;
        let ext = b.atlas.measure_text(px, what);
        let ty = cap_y + ((cap_h - ext.height) * 0.5).floor();
        // The first pair (what Enter does) is the one to notice: its cap is the accent color.
        let (cap_bg, key_col) = if i == 0 { (REV_TOP_ACCENT, REV_DARK_TEXT) } else { (REV_INPUT_BG, REV_TEXT_PRIMARY) };
        b.push_rect(x, cap_y, kw + cap_pad * 2.0, cap_h, cap_bg);
        b.push_text(x + cap_pad, ty, px, key, key_col, false);
        x += kw + cap_pad * 2.0 + (6.0 * scale).round();
        let fitted = b.atlas.truncate_to_width(px, what, (right - x).max(0.0));
        b.push_text(x, ty, px, &fitted, if i == 0 { REV_TEXT_PRIMARY } else { REV_TEXT_MUTED }, false);
        x += b.atlas.measure_text(px, &fitted).width + (16.0 * scale).round();
    }
}

/// `truncate_to_width` for text that may hold icon characters (icons kept whole, text cut).
fn truncate_with_icons(b: &QuadBuilder<'_>, px: f32, text: &str, max_w: f32) -> String {
    if b.measure_with_icons(px, text) <= max_w {
        return text.to_owned();
    }
    let mut out = String::new();
    for ch in text.chars() {
        out.push(ch);
        if b.measure_with_icons(px, &format!("{out}...")) > max_w {
            out.pop();
            break;
        }
    }
    out.push_str("...");
    out
}

fn is_ui_icon(key: u32) -> bool {
    (u32::from(crate::icons::ui::FIRST)..0x100).contains(&key)
}

/// `"\u{E020}Settings"` -> (Some(icon key), "Settings"); text without a leading icon is returned whole.
fn split_leading_icon(label: &str) -> (Option<u32>, &str) {
    let mut chars = label.chars();
    match chars.next().and_then(crate::icons::icon_key) {
        Some(key) => (Some(key), chars.as_str().trim_start()),
        None => (None, label),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_scrollbar(
    b: &mut QuadBuilder<'_>,
    x: f32,
    y: f32,
    h: f32,
    offset: usize,
    visible_count: usize,
    total_count: usize,
    scale: f32,
) {
    if total_count <= visible_count || visible_count == 0 || h <= 4.0 {
        return;
    }
    let bar_w = (2.0 * scale).round().max(2.0);
    b.push_rect(x, y, bar_w, h, REV_SCROLL_TRACK);
    let thumb_h = ((visible_count as f32 / total_count as f32) * h)
        .max((14.0 * scale).round())
        .min(h);
    let max_off = (total_count - visible_count) as f32;
    let frac = (offset as f32 / max_off).clamp(0.0, 1.0);
    let thumb_y = y + frac * (h - thumb_h);
    b.push_rect(x, thumb_y, bar_w, thumb_h, REV_SCROLL_THUMB);
}

fn layout_menu_page_revamp(
    b: &mut QuadBuilder<'_>,
    menu: &Menu,
    page: &MenuPage,
    vw: f32,
    vh: f32,
    scale: f32,
) -> Rect {
    if page.id == "browser" {
        return layout_server_browser_revamp(b, menu, page, vw, vh, scale);
    }
    if page.tiles {
        return layout_menu_tiles_revamp(b, menu, page, vw, vh, scale);
    }

    let safe_margin = (24.0 * scale).round();
    let base_w = if page.wide { 540.0 } else { 420.0 };
    let panel_w = (base_w * scale)
        .round()
        .min((vw - safe_margin * 2.0).max(220.0));

    let pad_x = (16.0 * scale).round();
    let sep_h = (1.0 * scale).round().max(1.0);
    let header_h = (56.0 * scale).round();
    let row_h = (34.0 * scale).round();
    let input_row_h = (54.0 * scale).round();
    let footer_h = (26.0 * scale).round();
    let item_px = (14.0 * scale).round();
    let hint_px = (12.0 * scale).round();

    let visible = page.visible_range();
    let vis_len = visible.len();
    let mut rows_total_h = 0.0f32;
    for idx in visible.clone() {
        rows_total_h += match page.items[idx].kind {
            MenuItemKind::TextInput(_) => input_row_h,
            _ => row_h,
        };
    }

    let banner_h = banner_height(panel_w, scale);
    let panel_h = (banner_h + header_h + sep_h + rows_total_h + sep_h + footer_h)
        .min((vh - safe_margin).max(120.0));
    let (panel_x, panel_y) = resolve_panel_origin(menu.placement, panel_w, panel_h, vw, vh, scale);
    let full = Rect::new(panel_x, panel_y, panel_w, panel_h);

    draw_revamp_panel_frame(b, full, scale);
    let panel = draw_revamp_banner(b, full, banner_h, scale);

    let counter = if page.items.is_empty() {
        String::new()
    } else {
        format!("{} / {}", page.selected + 1, page.items.len())
    };
    draw_revamp_header(b, panel, pad_x, header_h, page, &counter, scale);

    let mut cursor_y = panel.y + header_h + sep_h;
    let rows_start_y = cursor_y;
    let has_scroll = page.items.len() > page.max_visible_rows;
    let scrollbar_pad = if has_scroll { (8.0 * scale).round() } else { 0.0 };
    let inner_w = (panel.w - pad_x * 2.0 - scrollbar_pad).max(60.0);
    let row_right_edge = panel.right() - pad_x - scrollbar_pad;

    for (pos_in_vis, idx) in visible.enumerate() {
        let item = &page.items[idx];
        let is_selected = idx == page.selected && item.is_selectable();
        let cur_h = match &item.kind {
            MenuItemKind::TextInput(field) => {
                if is_selected {
                    b.push_rect(
                        panel.x + sep_h,
                        cursor_y,
                        panel.w - sep_h * 2.0,
                        input_row_h,
                        REV_ROW_SELECTED,
                    );
                }
                layout_text_input_row_revamp(
                    b,
                    panel.x + pad_x,
                    cursor_y,
                    inner_w,
                    input_row_h,
                    &item.label,
                    field,
                    is_selected,
                    item_px,
                    hint_px,
                    scale,
                );
                input_row_h
            }
            _ => {
                if is_selected {
                    b.push_rect(
                        panel.x + sep_h,
                        cursor_y,
                        panel.w - sep_h * 2.0,
                        row_h,
                        REV_ROW_SELECTED,
                    );
                }
                layout_standard_row_revamp(
                    b,
                    panel.x + pad_x,
                    row_right_edge,
                    cursor_y,
                    inner_w,
                    row_h,
                    item,
                    is_selected,
                    item_px,
                    scale,
                );
                row_h
            }
        };

        if !is_selected && pos_in_vis + 1 < vis_len {
            b.push_rect(
                panel.x + pad_x,
                cursor_y + cur_h - sep_h,
                inner_w,
                sep_h,
                REV_HAIRLINE,
            );
        }
        cursor_y += cur_h;
    }

    if has_scroll {
        draw_scrollbar(
            b,
            panel.right() - (7.0 * scale).round(),
            rows_start_y + (4.0 * scale).round(),
            (rows_total_h - (8.0 * scale).round()).max(12.0),
            page.scroll_offset,
            page.max_visible_rows,
            page.items.len(),
            scale,
        );
    }

    draw_revamp_footer(b, panel, pad_x, cursor_y, footer_h, menu, page, scale);
    full
}

/// The home page: a grid of cards, each with the game's icon, a name and one line under it.
fn layout_menu_tiles_revamp(b: &mut QuadBuilder<'_>, menu: &Menu, page: &MenuPage, vw: f32, vh: f32, scale: f32) -> Rect {
    let cols = crate::model::TILE_COLS;
    let safe_margin = (24.0 * scale).round();
    let panel_w = (640.0 * scale).round().min((vw - safe_margin * 2.0).max(260.0));
    let pad_x = (16.0 * scale).round();
    let gap = (8.0 * scale).round();
    let sep_h = (1.0 * scale).round().max(1.0);
    let header_h = (56.0 * scale).round();
    let footer_h = (30.0 * scale).round();
    let tile_h = (62.0 * scale).round();
    let rows = page.items.len().div_ceil(cols).max(1);
    let grid_h = rows as f32 * tile_h + (rows as f32 - 1.0) * gap + gap * 2.0;

    let banner_h = banner_height(panel_w, scale);
    let panel_h = (banner_h + header_h + sep_h + grid_h + footer_h).min((vh - safe_margin).max(120.0));
    let (panel_x, panel_y) = resolve_panel_origin(menu.placement, panel_w, panel_h, vw, vh, scale);
    let full = Rect::new(panel_x, panel_y, panel_w, panel_h);
    draw_revamp_panel_frame(b, full, scale);
    let panel = draw_revamp_banner(b, full, banner_h, scale);
    draw_revamp_header(b, panel, pad_x, header_h, page, "", scale);

    let tile_w = ((panel.w - pad_x * 2.0 - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let top = panel.y + header_h + sep_h + gap;
    let (label_px, detail_px) = ((14.0 * scale).round(), (11.5 * scale).round());
    let icon_h = (26.0 * scale).round();
    for (i, item) in page.items.iter().enumerate() {
        let (r, c) = (i / cols, i % cols);
        let x = panel.x + pad_x + c as f32 * (tile_w + gap);
        let y = top + r as f32 * (tile_h + gap);
        let sel = i == page.selected && item.is_selectable();
        b.push_rect(x, y, tile_w, tile_h, if sel { REV_ROW_SELECTED } else { REV_SUBTLE_FILL });
        if !sel {
            b.push_rect(x, y, (3.0 * scale).round(), tile_h, REV_DIVIDER);
        }
        let (icon, text) = split_leading_icon(&item.label);
        let ix = x + (12.0 * scale).round();
        let tx = ix + if icon.is_some() { icon_h + (10.0 * scale).round() } else { 0.0 };
        if let Some(key) = icon {
            b.push_icon_tinted(ix, y + ((tile_h - icon_h) * 0.5).floor(), icon_h, key, if sel { REV_DARK_TEXT } else { REV_ACCENT_COOL });
        }
        let text_w = (x + tile_w - tx - (8.0 * scale).round()).max(20.0);
        let label = b.atlas.truncate_to_width(label_px, text, text_w);
        let (label_col, detail_col) = if !item.enabled {
            (REV_TEXT_DISABLED, REV_TEXT_DISABLED)
        } else if sel {
            (REV_DARK_TEXT, REV_DARK_MUTED)
        } else {
            (REV_TEXT_PRIMARY, REV_TEXT_MUTED)
        };
        if item.detail.is_empty() {
            let ext = b.atlas.measure_text(label_px, &label);
            b.push_text(tx, y + ((tile_h - ext.height) * 0.5).floor(), label_px, &label, label_col, false);
        } else {
            b.push_text(tx, y + (13.0 * scale).round(), label_px, &label, label_col, false);
            let detail = b.atlas.truncate_to_width(detail_px, &item.detail, text_w);
            b.push_text(tx, y + (34.0 * scale).round(), detail_px, &detail, detail_col, false);
        }
    }
    draw_revamp_footer(b, panel, pad_x, panel.y + panel.h - footer_h, footer_h, menu, page, scale);
    full
}

/// A section title inside a page: accent icon and caps text, then a thin line to the right edge.
fn draw_section_header(b: &mut QuadBuilder<'_>, x: f32, right_edge: f32, y: f32, row_h: f32, label: &str, scale: f32) {
    let px = (12.0 * scale).round();
    let (icon, text) = split_leading_icon(label);
    let icon_h = (px * 1.35).round();
    let base = y + row_h - (9.0 * scale).round();
    let mut tx = x;
    if let Some(key) = icon {
        tx += b.push_icon_tinted(x, base - icon_h + (2.0 * scale).round(), icon_h, key, REV_TOP_ACCENT) + (7.0 * scale).round();
    }
    let title = text.to_uppercase();
    let ext = b.atlas.measure_text(px, &title);
    b.push_text(tx, base - ext.height, px, &title, REV_TOP_ACCENT, false);
    let line_x = tx + ext.width + (10.0 * scale).round();
    let line_y = base - (ext.height * 0.5).round();
    if right_edge > line_x {
        b.push_rect(line_x, line_y, right_edge - line_x, (1.0 * scale).round().max(1.0), REV_DIVIDER);
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_standard_row_revamp(
    b: &mut QuadBuilder<'_>,
    x: f32,
    right_edge: f32,
    y: f32,
    inner_w: f32,
    row_h: f32,
    item: &MenuItem,
    is_selected: bool,
    item_px: f32,
    scale: f32,
) {
    if item.id.starts_with("sec_") {
        draw_section_header(b, x, right_edge, y, row_h, &item.label, scale);
        return;
    }
    let label_col = if !item.enabled && !matches!(item.kind, MenuItemKind::Label { .. }) {
        REV_TEXT_DISABLED
    } else if is_selected {
        REV_DARK_TEXT
    } else if matches!(item.kind, MenuItemKind::Label { .. }) {
        REV_TEXT_MUTED
    } else {
        REV_TEXT_SECONDARY
    };

    let right_display: Option<(String, Rgba)> = match &item.kind {
        MenuItemKind::Action => None,
        MenuItemKind::Submenu { .. } => Some((
            ">".to_owned(),
            if is_selected {
                REV_DARK_TEXT
            } else {
                REV_TEXT_MUTED
            },
        )),
        MenuItemKind::Label { value } => (!value.is_empty()).then(|| (value.clone(), REV_TEXT_PRIMARY)),
        MenuItemKind::Toggle {
            value,
            on_text,
            off_text,
        } => {
            let text = if *value { on_text } else { off_text }.to_uppercase();
            let col = if is_selected {
                if *value {
                    REV_SIGNAL_GREEN_DARK
                } else {
                    REV_DARK_MUTED
                }
            } else if *value {
                REV_SIGNAL_GREEN
            } else {
                REV_TEXT_MUTED
            };
            Some((text, col))
        }
        MenuItemKind::Choice { options, selected } => options.get(*selected).map(|opt| {
            let formatted = if is_selected && options.len() > 1 {
                format!("< {opt} >")
            } else {
                opt.clone()
            };
            let col = if is_selected {
                REV_DARK_TEXT
            } else {
                REV_TEXT_PRIMARY
            };
            (formatted, col)
        }),
        MenuItemKind::TextInput(_) => None,
        MenuItemKind::ServerRow(entry) => {
            let txt = format!("{} / {}", entry.players, entry.max_players);
            let col = if is_selected {
                REV_DARK_TEXT
            } else {
                REV_TEXT_MUTED
            };
            Some((txt, col))
        }
    };

    let gap = (12.0 * scale).round();
    let pip_size = if matches!(item.kind, MenuItemKind::Toggle { .. }) {
        (7.0 * scale).round().max(5.0)
    } else {
        0.0
    };
    let pip_pad = if pip_size > 0.0 {
        pip_size + (6.0 * scale).round()
    } else {
        0.0
    };

    let min_label_w = b.atlas.measure_text(item_px, &item.label).width.min(inner_w * 0.48);
    let right_max_w = (inner_w - min_label_w - gap - pip_pad).max(36.0);
    let fitted_right = right_display
        .as_ref()
        .map(|(t, col)| (b.atlas.truncate_to_width(item_px, t, right_max_w), *col));
    let right_w = fitted_right
        .as_ref()
        .map(|(t, _)| b.atlas.measure_text(item_px, t).width + pip_pad + gap)
        .unwrap_or(0.0);

    let (icon, label_text) = split_leading_icon(&item.label);
    let icon_h = (item_px * 1.3).round();
    let icon_w = if icon.is_some() { icon_h + (8.0 * scale).round() } else { 0.0 };
    let label_max_w = (inner_w - right_w - icon_w).max(36.0);
    let label = b.atlas.truncate_to_width(item_px, label_text, label_max_w);
    let label_ext = b.atlas.measure_text(item_px, &label);
    let ty = y + ((row_h - label_ext.height) * 0.5).floor();
    if let Some(key) = icon {
        let icon_col = if is_selected { REV_DARK_TEXT } else { REV_ACCENT_COOL };
        b.push_icon_tinted(x, y + ((row_h - icon_h) * 0.5).floor(), icon_h, key, icon_col);
    }
    b.push_text(x + icon_w, ty, item_px, &label, label_col, false);

    if let Some((rt, rcol)) = fitted_right {
        let rt_ext = b.atlas.measure_text(item_px, &rt);
        let rx = (right_edge - rt_ext.width).floor().max(x);
        if pip_size > 0.0
            && let MenuItemKind::Toggle { value, .. } = item.kind
        {
            let pip_x = (rx - pip_pad).floor();
            let pip_y = y + ((row_h - pip_size) * 0.5).floor();
            let pip_col = if value {
                if is_selected {
                    REV_SIGNAL_GREEN_DARK
                } else {
                    REV_SIGNAL_GREEN
                }
            } else if is_selected {
                REV_BAR_OFF_DARK
            } else {
                REV_BAR_OFF
            };
            b.push_rect(pip_x, pip_y, pip_size, pip_size, pip_col);
        }
        b.push_text(rx, ty, item_px, &rt, rcol, false);
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_text_input_row_revamp(
    b: &mut QuadBuilder<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    field: &TextInputField,
    is_selected: bool,
    item_px: f32,
    hint_px: f32,
    scale: f32,
) {
    let top_pad = (5.0 * scale).round();
    let label_col = if is_selected {
        REV_DARK_MUTED
    } else {
        REV_TEXT_MUTED
    };
    b.push_text(x, y + top_pad, hint_px, label, label_col, false);

    let box_y = y + (22.0 * scale).round();
    let box_h = (h - (27.0 * scale).round()).max((20.0 * scale).round());
    let box_bg = if is_selected {
        REV_INPUT_BG_ON_SEL
    } else {
        REV_INPUT_BG
    };
    b.push_rect(x, box_y, w, box_h, box_bg);

    // Emit exactly +2 rects only while editing (1 px bottom underline + 1 px cursor bar),
    // preserving the `rects_editing == rects_before + 2` invariant.
    let border_h = (1.0 * scale).round().max(1.0);
    let accent_col = if is_selected {
        REV_DARK_TEXT
    } else {
        REV_TEXT_PRIMARY
    };
    if field.editing {
        b.push_rect(x, box_y + box_h - border_h, w, border_h, accent_col);
    }

    let text_pad = (8.0 * scale).round();
    let inner_w = (w - text_pad * 2.0).max(16.0);
    let (display, color, show_cursor) = if field.value.is_empty() && !field.editing {
        (
            b.atlas.truncate_to_width(item_px, &field.placeholder, inner_w),
            if is_selected {
                REV_DARK_MUTED
            } else {
                REV_TEXT_MUTED
            },
            false,
        )
    } else {
        (
            visible_tail_for_input(b.atlas, item_px, &field.value, inner_w),
            if is_selected {
                REV_DARK_TEXT
            } else {
                REV_TEXT_PRIMARY
            },
            field.editing,
        )
    };

    let ext = b.atlas.measure_text(item_px, &display);
    let ty = box_y + ((box_h - ext.height) * 0.5).floor();
    b.push_text(x + text_pad, ty, item_px, &display, color, false);

    if show_cursor {
        let prefix: String = field.value.chars().take(field.cursor).collect();
        let prefix_w = b.atlas.measure_text(item_px, &prefix).width.min(inner_w);
        let cur_x = (x + text_pad + prefix_w).round();
        let cur_w = (1.0 * scale).round().max(1.0);
        let cur_y = box_y + (4.0 * scale).round();
        let cur_h = (box_h - (8.0 * scale).round()).max(8.0);
        b.push_rect(cur_x, cur_y, cur_w, cur_h, accent_col);
    }
}

fn layout_server_browser_revamp(
    b: &mut QuadBuilder<'_>,
    menu: &Menu,
    page: &MenuPage,
    vw: f32,
    vh: f32,
    scale: f32,
) -> Rect {
    let safe_margin = (24.0 * scale).round();
    let panel_w = (760.0 * scale)
        .round()
        .min((vw - safe_margin * 2.0).max(320.0));

    let pad_x = (16.0 * scale).round();
    let sep_h = (1.0 * scale).round().max(1.0);
    let header_h = (58.0 * scale).round();
    let refresh_bar_h = (30.0 * scale).round();
    let col_hdr_h = (24.0 * scale).round();
    let row_h = (46.0 * scale).round();
    let empty_h = (58.0 * scale).round();
    let footer_h = (26.0 * scale).round();

    let refresh_idx = page
        .items
        .iter()
        .position(|i| i.id == "browser_refresh");
    let status_text = page
        .items
        .iter()
        .find(|i| i.id == "browser_status" || i.id == "browser_empty")
        .map(|i| i.label.to_uppercase())
        .unwrap_or_default();

    let server_indices: Vec<usize> = page
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            if matches!(item.kind, MenuItemKind::ServerRow(_))
                || (item.id.starts_with("browser_server_") || item.id.starts_with("server_"))
            {
                Some(i)
            } else {
                None
            }
        })
        .collect();

    let refresh_section_h = if refresh_idx.is_some() {
        refresh_bar_h + sep_h
    } else {
        0.0
    };
    let fixed_h = header_h + sep_h + refresh_section_h + col_hdr_h + sep_h + sep_h + footer_h;
    let max_rows_by_vh = ((vh - safe_margin - fixed_h) / row_h).floor().max(1.0) as usize;
    let vis_cap = page
        .max_visible_rows
        .clamp(1, MAX_REVAMP_BROWSER_ROWS)
        .min(max_rows_by_vh);
    let vis_server_count = server_indices.len().min(vis_cap);
    let rows_area_h = if server_indices.is_empty() {
        empty_h
    } else {
        vis_server_count as f32 * row_h
    };

    let banner_h = banner_height(panel_w, scale);
    let panel_h = (banner_h + fixed_h + rows_area_h).min((vh - safe_margin).max(180.0));

    let (panel_x, panel_y) = resolve_panel_origin(menu.placement, panel_w, panel_h, vw, vh, scale);
    let full = Rect::new(panel_x, panel_y, panel_w, panel_h);

    draw_revamp_panel_frame(b, full, scale);
    let panel = draw_revamp_banner(b, full, banner_h, scale);
    draw_revamp_header(b, panel, pad_x, header_h, page, &status_text, scale);

    let mut cy = panel.y + header_h + sep_h;
    let inner_w = (panel.w - pad_x * 2.0).max(100.0);

    // Refresh action bar.
    if let Some(r_idx) = refresh_idx {
        let r_item = &page.items[r_idx];
        let r_sel = page.selected == r_idx && r_item.is_selectable();
        let bg = if r_sel { REV_ROW_SELECTED } else { REV_SUBTLE_FILL };
        b.push_rect(panel.x + sep_h, cy, panel.w - sep_h * 2.0, refresh_bar_h, bg);

        let bar_px = (12.5 * scale).round();
        let lbl = "REFRESH SERVER LIST";
        let lbl_ext = b.atlas.measure_text(bar_px, lbl);
        let ty = cy + ((refresh_bar_h - lbl_ext.height) * 0.5).floor();
        let lbl_col = if r_sel { REV_DARK_TEXT } else { REV_TEXT_SECONDARY };
        b.push_text(panel.x + pad_x, ty, bar_px, lbl, lbl_col, false);

        let r_hint = "ENTER";
        let r_ext = b.atlas.measure_text(bar_px, r_hint);
        let r_col = if r_sel { REV_DARK_MUTED } else { REV_TEXT_MUTED };
        b.push_text(
            (panel.right() - pad_x - r_ext.width).floor(),
            ty,
            bar_px,
            r_hint,
            r_col,
            false,
        );
        cy += refresh_bar_h;
        b.push_rect(panel.x, cy, panel.w, sep_h, REV_HAIRLINE);
        cy += sep_h;
    }

    // Column headers: NAME | PLAYERS | PING.
    let col_px = (11.5 * scale).round();
    let has_scroll = server_indices.len() > vis_cap;
    let scroll_pad = if has_scroll { (8.0 * scale).round() } else { 0.0 };
    let join_box_w = (42.0 * scale).round();
    let name_col_x = panel.x + pad_x + (11.0 * scale).round();
    let ping_col_right = panel.right() - join_box_w - (14.0 * scale).round() - scroll_pad;
    let players_col_right = ping_col_right - (128.0 * scale).round();

    let hdr_ext = b.atlas.measure_text(col_px, "NAME");
    let hdr_y = cy + ((col_hdr_h - hdr_ext.height) * 0.5).floor();
    b.push_text(name_col_x, hdr_y, col_px, "NAME", REV_TEXT_MUTED, false);

    let pl_w = b.atlas.measure_text(col_px, "PLAYERS").width;
    b.push_text(
        (players_col_right - pl_w).floor(),
        hdr_y,
        col_px,
        "PLAYERS",
        REV_TEXT_MUTED,
        false,
    );

    let pg_w = b.atlas.measure_text(col_px, "PING").width;
    b.push_text(
        (ping_col_right - pg_w).floor(),
        hdr_y,
        col_px,
        "PING",
        REV_TEXT_MUTED,
        false,
    );

    cy += col_hdr_h;
    b.push_rect(panel.x, cy, panel.w, sep_h, REV_DIVIDER);
    cy += sep_h;

    let rows_start_y = cy;
    if server_indices.is_empty() {
        let msg = if status_text.is_empty() {
            "NO PUBLIC SERVERS RIGHT NOW"
        } else {
            status_text.as_str()
        };
        let msg_px = (13.0 * scale).round();
        let fitted = b.atlas.truncate_to_width(msg_px, msg, inner_w);
        let ext = b.atlas.measure_text(msg_px, &fitted);
        let mx = panel.x + ((panel.w - ext.width) * 0.5).floor();
        let my = cy + ((empty_h - ext.height) * 0.5).floor();
        b.push_text(mx, my, msg_px, &fitted, REV_TEXT_MUTED, false);
        cy += empty_h;
    } else {
        // Compute server scroll window around selected server row.
        let sel_srv_pos = server_indices
            .iter()
            .position(|&idx| idx == page.selected)
            .unwrap_or(0);
        let max_srv_off = server_indices.len().saturating_sub(vis_cap);
        let srv_start = if sel_srv_pos >= vis_cap {
            (sel_srv_pos + 1 - vis_cap).min(max_srv_off)
        } else {
            0
        };
        let srv_slice = &server_indices[srv_start..(srv_start + vis_cap).min(server_indices.len())];

        for (pos, &item_idx) in srv_slice.iter().enumerate() {
            let item = &page.items[item_idx];
            let is_selected = item_idx == page.selected && item.is_selectable();

            if is_selected {
                b.push_rect(
                    panel.x + sep_h,
                    cy,
                    panel.w - sep_h * 2.0,
                    row_h,
                    REV_ROW_SELECTED,
                );
                // Right-side Join button cell separator + play triangle.
                let join_x = panel.right() - join_box_w - scroll_pad;
                b.push_rect(join_x, cy, sep_h, row_h, REV_ROW_SELECTED_DIV);
                draw_play_triangle(
                    b,
                    join_x + join_box_w * 0.5,
                    cy + row_h * 0.5,
                    scale,
                    REV_DARK_TEXT,
                );
            }

            match &item.kind {
                MenuItemKind::ServerRow(entry) => {
                    draw_revamp_server_row(
                        b,
                        panel,
                        pad_x,
                        name_col_x,
                        players_col_right,
                        ping_col_right,
                        cy,
                        row_h,
                        entry,
                        item.enabled,
                        is_selected,
                        scale,
                    );
                }
                _ => {
                    let row_px = (14.0 * scale).round();
                    let col = if is_selected {
                        REV_DARK_TEXT
                    } else if item.enabled {
                        REV_TEXT_PRIMARY
                    } else {
                        REV_TEXT_DISABLED
                    };
                    let txt = b.atlas.truncate_to_width(
                        row_px,
                        &item.label.to_uppercase(),
                        (players_col_right - name_col_x - (16.0 * scale).round()).max(60.0),
                    );
                    let ext = b.atlas.measure_text(row_px, &txt);
                    b.push_text(
                        name_col_x,
                        cy + ((row_h - ext.height) * 0.5).floor(),
                        row_px,
                        &txt,
                        col,
                        false,
                    );
                }
            }

            if !is_selected && pos + 1 < srv_slice.len() {
                b.push_rect(
                    panel.x + pad_x,
                    cy + row_h - sep_h,
                    panel.w - pad_x * 2.0 - scroll_pad,
                    sep_h,
                    REV_HAIRLINE,
                );
            }
            cy += row_h;
        }

        if has_scroll {
            draw_scrollbar(
                b,
                panel.right() - (7.0 * scale).round(),
                rows_start_y + (4.0 * scale).round(),
                (rows_area_h - (8.0 * scale).round()).max(12.0),
                srv_start,
                vis_cap,
                server_indices.len(),
                scale,
            );
        }
    }

    draw_revamp_footer(b, panel, pad_x, cy, footer_h, menu, page, scale);
    full
}

#[allow(clippy::too_many_arguments)]
fn draw_revamp_server_row(
    b: &mut QuadBuilder<'_>,
    panel: Rect,
    pad_x: f32,
    name_col_x: f32,
    players_col_right: f32,
    ping_col_right: f32,
    y: f32,
    row_h: f32,
    entry: &ServerEntry,
    enabled: bool,
    is_selected: bool,
    scale: f32,
) {
    let stripe_w = (3.0 * scale).round().max(2.0);
    let stripe_pad_y = (7.0 * scale).round();
    let stripe_col = if !enabled || entry.is_full {
        if is_selected {
            REV_DARK_MUTED
        } else {
            REV_TEXT_DISABLED
        }
    } else if entry.uses_tunnel {
        if is_selected {
            REV_TUNNEL_BLUE_DARK
        } else {
            REV_TUNNEL_BLUE
        }
    } else if is_selected {
        REV_DARK_TEXT
    } else {
        REV_DIRECT_STRIPE
    };
    b.push_rect(
        panel.x + pad_x,
        y + stripe_pad_y,
        stripe_w,
        (row_h - stripe_pad_y * 2.0).max(8.0),
        stripe_col,
    );

    let primary_col = if !enabled && !is_selected {
        REV_TEXT_DISABLED
    } else if is_selected {
        REV_DARK_TEXT
    } else {
        REV_TEXT_PRIMARY
    };
    let muted_col = if is_selected {
        REV_DARK_MUTED
    } else if !enabled {
        REV_TEXT_DISABLED
    } else {
        REV_TEXT_MUTED
    };

    // Line 1: Server name + Line 2: Host / Transport / Region / Status metadata.
    let name_px = (14.5 * scale).round();
    let sub_px = (11.5 * scale).round();
    let name_max_w = (players_col_right - name_col_x - (56.0 * scale).round()).max(80.0);

    // 0.13.0: the server's version after its name, green = same as ours, red = another one.
    let ver_tag = (!entry.mp_version.is_empty()).then(|| {
        let v = entry.mp_version.trim_start_matches(['v', 'V']);
        if entry.version_mismatch { format!("v{v} \u{00B7} can't join") } else { format!("v{v}") }
    });
    let ver_w = ver_tag.as_deref().map_or(0.0, |t| b.atlas.measure_text(sub_px, t).width + (10.0 * scale).round());
    let title = b.atlas.truncate_to_width(name_px, &entry.name, (name_max_w - ver_w).max(60.0));
    b.push_text(
        name_col_x,
        y + (7.0 * scale).round(),
        name_px,
        &title,
        primary_col,
        false,
    );
    if let Some(tag) = ver_tag.as_deref() {
        let col = match (entry.version_mismatch, is_selected) {
            (false, false) => REV_SIGNAL_GREEN,
            (false, true) => REV_SIGNAL_GREEN_DARK,
            (true, false) => REV_SIGNAL_RED,
            (true, true) => REV_SIGNAL_RED_DARK,
        };
        let tx = name_col_x + b.atlas.measure_text(name_px, &title).width + (10.0 * scale).round();
        b.push_text(tx, y + (9.0 * scale).round(), sub_px, tag, col, false);
    }

    let icon = |k: u8| crate::icons::icon_char(k).to_string();
    let mut meta_parts: Vec<String> = Vec::with_capacity(4);
    if !entry.host_name.is_empty() {
        meta_parts.push(format!("{}{}", icon(crate::icons::ui::PERSON), entry.host_name));
    }
    meta_parts.push(if entry.uses_tunnel {
        format!("{}IP hidden", icon(crate::icons::ui::SHIELD))
    } else {
        "Direct".to_owned()
    });
    if !entry.region.is_empty() {
        meta_parts.push(entry.region.clone());
    }
    if entry.is_full {
        meta_parts.push("Full".to_owned());
    }
    let meta_joined = meta_parts.join("   ");
    let sub = truncate_with_icons(b, sub_px, &meta_joined, name_max_w);
    b.push_text_with_icons(name_col_x, y + (26.0 * scale).round(), sub_px, &sub, muted_col);

    // Players count column (`34 / 40`).
    let players_str = format!("{} / {}", entry.players, entry.max_players);
    let players_ext = b.atlas.measure_text(name_px, &players_str);
    let players_y = y + ((row_h - players_ext.height) * 0.5).floor();
    let players_col = if entry.is_full {
        if is_selected {
            REV_SIGNAL_AMBER_DARK
        } else {
            REV_SIGNAL_AMBER
        }
    } else {
        primary_col
    };
    let bar_w = (56.0 * scale).round();
    let bar_h = (4.0 * scale).round().max(2.0);
    let players_y = players_y - (4.0 * scale).round();
    b.push_text(
        (players_col_right - players_ext.width).floor(),
        players_y,
        name_px,
        &players_str,
        players_col,
        false,
    );
    // How full it is, at a glance.
    let bar_x = (players_col_right - bar_w).floor();
    let bar_y = players_y + players_ext.height + (5.0 * scale).round();
    let fill = if entry.max_players == 0 { 0.0 } else { (f32::from(entry.players) / f32::from(entry.max_players)).clamp(0.0, 1.0) };
    b.push_rect(bar_x, bar_y, bar_w, bar_h, if is_selected { REV_ROW_SELECTED_DIV } else { REV_BAR_OFF });
    if fill > 0.0 {
        let col = if entry.is_full { players_col } else if is_selected { REV_DARK_TEXT } else { REV_ACCENT_COOL };
        b.push_rect(bar_x, bar_y, (bar_w * fill).round().max(bar_h), bar_h, col);
    }

    // Signal bars + Ping / Transport column.
    let (ping_label, active_bars, active_col) = if entry.ping_ms > 0 {
        let (bars, col) = if entry.ping_ms <= 65 {
            (
                4,
                if is_selected {
                    REV_SIGNAL_GREEN_DARK
                } else {
                    REV_SIGNAL_GREEN
                },
            )
        } else if entry.ping_ms <= 120 {
            (
                3,
                if is_selected {
                    REV_SIGNAL_AMBER_DARK
                } else {
                    REV_SIGNAL_AMBER
                },
            )
        } else if entry.ping_ms <= 200 {
            (
                2,
                if is_selected {
                    REV_SIGNAL_AMBER_DARK
                } else {
                    REV_SIGNAL_AMBER
                },
            )
        } else {
            (
                1,
                if is_selected {
                    REV_SIGNAL_RED_DARK
                } else {
                    REV_SIGNAL_RED
                },
            )
        };
        (entry.ping_ms.to_string(), bars, col)
    } else if entry.uses_tunnel {
        (
            "TUNNEL".to_owned(),
            4,
            if is_selected {
                REV_TUNNEL_BLUE_DARK
            } else {
                REV_TUNNEL_BLUE
            },
        )
    } else {
        (
            "UDP".to_owned(),
            3,
            if is_selected {
                REV_DARK_MUTED
            } else {
                REV_TEXT_MUTED
            },
        )
    };

    let off_col = if is_selected {
        REV_BAR_OFF_DARK
    } else {
        REV_BAR_OFF
    };
    let label_px = if entry.ping_ms > 0 { name_px } else { sub_px };
    let ping_ext = b.atlas.measure_text(label_px, &ping_label);
    let ping_x = (ping_col_right - ping_ext.width).floor();
    let ping_y = y + ((row_h - ping_ext.height) * 0.5).floor();
    b.push_text(ping_x, ping_y, label_px, &ping_label, primary_col, false);

    // Draw 4 ascending signal bars immediately to the left of `ping_x`.
    let bar_w = (3.0 * scale).round().max(2.0);
    let bar_gap = (2.0 * scale).round().max(1.0);
    let bars_total_w = 4.0 * bar_w + 3.0 * bar_gap;
    let bars_x0 = (ping_col_right - (54.0 * scale).round() - bars_total_w).floor();
    let bar_base_y = y + (row_h * 0.5 + (6.5 * scale)).round();
    let heights = [4.0, 7.0, 10.0, 13.0];
    for (i, h_base) in heights.iter().enumerate() {
        let bh = (h_base * scale).round().max(2.0);
        let bx = bars_x0 + i as f32 * (bar_w + bar_gap);
        let by = bar_base_y - bh;
        let col = if i < active_bars { active_col } else { off_col };
        b.push_rect(bx, by, bar_w, bh, col);
    }
}

fn draw_play_triangle(
    b: &mut QuadBuilder<'_>,
    cx: f32,
    cy: f32,
    scale: f32,
    color: Rgba,
) {
    // Crisp right-pointing geometric triangle built from horizontal flat bars (zero missing glyph).
    let half_h = (5.0 * scale).round().max(3.0);
    let max_w = (8.0 * scale).round().max(4.0);
    let step_h = (2.0 * scale).round().max(1.0);
    let x0 = (cx - max_w * 0.45).round();
    let mut dy = -half_h;
    while dy < half_h {
        let norm = (dy.abs() / half_h).clamp(0.0, 1.0);
        let w = ((1.0 - norm * 0.85) * max_w).round().max(2.0);
        let h = step_h.min(half_h - dy).max(1.0);
        b.push_rect(x0, (cy + dy).round(), w, h, color);
        dy += step_h;
    }
}

fn layout_confirm_dialog_revamp(
    b: &mut QuadBuilder<'_>,
    dlg: &ConfirmDialog,
    vw: f32,
    vh: f32,
    scale: f32,
) -> Rect {
    let dlg_w = (460.0 * scale).round().min((vw - 32.0).max(220.0));
    let pad_x = (18.0 * scale).round();
    let pad_y = (14.0 * scale).round();
    let sep_h = (1.0 * scale).round().max(1.0);
    let accent_h = (2.0 * scale).round().max(2.0);
    let title_px = (18.0 * scale).round();
    let body_px = (14.0 * scale).round();
    let btn_h = (32.0 * scale).round();
    let header_h = (40.0 * scale).round();

    let inner_w = (dlg_w - pad_x * 2.0).max(80.0);
    let lines = b.atlas.wrap_text(body_px, &dlg.message, inner_w);
    let line_h = b.atlas.measure_text(body_px, "Ag").line_height.ceil();
    let body_h = (lines.len().max(1) as f32 * line_h) + pad_y * 2.0;
    let footer_h = btn_h + pad_y * 2.0;
    let dlg_h = header_h + sep_h + body_h + sep_h + footer_h;

    let dlg_x = ((vw - dlg_w) * 0.5).round().max(0.0);
    let dlg_y = ((vh - dlg_h) * 0.5).round().max(0.0);
    let rect = Rect::new(dlg_x, dlg_y, dlg_w, dlg_h);

    b.push_rect(rect.x, rect.y, rect.w, rect.h, REV_PANEL_BG);
    b.push_rect(rect.x, rect.y, rect.w, accent_h, REV_TOP_ACCENT);
    b.push_rect(rect.x, rect.bottom() - sep_h, rect.w, sep_h, REV_PANEL_BORDER);
    b.push_rect(rect.x, rect.y, sep_h, rect.h, REV_PANEL_BORDER);
    b.push_rect(rect.right() - sep_h, rect.y, sep_h, rect.h, REV_PANEL_BORDER);

    let title_upper = dlg.title.to_uppercase();
    let title_ext = b.atlas.measure_text(title_px, &title_upper);
    let ty = rect.y + ((header_h - title_ext.height) * 0.5).floor();
    b.push_text(rect.x + pad_x, ty, title_px, &title_upper, REV_TEXT_PRIMARY, false);

    let mut cy = rect.y + header_h;
    b.push_rect(rect.x, cy, rect.w, sep_h, REV_DIVIDER);
    cy += sep_h + pad_y;

    for line in &lines {
        b.push_text(rect.x + pad_x, cy, body_px, line, REV_TEXT_SECONDARY, false);
        cy += line_h;
    }

    let btn_sep_y = rect.bottom() - footer_h - sep_h;
    b.push_rect(rect.x, btn_sep_y, rect.w, sep_h, REV_DIVIDER);

    let gap = (12.0 * scale).round();
    let btn_w = ((inner_w - gap) * 0.5).floor();
    let btn_y = btn_sep_y + sep_h + pad_y;
    let cancel_x = rect.x + pad_x;
    let confirm_x = cancel_x + btn_w + gap;

    let cancel_bg = if !dlg.selected_confirm {
        REV_ROW_SELECTED
    } else {
        REV_SUBTLE_FILL
    };
    let confirm_bg = if dlg.selected_confirm {
        REV_ROW_SELECTED
    } else {
        REV_SUBTLE_FILL
    };

    b.push_rect(cancel_x, btn_y, btn_w, btn_h, cancel_bg);
    b.push_rect(confirm_x, btn_y, btn_w, btn_h, confirm_bg);

    let cancel_lbl = dlg.cancel_label.to_uppercase();
    let cancel_ext = b.atlas.measure_text(body_px, &cancel_lbl);
    b.push_text(
        cancel_x + ((btn_w - cancel_ext.width) * 0.5).floor(),
        btn_y + ((btn_h - cancel_ext.height) * 0.5).floor(),
        body_px,
        &cancel_lbl,
        if !dlg.selected_confirm {
            REV_DARK_TEXT
        } else {
            REV_TEXT_SECONDARY
        },
        false,
    );

    let confirm_lbl = dlg.confirm_label.to_uppercase();
    let confirm_ext = b.atlas.measure_text(body_px, &confirm_lbl);
    b.push_text(
        confirm_x + ((btn_w - confirm_ext.width) * 0.5).floor(),
        btn_y + ((btn_h - confirm_ext.height) * 0.5).floor(),
        body_px,
        &confirm_lbl,
        if dlg.selected_confirm {
            REV_DARK_TEXT
        } else {
            REV_TEXT_SECONDARY
        },
        false,
    );

    rect
}

pub(crate) struct QuadBuilder<'a> {
    atlas: &'a FontAtlas,
    quads: Vec<QuadInstance>,
    limit: usize,
}

impl<'a> QuadBuilder<'a> {
    pub(crate) fn new(atlas: &'a FontAtlas) -> Self {
        Self::with_limit(atlas, MAX_QUADS)
    }

    pub(crate) fn with_limit(atlas: &'a FontAtlas, limit: usize) -> Self {
        let cap = limit.min(MAX_QUADS);
        Self {
            atlas,
            quads: Vec::with_capacity(cap.min(64)),
            limit: cap,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.quads.len()
    }

    pub(crate) fn push_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if self.quads.len() >= self.limit || w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        self.quads
            .push(QuadInstance::rect(x, y, w, h, self.atlas.white_uv(), color));
    }

    /// A rect with rounded corners (`r` px).
    pub(crate) fn push_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgba) {
        if self.quads.len() >= self.limit || w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        self.quads.push(QuadInstance::rounded_rect(x, y, w, h, r, self.atlas.white_uv(), color));
    }

    /// Fills `w` x `h` with image `key`, cropped from its middle to keep its proportions.
    pub(crate) fn push_image_cover(&mut self, x: f32, y: f32, w: f32, h: f32, key: u32) {
        let Some(atlas) = crate::icons::icon_atlas() else { return };
        let Some([mut u0, mut v0, mut u1, mut v1]) = atlas.uv(key) else { return };
        if self.quads.len() >= self.limit || w <= 0.0 || h <= 0.0 {
            return;
        }
        let (img, want) = (atlas.aspect(key), w / h);
        if want > img {
            let m = (v1 - v0) * (1.0 - img / want) * 0.5;
            (v0, v1) = (v0 + m, v1 - m);
        } else {
            let m = (u1 - u0) * (1.0 - want / img) * 0.5;
            (u0, u1) = (u0 + m, u1 - m);
        }
        let p = crate::quad::pack_uv_norm;
        self.quads.push(QuadInstance {
            pos_px: [x, y],
            size_px: [w, h],
            uv_min: [p(u0), p(v0)],
            uv_max: [p(u1), p(v1)],
            rgba: Rgba::new(255, 255, 255, 255).to_u32(),
            flags: crate::quad::FLAG_ICON,
        });
    }

    /// Draws icon `key` (see [`crate::icons`]) `h` px tall at `(x, y)`; returns its width
    /// (`0` when there is no icon atlas or no such icon).
    /// (`alpha` fades it with the text around it.)
    pub(crate) fn push_icon_alpha(&mut self, x: f32, y: f32, h: f32, key: u32, alpha: u8) -> f32 {
        let Some(atlas) = crate::icons::icon_atlas() else { return 0.0 };
        let Some([u0, v0, u1, v1]) = atlas.uv(key) else { return 0.0 };
        if self.quads.len() >= self.limit || h <= 0.0 {
            return 0.0;
        }
        let w = (h * atlas.aspect(key)).round();
        let p = crate::quad::pack_uv_norm;
        self.quads.push(QuadInstance {
            pos_px: [x, y],
            size_px: [w, h],
            uv_min: [p(u0), p(v0)],
            uv_max: [p(u1), p(v1)],
            rgba: Rgba::new(255, 255, 255, alpha).to_u32(),
            flags: crate::quad::FLAG_ICON,
        });
        w
    }

    /// A UI icon (white art) drawn in `color`. Returns its width (0 if the atlas has no such icon).
    pub(crate) fn push_icon_tinted(&mut self, x: f32, y: f32, h: f32, key: u32, color: Rgba) -> f32 {
        let Some(atlas) = crate::icons::icon_atlas() else { return 0.0 };
        let Some([u0, v0, u1, v1]) = atlas.uv(key) else { return 0.0 };
        if self.quads.len() >= self.limit || h <= 0.0 {
            return 0.0;
        }
        let w = (h * atlas.aspect(key)).round();
        let p = crate::quad::pack_uv_norm;
        self.quads.push(QuadInstance {
            pos_px: [x, y],
            size_px: [w, h],
            uv_min: [p(u0), p(v0)],
            uv_max: [p(u1), p(v1)],
            rgba: color.to_u32(),
            flags: crate::quad::FLAG_ICON,
        });
        w
    }

    /// Text that may hold icon characters: each one is drawn as its icon, the rest as text.
    pub(crate) fn push_text_with_icons(&mut self, x: f32, y: f32, font_px: f32, text: &str, color: Rgba) {
        let mut pen = x;
        let mut run = String::new();
        for ch in text.chars() {
            if let Some(key) = crate::icons::icon_key(ch) {
                if !run.is_empty() {
                    self.push_text(pen, y, font_px, &run, color, true);
                    pen += self.atlas.measure_text(font_px, &run).width;
                    run.clear();
                }
                let ih = (font_px * 1.25).round();
                let iy = y - ((ih - font_px) * 0.5).round();
                // Game UI icons are white art and take the text color; weapon pictures keep theirs.
                pen += if is_ui_icon(key) { self.push_icon_tinted(pen, iy, ih, key, color) } else { self.push_icon_alpha(pen, iy, ih, key, color.a) };
            } else {
                run.push(ch);
            }
        }
        if !run.is_empty() {
            self.push_text(pen, y, font_px, &run, color, true);
        }
    }

    pub(crate) fn push_text(
        &mut self,
        x: f32,
        y: f32,
        font_px: f32,
        text: &str,
        color: Rgba,
        shadow: bool,
    ) {
        if text.is_empty() || color.a == 0 {
            return;
        }
        let atlas_w = self.atlas.width();
        let atlas_h = self.atlas.height();
        let extra_uv = if shadow { 1.0 } else { 0.0 };

        let mut pen_x = x;
        let mut prev: Option<char> = None;
        for ch in text.chars() {
            if self.quads.len() >= self.limit {
                break;
            }
            if let Some(p) = prev {
                pen_x += self.atlas.kerning(font_px, p, ch);
            }
            if let Some(g) = self.atlas.resolve_glyph(font_px, ch) {
                if g.metrics.width > 0 && g.metrics.height > 0 {
                    let gx = (pen_x + g.metrics.bearing_x * g.scale).round();
                    let gy = (y + g.metrics.offset_y * g.scale).round();
                    let gw = f32::from(g.metrics.width) * g.scale + extra_uv * g.scale;
                    let gh = f32::from(g.metrics.height) * g.scale + extra_uv * g.scale;
                    let uv_min = g.metrics.uv_min(atlas_w, atlas_h);
                    let uv_max = g.metrics.uv_max_padded(atlas_w, atlas_h, extra_uv);
                    self.quads
                        .push(QuadInstance::glyph(gx, gy, gw, gh, uv_min, uv_max, color, shadow));
                }
                pen_x += g.metrics.advance * g.scale;
            }
            prev = Some(ch);
        }
    }

    /// Width of text that may hold icon characters (as [`Self::push_text_with_icons`] draws it).
    pub(crate) fn measure_with_icons(&self, font_px: f32, text: &str) -> f32 {
        let ih = (font_px * 1.25).round();
        let mut w = 0.0;
        let mut run = String::new();
        for ch in text.chars() {
            if let Some(key) = crate::icons::icon_key(ch) {
                w += self.atlas.measure_text(font_px, &run).width;
                run.clear();
                if let Some(a) = crate::icons::icon_atlas().filter(|a| a.uv(key).is_some()) {
                    w += (ih * a.aspect(key)).round();
                }
            } else {
                run.push(ch);
            }
        }
        w + self.atlas.measure_text(font_px, &run).width
    }

    pub(crate) fn atlas(&self) -> &'a FontAtlas {
        self.atlas
    }

    pub(crate) fn finish(self) -> Vec<QuadInstance> {
        self.quads
    }
}
