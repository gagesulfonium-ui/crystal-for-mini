//! Reusable egui widgets and small chart painters for **crystal for mini**.
//!
//! Everything here paints with the shared design tokens in [`crate::theme`],
//! so panels stay visually consistent and no screen-local colours leak in.

use crate::i18n::Lang;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Margin, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

// ---------------------------------------------------------------- layout

/// Group header with an accent bar: `▍ Structure`.
pub fn section_header(ui: &mut Ui, lang: Lang, zh: &str, en: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (bar, _) = ui.allocate_exact_size(egui::vec2(3.0, 14.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), theme::ACCENT);
        ui.label(
            RichText::new(crate::i18n::t(lang, zh, en))
                .size(13.0)
                .strong()
                .color(theme::TEXT),
        );
    });
    ui.add_space(1.0);
}

/// Raised card that fills the available width.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    theme::card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Small caption-style horizontal separator with a label.
pub fn divider_label(ui: &mut Ui, lang: Lang, zh: &str, en: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::i18n::t(lang, zh, en))
                .size(10.5)
                .color(theme::TEXT_FAINT),
        );
        let rect = ui.available_rect_before_wrap();
        if rect.width() > 8.0 {
            let y = rect.center().y;
            ui.painter().line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                Stroke::new(1.0_f32, theme::BORDER_SOFT),
            );
        }
    });
}

/// Key/value row with the value right-aligned.
pub fn kv(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(11.5).color(theme::TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(RichText::new(value).size(12.0).color(theme::TEXT))
                    .truncate()
                    .halign(egui::Align::RIGHT),
            );
        });
    });
}

/// Key/value row with the value in monospace (numbers, formulas).
pub fn kv_mono(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(11.5).color(theme::TEXT_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(value)
                        .font(theme::mono(11.5))
                        .color(theme::TEXT),
                )
                .truncate()
                .halign(egui::Align::RIGHT),
            );
        });
    });
}

/// Two-column grid of key/value rows, `id` must be unique in the panel.
pub fn kv_grid(ui: &mut Ui, id: &str, rows: &[(String, String)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing(egui::vec2(8.0, 3.0))
        .show(ui, |ui| {
            for (k, v) in rows {
                ui.label(
                    RichText::new(k.as_str())
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
                ui.add(
                    egui::Label::new(RichText::new(v.as_str()).size(12.0).color(theme::TEXT))
                        .truncate()
                        .halign(egui::Align::RIGHT),
                );
                ui.end_row();
            }
        });
}

// ---------------------------------------------------------------- controls

/// Labelled checkbox; returns true when toggled.
pub fn toggle(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    ui.checkbox(value, RichText::new(label).size(12.0).color(theme::TEXT))
        .changed()
}

/// Labelled slider with the value shown; label left, control right.
pub fn slider_row(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    decimals: usize,
    suffix: &str,
) -> Response {
    let mut response: Option<Response> = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.5).color(theme::TEXT_SECONDARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.add(
                egui::Slider::new(value, range)
                    .show_value(true)
                    .max_decimals(decimals)
                    .suffix(suffix),
            );
            response = Some(r);
        });
    });
    response.unwrap_or_else(|| ui.allocate_response(Vec2::ZERO, Sense::hover()))
}

/// Segmented control; returns true when the selection changed.
pub fn segmented(ui: &mut Ui, options: &[&str], selected: &mut usize) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, label) in options.iter().enumerate() {
            let on = *selected == i;
            let text = RichText::new(*label).size(11.5).color(if on {
                theme::INK
            } else {
                theme::TEXT_SECONDARY
            });
            let button = egui::Button::new(text)
                .fill(if on { theme::ACCENT } else { theme::CARD })
                .stroke(Stroke::new(
                    1.0_f32,
                    if on {
                        theme::ACCENT
                    } else {
                        theme::BORDER_SOFT
                    },
                ))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 26.0));
            if ui.add(button).clicked() && !on {
                *selected = i;
                changed = true;
            }
        }
    });
    changed
}

/// Accent-filled primary action button.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Button::new(
            RichText::new(text)
                .size(12.5)
                .strong()
                .color(Color32::from_rgb(0x07, 0x10, 0x14)),
        )
        .fill(theme::ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6))
        .min_size(egui::vec2(0.0, 28.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Neutral card-coloured action button.
pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(12.0).color(theme::TEXT))
            .fill(theme::CARD)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .corner_radius(CornerRadius::same(6))
            .min_size(egui::vec2(0.0, 26.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Small pill-shaped label.
pub fn chip(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let fill = theme::alpha(color, 42);
    let stroke = theme::alpha(color, 110);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(color));
        })
        .response
}

/// Colour square swatch.
pub fn swatch(ui: &mut Ui, color: Color32, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), color);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, theme::alpha(theme::TEXT, 70)),
        StrokeKind::Inside,
    );
    response
}

/// Centred empty/placeholder state.
pub fn empty_state(ui: &mut Ui, lang: Lang, zh: &str, en: &str, hint_zh: &str, hint_en: &str) {
    ui.add_space(18.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(crate::i18n::t(lang, zh, en))
                .size(13.0)
                .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(crate::i18n::t(lang, hint_zh, hint_en))
                .size(11.0)
                .color(theme::TEXT_MUTED),
        );
    });
    ui.add_space(18.0);
}

/// Rounded badge with a count.
pub fn count_badge(ui: &mut Ui, count: usize, color: Color32) {
    let text = RichText::new(format!("{count}")).size(10.5).color(color);
    egui::Frame::new()
        .fill(theme::alpha(color, 34))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(text);
        });
}

// ---------------------------------------------------------------- charts

/// Data for [`line_plot`].
pub struct PlotData<'a> {
    pub title: &'a str,
    pub xs: &'a [f32],
    pub ys: &'a [f32],
    pub y_max: f32,
    pub color: Color32,
    pub fill: bool,
    pub x_label: &'a str,
    /// Optional (x, y) markers drawn as thin gold stems.
    pub markers: &'a [(f32, f32)],
}

fn tick_text(value: f32, span: f32) -> String {
    if span >= 100.0 {
        format!("{value:.0}")
    } else if span >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

/// Paints a compact scientific line chart inside the available width.
pub fn line_plot(ui: &mut Ui, height: f32, plot: &PlotData<'_>) {
    let width = ui.available_width().max(120.0);
    let (rect, _response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(theme::RADIUS), theme::PANEL_SUNKEN);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::RADIUS),
        Stroke::new(1.0_f32, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );

    painter.text(
        rect.left_top() + egui::vec2(10.0, 6.0),
        Align2::LEFT_TOP,
        plot.title,
        theme::caption(),
        theme::TEXT_SECONDARY,
    );
    painter.text(
        rect.right_top() + egui::vec2(-10.0, 6.0),
        Align2::RIGHT_TOP,
        plot.x_label,
        theme::caption(),
        theme::TEXT_MUTED,
    );

    let inner = Rect::from_min_max(
        rect.min + egui::vec2(44.0, 26.0),
        rect.max - egui::vec2(10.0, 24.0),
    );
    if inner.width() <= 10.0 || inner.height() <= 10.0 {
        return;
    }

    let y_max = if plot.y_max.is_finite() && plot.y_max > 0.0 {
        plot.y_max
    } else {
        1.0
    };

    // Grid + y ticks.
    for step in 0..=4 {
        let frac = step as f32 / 4.0;
        let y = inner.bottom() - frac * inner.height();
        painter.line_segment(
            [Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)],
            Stroke::new(1.0_f32, theme::BORDER_SOFT),
        );
        let label = if step == 0 || step == 4 {
            format!("{:.2}", y_max * frac)
        } else {
            format!("{:.1}", y_max * frac)
        };
        painter.text(
            Pos2::new(inner.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            label,
            theme::caption(),
            theme::TEXT_MUTED,
        );
    }

    let empty = plot.xs.len() < 2 || plot.ys.len() != plot.xs.len();
    if empty {
        painter.text(
            inner.center(),
            Align2::CENTER_CENTER,
            "—",
            theme::body(),
            theme::TEXT_FAINT,
        );
        return;
    }

    let x0 = plot.xs[0];
    let x1 = *plot.xs.last().unwrap_or(&1.0);
    let span = (x1 - x0).max(1e-9);

    for step in 0..=4 {
        let frac = step as f32 / 4.0;
        let x = inner.left() + frac * inner.width();
        painter.line_segment(
            [Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())],
            Stroke::new(1.0_f32, theme::alpha(theme::BORDER_SOFT, 150)),
        );
        if step % 2 == 0 {
            painter.text(
                Pos2::new(x, inner.bottom() + 4.0),
                Align2::CENTER_TOP,
                tick_text(x0 + span * frac, span),
                theme::caption(),
                theme::TEXT_MUTED,
            );
        }
    }

    let map_x = |x: f32| inner.left() + ((x - x0) / span).clamp(0.0, 1.0) * inner.width();
    let map_y = |y: f32| inner.bottom() - (y / y_max).clamp(0.0, 1.0) * inner.height();
    let [r, g, b, _] = plot.color.to_array();
    let fill_color = Color32::from_rgba_unmultiplied(r, g, b, 46);
    let soft_gold = Color32::from_rgba_unmultiplied(0xD8, 0xA6, 0x57, 120);

    if plot.fill {
        let columns = inner.width().round().clamp(1.0, 1000.0) as usize;
        let n = plot.xs.len();
        for c in 0..columns {
            let t = if columns > 1 {
                c as f32 / (columns - 1) as f32
            } else {
                0.0
            };
            let fi = t * (n - 1) as f32;
            let i0 = (fi.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let frac = fi - i0 as f32;
            let y = plot.ys[i0] * (1.0 - frac) + plot.ys[i1] * frac;
            let px = inner.left() + t * inner.width();
            let py = map_y(y);
            painter.line_segment(
                [Pos2::new(px, inner.bottom()), Pos2::new(px, py)],
                Stroke::new(1.0_f32, fill_color),
            );
        }
    }

    for &(mx, my) in plot.markers {
        let pos = Pos2::new(map_x(mx), map_y(my));
        painter.line_segment(
            [Pos2::new(pos.x, inner.bottom()), pos],
            Stroke::new(1.0_f32, soft_gold),
        );
        painter.circle_filled(pos, 1.6, theme::GOLD);
    }

    let points: Vec<Pos2> = plot
        .xs
        .iter()
        .zip(plot.ys.iter())
        .map(|(&x, &y)| Pos2::new(map_x(x), map_y(y)))
        .collect();
    painter.add(Shape::line(points, Stroke::new(1.6_f32, plot.color)));

    // Baseline.
    painter.line_segment(
        [
            Pos2::new(inner.left(), inner.bottom()),
            Pos2::new(inner.right(), inner.bottom()),
        ],
        Stroke::new(1.0_f32, theme::BORDER),
    );
}

/// One spot in a [`scatter_plot`].
pub struct ScatterPoint {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub color: Color32,
    pub label: Option<String>,
}

/// Reciprocal-space spot plot (SAED) centred on the transmitted beam.
pub fn scatter_plot(
    ui: &mut Ui,
    height: f32,
    points: &[ScatterPoint],
    half_extent: f32,
    title: &str,
    x_label: &str,
    y_label: &str,
) {
    let width = ui.available_width().max(140.0);
    let (rect, _response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(theme::RADIUS), theme::INK);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::RADIUS),
        Stroke::new(1.0_f32, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );
    painter.text(
        rect.left_top() + egui::vec2(10.0, 6.0),
        Align2::LEFT_TOP,
        title,
        theme::caption(),
        theme::TEXT_SECONDARY,
    );
    painter.text(
        rect.right_top() + egui::vec2(-10.0, 6.0),
        Align2::RIGHT_TOP,
        format!("{x_label} / {y_label}"),
        theme::caption(),
        theme::TEXT_MUTED,
    );

    let inner = Rect::from_min_max(
        rect.min + egui::vec2(10.0, 26.0),
        rect.max - egui::vec2(10.0, 10.0),
    );
    let side = inner.width().min(inner.height()).max(10.0);
    let center = inner.center();
    let half = side * 0.5;
    let extent = if half_extent.is_finite() && half_extent > 0.0 {
        half_extent
    } else {
        1.0
    };
    let map = |x: f32, y: f32| {
        Pos2::new(
            center.x + (x / extent) * half,
            center.y - (y / extent) * half,
        )
    };

    // Reciprocal-space rings; each ring is a fixed g magnitude.
    for ring in 1..=4 {
        let radius = half * ring as f32 / 4.0;
        painter.circle_stroke(
            center,
            radius,
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(0x2F, 0x3D, 0x4E, 120),
            ),
        );
    }
    painter.line_segment(
        [
            Pos2::new(center.x - half, center.y),
            Pos2::new(center.x + half, center.y),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(0x2F, 0x3D, 0x4E, 170),
        ),
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - half),
            Pos2::new(center.x, center.y + half),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(0x2F, 0x3D, 0x4E, 170),
        ),
    );
    painter.text(
        Pos2::new(center.x + half, center.y + 4.0),
        Align2::RIGHT_TOP,
        format!("{extent:.1} Å⁻¹"),
        theme::caption(),
        theme::TEXT_FAINT,
    );

    for point in points {
        let pos = map(point.x, point.y);
        if !inner.expand(8.0).contains(pos) {
            continue;
        }
        painter.circle_filled(pos, point.radius.max(1.5), point.color);
        if let Some(label) = &point.label {
            painter.text(
                pos + egui::vec2(point.radius + 3.0, -1.0),
                Align2::LEFT_CENTER,
                label,
                theme::caption(),
                theme::TEXT_SECONDARY,
            );
        }
    }
}

// ---------------------------------------------------------------- text safety

/// Clamps file-derived text for display: control characters are replaced,
/// newlines become spaces, and the result is capped at `max_chars` characters
/// with an ellipsis. This keeps pathological file metadata (very long titles,
/// labels or notes) from bloating layout or per-frame text shaping.
pub fn clamp_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for ch in text.chars() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        count += 1;
        if ch == '\n' || ch == '\r' || ch == '\t' {
            out.push(' ');
        } else if ch.is_control() {
            // Drop other control characters entirely.
        } else {
            out.push(ch);
        }
    }
    out
}

/// Like [`clamp_text`] but preserves line breaks for notes and warnings.
pub fn clamp_multiline(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for ch in text.chars() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        count += 1;
        if ch == '\n' {
            out.push('\n');
        } else if ch == '\t' {
            out.push(' ');
        } else if ch == '\r' || ch.is_control() {
            // Drop.
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------- formatting
