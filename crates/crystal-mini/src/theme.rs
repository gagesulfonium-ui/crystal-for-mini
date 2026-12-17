//! Design tokens and egui theme installation for **crystal for mini**.
//!
//! The palette is shared by every window, panel and widget: graphite surfaces,
//! a single cyan-teal accent for interaction, muted semantic colours and a
//! neutral type ramp. These tokens mirror the original `crystal++` `Theme.h`
//! (dark graphite + teal accent) so the desktop product keeps its identity.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Visuals,
};
use std::sync::Arc;

// ---------------------------------------------------------------- surfaces
pub const INK: Color32 = Color32::from_rgb(0x0A, 0x0E, 0x13);
pub const TOOLBAR: Color32 = Color32::from_rgb(0x15, 0x1C, 0x26);
pub const RAIL: Color32 = Color32::from_rgb(0x14, 0x1B, 0x24);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x20, 0x2B);
pub const CARD: Color32 = Color32::from_rgb(0x1D, 0x26, 0x33);
pub const PANEL_RAISED: Color32 = Color32::from_rgb(0x22, 0x2D, 0x3B);
pub const PANEL_HOVER: Color32 = Color32::from_rgb(0x2A, 0x37, 0x48);
pub const PANEL_SUNKEN: Color32 = Color32::from_rgb(0x11, 0x17, 0x20);
pub const STATUS_BAR: Color32 = Color32::from_rgb(0x13, 0x19, 0x22);

// ---------------------------------------------------------------- lines
pub const BORDER: Color32 = Color32::from_rgb(0x2F, 0x3D, 0x4E);
pub const BORDER_SOFT: Color32 = Color32::from_rgb(0x24, 0x2F, 0x3D);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x3D, 0x4F, 0x63);

// ---------------------------------------------------------------- type
pub const TEXT: Color32 = Color32::from_rgb(0xEA, 0xF0, 0xF6);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xA3, 0xB1, 0xC2);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x72, 0x82, 0x95);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x52, 0x60, 0x71);

// ---------------------------------------------------------------- accents
pub const ACCENT: Color32 = Color32::from_rgb(0x46, 0xBD, 0xD0);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0x2D, 0x8E, 0x9E);
pub const GOLD: Color32 = Color32::from_rgb(0xD8, 0xA6, 0x57);
pub const DANGER: Color32 = Color32::from_rgb(0xD9, 0x6C, 0x6C);
pub const SUCCESS: Color32 = Color32::from_rgb(0x62, 0xB9, 0x8B);
pub const SELECTION: Color32 = Color32::from_rgba_premultiplied(0x0B, 0x1D, 0x21, 0x2E);

// ---------------------------------------------------------------- geometry
pub const RADIUS_SM: u8 = 5;
pub const RADIUS: u8 = 8;
pub const RADIUS_LG: u8 = 10;
pub const RAIL_WIDTH: f32 = 62.0;
pub const TOPBAR_HEIGHT: f32 = 52.0;
pub const STATUSBAR_HEIGHT: f32 = 28.0;

/// Text style names registered on the egui context.
pub const TS_CAPTION: &str = "cm-caption";
pub const TS_SMALL: &str = "cm-small";
pub const TS_BODY: &str = "cm-body";
pub const TS_TITLE: &str = "cm-title";
pub const TS_HEADLINE: &str = "cm-headline";
pub const TS_DISPLAY: &str = "cm-display";

/// Blends `color` over an opaque background with the given alpha (0..=255).
pub fn alpha(color: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = color.to_array();
    let bg = PANEL;
    let [br, bgc, bb, _] = bg.to_array();
    let t = a as f32 / 255.0;
    Color32::from_rgb(
        (r as f32 * t + br as f32 * (1.0 - t)).round() as u8,
        (g as f32 * t + bgc as f32 * (1.0 - t)).round() as u8,
        (b as f32 * t + bb as f32 * (1.0 - t)).round() as u8,
    )
}

/// Converts a packed `0xRRGGBBAA` CPK colour into an egui colour.
pub fn packed_rgba(packed: u32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ((packed >> 24) & 0xFF) as u8,
        ((packed >> 16) & 0xFF) as u8,
        ((packed >> 8) & 0xFF) as u8,
        (packed & 0xFF) as u8,
    )
}

/// Converts a packed `0xRRGGBB` colour into an egui colour.
pub fn packed_rgb(packed: u32) -> Color32 {
    Color32::from_rgb(
        ((packed >> 16) & 0xFF) as u8,
        ((packed >> 8) & 0xFF) as u8,
        (packed & 0xFF) as u8,
    )
}

pub fn caption() -> FontId {
    FontId::new(11.0, FontFamily::Proportional)
}

pub fn body() -> FontId {
    FontId::new(13.0, FontFamily::Proportional)
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

// ---------------------------------------------------------------- fonts
/// Candidate CJK system fonts, in preference order (Windows first, then
/// common alternatives). Only local system fonts are read; nothing is
/// downloaded or bundled from the network.
const CJK_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\msyh.ttf",
    r"C:\Windows\Fonts\msyhl.ttc",
    r"C:\Windows\Fonts\simsun.ttc",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/System/Library/Fonts/PingFang.ttc",
];

/// Installs the egui default fonts plus the first available system CJK font as
/// a fallback. Returns the path of the font that was loaded, if any.
pub fn install_fonts(ctx: &egui::Context) -> Option<&'static str> {
    let mut fonts = FontDefinitions::default();
    let mut loaded: Option<&'static str> = None;
    for path in CJK_CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let mut data = FontData::from_owned(bytes);
        // Font collections (.ttc) use face index 0 (regular weight).
        data.index = 0;
        fonts
            .font_data
            .insert("cjk_fallback".to_owned(), Arc::new(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("cjk_fallback".to_owned());
        }
        loaded = Some(path);
        break;
    }
    ctx.set_fonts(fonts);
    loaded
}

/// Installs the dark graphite + teal theme and the type ramp on `ctx`.
///
/// The application is always dark. The theme preference is pinned so the
/// Windows light/dark setting cannot swap the active style out from under us,
/// and the customised style is written to BOTH theme slots for good measure
/// (egui stores separate dark and light styles and `set_style` only touches
/// the currently active one).
pub fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL_RAISED;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS);
    visuals.extreme_bg_color = PANEL_SUNKEN;
    visuals.faint_bg_color = CARD;
    visuals.code_bg_color = PANEL_SUNKEN;
    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = GOLD;
    visuals.error_fg_color = DANGER;
    visuals.selection.bg_fill = SELECTION;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = PANEL;
    widgets.noninteractive.weak_bg_fill = PANEL;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SOFT);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    widgets.noninteractive.corner_radius = CornerRadius::same(RADIUS_SM);

    // `bg_fill` drives slider rails, scroll handles and checkbox boxes; it is
    // one step lighter than buttons (`weak_bg_fill` = card) so controls stay
    // visible on cards of the same colour.
    widgets.inactive.bg_fill = PANEL_RAISED;
    widgets.inactive.weak_bg_fill = CARD;
    widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SOFT);
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.inactive.corner_radius = CornerRadius::same(RADIUS_SM);

    widgets.hovered.bg_fill = PANEL_HOVER;
    widgets.hovered.weak_bg_fill = PANEL_HOVER;
    widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.hovered.corner_radius = CornerRadius::same(RADIUS_SM);

    widgets.active.bg_fill = ACCENT_DEEP;
    widgets.active.weak_bg_fill = ACCENT_DEEP;
    widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    widgets.active.corner_radius = CornerRadius::same(RADIUS_SM);

    widgets.open.bg_fill = PANEL_HOVER;
    widgets.open.weak_bg_fill = PANEL_HOVER;
    widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT);
    widgets.open.corner_radius = CornerRadius::same(RADIUS_SM);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(56.0, 28.0);
    style.spacing.slider_width = 150.0;
    style.spacing.combo_width = 130.0;
    style.spacing.window_margin = Margin::same(12);
    // Solid, slim scroll bars. `foreground_color = false` makes the handle use
    // the muted inactive fill instead of the bright text colour (egui's solid
    // default), which would otherwise paint white bars on the graphite panels.
    style.spacing.scroll.floating = false;
    style.spacing.scroll.foreground_color = false;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.bar_inner_margin = 3.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.indent = 16.0;

    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(15.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0, FontFamily::Monospace),
    );
    style
        .text_styles
        .insert(TextStyle::Name(TS_CAPTION.into()), caption());
    style.text_styles.insert(
        TextStyle::Name(TS_SMALL.into()),
        FontId::new(12.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Name(TS_BODY.into()), body());
    style.text_styles.insert(
        TextStyle::Name(TS_TITLE.into()),
        FontId::new(15.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Name(TS_HEADLINE.into()),
        FontId::new(18.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Name(TS_DISPLAY.into()),
        FontId::new(24.0, FontFamily::Proportional),
    );
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(egui::ThemePreference::Dark);
}

/// Frame for the main side panel.
pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .inner_margin(Margin::symmetric(14, 12))
        .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
}

/// Frame for the tab rail.
pub fn rail_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(RAIL)
        .inner_margin(Margin::symmetric(3, 10))
        .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
}

/// Frame for the top toolbar.
pub fn toolbar_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(TOOLBAR)
        .inner_margin(Margin::symmetric(14, 8))
        .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
}

/// Frame for the status bar.
pub fn status_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(STATUS_BAR)
        .inner_margin(Margin::symmetric(14, 4))
        .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
}

/// Frame for a raised card inside a panel.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .inner_margin(Margin::same(10))
        .stroke(Stroke::new(1.0_f32, BORDER_SOFT))
        .corner_radius(CornerRadius::same(RADIUS))
}

/// Frame for a modal window (library, atom editor, help).
pub fn modal_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL_RAISED)
        .inner_margin(Margin::same(16))
        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
        .corner_radius(CornerRadius::same(12))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(160),
        })
}
