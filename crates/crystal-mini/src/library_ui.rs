//! Embedded assets and the crystal library modal.
//!
//! Both the structure library (263 CIF files + `index.tsv`) and the bundled
//! examples are compiled into the binary with `include_dir!`. Nothing is
//! fetched at runtime; file names coming from the index are validated by
//! `crystal_core::safe_library_file_name` before they are looked up, so a
//! hostile index row can never escape the embedded asset directory.

use crate::i18n::{t, Lang};
use crate::theme;
use crate::widgets;
use crystal_core::{filter_library, parse_library_index, safe_library_file_name, LibraryEntry};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, StrokeKind};
use include_dir::{include_dir, Dir};

/// All bundled assets (library + examples), compiled into the executable.
pub static ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/assets");

/// Returns the UTF-8 text of an embedded asset at a fixed, compile-time path.
pub fn asset_text(path: &str) -> Option<&'static str> {
    ASSETS.get_file(path).and_then(|f| f.contents_utf8())
}

/// Parsed library index (263 entries).
pub fn library_entries() -> Vec<LibraryEntry> {
    let Some(index) = asset_text("library/index.tsv") else {
        return Vec::new();
    };
    parse_library_index(index)
}

/// Looks up a library CIF by its validated base name.
pub fn library_cif_text(file: &str) -> Option<&'static str> {
    let safe = safe_library_file_name(file)?;
    asset_text(&format!("library/{safe}"))
}

/// State of the library modal.
pub struct LibraryUi {
    pub open: bool,
    pub query: String,
    entries: Vec<LibraryEntry>,
    focus_search: bool,
}

impl Default for LibraryUi {
    fn default() -> Self {
        Self::new()
    }
}

impl LibraryUi {
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            entries: library_entries(),
            focus_search: false,
        }
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn open_modal(&mut self) {
        self.open = true;
        self.focus_search = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Shows the modal when open; returns the entry the user clicked.
    pub fn show(&mut self, ctx: &egui::Context, lang: Lang) -> Option<LibraryEntry> {
        if !self.open {
            return None;
        }
        let mut clicked: Option<LibraryEntry> = None;
        let mut close_requested = false;
        let total = self.entries.len();

        let modal = egui::Modal::new(egui::Id::new("crystal-library-modal"))
            .frame(theme::modal_frame())
            .backdrop_color(Color32::from_black_alpha(160));
        let response = modal.show(ctx, |ui| {
            ui.set_width(760.0);
            ui.set_max_height(560.0);

            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(t(lang, "晶体库", "Crystal Library"))
                            .size(18.0)
                            .strong()
                            .color(theme::TEXT),
                    );
                    let subtitle = match lang {
                        Lang::Zh => format!("{total} 个内置结构 · 完全离线 · 点击即加载"),
                        Lang::En => {
                            format!("{total} built-in structures · fully offline · click to load")
                        }
                    };
                    ui.label(RichText::new(subtitle).size(11.5).color(theme::TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn = egui::Button::new(RichText::new("×").size(14.0).color(theme::TEXT_SECONDARY))
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(egui::vec2(30.0, 28.0));
                    if ui.add(btn).on_hover_text(t(lang, "关闭 (Esc)", "Close (Esc)")).clicked() {
                        close_requested = true;
                    }
                });
            });

            ui.add_space(8.0);
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(t(
                        lang,
                        "搜索名称 / 化学式 / 空间群 / COD 编号…",
                        "Search name / formula / space group / COD…",
                    ))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 7)),
            );
            if self.focus_search {
                search.request_focus();
                self.focus_search = false;
            }
            ui.add_space(6.0);

            let filtered = filter_library(&self.entries, &self.query);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {}/{}",
                        t(lang, "匹配", "Matches"),
                        filtered.len(),
                        total
                    ))
                    .size(11.0)
                    .color(theme::TEXT_MUTED),
                );
                if !self.query.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(t(lang, "清除搜索", "Clear search"))
                                        .size(11.0)
                                        .color(theme::TEXT_SECONDARY),
                                )
                                .fill(theme::CARD)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                                .corner_radius(CornerRadius::same(5)),
                            )
                            .clicked()
                        {
                            self.query.clear();
                        }
                    });
                }
            });
            ui.add_space(2.0);

            let list_height = 420.0;
            egui::ScrollArea::vertical()
                .id_salt("crystal-library-list")
                .auto_shrink([false, false])
                .max_height(list_height)
                .show(ui, |ui| {
                    if filtered.is_empty() {
                        widgets::empty_state(
                            ui,
                            lang,
                            "没有匹配的结构",
                            "No matching structures",
                            "尝试输入元素符号、矿物名称或空间群，例如 quartz、SiO₂、F m -3 m",
                            "Try an element symbol, mineral name or space group, e.g. quartz, SiO₂, F m -3 m",
                        );
                        return;
                    }
                    for entry in &filtered {
                        let primary = match lang {
                            Lang::Zh => {
                                if entry.zh.is_empty() {
                                    entry.en.clone()
                                } else {
                                    entry.zh.clone()
                                }
                            }
                            Lang::En => entry.en.clone(),
                        };
                        let secondary = match lang {
                            Lang::Zh => entry.en.clone(),
                            Lang::En => entry.zh.clone(),
                        };
                        let resp = ui
                            .scope_builder(
                                egui::UiBuilder::new().sense(egui::Sense::click()),
                                |ui| {
                                    ui.set_min_width(ui.available_width());
                                    egui::Frame::new()
                                        .fill(theme::CARD)
                                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(&primary)
                                                            .size(13.0)
                                                            .strong()
                                                            .color(theme::TEXT),
                                                    );
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        if !secondary.is_empty() {
                                                            ui.label(
                                                                RichText::new(&secondary)
                                                                    .size(11.0)
                                                                    .color(theme::TEXT_MUTED),
                                                            );
                                                        }
                                                        if !entry.formula.is_empty() {
                                                            widgets::chip(
                                                                ui,
                                                                &entry.formula,
                                                                theme::ACCENT,
                                                            );
                                                        }
                                                        if !entry.space_group.is_empty() {
                                                            ui.label(
                                                                RichText::new(&entry.space_group)
                                                                    .size(11.0)
                                                                    .color(theme::TEXT_SECONDARY),
                                                            );
                                                        }
                                                    });
                                                });
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        let tag = if entry.cod.is_empty() {
                                                            entry.file.clone()
                                                        } else {
                                                            format!("COD {}", entry.cod)
                                                        };
                                                        ui.label(
                                                            RichText::new(tag)
                                                                .font(theme::mono(10.5))
                                                                .color(theme::TEXT_FAINT),
                                                        );
                                                    },
                                                );
                                            });
                                        });
                                },
                            )
                            .response;
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                resp.rect,
                                CornerRadius::same(7),
                                Stroke::new(1.0_f32, theme::ACCENT),
                                StrokeKind::Inside,
                            );
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            clicked = Some((*entry).clone());
                        }
                        ui.add_space(4.0);
                    }
                });

            ui.add_space(6.0);
            ui.label(
                RichText::new(t(
                    lang,
                    "点击条目加载结构 · 按 Esc 或点击外部关闭 · 所有数据均来自本地嵌入资源",
                    "Click an entry to load · Esc or click outside to close · all data is embedded locally",
                ))
                .size(10.5)
                .color(theme::TEXT_FAINT),
            );
        });

        if close_requested || response.backdrop_response.clicked() {
            self.open = false;
        }
        if let Some(entry) = clicked {
            self.open = false;
            return Some(entry);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_library_has_263_entries() {
        let entries = library_entries();
        assert_eq!(entries.len(), 263, "library index must list 263 structures");
        assert!(library_cif_text("halite.cif").is_some());
        assert!(library_cif_text("../Cargo.toml").is_none());
        assert!(ASSETS.get_file("examples/quartz.cif").is_some());
        assert!(ASSETS
            .get_file("examples/topology/dia-c7-axial.clnet")
            .is_some());
    }
}
