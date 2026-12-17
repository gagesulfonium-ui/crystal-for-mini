//! Panel, toolbar, modal and toast rendering for **crystal for mini**.
//!
//! All methods here are `impl CrystalApp` blocks; application state and
//! document logic live in `app.rs`. Every control is wired to real state: no
//! decorative or fake buttons.

use crate::app::{
    angle_degrees, background_from_index, background_index, distance_angstrom, CrystalApp,
    GuardDecision, MeasureKind, PendingAction, Tab, ToastKind,
};
use crate::i18n::{t, Lang, SHORTCUTS};
use crate::settings::Settings;
use crate::theme;
use crate::viewport::{BackgroundPreset, DisplayStyle, ViewportOutput};
use crate::widgets::{self, PlotData, ScatterPoint};
use crystal_core::{
    compute_crystal_metrics, density_g_cm3, element_symbol, get_element, interplanar_spacing,
    plane_normal_world, xrd_radiation_from_index, xrd_radiation_name, XrdRadiation,
};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, DragValue, FontFamily, FontId, Layout, Margin, Pos2, Rect,
    RichText, Stroke, StrokeKind, Ui,
};
use std::time::Instant;

// ---------------------------------------------------------------- helpers

fn background_name(lang: Lang, bg: BackgroundPreset) -> &'static str {
    match bg {
        BackgroundPreset::Obsidian => t(lang, "黑曜石 Obsidian", "Obsidian"),
        BackgroundPreset::Paper => t(lang, "纸白 Paper", "Paper"),
        BackgroundPreset::Sapphire => t(lang, "蓝宝石 Sapphire", "Sapphire"),
        BackgroundPreset::Gallery => t(lang, "画廊灰 Gallery", "Gallery"),
        BackgroundPreset::Parchment => t(lang, "羊皮纸 Parchment", "Parchment"),
    }
}

fn tab_titles(tab: Tab) -> (&'static str, &'static str, &'static str, &'static str) {
    match tab {
        Tab::Structure => ("结构", "Structure", "结构", "Struct"),
        Tab::Atoms => ("原子", "Atoms", "原子", "Atoms"),
        Tab::Bonds => ("化学键", "Bonds", "化学键", "Bonds"),
        Tab::Cell => ("晶胞", "Cell", "晶胞", "Cell"),
        Tab::Polyhedra => ("多面体", "Polyhedra", "多面体", "Poly"),
        Tab::Analysis => ("分析", "Analysis", "分析", "Analyze"),
        Tab::Render => ("渲染", "Render", "渲染", "Render"),
        Tab::Performance => ("性能", "Performance", "性能", "Perf"),
        Tab::Settings => ("设置", "Settings", "设置", "Setup"),
    }
}

fn element_name(info: &crystal_core::ElementInfo, lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => info.name_zh,
        Lang::En => info.name_en,
    }
}

fn atom_info_line(structure: &crystal_core::Structure, site: usize, lang: Lang) -> String {
    let Some(atom) = structure.atoms.get(site) else {
        return String::new();
    };
    let info = get_element(atom.z);
    let label = structure
        .sites
        .get(atom.site)
        .map(|s| widgets::clamp_text(&s.label, 48))
        .unwrap_or_default();
    let name = format!("{} {}", info.symbol, element_name(info, lang));
    let label_part = if label.is_empty() || label == info.symbol {
        name
    } else {
        format!("{label} · {name}")
    };
    format!(
        "#{site} {label_part} · frac ({:.3}, {:.3}, {:.3}) · occ {:.2}",
        atom.frac.x, atom.frac.y, atom.frac.z, atom.occupancy
    )
}

fn xrd_index(rad: XrdRadiation) -> usize {
    match rad {
        XrdRadiation::CuKa => 0,
        XrdRadiation::MoKa => 1,
        XrdRadiation::CoKa => 2,
        XrdRadiation::CrKa => 3,
        XrdRadiation::Synchrotron => 4,
    }
}

fn summary_text(app: &CrystalApp, lang: Lang) -> String {
    let st = &app.structure;
    let metrics = compute_crystal_metrics(st);
    let mut out = String::new();
    out.push_str(&format!(
        "crystal for mini v{} — {}\n",
        crystal_core::PRODUCT_VERSION,
        t(lang, "结构摘要", "structure summary")
    ));
    out.push_str(&format!("Title: {}\n", widgets::clamp_text(&st.title, 128)));
    out.push_str(&format!(
        "Formula: {}\n",
        widgets::clamp_text(
            if st.cell_contents.is_empty() {
                &st.formula
            } else {
                &st.cell_contents
            },
            128
        )
    ));
    let sg = if st.space_group_name.is_empty() {
        "—".to_string()
    } else if st.space_group_number > 0 {
        format!(
            "{} (#{})",
            widgets::clamp_text(&st.space_group_name, 48),
            st.space_group_number
        )
    } else {
        widgets::clamp_text(&st.space_group_name, 48)
    };
    out.push_str(&format!("Space group: {sg}\n"));
    let c = &st.cell;
    out.push_str(&format!(
        "Cell: a={:.4} Å b={:.4} Å c={:.4} Å α={:.3}° β={:.3}° γ={:.3}°\n",
        c.a, c.b, c.c, c.alpha, c.beta, c.gamma
    ));
    out.push_str(&format!(
        "Volume: {:.4} Å³   Density: {:.4} g/cm³   Crystal system: {}\n",
        c.volume,
        density_g_cm3(st),
        match lang {
            Lang::Zh => metrics.system_zh,
            Lang::En => metrics.system_en,
        }
    ));
    out.push_str(&format!(
        "Atoms: {} (sites: {})   Bonds: {}   Symmetry ops: {}\n",
        st.atoms.len(),
        st.sites.len(),
        st.bonds.len(),
        st.symmetry_ops.len()
    ));
    let mut composition = Vec::new();
    for z in &st.element_order {
        if let Some(count) = st.element_counts.get(z) {
            composition.push(format!("{} {}", element_symbol(*z), count));
        }
    }
    if !composition.is_empty() {
        out.push_str(&format!("Elements: {}\n", composition.join(", ")));
    }
    out.push_str(&format!(
        "Source: {} · {}\n",
        st.format.name(),
        widgets::clamp_text(&app.source_label, 96)
    ));
    out
}

// ---------------------------------------------------------------- toolbar

impl CrystalApp {
    pub(crate) fn top_bar(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new("◆").size(15.0).color(theme::ACCENT));
            ui.label(
                RichText::new("crystal for mini")
                    .size(15.5)
                    .strong()
                    .color(theme::TEXT),
            );
            widgets::chip(ui, concat!("v", env!("CARGO_PKG_VERSION")), theme::ACCENT);
            ui.label(RichText::new("│").size(14.0).color(theme::BORDER));
            let name = if self.source_label.is_empty() {
                t(lang, "未打开结构", "No structure open").to_string()
            } else {
                widgets::clamp_text(&self.source_label, 40)
            };
            ui.label(RichText::new(name).size(12.5).color(theme::TEXT_SECONDARY))
                .on_hover_text(widgets::clamp_text(&self.source_label, 160));
            if self.p1_mode {
                widgets::chip(ui, "P1", theme::GOLD).on_hover_text(t(
                    lang,
                    "原子编辑后结构以 P1 展开，CIF 导出同样为 P1",
                    "Structure was expanded to P1 after atom edits; CIF export is P1 too",
                ));
            }
            if self.dirty {
                ui.label(RichText::new("*").size(15.0).color(theme::GOLD))
                    .on_hover_text(t(lang, "有未保存的修改", "Unsaved changes"));
            }

            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let help =
                    egui::Button::new(RichText::new("?").size(13.0).color(theme::TEXT_SECONDARY))
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(egui::vec2(30.0, 28.0));
                if ui
                    .add(help)
                    .on_hover_text(t(lang, "帮助与快捷键 (F1)", "Help & shortcuts (F1)"))
                    .clicked()
                {
                    self.show_help = !self.show_help;
                }
                let lang_btn = egui::Button::new(
                    RichText::new(lang.other_code())
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(32.0, 28.0));
                if ui
                    .add(lang_btn)
                    .on_hover_text(format!(
                        "{} → {} (L)",
                        t(lang, "切换语言", "Switch language"),
                        lang.other_label()
                    ))
                    .clicked()
                {
                    self.toggle_language();
                }

                ui.menu_button(
                    RichText::new(t(lang, "导出", "Export"))
                        .size(12.0)
                        .color(theme::TEXT),
                    |ui| {
                        ui.set_min_width(210.0);
                        if ui
                            .button(t(
                                lang,
                                "PNG 图像 1× (1600×1000)",
                                "PNG image 1× (1600×1000)",
                            ))
                            .clicked()
                        {
                            self.export_png_dialog(1);
                            ui.close_menu();
                        }
                        if ui
                            .button(t(
                                lang,
                                "PNG 图像 2× (2× 超采样)",
                                "PNG image 2× (2× supersampled)",
                            ))
                            .clicked()
                        {
                            self.export_png_dialog(2);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui
                            .button(t(lang, "CIF 结构文件", "CIF structure"))
                            .clicked()
                        {
                            self.export_cif_dialog();
                            ui.close_menu();
                        }
                        if ui
                            .button(t(lang, "XYZ 坐标文件", "XYZ coordinates"))
                            .clicked()
                        {
                            self.export_xyz_dialog();
                            ui.close_menu();
                        }
                        ui.separator();
                        let has_xrd = self.xrd_pattern.is_some();
                        if ui
                            .add_enabled(
                                has_xrd,
                                egui::Button::new(t(lang, "PXRD 图谱 CSV", "PXRD pattern CSV")),
                            )
                            .clicked()
                        {
                            self.export_xrd_csv_dialog();
                            ui.close_menu();
                        }
                    },
                );

                ui.separator();

                let reset = egui::Button::new(
                    RichText::new(t(lang, "重置", "Reset"))
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui.add(reset).on_hover_text("Home").clicked() {
                    self.reset_view();
                }
                let fit = egui::Button::new(
                    RichText::new(t(lang, "适应", "Fit"))
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui.add(fit).on_hover_text("R / F").clicked() {
                    self.fit_view();
                }

                ui.separator();

                let redo = egui::Button::new(
                    RichText::new(format!("{}", t(lang, "重做", "Redo")))
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui
                    .add_enabled(!self.redo_stack.is_empty(), redo)
                    .on_hover_text("Ctrl+Y")
                    .clicked()
                {
                    self.redo();
                }
                let undo = egui::Button::new(
                    RichText::new(format!("{}", t(lang, "撤销", "Undo")))
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui
                    .add_enabled(!self.undo_stack.is_empty(), undo)
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    self.undo();
                }

                ui.separator();

                let open = egui::Button::new(
                    RichText::new(format!("{}…", t(lang, "打开", "Open")))
                        .size(12.0)
                        .color(theme::TEXT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui.add(open).on_hover_text("Ctrl+O").clicked() {
                    // Guarded: a dirty document opens the unsaved-changes modal.
                    self.request_document_action(PendingAction::OpenDialog);
                }
                let lib = egui::Button::new(
                    RichText::new(format!("{}", t(lang, "晶体库", "Library")))
                        .size(12.0)
                        .color(theme::ACCENT),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::ACCENT_DEEP))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 28.0));
                if ui
                    .add(lib)
                    .on_hover_text(format!(
                        "Ctrl+L · {} {}",
                        self.library.count(),
                        t(lang, "个内嵌结构", "embedded structures")
                    ))
                    .clicked()
                {
                    self.library.open_modal();
                }
            });
        });
    }

    // ------------------------------------------------------------ rail

    pub(crate) fn rail(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add_space(2.0);
            for tab in Tab::ALL {
                let on = self.tab == tab;
                let (zh, en, short_zh, short_en) = tab_titles(tab);
                let label = match lang {
                    Lang::Zh => short_zh,
                    Lang::En => short_en,
                };
                let text = RichText::new(label)
                    .size(if lang == Lang::Zh { 11.5 } else { 9.5 })
                    .color(if on {
                        theme::INK
                    } else {
                        theme::TEXT_SECONDARY
                    });
                let button = egui::Button::new(text)
                    .fill(if on {
                        theme::ACCENT
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if on {
                            theme::ACCENT
                        } else {
                            Color32::TRANSPARENT
                        },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(egui::vec2(50.0, 40.0));
                let resp = ui
                    .add(button)
                    .on_hover_text(format!("{} / {}", zh, en))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    self.tab = tab;
                    self.focus_cell_edit = false;
                    self.mark_settings_dirty();
                }
            }
            ui.add_space(10.0);
            let collapse =
                egui::Button::new(RichText::new("<").size(15.0).color(theme::TEXT_MUTED))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, Color32::TRANSPARENT))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(50.0, 30.0));
            if ui
                .add(collapse)
                .on_hover_text(t(lang, "折叠面板 (Tab)", "Collapse panel (Tab)"))
                .clicked()
            {
                self.panel_collapsed = true;
            }
        });
    }

    pub(crate) fn rail_collapsed(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.vertical_centered(|ui| {
            ui.add_space(8.0);
            let expand = egui::Button::new(RichText::new(">").size(15.0).color(theme::ACCENT))
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(22.0, 40.0));
            if ui
                .add(expand)
                .on_hover_text(t(lang, "展开面板 (Tab)", "Expand panel (Tab)"))
                .clicked()
            {
                self.panel_collapsed = false;
            }
        });
    }

    // ------------------------------------------------------------ status bar

    pub(crate) fn status_bar(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let info = if let Some(site) = self.hovered_atom {
                atom_info_line(&self.structure, site, lang)
            } else if let Some(site) = self.selected_atom {
                format!(
                    "{} · {}",
                    t(lang, "已选中", "Selected"),
                    atom_info_line(&self.structure, site, lang)
                )
            } else if self.measure_mode {
                t(
                    lang,
                    "测量模式：点击原子添加测量点 · Esc 取消上一点",
                    "Measure mode: click atoms to add points · Esc cancels the last point",
                )
                .to_string()
            } else if self.library.open {
                t(lang, "晶体库已打开 · Esc 关闭", "Library open · Esc closes").to_string()
            } else {
                t(
                    lang,
                    "就绪 · 左键拖动旋转 · 右键/中键拖动平移 · 滚轮缩放",
                    "Ready · drag to orbit · right/middle drag to pan · wheel to zoom",
                )
                .to_string()
            };
            ui.add(
                egui::Label::new(
                    RichText::new(widgets::clamp_text(&info, 150))
                        .size(11.0)
                        .color(theme::TEXT_SECONDARY),
                )
                .truncate(),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(format!("{:.0} FPS · {:.1} ms", self.perf.fps, self.perf.frame_ms))
                        .font(theme::mono(10.5))
                        .color(theme::TEXT_MUTED),
                )
                .on_hover_text(t(
                    lang,
                    "基于帧间隔的实时帧率（自动旋转或交互时持续重绘）",
                    "Live frame rate from the frame interval (repaints continuously while auto-rotating or interacting)",
                ));
                ui.label(RichText::new("│").size(11.0).color(theme::BORDER));
                ui.label(
                    RichText::new(format!(
                        "{} {} · {} {} · {} {}",
                        self.scene.stats.atoms,
                        t(lang, "原子", "atoms"),
                        self.scene.stats.bonds,
                        t(lang, "键", "bonds"),
                        self.scene.stats.polyhedra,
                        t(lang, "多面体", "polyhedra")
                    ))
                    .font(theme::mono(10.5))
                    .color(theme::TEXT_MUTED),
                );
                if self.dirty {
                    ui.label(RichText::new(t(lang, "未保存修改", "Unsaved changes")).size(10.5).color(theme::GOLD));
                }
            });
        });
    }

    // ------------------------------------------------------------ viewport chrome

    pub(crate) fn paint_viewport_chrome(&mut self, ui: &mut Ui, out: &ViewportOutput) {
        let rect = out.viewport_rect;
        if rect.width() < 80.0 || rect.height() < 80.0 {
            return;
        }
        let lang = self.lang;
        let painter = ui.painter_at(rect);

        // Bottom-left interaction hint.
        let hint = t(
            lang,
            "左键拖动旋转 · 右键/中键平移 · 滚轮缩放 · 单击选择 · 双击聚焦",
            "Drag to orbit · right/middle drag to pan · wheel to zoom · click to select · double-click to focus",
        );
        painter.text(
            Pos2::new(rect.left() + 14.0, rect.bottom() - 10.0),
            Align2::LEFT_BOTTOM,
            hint,
            FontId::new(10.5, FontFamily::Proportional),
            Color32::from_rgba_unmultiplied(0xEA, 0xF0, 0xF6, 96),
        );

        // Measurement mode banner.
        if self.measure_mode {
            let text = t(
                lang,
                "测量模式 · 点击原子添加测量点 · Esc 取消",
                "Measure mode · click atoms to add points · Esc cancels",
            );
            let button_w = 0.0;
            let galley = painter.layout_no_wrap(
                text.to_string(),
                FontId::new(11.5, FontFamily::Proportional),
                theme::INK,
            );
            let size = galley.size() + egui::vec2(22.0, 10.0);
            let r = Rect::from_center_size(
                Pos2::new(rect.center().x, rect.top() + 24.0),
                size + egui::vec2(button_w, 0.0),
            );
            painter.rect_filled(r, CornerRadius::same(14), theme::ACCENT);
            painter.galley(r.min + egui::vec2(11.0, 5.0), galley, theme::INK);
        }

        // Hover / selection info card in the top-right corner.
        let Some(site) = self.hovered_atom.or(self.selected_atom) else {
            return;
        };
        let Some(atom) = self.structure.atoms.get(site) else {
            return;
        };
        let info = get_element(atom.z);
        let site_label = self
            .structure
            .sites
            .get(atom.site)
            .map(|s| widgets::clamp_text(&s.label, 48))
            .unwrap_or_default();
        let title = if site_label.is_empty() || site_label == info.symbol {
            format!("{} · {}", info.symbol, element_name(info, lang))
        } else {
            format!("{} · {}", site_label, element_name(info, lang))
        };
        let state = if self.selected_atom == Some(site) {
            t(lang, "已选中", "selected")
        } else {
            t(lang, "悬停", "hovered")
        };
        let lines = [
            format!(
                "{} ({}) · Z = {} · {} · {}",
                element_name(info, lang),
                info.symbol,
                atom.z,
                t(lang, "占有率", "occ"),
                atom.occupancy
            ),
            format!(
                "{} ({:.4}, {:.4}, {:.4})",
                t(lang, "分数坐标", "fractional"),
                atom.frac.x,
                atom.frac.y,
                atom.frac.z
            ),
            format!(
                "{} ({:.3}, {:.3}, {:.3}) Å",
                t(lang, "笛卡尔", "cartesian"),
                atom.cart.x,
                atom.cart.y,
                atom.cart.z
            ),
            format!("{} · {}", state, t(lang, "F2 编辑", "F2 to edit")),
        ];
        // Top-left of the viewport: the renderer draws its element legend in
        // the top-right corner, so the info card must not overlap it.
        let width = 292.0;
        let height = 40.0 + 17.0 * lines.len() as f32;
        if rect.left() + width + 14.0 >= rect.right() - 8.0 {
            return;
        }
        let card = Rect::from_min_size(
            Pos2::new(rect.left() + 14.0, rect.top() + 14.0),
            egui::vec2(width, height),
        );
        painter.rect_filled(
            card,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(0x0F, 0x14, 0x1B, 228),
        );
        painter.rect_stroke(
            card,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, theme::BORDER),
            StrokeKind::Inside,
        );
        let cpk = theme::packed_rgba(info.cpk_color);
        let swatch_rect =
            Rect::from_min_size(card.min + egui::vec2(11.0, 11.0), egui::vec2(11.0, 11.0));
        painter.rect_filled(swatch_rect, CornerRadius::same(5), cpk);
        painter.text(
            card.min + egui::vec2(29.0, 8.0),
            Align2::LEFT_TOP,
            widgets::clamp_text(&title, 48),
            FontId::new(12.5, FontFamily::Proportional),
            theme::TEXT,
        );
        for (i, line) in lines.iter().enumerate() {
            painter.text(
                card.min + egui::vec2(11.0, 30.0 + 17.0 * i as f32),
                Align2::LEFT_TOP,
                line,
                FontId::new(10.5, FontFamily::Monospace),
                theme::TEXT_SECONDARY,
            );
        }
    }

    // ------------------------------------------------------------ panel dispatch

    pub(crate) fn panel_content(&mut self, ui: &mut Ui) {
        match self.tab {
            Tab::Structure => self.panel_structure(ui),
            Tab::Atoms => self.panel_atoms(ui),
            Tab::Bonds => self.panel_bonds(ui),
            Tab::Cell => self.panel_cell(ui),
            Tab::Polyhedra => self.panel_polyhedra(ui),
            Tab::Analysis => self.panel_analysis(ui),
            Tab::Render => self.panel_render(ui),
            Tab::Performance => self.panel_performance(ui),
            Tab::Settings => self.panel_settings(ui),
        }
        ui.add_space(16.0);
    }

    // ------------------------------------------------------------ structure

    fn panel_structure(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "结构概览", "Structure overview");
        if self.structure.is_empty() {
            widgets::card(ui, |ui| {
                widgets::empty_state(
                    ui,
                    lang,
                    "尚未加载结构",
                    "No structure loaded",
                    "点击“打开”或按 Ctrl+O 选择 CIF / XYZ / VESTA / POSCAR / PDB 文件",
                    "Click Open or press Ctrl+O to pick a CIF / XYZ / VESTA / POSCAR / PDB file",
                );
            });
            return;
        }
        let st = &self.structure;
        let metrics = compute_crystal_metrics(st);
        let density = density_g_cm3(st);
        let formula = if st.cell_contents.is_empty() {
            st.formula.clone()
        } else {
            st.cell_contents.clone()
        };
        let title = if st.title.trim().is_empty() {
            self.source_label.clone()
        } else {
            st.title.clone()
        };
        let sg = if st.space_group_name.is_empty() {
            if st.space_group_number > 0 {
                format!("#{}", st.space_group_number)
            } else {
                "—".to_string()
            }
        } else if st.space_group_number > 0 {
            format!("{} · #{}", st.space_group_name, st.space_group_number)
        } else {
            st.space_group_name.clone()
        };
        let cell = st.cell;
        let source = format!(
            "{} · {}",
            st.format.name(),
            if self.from_library {
                t(lang, "内置晶体库", "built-in library").to_string()
            } else if let Some(path) = &self.source_path {
                widgets::clamp_text(&path.display().to_string(), 64)
            } else {
                widgets::clamp_text(&self.source_label, 48)
            }
        );
        let atom_count = st.atoms.len();
        let site_count = st.sites.len();
        let bond_count = st.bonds.len();
        let sym_count = st.symmetry_ops.len();
        let truncated = st.truncated;
        let elements: Vec<(i32, usize)> = st
            .element_order
            .iter()
            .filter_map(|z| st.element_counts.get(z).map(|c| (*z, *c)))
            .collect();
        let notes = widgets::clamp_multiline(&st.note, 4000);
        let warnings = widgets::clamp_multiline(&st.warnings, 4000);
        let packing = metrics.packing_fraction;
        let system = match lang {
            Lang::Zh => metrics.system_zh,
            Lang::En => metrics.system_en,
        };
        let source_label = widgets::clamp_text(&self.source_label, 80);

        widgets::card(ui, |ui| {
            ui.label(
                RichText::new(widgets::clamp_text(&title, 96))
                    .size(15.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    RichText::new(widgets::clamp_text(&formula, 128))
                        .size(13.0)
                        .color(theme::ACCENT),
                );
                if truncated {
                    widgets::chip(ui, t(lang, "已截断", "truncated"), theme::GOLD);
                }
                if self.p1_mode {
                    widgets::chip(ui, "P1", theme::GOLD);
                }
            });
            ui.add_space(6.0);
            widgets::kv(ui, t(lang, "来源 Source", "Source"), &source);
            if title != source_label {
                widgets::kv_mono(ui, t(lang, "文件 File", "File"), &source_label);
            }
            widgets::kv(ui, t(lang, "空间群 Space group", "Space group"), &sg);
            widgets::kv(ui, t(lang, "晶系 Crystal system", "Crystal system"), system);
            // Cell parameters as fully visible rows (a/b/c and α/β/γ) so no
            // angle is ever hidden behind an ellipsis at the default width.
            ui.add_space(2.0);
            ui.label(
                RichText::new(t(lang, "晶胞参数 Cell parameters", "Cell parameters"))
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );
            egui::Grid::new("structure-cell-params")
                .num_columns(4)
                .spacing(egui::vec2(6.0, 3.0))
                .show(ui, |ui| {
                    let rows = [
                        (
                            "a",
                            format!("{:.4} Å", cell.a),
                            "α",
                            format!("{:.3}°", cell.alpha),
                        ),
                        (
                            "b",
                            format!("{:.4} Å", cell.b),
                            "β",
                            format!("{:.3}°", cell.beta),
                        ),
                        (
                            "c",
                            format!("{:.4} Å", cell.c),
                            "γ",
                            format!("{:.3}°", cell.gamma),
                        ),
                    ];
                    for (l1, v1, l2, v2) in rows {
                        ui.label(
                            RichText::new(l1)
                                .font(theme::mono(11.0))
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(RichText::new(v1).font(theme::mono(11.5)).color(theme::TEXT));
                        ui.label(
                            RichText::new(l2)
                                .font(theme::mono(11.0))
                                .color(theme::TEXT_MUTED),
                        );
                        ui.label(RichText::new(v2).font(theme::mono(11.5)).color(theme::TEXT));
                        ui.end_row();
                    }
                });
            ui.add_space(2.0);
            widgets::kv_mono(
                ui,
                t(lang, "体积 Volume", "Volume"),
                &format!("{:.3} Å³", cell.volume),
            );
            widgets::kv_mono(
                ui,
                t(lang, "密度 Density", "Density"),
                &format!("{:.4} g/cm³", density),
            );
            if packing > 0.0 {
                widgets::kv_mono(
                    ui,
                    t(lang, "堆积率 Packing", "Packing fraction"),
                    &format!("{:.1} %", packing * 100.0),
                );
            }
            widgets::kv_mono(
                ui,
                t(lang, "原子 / 位点 Atoms / sites", "Atoms / sites"),
                &format!("{atom_count} / {site_count}"),
            );
            widgets::kv_mono(
                ui,
                t(lang, "化学键 Bonds", "Bonds"),
                &format!("{bond_count}"),
            );
            widgets::kv_mono(
                ui,
                t(lang, "对称操作 Symmetry ops", "Symmetry operations"),
                &format!("{sym_count}"),
            );
        });

        widgets::section_header(ui, lang, "元素组成", "Composition");
        widgets::card(ui, |ui| {
            if elements.is_empty() {
                ui.label(
                    RichText::new(t(lang, "没有元素信息", "No element information"))
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.spacing_mut().item_spacing.y = 5.0;
                    for (z, count) in &elements {
                        let info = get_element(*z);
                        widgets::swatch(ui, theme::packed_rgba(info.cpk_color), 12.0);
                        widgets::chip(ui, &format!("{} × {count}", info.symbol), theme::TEXT);
                    }
                });
            }
            ui.add_space(6.0);
            let summary = summary_text(self, lang);
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "复制摘要", "Copy summary")).clicked() {
                    ui.ctx().copy_text(summary);
                    self.toast(
                        ToastKind::Success,
                        t(
                            lang,
                            "结构摘要已复制到剪贴板",
                            "Structure summary copied to clipboard",
                        )
                        .to_string(),
                    );
                }
                if widgets::secondary_button(ui, t(lang, "适应视图", "Fit to view")).clicked() {
                    self.fit_view();
                }
            });
        });

        if !warnings.is_empty() || !notes.is_empty() {
            widgets::section_header(ui, lang, "解析备注与警告", "Parse notes & warnings");
            widgets::card(ui, |ui| {
                if !warnings.is_empty() {
                    ui.label(
                        RichText::new(format!("! {}", t(lang, "警告", "Warnings")))
                            .size(11.5)
                            .strong()
                            .color(theme::GOLD),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("structure-warnings")
                        .max_height(110.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&warnings)
                                    .size(11.0)
                                    .color(theme::TEXT_SECONDARY),
                            );
                        });
                    ui.add_space(4.0);
                }
                if !notes.is_empty() {
                    ui.label(
                        RichText::new(t(lang, "备注", "Notes"))
                            .size(11.5)
                            .strong()
                            .color(theme::TEXT_SECONDARY),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("structure-notes")
                        .max_height(130.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&notes)
                                    .size(11.0)
                                    .color(theme::TEXT_SECONDARY),
                            );
                        });
                }
            });
        }
    }

    // ------------------------------------------------------------ atoms

    fn panel_atoms(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "显示样式", "Display style");
        let mut rebuild = false;
        widgets::card(ui, |ui| {
            let mut style_idx = match self.view.style {
                DisplayStyle::BallStick => 0,
                DisplayStyle::SpaceFilling => 1,
                DisplayStyle::Polyhedra => 2,
            };
            let opts = [
                t(lang, "球棍", "Ball & stick"),
                t(lang, "空间填充", "Space filling"),
                t(lang, "多面体", "Polyhedra"),
            ];
            if widgets::segmented(ui, &opts, &mut style_idx) {
                let style = match style_idx {
                    1 => DisplayStyle::SpaceFilling,
                    2 => DisplayStyle::Polyhedra,
                    _ => DisplayStyle::BallStick,
                };
                self.set_style(style, true);
            }
            if widgets::slider_row(
                ui,
                t(lang, "原子半径比例", "Atom scale"),
                &mut self.view.atom_scale,
                0.10..=1.50,
                2,
                "×",
            )
            .changed()
            {
                self.mark_settings_dirty();
            }
            ui.add_space(2.0);
            let mut toggles_changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if widgets::toggle(
                    ui,
                    &format!("{} (B)", t(lang, "化学键", "Bonds")),
                    &mut self.view.show_bonds,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    &format!("{} (C)", t(lang, "晶胞", "Cell")),
                    &mut self.view.show_cell,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    &format!("{} (H)", t(lang, "标签", "Labels")),
                    &mut self.view.show_labels,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    &format!("{} (G)", t(lang, "图例", "Legend")),
                    &mut self.view.show_legend,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(ui, t(lang, "坐标轴", "Axes"), &mut self.view.show_axes) {
                    toggles_changed = true;
                }
                if widgets::toggle(ui, t(lang, "宝石质感", "Gemstone"), &mut self.view.gem_mode)
                {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "环境遮蔽 AO", "Ambient occlusion"),
                    &mut self.view.show_ao,
                ) {
                    toggles_changed = true;
                    rebuild = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "暗角", "Vignette"),
                    &mut self.view.show_vignette,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "边界原子", "Boundary atoms"),
                    &mut self.include_boundary,
                ) {
                    rebuild = true;
                    toggles_changed = true;
                }
            });
            if toggles_changed {
                self.mark_settings_dirty();
            }
            ui.label(
                RichText::new(t(
                    lang,
                    "边界原子显示跨晶胞成键的外部配位原子；宝石质感仅改变着色，不改变科学数据。",
                    "Boundary atoms draw coordination atoms outside the cell; gemstone shading only changes appearance.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });
        if rebuild {
            self.rebuild_scene(false);
        }

        widgets::section_header(ui, lang, "元素表", "Element table");
        let elements: Vec<(i32, usize)> = self
            .structure
            .element_order
            .iter()
            .filter_map(|z| self.structure.element_counts.get(z).map(|c| (*z, *c)))
            .collect();
        widgets::card(ui, |ui| {
            if elements.is_empty() {
                widgets::empty_state(
                    ui,
                    lang,
                    "没有元素",
                    "No elements",
                    "加载结构后这里会列出每种元素",
                    "Load a structure to list its elements here",
                );
                return;
            }
            ui.label(
                RichText::new(t(
                    lang,
                    "右侧：可见性复选框与半径倍数 ×；下方为共价半径 / 范德华半径 / 原子量 / 电负性。",
                    "Right: visibility checkbox and radius multiplier ×; below: covalent / van der Waals radii, mass, electronegativity.",
                ))
                .size(10.0)
                .color(theme::TEXT_MUTED),
            );
            ui.add_space(3.0);
            for (z, count) in elements {
                let info = get_element(z);
                egui::Frame::new()
                    .fill(theme::PANEL_SUNKEN)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            widgets::swatch(ui, theme::packed_rgba(info.cpk_color), 11.0);
                            ui.label(
                                RichText::new(format!("{} {}", info.symbol, element_name(info, lang)))
                                    .size(12.0)
                                    .strong()
                                    .color(theme::TEXT),
                            );
                            widgets::count_badge(ui, count, theme::ACCENT);
                            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if (1..=118).contains(&z) {
                                    let idx = (z - 1) as usize;
                                    let mut scale =
                                        self.view.element_radius_scale[idx].clamp(0.2, 3.0);
                                    if ui
                                        .add(
                                            DragValue::new(&mut scale)
                                                .speed(0.02)
                                                .range(0.2..=3.0)
                                                .max_decimals(2)
                                                .prefix("×"),
                                        )
                                        .on_hover_text(t(
                                            lang,
                                            "该元素的显示半径倍数（0.2–3.0）",
                                            "Display radius multiplier for this element (0.2–3.0)",
                                        ))
                                        .changed()
                                    {
                                        self.view.element_radius_scale[idx] = scale;
                                    }
                                    let mut visible = self.view.element_visible[idx];
                                    if ui
                                        .checkbox(&mut visible, "")
                                        .on_hover_text(t(
                                            lang,
                                            "显示 / 隐藏该元素（隐藏后不可拾取、不进入图例）",
                                            "Show / hide this element (hidden atoms cannot be picked and leave the legend)",
                                        ))
                                        .changed()
                                    {
                                        self.view.element_visible[idx] = visible;
                                    }
                                }
                            });
                        });
                        ui.label(
                            RichText::new(format!(
                                "cov {:.2} · vdW {:.2} Å · m {:.3} · EN {:.2}",
                                info.covalent_radius,
                                info.vdw_radius,
                                info.atomic_mass,
                                info.electronegativity
                            ))
                            .font(theme::mono(10.0))
                            .color(theme::TEXT_MUTED),
                        );
                    });
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                if widgets::secondary_button(
                    ui,
                    t(lang, "全部显示 / 重置半径", "Show all / reset radii"),
                )
                .clicked()
                {
                    self.view.element_visible = [true; 119];
                    self.view.element_radius_scale = [1.0; 119];
                }
            });
        });

        widgets::section_header(ui, lang, "原子编辑", "Atom editing");
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "新原子元素", "New atom element"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                egui::ComboBox::from_id_salt("new-atom-element")
                    .selected_text({
                        let info = get_element(self.new_atom_z);
                        format!("{} · {}", info.symbol, element_name(info, lang))
                    })
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for z in common_elements() {
                            let info = get_element(z);
                            ui.selectable_value(
                                &mut self.new_atom_z,
                                z,
                                format!("{} · {}", info.symbol, element_name(info, lang)),
                            );
                        }
                    });
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, &format!("+ {}", t(lang, "添加原子", "Add atom")))
                    .clicked()
                {
                    self.add_atom();
                }
                let has_sel = self.selected_atom.is_some();
                if ui
                    .add_enabled(
                        has_sel,
                        egui::Button::new(
                            RichText::new(format!("{} (F2)", t(lang, "编辑选中", "Edit selected")))
                                .size(12.0)
                                .color(theme::TEXT),
                        )
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(egui::vec2(0.0, 26.0)),
                    )
                    .clicked()
                {
                    self.begin_atom_edit_selected();
                }
                let delete = egui::Button::new(
                    RichText::new(format!(
                        "{} {}",
                        "×",
                        t(lang, "删除选中", "Delete selected")
                    ))
                    .size(12.0)
                    .color(if has_sel {
                        theme::DANGER
                    } else {
                        theme::TEXT_MUTED
                    }),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(0.0, 26.0));
                if ui.add_enabled(has_sel, delete).clicked() {
                    self.delete_selected_atom();
                }
            });
            ui.add_space(2.0);
            if let Some(sel) = self.selected_atom {
                widgets::kv(
                    ui,
                    t(lang, "选中原子", "Selected atom"),
                    &atom_info_line(&self.structure, sel, lang),
                );
            } else {
                ui.label(
                    RichText::new(t(
                        lang,
                        "在视口中点击原子进行选择；双击聚焦；F2 编辑。",
                        "Click an atom in the viewport to select it; double-click to focus; F2 edits.",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            }
        });
    }

    // ------------------------------------------------------------ bonds

    fn panel_bonds(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "化学键", "Chemical bonds");
        widgets::card(ui, |ui| {
            if widgets::toggle(
                ui,
                &format!("{} (B)", t(lang, "显示化学键", "Show bonds")),
                &mut self.view.show_bonds,
            ) {
                self.mark_settings_dirty();
            }
            if widgets::slider_row(
                ui,
                t(lang, "键半径", "Bond radius"),
                &mut self.view.bond_radius,
                0.01..=0.30,
                3,
                " Å",
            )
            .changed()
            {
                self.mark_settings_dirty();
            }
            if widgets::slider_row(
                ui,
                t(lang, "键长容差", "Length tolerance"),
                &mut self.bonding.tolerance,
                0.85..=1.50,
                2,
                "×",
            )
            .changed()
            {
                self.pending_rebond = true;
            }
            if widgets::toggle(
                ui,
                t(lang, "包含氢键", "Include hydrogen bonds"),
                &mut self.bonding.include_hydrogen_bonds,
            ) {
                self.pending_rebond = true;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "重新计算", "Recompute")).clicked() {
                    self.apply_bonding();
                }
                if self.auto_bond {
                    widgets::chip(ui, t(lang, "自动成键", "auto-bond"), theme::SUCCESS);
                } else {
                    widgets::chip(ui, t(lang, "手动", "manual"), theme::GOLD);
                }
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "容差基于共价半径之和；氢键窗口 2.20–3.30 Å；拖动手感实时合并重建。",
                    "Tolerance scales the covalent-radius sum; H-bond window 2.20–3.30 Å; drags coalesce into one rebuild.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });

        widgets::section_header(ui, lang, "键统计", "Bond statistics");
        let bonds = &self.structure.bonds;
        let count = bonds.len();
        let (mut min_len, mut max_len, mut sum_len) = (f32::INFINITY, 0.0f32, 0.0f64);
        let mut h_bonds = 0usize;
        let mut multi = 0usize;
        for bond in bonds {
            let len = bond.length as f64;
            if len.is_finite() && len > 0.0 {
                min_len = min_len.min(bond.length);
                max_len = max_len.max(bond.length);
                sum_len += len;
            }
            if bond.flags & crystal_core::bond_flags::HYDROGEN != 0 {
                h_bonds += 1;
            }
            if bond.order > 1 {
                multi += 1;
            }
        }
        let mean_len = if count > 0 && sum_len > 0.0 {
            sum_len / bonds.iter().filter(|b| b.length > 0.0).count().max(1) as f64
        } else {
            0.0
        };
        let report = &self.bond_report;
        let rows: Vec<(String, String)> = vec![
            (
                t(lang, "结构键数", "Structure bonds").to_string(),
                format!("{count}"),
            ),
            (
                t(lang, "场景键数", "Scene bonds").to_string(),
                format!("{}", self.scene.stats.bonds),
            ),
            (
                t(lang, "平均键长", "Mean length").to_string(),
                if count > 0 {
                    format!("{mean_len:.4} Å")
                } else {
                    "—".to_string()
                },
            ),
            (
                t(lang, "最短 / 最长", "Min / max").to_string(),
                if count > 0 && min_len.is_finite() {
                    format!("{min_len:.4} / {max_len:.4} Å")
                } else {
                    "—".to_string()
                },
            ),
            (
                t(lang, "多重键", "Multiple bonds").to_string(),
                format!("{multi}"),
            ),
            (
                t(lang, "氢键", "Hydrogen bonds").to_string(),
                format!("{h_bonds}"),
            ),
            (
                t(lang, "候选 / 接受", "Candidates / accepted").to_string(),
                format!("{} / {}", report.candidates, report.accepted),
            ),
            (
                t(lang, "过长 / 过短", "Rejected long / short").to_string(),
                format!("{} / {}", report.rejected_long, report.rejected_short),
            ),
            (
                t(lang, "价态限制", "Valence-capped").to_string(),
                format!("{}", report.capped_by_valence),
            ),
            (
                t(lang, "未成键原子", "Unbonded atoms").to_string(),
                format!("{}", report.unbonded_atoms),
            ),
            (
                t(lang, "成键耗时", "Bonding time").to_string(),
                format!("{:.2} ms", report.elapsed_ms),
            ),
        ];
        widgets::card(ui, |ui| {
            widgets::kv_grid(ui, "bond-stat-grid", &rows);
            let summary = widgets::clamp_multiline(&report.summary, 600);
            if !summary.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(summary).size(10.5).color(theme::TEXT_MUTED));
            }
        });
    }

    // ------------------------------------------------------------ cell

    fn panel_cell(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "超胞与显示", "Supercell & display");
        let mut rebuild = false;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "超胞", "Supercell"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                for (axis, name) in ["a", "b", "c"].iter().enumerate() {
                    ui.label(
                        RichText::new(format!("{name}×"))
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                    if ui
                        .add(
                            DragValue::new(&mut self.supercell[axis])
                                .speed(0.05)
                                .range(1..=4),
                        )
                        .on_hover_text(t(
                            lang,
                            "1–4（拖动结束后重建场景）",
                            "1–4 (scene rebuilds after the drag ends)",
                        ))
                        .changed()
                    {
                        self.scene_dirty = true;
                        self.mark_settings_dirty();
                    }
                }
            });
            let sx = self.supercell[0].clamp(1, 4);
            let sy = self.supercell[1].clamp(1, 4);
            let sz = self.supercell[2].clamp(1, 4);
            let units = (sx * sy * sz) as usize;
            widgets::kv_mono(
                ui,
                t(lang, "显示原子（估算）", "Displayed atoms (est.)"),
                &format!(
                    "{} × {} = {}",
                    self.structure.atoms.len(),
                    units,
                    self.structure.atoms.len() * units
                ),
            );
            ui.add_space(2.0);
            let mut toggles_changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if widgets::toggle(
                    ui,
                    &format!("{} (C)", t(lang, "晶胞线框", "Cell wireframe")),
                    &mut self.view.show_cell,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "子晶胞", "Subcell"),
                    &mut self.view.show_subcell,
                ) {
                    toggles_changed = true;
                }
                if widgets::toggle(ui, t(lang, "坐标轴", "Axes"), &mut self.view.show_axes) {
                    toggles_changed = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "边界原子", "Boundary atoms"),
                    &mut self.include_boundary,
                ) {
                    toggles_changed = true;
                    rebuild = true;
                }
            });
            if toggles_changed {
                self.mark_settings_dirty();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::secondary_button(ui, t(lang, "适应完整晶胞", "Fit full cell")).clicked()
                {
                    self.fit_view();
                }
                if widgets::primary_button(ui, t(lang, "写入结构", "Apply supercell")).clicked()
                {
                    self.bake_supercell();
                }
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "“写入结构”把超胞展开为新的 P1 结构，可撤销（Ctrl+Z）。",
                    "\"Apply supercell\" bakes the supercell into a new P1 structure; undoable with Ctrl+Z.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });
        if rebuild {
            self.rebuild_scene(false);
        }

        widgets::section_header(ui, lang, "晶胞参数", "Cell parameters");
        let valid = self.structure.cell.valid;
        let mut focus_resp: Option<egui::Response> = None;
        let mut apply_now = false;
        let mut reset_now = false;
        widgets::card(ui, |ui| {
            if !valid {
                ui.label(
                    RichText::new(t(
                        lang,
                        "当前结构没有周期晶胞（例如分子 XYZ/PDB）。设置参数并应用后会成为周期晶胞。",
                        "This structure has no periodic cell (e.g. a molecular XYZ/PDB). Applying parameters creates one.",
                    ))
                    .size(10.5)
                    .color(theme::GOLD),
                );
                ui.add_space(4.0);
            }
            egui::Grid::new("cell-edit-grid")
                .num_columns(2)
                .spacing(egui::vec2(10.0, 5.0))
                .show(ui, |ui| {
                    ui.label(RichText::new("a").size(11.5).color(theme::TEXT_MUTED));
                    focus_resp = Some(
                        ui.add(
                            DragValue::new(&mut self.cell_edit.a)
                                .speed(0.01)
                                .range(0.1_f64..=2000.0)
                                .max_decimals(4)
                                .suffix(" Å"),
                        ),
                    );
                    ui.end_row();
                    ui.label(RichText::new("b").size(11.5).color(theme::TEXT_MUTED));
                    ui.add(
                        DragValue::new(&mut self.cell_edit.b)
                            .speed(0.01)
                            .range(0.1_f64..=2000.0)
                            .max_decimals(4)
                            .suffix(" Å"),
                    );
                    ui.end_row();
                    ui.label(RichText::new("c").size(11.5).color(theme::TEXT_MUTED));
                    ui.add(
                        DragValue::new(&mut self.cell_edit.c)
                            .speed(0.01)
                            .range(0.1_f64..=2000.0)
                            .max_decimals(4)
                            .suffix(" Å"),
                    );
                    ui.end_row();
                    ui.label(RichText::new("α").size(11.5).color(theme::TEXT_MUTED));
                    ui.add(
                        DragValue::new(&mut self.cell_edit.alpha)
                            .speed(0.1)
                            .range(1.0_f64..=179.0)
                            .max_decimals(3)
                            .suffix("°"),
                    );
                    ui.end_row();
                    ui.label(RichText::new("β").size(11.5).color(theme::TEXT_MUTED));
                    ui.add(
                        DragValue::new(&mut self.cell_edit.beta)
                            .speed(0.1)
                            .range(1.0_f64..=179.0)
                            .max_decimals(3)
                            .suffix("°"),
                    );
                    ui.end_row();
                    ui.label(RichText::new("γ").size(11.5).color(theme::TEXT_MUTED));
                    ui.add(
                        DragValue::new(&mut self.cell_edit.gamma)
                            .speed(0.1)
                            .range(1.0_f64..=179.0)
                            .max_decimals(3)
                            .suffix("°"),
                    );
                    ui.end_row();
                });
            if self.focus_cell_edit || self.cell_edit.focus {
                if let Some(resp) = &focus_resp {
                    resp.request_focus();
                }
                self.focus_cell_edit = false;
                self.cell_edit.focus = false;
            }
            if let Some(err) = &self.cell_edit_error {
                ui.label(
                    RichText::new(format!("! {}", widgets::clamp_text(err, 180)))
                        .size(11.0)
                        .color(theme::DANGER),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "应用", "Apply")).clicked() {
                    apply_now = true;
                }
                if widgets::secondary_button(ui, t(lang, "重置", "Reset")).clicked() {
                    reset_now = true;
                }
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "长度必须为正；角度必须在 (0°, 180°)；Ctrl+E 可直接跳到此处。",
                    "Lengths must be positive; angles must lie in (0°, 180°); Ctrl+E jumps here.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
            let cell = self.structure.cell;
            widgets::kv_mono(
                ui,
                t(lang, "当前体积", "Current volume"),
                &format!("{:.3} Å³", cell.volume),
            );
            widgets::kv_mono(
                ui,
                t(lang, "当前密度", "Current density"),
                &format!("{:.4} g/cm³", density_g_cm3(&self.structure)),
            );
        });
        if apply_now {
            self.apply_cell_edit();
        }
        if reset_now {
            self.reset_cell_edit();
        }
    }

    // ------------------------------------------------------------ polyhedra

    fn panel_polyhedra(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "配位多面体", "Coordination polyhedra");
        let mut rebuild = false;
        widgets::card(ui, |ui| {
            if widgets::toggle(
                ui,
                t(lang, "构建多面体", "Build polyhedra"),
                &mut self.build_polyhedra,
            ) {
                self.view.show_polyhedra = self.build_polyhedra;
                rebuild = true;
                self.mark_settings_dirty();
            }
            if widgets::toggle(
                ui,
                t(lang, "在视口中显示", "Show in viewport"),
                &mut self.view.show_polyhedra,
            ) {
                self.mark_settings_dirty();
            }
            if widgets::slider_row(
                ui,
                t(lang, "不透明度", "Opacity"),
                &mut self.view.polyhedron_opacity,
                0.05..=0.90,
                2,
                "",
            )
            .changed()
            {
                self.mark_settings_dirty();
            }
            if widgets::toggle(
                ui,
                t(lang, "显示棱边", "Show edges"),
                &mut self.view.show_polyhedron_edges,
            ) {
                self.mark_settings_dirty();
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "中心元素", "Center elements"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                if widgets::secondary_button(ui, t(lang, "自动", "Auto")).clicked() {
                    self.poly_center_zs.clear();
                    rebuild = true;
                }
            });
            let elements: Vec<i32> = self
                .structure
                .element_order
                .iter()
                .copied()
                .filter(|z| *z > 1)
                .collect();
            if elements.is_empty() {
                ui.label(
                    RichText::new(t(
                        lang,
                        "结构中没有可作为中心的元素",
                        "No element in this structure can act as a centre",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for z in elements {
                        let mut on = self.poly_center_zs.contains(&z);
                        if ui
                            .checkbox(
                                &mut on,
                                RichText::new(element_symbol(z))
                                    .size(12.0)
                                    .color(theme::TEXT),
                            )
                            .changed()
                        {
                            if on {
                                self.poly_center_zs.push(z);
                            } else {
                                self.poly_center_zs.retain(|&v| v != z);
                            }
                            rebuild = true;
                        }
                    }
                });
            }
            if self.poly_center_zs.is_empty() {
                ui.label(
                    RichText::new(t(
                        lang,
                        "自动：电负性最低的非氢元素",
                        "Auto: least electronegative non-hydrogen element",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            }
            widgets::kv_mono(
                ui,
                t(lang, "场景多面体数", "Scene polyhedra"),
                &format!("{}", self.scene.stats.polyhedra),
            );
            if self.scene.stats.polyhedra_limited {
                ui.label(
                    RichText::new(t(
                        lang,
                        "多面体数量达到上限，部分未构建",
                        "Polyhedron limit reached; some were skipped",
                    ))
                    .size(10.5)
                    .color(theme::GOLD),
                );
            }
        });
        if rebuild {
            self.rebuild_scene(false);
        }

        widgets::section_header(ui, lang, "配位统计", "Coordination statistics");
        let metrics = self.poly_metrics.clone();
        widgets::card(ui, |ui| {
            if metrics.is_empty() {
                widgets::empty_state(
                    ui,
                    lang,
                    "暂无配位数据",
                    "No coordination data yet",
                    "启用多面体并选择中心元素后，这里显示配位数、键长、畸变与 ECoN",
                    "Enable polyhedra and pick centre elements to see coordination numbers, bond lengths, distortion and ECoN",
                );
                return;
            }
            let mut sum_cn = 0usize;
            for m in &metrics {
                sum_cn += m.coordination_number;
            }
            widgets::kv_grid(
                ui,
                "poly-summary",
                &[
                    (
                        t(lang, "多面体总数", "Polyhedra").to_string(),
                        format!("{}", metrics.len()),
                    ),
                    (
                        t(lang, "平均配位数", "Mean CN").to_string(),
                        format!("{:.2}", sum_cn as f64 / metrics.len() as f64),
                    ),
                ],
            );
            ui.add_space(4.0);
            let shown = metrics.len().min(14);
            for m in metrics.iter().take(shown) {
                let info = get_element(m.center_z);
                let shape = match lang {
                    Lang::Zh => m.shape_zh,
                    Lang::En => m.shape_en,
                };
                egui::Frame::new()
                    .fill(theme::PANEL_SUNKEN)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            widgets::swatch(ui, theme::packed_rgba(info.cpk_color), 10.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    widgets::clamp_text(&m.site_label, 24),
                                    info.symbol
                                ))
                                .size(12.0)
                                .strong()
                                .color(theme::TEXT),
                            );
                            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                widgets::chip(
                                    ui,
                                    &format!("{}{}", t(lang, "配位数 ", "CN "), m.coordination_number),
                                    theme::ACCENT,
                                );
                            });
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} {:.3} Å  ·  {:.3}–{:.3} Å  ·  {} {:.2}  ·  ECoN {:.2}  ·  V {:.2} Å³  ·  {}",
                                t(lang, "平均键长", "mean"),
                                m.mean_bond_length,
                                m.min_bond_length,
                                m.max_bond_length,
                                t(lang, "畸变", "distortion"),
                                m.distortion_index,
                                m.econ,
                                m.volume,
                                shape,
                            ))
                            .font(theme::mono(10.0))
                            .color(theme::TEXT_SECONDARY),
                        );
                    });
                ui.add_space(3.0);
            }
            if metrics.len() > shown {
                ui.label(
                    RichText::new(format!(
                        "… {} {}",
                        t(lang, "以及另外", "and"),
                        metrics.len() - shown
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            }
        });
    }

    // ------------------------------------------------------------ analysis

    fn panel_analysis(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let mut idx = crate::app::AnalysisTab::ALL
            .iter()
            .position(|t| *t == self.analysis_tab)
            .unwrap_or(0);
        let labels = [
            t(lang, "测量", "Measure"),
            t(lang, "拓扑", "Topology"),
            t(lang, "PXRD", "PXRD"),
            t(lang, "RDF", "RDF"),
            t(lang, "SAED", "SAED"),
            t(lang, "晶面", "Plane"),
            t(lang, "配位", "Stats"),
        ];
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for (i, label) in labels.iter().enumerate() {
                let on = idx == i;
                let text = RichText::new(*label).size(11.0).color(if on {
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
                    .min_size(egui::vec2(0.0, 25.0));
                if ui.add(button).clicked() && !on {
                    idx = i;
                }
            }
        });
        self.analysis_tab = crate::app::AnalysisTab::ALL[idx];
        ui.add_space(2.0);
        match self.analysis_tab {
            crate::app::AnalysisTab::Measure => self.analysis_measurement(ui),
            crate::app::AnalysisTab::Topology => self.analysis_topology(ui),
            crate::app::AnalysisTab::Xrd => self.analysis_xrd(ui),
            crate::app::AnalysisTab::Rdf => self.analysis_rdf(ui),
            crate::app::AnalysisTab::Saed => self.analysis_saed(ui),
            crate::app::AnalysisTab::Lattice => self.analysis_lattice(ui),
            crate::app::AnalysisTab::Coordination => self.analysis_coordination(ui),
        }
    }

    fn analysis_measurement(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "距离与角度测量", "Distance & angle measurement");
        widgets::card(ui, |ui| {
            let mut kind_idx = match self.measure_kind {
                MeasureKind::Distance => 0,
                MeasureKind::Angle => 1,
            };
            let opts = [t(lang, "距离", "Distance"), t(lang, "角度", "Angle")];
            if widgets::segmented(ui, &opts, &mut kind_idx) {
                self.set_measure_kind(if kind_idx == 0 {
                    MeasureKind::Distance
                } else {
                    MeasureKind::Angle
                });
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if widgets::toggle(
                    ui,
                    &format!("{} (M)", t(lang, "测量模式", "Measure mode")),
                    &mut self.measure_mode,
                ) {
                    self.overlays.show_measurement_points =
                        self.measure_mode || !self.measure_points.is_empty();
                }
                if widgets::secondary_button(ui, t(lang, "清除", "Clear")).clicked() {
                    self.clear_measurement();
                }
            });
            if self.measure_points.is_empty() {
                ui.label(
                    RichText::new(match self.measure_kind {
                        MeasureKind::Distance => t(
                            lang,
                            "开启测量模式后依次点击两个原子，得到键长/距离（Å）。",
                            "Enable measure mode and click two atoms to measure a distance (Å).",
                        ),
                        MeasureKind::Angle => t(
                            lang,
                            "开启测量模式后依次点击三个原子，以第二个原子为顶点计算键角（°）。",
                            "Enable measure mode and click three atoms; the second is the vertex of the angle (°).",
                        ),
                    })
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            } else {
                let pts = self.measure_points.clone();
                let sites = self.measure_sites.clone();
                for i in 0..pts.len().saturating_sub(1) {
                    let d = distance_angstrom(pts[i], pts[i + 1]);
                    let a = sites.get(i).copied().unwrap_or(0);
                    let b = sites.get(i + 1).copied().unwrap_or(0);
                    widgets::kv_mono(ui, &format!("d(#{a}–#{b})"), &format!("{d:.4} Å"));
                }
                if pts.len() == 3 {
                    let angle = angle_degrees(pts[0], pts[1], pts[2]);
                    let a = sites.first().copied().unwrap_or(0);
                    let v = sites.get(1).copied().unwrap_or(0);
                    let c = sites.get(2).copied().unwrap_or(0);
                    widgets::kv_mono(
                        ui,
                        &format!("{} #{a},#{v},#{c}", t(lang, "键角", "angle")),
                        &format!("{angle:.2}°"),
                    );
                }
            }
        });
    }

    fn analysis_topology(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "周期网络拓扑", "Periodic net topology");
        widgets::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if widgets::primary_button(ui, t(lang, "分析拓扑", "Analyze topology")).clicked()
                {
                    self.analyze_topology();
                }
                if widgets::secondary_button(ui, t(lang, "7 重穿插示例", "7-fold demo")).clicked()
                {
                    self.request_document_action(PendingAction::TopologyDemo("7"));
                }
                if widgets::secondary_button(ui, t(lang, "5 重穿插示例", "5-fold demo")).clicked()
                {
                    self.request_document_action(PendingAction::TopologyDemo("5"));
                }
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "示例使用内嵌的 dia-c7-axial / atc-dia-c5-centers 结构与 .clnet 网络边；不会读取磁盘上的同名文件。",
                    "Demos use the embedded dia-c7-axial / atc-dia-c5-centers structures and .clnet net edges; same-named disk files are never loaded automatically.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
            if let Some(err) = &self.topology.error {
                ui.label(
                    RichText::new(widgets::clamp_text(err, 200))
                        .size(11.0)
                        .color(theme::DANGER),
                );
            }
        });

        let Some(graph) = self.topology.graph.as_ref() else {
            widgets::card(ui, |ui| {
                widgets::empty_state(
                    ui,
                    lang,
                    "尚未分析拓扑",
                    "Topology not analysed yet",
                    "点击“分析拓扑”从当前化学键推导独立网络；或加载 7 重 / 5 重穿插示例",
                    "Click Analyze topology to derive independent nets from the current bonds, or load the 7-fold / 5-fold demos",
                );
            });
            return;
        };

        let nets = graph.full_nets.max(graph.families.len() as i64);
        let family_count = graph.families.len();
        let families: Vec<(i64, usize, String, i64)> = graph
            .families
            .iter()
            .take(12)
            .map(|fam| {
                let mut degrees: Vec<String> = fam
                    .degrees
                    .iter()
                    .map(|(k, v)| format!("{k}:{v}"))
                    .collect();
                degrees.truncate(4);
                (
                    fam.first_net,
                    fam.sites,
                    degrees.join(" "),
                    fam.multiplicity,
                )
            })
            .collect();
        let edges = self.topology.edges.len();
        let supplied = self.topology.supplied;
        let demo = self.topology.demo;
        let local: Option<(Vec<i32>, i32, bool, usize)> = self
            .topology
            .local
            .as_ref()
            .map(|l| (l.shells.clone(), l.ring, l.limited, l.ring_path.len()));
        let atom_count = self.structure.atoms.len();
        let mut show_changed = false;

        widgets::card(ui, |ui| {
            widgets::kv_grid(
                ui,
                "topology-summary",
                &[
                    (
                        t(lang, "独立网络", "Independent nets").to_string(),
                        format!("{nets}"),
                    ),
                    (
                        t(lang, "平移族", "Translation families").to_string(),
                        format!("{family_count}"),
                    ),
                    (
                        t(lang, "分析边数", "Edges analysed").to_string(),
                        format!("{edges}"),
                    ),
                    (
                        t(lang, "来源", "Source").to_string(),
                        match (demo, supplied) {
                            (Some("7"), _) => {
                                t(lang, "7 重示例 (.clnet)", "7-fold demo (.clnet)").to_string()
                            }
                            (Some(_), _) => {
                                t(lang, "5 重示例 (.clnet)", "5-fold demo (.clnet)").to_string()
                            }
                            (None, true) => "supplied .clnet".to_string(),
                            (None, false) => t(lang, "结构化学键", "structure bonds").to_string(),
                        },
                    ),
                ],
            );
            if widgets::toggle(
                ui,
                t(lang, "显示网络连线", "Show net lines"),
                &mut self.topology.show_lines,
            ) {
                show_changed = true;
            }
            if widgets::toggle(
                ui,
                t(lang, "高亮最短环", "Highlight shortest ring"),
                &mut self.topology.show_rings,
            ) {
                show_changed = true;
            }
            if families.is_empty() {
                ui.label(
                    RichText::new(t(
                        lang,
                        "没有识别出平移族",
                        "No translation families were identified",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            } else {
                ui.add_space(2.0);
                for (net, sites, degrees, mult) in &families {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let color = theme::packed_rgb(crystal_core::net_color(*net));
                        widgets::swatch(ui, color, 10.0);
                        ui.label(
                            RichText::new(format!(
                                "{} #{net} · {sites} {} · {} {degrees}",
                                t(lang, "网络", "net"),
                                t(lang, "位点", "sites"),
                                t(lang, "度", "deg"),
                            ))
                            .size(11.0)
                            .color(theme::TEXT_SECONDARY),
                        );
                        if *mult > 1 || *sites > 1 {
                            ui.label(
                                RichText::new(format!("×{mult}"))
                                    .font(theme::mono(10.0))
                                    .color(theme::TEXT_FAINT),
                            );
                        }
                    });
                }
                if family_count > families.len() {
                    ui.label(
                        RichText::new(format!("… +{}", family_count - families.len()))
                            .size(10.5)
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "原子", "Atom"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                if ui
                    .add(
                        DragValue::new(&mut self.topology.atom)
                            .speed(0.1)
                            .range(0..=atom_count.saturating_sub(1) as i32),
                    )
                    .changed()
                {
                    self.analyze_topology_site();
                }
                if widgets::secondary_button(ui, t(lang, "分析该原子", "Analyze site")).clicked()
                {
                    self.analyze_topology_site();
                }
                ui.label(
                    RichText::new(t(
                        lang,
                        "或在视口中点击原子",
                        "or click an atom in the viewport",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            });
            match &local {
                Some((shells, ring, limited, ring_len)) => {
                    let shell_text = if shells.is_empty() {
                        "—".to_string()
                    } else {
                        shells
                            .iter()
                            .map(|n| n.to_string())
                            .collect::<Vec<_>>()
                            .join(" / ")
                    };
                    widgets::kv_mono(ui, t(lang, "1–5 壳层配位", "Shells 1–5"), &shell_text);
                    widgets::kv_mono(
                        ui,
                        t(lang, "最短环", "Shortest ring"),
                        &if *ring > 0 {
                            format!("{ring} · {ring_len} {}", t(lang, "个顶点", "vertices"))
                        } else {
                            "—".to_string()
                        },
                    );
                    if *limited {
                        ui.label(
                            RichText::new(t(lang, "环搜索达到上限", "Ring search hit its limit"))
                                .size(10.5)
                                .color(theme::GOLD),
                        );
                    }
                }
                None => {
                    ui.label(
                        RichText::new(t(
                            lang,
                            "选择原子查看壳层与最短环",
                            "Pick an atom to inspect shells and the shortest ring",
                        ))
                        .size(10.5)
                        .color(theme::TEXT_MUTED),
                    );
                }
            }
        });
        if show_changed {
            self.rebuild_topology_lines();
        }
    }

    fn analysis_xrd(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "粉末 X 射线衍射 PXRD", "Powder X-ray diffraction");
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "辐射", "Radiation"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                let mut idx = xrd_index(self.xrd_radiation);
                egui::ComboBox::from_id_salt("xrd-radiation")
                    .selected_text(xrd_radiation_name(xrd_radiation_from_index(idx)))
                    .width(128.0)
                    .show_ui(ui, |ui| {
                        for i in 0..=4usize {
                            if ui
                                .selectable_value(
                                    &mut idx,
                                    i,
                                    xrd_radiation_name(xrd_radiation_from_index(i)),
                                )
                                .changed()
                            {
                                self.xrd_radiation = xrd_radiation_from_index(i);
                                self.xrd_pattern = None;
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "计算 PXRD", "Compute PXRD")).clicked() {
                    self.compute_xrd();
                }
                let has = self.xrd_pattern.is_some();
                if ui
                    .add_enabled(
                        has,
                        egui::Button::new(
                            RichText::new(t(lang, "导出 CSV", "Export CSV"))
                                .size(12.0)
                                .color(theme::TEXT),
                        )
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SOFT))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(egui::vec2(0.0, 26.0)),
                    )
                    .clicked()
                {
                    self.export_xrd_csv_dialog();
                }
            });
        });

        let Some(pattern) = &self.xrd_pattern else {
            widgets::card(ui, |ui| {
                widgets::empty_state(
                    ui,
                    lang,
                    "尚未计算衍射图谱",
                    "Diffraction pattern not computed yet",
                    "选择辐射源后点击“计算 PXRD”；峰位、d 值与相对强度将按结构因子计算",
                    "Pick a radiation source and click Compute PXRD; peak positions, d-spacings and relative intensities use structure factors",
                );
            });
            return;
        };

        let xs: Vec<f32> = (0..pattern.profile.len())
            .map(|i| (pattern.two_theta_min + i as f64 * pattern.profile_step) as f32)
            .collect();
        let ys: Vec<f32> = pattern.profile.clone();
        let y_max = ys.iter().cloned().fold(0.0f32, f32::max).max(1e-6) * 1.06;
        let intensity_max = pattern
            .peaks
            .iter()
            .map(|p| p.intensity)
            .fold(0.0f64, f64::max)
            .max(1e-9);
        let markers: Vec<(f32, f32)> = pattern
            .peaks
            .iter()
            .map(|p| {
                (
                    p.two_theta as f32,
                    (p.intensity / intensity_max) as f32 * y_max * 0.92,
                )
            })
            .collect();
        let title = format!(
            "PXRD · {} · λ = {:.4} Å",
            xrd_radiation_name(xrd_radiation_from_index(xrd_index(self.xrd_radiation))),
            pattern.wavelength
        );
        let mut top: Vec<&crystal_core::XrdPeak> = pattern.peaks.iter().collect();
        top.sort_by(|a, b| {
            b.intensity
                .partial_cmp(&a.intensity)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top.truncate(10);
        let top_rows: Vec<(String, String)> = top
            .iter()
            .map(|p| {
                (
                    format!("({} {} {}) ×{}", p.h, p.k, p.l, p.multiplicity),
                    format!(
                        "2θ {:.2}° · d {:.3} Å · I {:.1}",
                        p.two_theta,
                        p.d_spacing,
                        100.0 * p.intensity / intensity_max
                    ),
                )
            })
            .collect();
        let peaks = pattern.peaks.len();
        let tested = pattern.reflections_tested;
        let truncated = pattern.truncated;
        let range = (pattern.two_theta_min, pattern.two_theta_max);

        widgets::card(ui, |ui| {
            widgets::line_plot(
                ui,
                230.0,
                &PlotData {
                    title: &title,
                    xs: &xs,
                    ys: &ys,
                    y_max,
                    color: theme::ACCENT,
                    fill: true,
                    x_label: t(lang, "2θ (°)", "2θ (°)"),
                    markers: &markers,
                },
            );
            ui.add_space(4.0);
            widgets::kv_grid(
                ui,
                "xrd-summary",
                &[
                    (
                        t(lang, "衍射峰数", "Reflections").to_string(),
                        format!("{peaks}"),
                    ),
                    (
                        t(lang, "2θ 范围", "2θ range").to_string(),
                        format!("{:.0}–{:.0}°", range.0, range.1),
                    ),
                    (
                        t(lang, "测试反射数", "Reflections tested").to_string(),
                        format!("{tested}"),
                    ),
                    (
                        t(lang, "结果截断", "Truncated").to_string(),
                        crate::i18n::yes_no(lang, truncated).to_string(),
                    ),
                ],
            );
            if !top_rows.is_empty() {
                ui.add_space(4.0);
                widgets::divider_label(ui, lang, "最强峰", "Strongest peaks");
                for (hkl, text) in &top_rows {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(hkl)
                                .font(theme::mono(10.5))
                                .color(theme::ACCENT),
                        );
                        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(text)
                                    .font(theme::mono(10.5))
                                    .color(theme::TEXT_SECONDARY),
                            );
                        });
                    });
                }
            }
        });
    }

    fn analysis_rdf(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "径向分布函数 RDF", "Radial distribution function");
        widgets::card(ui, |ui| {
            if widgets::primary_button(ui, t(lang, "计算 RDF", "Compute RDF")).clicked() {
                self.compute_rdf();
            }
        });
        let Some(result) = &self.rdf_result else {
            widgets::card(ui, |ui| {
                widgets::empty_state(
                    ui,
                    lang,
                    "尚未计算 RDF",
                    "RDF not computed yet",
                    "点击“计算 RDF”得到 0.5–8.0 Å 的径向分布 g(r)",
                    "Click Compute RDF to evaluate g(r) over 0.5–8.0 Å",
                );
            });
            return;
        };
        let y_max = result.max_g.max(1.0) * 1.08;
        let xs = &result.r;
        let ys = &result.g;
        let markers = [(result.first_peak_r, result.max_g.max(0.0) * 0.92)];
        let title = format!(
            "RDF g(r) · {} {:.2} Å",
            t(lang, "第一峰", "first peak"),
            result.first_peak_r
        );
        widgets::card(ui, |ui| {
            widgets::line_plot(
                ui,
                210.0,
                &PlotData {
                    title: &title,
                    xs,
                    ys,
                    y_max,
                    color: theme::GOLD,
                    fill: true,
                    x_label: t(lang, "r (Å)", "r (Å)"),
                    markers: &markers,
                },
            );
            ui.add_space(4.0);
            widgets::kv_grid(
                ui,
                "rdf-summary",
                &[
                    (
                        t(lang, "第一峰位置", "First peak").to_string(),
                        format!("{:.3} Å", result.first_peak_r),
                    ),
                    (
                        t(lang, "最大 g(r)", "Max g(r)").to_string(),
                        format!("{:.3}", result.max_g),
                    ),
                    (
                        t(lang, "区间", "Range").to_string(),
                        format!(
                            "{:.2}–{:.2} Å · {} {}",
                            result.r_min,
                            result.r_max,
                            result.r.len(),
                            t(lang, "点", "bins")
                        ),
                    ),
                ],
            );
        });
    }

    fn analysis_saed(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(
            ui,
            lang,
            "选区电子衍射 SAED",
            "Selected-area electron diffraction",
        );
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "晶带轴 [h k l]", "Zone axis [h k l]"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add(DragValue::new(&mut self.saed.h).speed(0.1).range(-9..=9));
                ui.add(DragValue::new(&mut self.saed.k).speed(0.1).range(-9..=9));
                ui.add(DragValue::new(&mut self.saed.l).speed(0.1).range(-9..=9));
            });
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "计算 SAED", "Compute SAED")).clicked() {
                    self.compute_saed();
                }
                if self.saed.pattern.is_some() {
                    widgets::chip(ui, t(lang, "已计算", "computed"), theme::SUCCESS);
                }
            });
            if let Some(err) = &self.saed.error {
                ui.label(
                    RichText::new(widgets::clamp_text(err, 180))
                        .size(11.0)
                        .color(theme::DANGER),
                );
            }
        });
        let Some(pattern) = &self.saed.pattern else {
            widgets::card(ui, |ui| {
                widgets::empty_state(
                    ui,
                    lang,
                    "尚未计算电子衍射",
                    "Electron diffraction not computed yet",
                    "输入晶带轴（如 [0 0 1]、[1 1 0]）后点击“计算 SAED”，显示倒易点阵斑点",
                    "Enter a zone axis (e.g. [0 0 1], [1 1 0]) and click Compute SAED to plot reciprocal-lattice spots",
                );
            });
            return;
        };
        let spot_count = pattern.spots.len();
        let extent = pattern.max_inv_d.max(0.2) as f32 * 0.92;
        // Only label a handful of spots: dense reciprocal lattices (e.g. halite
        // [0 0 1] with dozens of reflections) turn into unreadable label soup.
        let allow_labels = spot_count <= 40;
        let label_limit = 10usize;
        let mut labelled = 0usize;
        let mut points: Vec<ScatterPoint> = Vec::with_capacity(spot_count);
        for spot in &pattern.spots {
            let intensity = spot.rel_intensity.clamp(0.0, 1.0) as f32;
            let radius = 1.8 + 5.2 * intensity.sqrt();
            let color = if spot.transmitted {
                theme::GOLD
            } else {
                let mix = 0.35 + 0.65 * intensity;
                Color32::from_rgb(
                    (0x46 as f32 * (1.0 - mix) + 0xEA as f32 * mix) as u8,
                    (0xBD as f32 * (1.0 - mix) + 0xF0 as f32 * mix) as u8,
                    (0xD0 as f32 * (1.0 - mix) + 0xF6 as f32 * mix) as u8,
                )
            };
            let label = if spot.transmitted {
                if allow_labels {
                    Some("000".to_string())
                } else {
                    None
                }
            } else if allow_labels && intensity > 0.80 && labelled < label_limit {
                labelled += 1;
                Some(format!("{} {} {}", spot.h, spot.k, spot.l))
            } else {
                None
            };
            points.push(ScatterPoint {
                x: spot.gx,
                y: spot.gy,
                radius,
                color,
                label,
            });
        }
        let mut brightest: Vec<&crystal_core::SaedSpot> =
            pattern.spots.iter().filter(|s| !s.transmitted).collect();
        brightest.sort_by(|a, b| {
            b.rel_intensity
                .partial_cmp(&a.rel_intensity)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        brightest.truncate(10);
        let rows: Vec<String> = brightest
            .iter()
            .map(|s| {
                format!(
                    "({} {} {})  g=({:+.2}, {:+.2})  d={:.3} Å  I={:.2}",
                    s.h, s.k, s.l, s.gx, s.gy, s.d_spacing, s.rel_intensity
                )
            })
            .collect();
        let title = format!(
            "SAED · [{} {} {}] · {} · {}",
            pattern.zone_axis.x,
            pattern.zone_axis.y,
            pattern.zone_axis.z,
            pattern.x_axis_label,
            pattern.y_axis_label
        );
        widgets::card(ui, |ui| {
            widgets::scatter_plot(
                ui,
                290.0,
                &points,
                extent,
                &title,
                &pattern.x_axis_label,
                &pattern.y_axis_label,
            );
            ui.add_space(4.0);
            widgets::kv_mono(ui, t(lang, "斑点数量", "Spots"), &format!("{spot_count}"));
            widgets::kv_mono(
                ui,
                t(lang, "最大 |g|", "Max |g|"),
                &format!("{:.2} Å⁻¹", pattern.max_inv_d),
            );
            if !rows.is_empty() {
                ui.add_space(4.0);
                widgets::divider_label(ui, lang, "最亮斑点", "Brightest spots");
                for text in &rows {
                    ui.label(
                        RichText::new(widgets::clamp_text(text, 64))
                            .font(theme::mono(10.0))
                            .color(theme::TEXT_SECONDARY),
                    );
                }
            }
        });
    }

    fn analysis_lattice(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "晶面与面间距", "Lattice plane & d-spacing");
        let mut changed = false;
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "晶面 (h k l)", "Plane (h k l)"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                changed |= ui
                    .add(DragValue::new(&mut self.lattice.h).speed(0.1).range(-9..=9))
                    .changed();
                changed |= ui
                    .add(DragValue::new(&mut self.lattice.k).speed(0.1).range(-9..=9))
                    .changed();
                changed |= ui
                    .add(DragValue::new(&mut self.lattice.l).speed(0.1).range(-9..=9))
                    .changed();
            });
            changed |= widgets::slider_row(
                ui,
                t(lang, "偏移", "Offset"),
                &mut self.lattice.offset,
                0.0..=1.0,
                2,
                "",
            )
            .changed();
            changed |= widgets::toggle(
                ui,
                t(lang, "显示晶面", "Show plane"),
                &mut self.lattice.show,
            );
            let valid = self.structure.cell.valid;
            if !valid {
                ui.label(
                    RichText::new(t(
                        lang,
                        "结构没有有效晶胞，无法显示晶面",
                        "No valid cell: lattice planes are unavailable",
                    ))
                    .size(10.5)
                    .color(theme::GOLD),
                );
            } else if self.lattice.h == 0 && self.lattice.k == 0 && self.lattice.l == 0 {
                ui.label(
                    RichText::new(t(lang, "请指定非零 (h k l)", "Specify a non-zero (h k l)"))
                        .size(10.5)
                        .color(theme::GOLD),
                );
            } else {
                let d = interplanar_spacing(
                    &self.structure.cell,
                    self.lattice.h,
                    self.lattice.k,
                    self.lattice.l,
                );
                let normal = plane_normal_world(
                    &self.structure.cell,
                    self.lattice.h,
                    self.lattice.k,
                    self.lattice.l,
                );
                widgets::kv_mono(
                    ui,
                    &format!(
                        "d({} {} {})",
                        self.lattice.h, self.lattice.k, self.lattice.l
                    ),
                    &format!("{:.4} Å", d),
                );
                widgets::kv_mono(
                    ui,
                    t(lang, "法向 (世界坐标)", "Normal (world)"),
                    &format!("({:+.3}, {:+.3}, {:+.3})", normal.x, normal.y, normal.z),
                );
                if self.lattice.show && self.overlays.lattice_plane.is_none() {
                    ui.label(
                        RichText::new(t(
                            lang,
                            "当前超胞内无法构建该晶面网格",
                            "The plane mesh could not be built in this supercell",
                        ))
                        .size(10.5)
                        .color(theme::GOLD),
                    );
                }
            }
        });
        if changed {
            self.update_lattice_plane();
        }
    }

    fn analysis_coordination(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "配位与键统计", "Coordination & bond statistics");
        let atom_count = self.structure.atoms.len();
        let mut degree = vec![0u32; atom_count];
        let mut sum = 0.0f64;
        let mut count = 0usize;
        let (mut min_len, mut max_len) = (f32::INFINITY, 0.0f32);
        for bond in &self.structure.bonds {
            if bond.a < atom_count {
                degree[bond.a] += 1;
            }
            if bond.b < atom_count {
                degree[bond.b] += 1;
            }
            let len = bond.length;
            if len.is_finite() && len > 0.0 {
                sum += len as f64;
                count += 1;
                min_len = min_len.min(len);
                max_len = max_len.max(len);
            }
        }
        let max_degree = degree.iter().copied().max().unwrap_or(0);
        let bonded_atoms = degree.iter().filter(|&&d| d > 0).count();
        let mean_degree = if bonded_atoms > 0 {
            degree.iter().map(|&d| d as f64).sum::<f64>() / bonded_atoms as f64
        } else {
            0.0
        };
        let unbonded = atom_count.saturating_sub(bonded_atoms);
        let rows = vec![
            (
                t(lang, "最大配位数", "Max coordination").to_string(),
                format!("{max_degree}"),
            ),
            (
                t(lang, "平均配位数（成键原子）", "Mean coordination (bonded)").to_string(),
                format!("{mean_degree:.2}"),
            ),
            (
                t(lang, "成键 / 未成键原子", "Bonded / unbonded atoms").to_string(),
                format!("{bonded_atoms} / {unbonded}"),
            ),
            (
                t(lang, "平均键长", "Mean bond length").to_string(),
                if count > 0 {
                    format!("{:.4} Å", sum / count as f64)
                } else {
                    "—".to_string()
                },
            ),
            (
                t(lang, "键长范围", "Bond length range").to_string(),
                if count > 0 && min_len.is_finite() {
                    format!("{min_len:.4} – {max_len:.4} Å")
                } else {
                    "—".to_string()
                },
            ),
        ];
        widgets::card(ui, |ui| {
            widgets::kv_grid(ui, "coordination-grid", &rows);
        });
    }

    // ------------------------------------------------------------ render

    fn panel_render(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "显示与着色", "Display & shading");
        widgets::card(ui, |ui| {
            let mut style_idx = match self.view.style {
                DisplayStyle::BallStick => 0,
                DisplayStyle::SpaceFilling => 1,
                DisplayStyle::Polyhedra => 2,
            };
            let opts = [
                t(lang, "球棍", "Ball & stick"),
                t(lang, "空间填充", "Space filling"),
                t(lang, "多面体", "Polyhedra"),
            ];
            if widgets::segmented(ui, &opts, &mut style_idx) {
                let style = match style_idx {
                    1 => DisplayStyle::SpaceFilling,
                    2 => DisplayStyle::Polyhedra,
                    _ => DisplayStyle::BallStick,
                };
                self.set_style(style, true);
            }
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if widgets::toggle(
                    ui,
                    t(lang, "宝石质感", "Gemstone shading"),
                    &mut self.view.gem_mode,
                ) {
                    changed = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "环境遮蔽 AO", "Ambient occlusion"),
                    &mut self.view.show_ao,
                ) {
                    changed = true;
                    self.scene_dirty = true;
                }
                if widgets::toggle(
                    ui,
                    t(lang, "暗角", "Vignette"),
                    &mut self.view.show_vignette,
                ) {
                    changed = true;
                }
            });
            if changed {
                self.mark_settings_dirty();
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "背景", "Background"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                let mut idx = background_index(self.view.background);
                egui::ComboBox::from_id_salt("background-preset")
                    .selected_text(background_name(lang, self.view.background))
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        for i in 0..=4u8 {
                            if ui
                                .selectable_value(
                                    &mut idx,
                                    i,
                                    background_name(lang, background_from_index(i)),
                                )
                                .changed()
                            {
                                self.view.background = background_from_index(i);
                                self.mark_settings_dirty();
                            }
                        }
                    });
            });
        });

        widgets::section_header(ui, lang, "视角与相机", "View & camera");
        widgets::card(ui, |ui| {
            if widgets::slider_row(
                ui,
                t(lang, "视野 FOV", "Field of view"),
                &mut self.view.fov_deg,
                20.0..=80.0,
                0,
                "°",
            )
            .changed()
            {
                let fov = self.view.fov_deg;
                self.view.set_fov(fov);
                self.mark_settings_dirty();
            }
            let mut changed = false;
            if widgets::toggle(
                ui,
                t(lang, "自动旋转", "Auto-rotate"),
                &mut self.view.auto_rotate,
            ) {
                self.view.camera.auto_rotate = self.view.auto_rotate;
                changed = true;
            }
            if widgets::slider_row(
                ui,
                t(lang, "旋转速度", "Rotation speed"),
                &mut self.view.rotate_speed,
                0.0..=60.0,
                0,
                "°/s",
            )
            .changed()
            {
                self.view.camera.rotate_speed = self.view.rotate_speed;
                changed = true;
            }
            if widgets::toggle(
                ui,
                &format!("{} (P)", t(lang, "正交投影", "Orthographic")),
                &mut self.view.camera.orthographic,
            ) {
                changed = true;
            }
            if changed {
                self.mark_settings_dirty();
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if widgets::secondary_button(
                    ui,
                    &format!("{} (Home)", t(lang, "重置视角", "Reset view")),
                )
                .clicked()
                {
                    self.reset_view();
                }
                if widgets::secondary_button(
                    ui,
                    &format!("{} (R)", t(lang, "适应视图", "Fit view")),
                )
                .clicked()
                {
                    self.fit_view();
                }
            });
        });

        widgets::section_header(ui, lang, "导出", "Export");
        widgets::card(ui, |ui| {
            ui.label(
                RichText::new(t(
                    lang,
                    "PNG 图像（确定性 CPU 软件渲染）",
                    "PNG image (deterministic CPU software render)",
                ))
                .size(11.5)
                .color(theme::TEXT_SECONDARY),
            );
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "PNG 1×", "PNG 1×")).clicked() {
                    self.export_png_dialog(1);
                }
                if widgets::secondary_button(
                    ui,
                    t(lang, "PNG 2× (超采样)", "PNG 2× (supersampled)"),
                )
                .clicked()
                {
                    self.export_png_dialog(2);
                }
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(t(lang, "结构文件", "Structure files"))
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.horizontal(|ui| {
                if widgets::secondary_button(ui, t(lang, "导出 CIF", "Export CIF")).clicked() {
                    self.export_cif_dialog();
                }
                if widgets::secondary_button(ui, t(lang, "导出 XYZ", "Export XYZ")).clicked() {
                    self.export_xyz_dialog();
                }
            });
            if self.p1_mode {
                ui.label(
                    RichText::new(t(
                        lang,
                        "原子编辑后结构为 P1 展开，CIF 导出同样为 P1。",
                        "After atom edits the structure is P1-expanded; CIF export is P1 as well.",
                    ))
                    .size(10.5)
                    .color(theme::GOLD),
                );
            } else {
                ui.label(
                    RichText::new(t(
                        lang,
                        "CIF 保留原始对称性；XYZ 导出展开后的晶胞原子。",
                        "CIF keeps the original symmetry; XYZ exports the expanded cell atoms.",
                    ))
                    .size(10.5)
                    .color(theme::TEXT_MUTED),
                );
            }
        });
    }

    // ------------------------------------------------------------ performance

    fn panel_performance(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "实时性能", "Live performance");
        widgets::card(ui, |ui| {
            widgets::kv_grid(
                ui,
                "perf-live",
                &[
                    (
                        t(lang, "帧率（指数平滑）", "FPS (smoothed)").to_string(),
                        format!("{:.1}", self.perf.fps),
                    ),
                    (
                        t(lang, "帧时间（平滑）", "Frame time (smoothed)").to_string(),
                        format!("{:.2} ms", self.perf.frame_ms),
                    ),
                    (
                        t(lang, "上一帧", "Last frame").to_string(),
                        format!("{:.2} ms", self.perf.last_frame_ms),
                    ),
                    (
                        t(lang, "峰值帧时间", "Max frame").to_string(),
                        format!("{:.2} ms", self.perf.max_frame_ms),
                    ),
                    (
                        t(lang, "已渲染帧数", "Frames rendered").to_string(),
                        format!("{}", self.perf.frames),
                    ),
                    (
                        t(lang, "连续重绘", "Continuous repaint").to_string(),
                        crate::i18n::yes_no(
                            lang,
                            self.view.auto_rotate || self.view.camera.auto_rotate,
                        )
                        .to_string(),
                    ),
                ],
            );
            ui.label(
                RichText::new(t(
                    lang,
                    "帧率来自 egui 帧间隔；关闭自动旋转时界面按需重绘，空闲时帧率反映最近一次交互。",
                    "FPS comes from the egui frame interval; with auto-rotation off the UI repaints on demand, so idle FPS reflects the last interaction.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });

        let stats = &self.scene.stats;
        let build_ms = self.last_build_ms;
        let rows_scene = vec![
            (
                t(lang, "显示原子", "Scene atoms").to_string(),
                format!("{}", stats.atoms),
            ),
            (
                t(lang, "边界原子", "Boundary atoms").to_string(),
                format!("{}", stats.boundary_atoms),
            ),
            (
                t(lang, "显示化学键", "Scene bonds").to_string(),
                format!("{}", stats.bonds),
            ),
            (
                t(lang, "多面体", "Polyhedra").to_string(),
                format!("{}", stats.polyhedra),
            ),
            (
                t(lang, "晶胞原子 / 键", "Unit-cell atoms / bonds").to_string(),
                format!("{} / {}", stats.unit_cell_atoms, stats.unit_cell_bonds),
            ),
            (
                t(lang, "超胞", "Supercell").to_string(),
                format!(
                    "{}×{}×{}",
                    stats.supercell_x, stats.supercell_y, stats.supercell_z
                ),
            ),
            (
                t(lang, "完整晶胞", "Complete cell").to_string(),
                crate::i18n::yes_no(lang, stats.complete_cell).to_string(),
            ),
            (
                t(lang, "结果截断", "Truncated").to_string(),
                crate::i18n::yes_no(lang, stats.truncated).to_string(),
            ),
            (
                t(lang, "多面体受限", "Polyhedra limited").to_string(),
                crate::i18n::yes_no(lang, stats.polyhedra_limited).to_string(),
            ),
        ];
        widgets::section_header(ui, lang, "场景构建", "Scene construction");
        widgets::card(ui, |ui| {
            widgets::kv_grid(ui, "perf-scene", &rows_scene);
            ui.add_space(2.0);
            widgets::kv_grid(
                ui,
                "perf-timings",
                &[
                    (
                        t(lang, "本次构建", "Last rebuild").to_string(),
                        format!("{build_ms:.2} ms"),
                    ),
                    (
                        t(lang, "内核场景构建", "Kernel build").to_string(),
                        format!("{:.2} ms", stats.build_ms),
                    ),
                    (
                        t(lang, "成键", "Bonding").to_string(),
                        format!("{:.2} ms", stats.bond_ms),
                    ),
                    (
                        t(lang, "多面体", "Polyhedra").to_string(),
                        format!("{:.2} ms", stats.poly_ms),
                    ),
                    (
                        t(lang, "线程数", "Threads").to_string(),
                        format!("{}", stats.threads_used),
                    ),
                    (
                        t(lang, "启动耗时", "Startup").to_string(),
                        format!("{:.1} ms", self.startup_ms),
                    ),
                ],
            );
        });

        let atom_bytes = self.structure.atoms.capacity()
            * std::mem::size_of::<crystal_core::Atom>()
            + self.structure.bonds.capacity() * std::mem::size_of::<crystal_core::Bond>()
            + self.structure.sites.capacity() * std::mem::size_of::<crystal_core::AtomSite>()
            + self.scene.atoms.capacity() * std::mem::size_of::<crystal_core::SceneAtom>()
            + self.scene.bonds.capacity() * std::mem::size_of::<crystal_core::SceneBond>()
            + self.scene.polyhedra.capacity()
                * std::mem::size_of::<crystal_core::ScenePolyhedron>();
        widgets::section_header(ui, lang, "数据规模", "Document size");
        widgets::card(ui, |ui| {
            widgets::kv_grid(
                ui,
                "perf-doc",
                &[
                    (
                        t(lang, "原子", "Atoms").to_string(),
                        format!("{}", self.structure.atoms.len()),
                    ),
                    (
                        t(lang, "位点", "Sites").to_string(),
                        format!("{}", self.structure.sites.len()),
                    ),
                    (
                        t(lang, "化学键", "Bonds").to_string(),
                        format!("{}", self.structure.bonds.len()),
                    ),
                    (
                        t(lang, "对称操作", "Symmetry operations").to_string(),
                        format!("{}", self.structure.symmetry_ops.len()),
                    ),
                    (
                        t(lang, "元素种类", "Element species").to_string(),
                        format!("{}", self.structure.element_counts.len()),
                    ),
                    (
                        t(lang, "模型内存（估算）", "Model memory (estimate)").to_string(),
                        format!("{:.1} KiB", atom_bytes as f64 / 1024.0),
                    ),
                ],
            );
            ui.label(
                RichText::new(t(
                    lang,
                    "内存为 Rust 结构体容量估算（不含字体、纹理与 UI）；无虚假数值。",
                    "Memory is an estimate from Rust container capacities (excluding fonts, textures and UI); no fabricated numbers.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });
    }

    // ------------------------------------------------------------ settings

    fn panel_settings(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        widgets::section_header(ui, lang, "语言与设置", "Language & settings");
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "界面语言", "Interface language"))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                let mut idx = if self.lang == Lang::Zh {
                    0usize
                } else {
                    1usize
                };
                if widgets::segmented(ui, &["中文", "English"], &mut idx) {
                    self.lang = if idx == 0 { Lang::Zh } else { Lang::En };
                    self.mark_settings_dirty();
                    self.update_title();
                }
            });
            let settings_path = Settings::path()
                .map(|p| widgets::clamp_text(&p.display().to_string(), 90))
                .unwrap_or_else(|| t(lang, "不可用", "unavailable").to_string());
            widgets::kv(ui, t(lang, "设置文件", "Settings file"), &settings_path);
            if let Some(err) = &self.settings_error {
                ui.label(
                    RichText::new(format!("! {}", widgets::clamp_text(err, 160)))
                        .size(10.5)
                        .color(theme::DANGER),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::secondary_button(ui, t(lang, "立即保存", "Save now")).clicked() {
                    self.save_settings_now();
                    if self.settings_error.is_none() {
                        self.toast(
                            ToastKind::Success,
                            t(lang, "设置已保存", "Settings saved").to_string(),
                        );
                    }
                }
                if widgets::secondary_button(ui, t(lang, "恢复默认设置", "Restore defaults"))
                    .clicked()
                {
                    self.restore_defaults();
                    self.toast(
                        ToastKind::Info,
                        t(
                            lang,
                            "已恢复默认显示与成键设置",
                            "Display and bonding defaults restored",
                        )
                        .to_string(),
                    );
                }
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "设置自动保存到 %APPDATA%\\crystal-for-mini\\settings.json；写入失败不影响使用。",
                    "Settings are saved to %APPDATA%\\crystal-for-mini\\settings.json; save failures never block the app.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });

        widgets::section_header(ui, lang, "关于", "About");
        widgets::card(ui, |ui| {
            ui.label(
                RichText::new("crystal for mini")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.label(
                RichText::new(format!(
                    "v{} · {}",
                    crystal_core::PRODUCT_VERSION,
                    crystal_core::PRODUCT_TAGLINE
                ))
                .size(11.5)
                .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            widgets::kv(
                ui,
                t(lang, "版本", "Version"),
                &format!("crystal for mini v{}", crystal_core::PRODUCT_VERSION),
            );
            widgets::kv(
                ui,
                t(lang, "构建类型", "Build"),
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                },
            );
            widgets::kv(
                ui,
                t(lang, "界面框架", "UI framework"),
                "eframe 0.31 · egui · glow",
            );
            widgets::kv(
                ui,
                t(lang, "CJK 字体", "CJK font"),
                &self
                    .cjk_font
                    .map(|p| widgets::clamp_text(p, 60))
                    .unwrap_or_else(|| {
                        t(
                            lang,
                            "未找到系统 CJK 字体（仅英文可读）",
                            "no system CJK font found",
                        )
                        .to_string()
                    }),
            );
            widgets::kv(
                ui,
                t(lang, "科学内核", "Kernel"),
                "crystal-core (safe Rust)",
            );
            ui.label(
                RichText::new(t(
                    lang,
                    "本程序不访问网络、不启动外部进程；内核为安全 Rust（无 unsafe）；所有文件读写均来自显式选择的路径或命令行参数。",
                    "No network access, no external processes; the kernel is safe Rust (no unsafe); all file I/O uses explicitly chosen paths or CLI arguments.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });

        widgets::section_header(ui, lang, "快捷键", "Keyboard shortcuts");
        widgets::card(ui, |ui| {
            egui::Grid::new("shortcut-grid")
                .num_columns(2)
                .spacing(egui::vec2(14.0, 4.0))
                .show(ui, |ui| {
                    for (keys, zh, en) in SHORTCUTS {
                        ui.label(
                            RichText::new(*keys)
                                .font(theme::mono(11.0))
                                .color(theme::ACCENT),
                        );
                        ui.label(
                            RichText::new(t(lang, zh, en))
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.end_row();
                    }
                });
        });
    }

    // ------------------------------------------------------------ panic recovery banner

    /// Dismissible recovery banner shown when a frame-boundary panic was caught
    /// (security review R-5). It is drawn by the `eframe::App::update` wrapper
    /// outside the fallible frame body, so it stays visible even when the same
    /// frame panics again, and it never blocks the window close button.
    pub(crate) fn panic_banner_ui(&mut self, ctx: &egui::Context) {
        let Some(message) = self.panic_notice.clone() else {
            return;
        };
        let lang = self.lang;
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("cm-panic-banner"))
            .order(egui::Order::Foreground)
            .anchor(
                egui::Align2::CENTER_TOP,
                [0.0, theme::TOPBAR_HEIGHT + 10.0],
            )
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x3A, 0x1E, 0x20))
                    .stroke(Stroke::new(1.5_f32, theme::DANGER))
                    .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                    .inner_margin(Margin::symmetric(14, 9))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(720.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("!").size(15.0).strong().color(theme::DANGER));
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(t(
                                        lang,
                                        "界面遇到内部错误，已恢复运行，可继续操作或关闭窗口。",
                                        "The interface hit an internal error and recovered; you can keep working or close the window.",
                                    ))
                                    .size(12.0)
                                    .strong()
                                    .color(theme::TEXT),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} #{}{}",
                                        widgets::clamp_text(&message, 160),
                                        t(lang, "发生次数", "occurrences"),
                                        self.panic_count,
                                        t(
                                            lang,
                                            "（已写入 panic.log）",
                                            " (recorded in panic.log)"
                                        )
                                    ))
                                    .size(10.5)
                                    .color(theme::TEXT_SECONDARY),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                let button = egui::Button::new(
                                    RichText::new(t(lang, "关闭提示", "Dismiss"))
                                        .size(11.5)
                                        .color(theme::TEXT),
                                )
                                .fill(theme::CARD)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(egui::vec2(0.0, 26.0));
                                if ui.add(button).clicked() {
                                    dismiss = true;
                                }
                            });
                        });
                    });
            });
        if dismiss {
            self.clear_panic_notice();
        }
    }

    // ------------------------------------------------------------ modals

    /// Unsaved-changes guard: shown when a dirty document is about to be
    /// closed, replaced via Open, replaced from the library, replaced by a
    /// dropped file or replaced by a topology demo.
    ///
    /// "Save CIF…" opens the native save dialog and only continues with the
    /// pending action when the CIF write succeeds. Cancel / Esc / backdrop
    /// keeps the document and cancels the action.
    pub(crate) fn close_guard_modal(&mut self, ctx: &egui::Context) {
        let Some(guard) = self.close_guard.clone() else {
            return;
        };
        let lang = self.lang;
        let doc = if self.source_label.is_empty() {
            t(lang, "当前结构", "The current structure").to_string()
        } else {
            format!(
                "{} “{}”",
                t(lang, "当前结构", "The current structure"),
                widgets::clamp_text(&self.source_label, 52)
            )
        };
        let detail = match &guard.action {
            PendingAction::Close => t(
                lang,
                "继续将关闭窗口并丢失这些修改。",
                "Continuing will close the window and lose those changes.",
            )
            .to_string(),
            PendingAction::OpenDialog => t(
                lang,
                "继续将打开另一个结构文件，并丢失这些修改。",
                "Continuing will open another structure file and lose those changes.",
            )
            .to_string(),
            PendingAction::LoadPath(path) => format!(
                "{} “{}” {}",
                t(
                    lang,
                    "继续将加载拖放的文件",
                    "Continuing will load the dropped file"
                ),
                widgets::clamp_text(&path.display().to_string(), 56),
                t(lang, "并丢失这些修改。", "and lose those changes."),
            ),
            PendingAction::LibraryEntry(entry) => {
                let name = match lang {
                    Lang::Zh if !entry.zh.is_empty() => format!("{} ({})", entry.zh, entry.en),
                    _ => entry.en.clone(),
                };
                format!(
                    "{} “{}” {}",
                    t(
                        lang,
                        "继续将加载晶体库条目",
                        "Continuing will load the library entry"
                    ),
                    widgets::clamp_text(&name, 64),
                    t(lang, "并丢失这些修改。", "and lose those changes."),
                )
            }
            PendingAction::TopologyDemo(which) => {
                let name = if *which == "7" {
                    "7-fold dia-c7-axial"
                } else {
                    "5-fold atc-dia-c5-centers"
                };
                format!(
                    "{} {} {}",
                    t(
                        lang,
                        "继续将加载内嵌拓扑示例",
                        "Continuing will load the embedded topology demo"
                    ),
                    name,
                    t(lang, "并丢失这些修改。", "and lose those changes."),
                )
            }
        };
        let error_text = guard
            .error
            .as_ref()
            .map(|err| widgets::clamp_text(err, 260));
        let enter_pressed = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut choice: Option<GuardDecision> = None;
        let mut save_requested = false;

        let modal = egui::Modal::new(egui::Id::new("cm-unsaved-guard-modal"))
            .frame(theme::modal_frame())
            .backdrop_color(Color32::from_black_alpha(175));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "未保存的修改", "Unsaved changes"))
                        .size(17.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    let close_btn = egui::Button::new(
                        RichText::new("×").size(13.0).color(theme::TEXT_SECONDARY),
                    )
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(28.0, 26.0));
                    if ui
                        .add(close_btn)
                        .on_hover_text(t(lang, "取消 (Esc)", "Cancel (Esc)"))
                        .clicked()
                    {
                        choice = Some(GuardDecision::Cancel);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "{doc} {}",
                    t(lang, "有未保存的修改。", "has unsaved changes.")
                ))
                .size(12.5)
                .color(theme::TEXT),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(&detail)
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(t(
                    lang,
                    "“保存 CIF…”通过原生保存对话框写出当前结构（原子编辑后按 P1 展开）；只有保存成功才会继续操作。",
                    "“Save CIF…” writes the current structure through the native save dialog (P1-expanded after atom edits); the action only continues when the save succeeds.",
                ))
                .size(11.0)
                .color(theme::TEXT_MUTED),
            );
            if let Some(err) = &error_text {
                ui.add_space(5.0);
                ui.label(
                    RichText::new(format!("! {err}"))
                        .size(11.0)
                        .color(theme::DANGER),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::primary_button(ui, t(lang, "保存 CIF…", "Save CIF…")).clicked() {
                    save_requested = true;
                }
                if widgets::secondary_button(ui, t(lang, "放弃修改", "Discard changes")).clicked() {
                    choice = Some(GuardDecision::Discard);
                }
                if widgets::secondary_button(ui, t(lang, "取消", "Cancel")).clicked() {
                    choice = Some(GuardDecision::Cancel);
                }
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(t(
                    lang,
                    "Esc 取消 · Enter 保存 CIF 并继续 · 点击外部取消",
                    "Esc cancels · Enter saves CIF and continues · clicking outside cancels",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });

        if enter_pressed && choice.is_none() && !save_requested {
            save_requested = true;
        }
        if save_requested {
            // Native save dialog; the action only continues when a path was
            // chosen AND the CIF write succeeded.
            let default_name = self.default_cif_name();
            let path = rfd::FileDialog::new()
                .add_filter("CIF", &["cif"])
                .set_file_name(default_name)
                .save_file();
            self.resolve_guard(GuardDecision::Save, path.as_deref());
            return;
        }
        if let Some(decision) = choice {
            self.resolve_guard(decision, None);
        } else if resp.backdrop_response.clicked() {
            self.resolve_guard(GuardDecision::Cancel, None);
        }
    }

    pub(crate) fn atom_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut edit) = self.atom_edit.take() else {
            return;
        };
        let lang = self.lang;
        let mut apply = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("cm-atom-edit-modal"))
            .frame(theme::modal_frame())
            .backdrop_color(Color32::from_black_alpha(150));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(410.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} #{}", t(lang, "编辑原子", "Edit atom"), edit.index))
                        .size(17.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("×").size(13.0).color(theme::TEXT_SECONDARY))
                                .fill(theme::CARD)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(egui::vec2(28.0, 26.0)),
                        )
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(t(lang, "元素（符号 / 英文名 / 原子序数）", "Element (symbol / name / atomic number)"))
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            );
            let el_resp = ui.add(
                egui::TextEdit::singleline(&mut edit.element)
                    .hint_text("Fe")
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 5)),
            );
            if edit.focus {
                el_resp.request_focus();
                edit.focus = false;
            }
            ui.add_space(4.0);
            ui.label(RichText::new(t(lang, "分数坐标 (x, y, z)", "Fractional coordinates (x, y, z)")).size(11.5).color(theme::TEXT_SECONDARY));
            ui.horizontal(|ui| {
                ui.label(RichText::new("x").color(theme::TEXT_MUTED));
                ui.add(DragValue::new(&mut edit.fx).speed(0.002).range(-10.0_f64..=10.0).max_decimals(5));
                ui.label(RichText::new("y").color(theme::TEXT_MUTED));
                ui.add(DragValue::new(&mut edit.fy).speed(0.002).range(-10.0_f64..=10.0).max_decimals(5));
                ui.label(RichText::new("z").color(theme::TEXT_MUTED));
                ui.add(DragValue::new(&mut edit.fz).speed(0.002).range(-10.0_f64..=10.0).max_decimals(5));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t(lang, "占有率", "Occupancy")).size(11.5).color(theme::TEXT_SECONDARY));
                ui.add(DragValue::new(&mut edit.occupancy).speed(0.01).range(0.0_f64..=1.0).max_decimals(3));
            });
            if let Some(err) = &edit.error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("! {}", widgets::clamp_text(err, 220)))
                        .size(11.0)
                        .color(theme::DANGER),
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if widgets::primary_button(ui, t(lang, "应用 (Enter)", "Apply")).clicked() {
                    apply = true;
                }
                if widgets::secondary_button(ui, t(lang, "取消 (Esc)", "Cancel")).clicked() {
                    cancel = true;
                }
            });
            ui.add_space(2.0);
            ui.label(
                RichText::new(t(
                    lang,
                    "提示：原子编辑会把结构展开为 P1，所有原子成为独立位点；可撤销。",
                    "Note: atom edits expand the structure to P1 so every atom is an explicit site; undoable.",
                ))
                .size(10.5)
                .color(theme::TEXT_MUTED),
            );
        });
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if apply || enter {
            self.commit_atom_edit(&edit);
        } else if cancel || resp.backdrop_response.clicked() {
            self.atom_edit = None;
        } else {
            self.atom_edit = Some(edit);
        }
    }

    pub(crate) fn help_modal(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let lang = self.lang;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("cm-help-modal"))
            .frame(theme::modal_frame())
            .backdrop_color(Color32::from_black_alpha(160));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(640.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, "帮助与快捷键", "Help & shortcuts"))
                        .size(18.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("×").size(13.0).color(theme::TEXT_SECONDARY))
                                .fill(theme::CARD)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(egui::vec2(28.0, 26.0)),
                        )
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.label(
                RichText::new(t(
                    lang,
                    "crystal for mini 是一个安全、原生的晶体学工作台：打开结构、查看配位与对称性、测量、衍射分析与高质量导出。",
                    "crystal for mini is a secure, native crystallography workbench: open structures, inspect coordination and symmetry, measure, run diffraction analysis and export polished images.",
                ))
                .size(11.5)
                .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("help-scroll")
                .max_height(440.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    widgets::divider_label(ui, lang, "快捷键", "Keyboard shortcuts");
                    egui::Grid::new("help-shortcut-grid")
                        .num_columns(2)
                        .spacing(egui::vec2(18.0, 5.0))
                        .show(ui, |ui| {
                            for (keys, zh, en) in SHORTCUTS {
                                ui.label(RichText::new(*keys).font(theme::mono(11.5)).color(theme::ACCENT));
                                ui.label(RichText::new(t(lang, zh, en)).size(12.0).color(theme::TEXT));
                                ui.end_row();
                            }
                        });
                    ui.add_space(8.0);
                    widgets::divider_label(ui, lang, "鼠标", "Mouse");
                    ui.label(
                        RichText::new(t(
                            lang,
                            "左键拖动旋转 · 右键/中键拖动平移 · 滚轮缩放 · 单击选择原子 · 双击聚焦原子 · 测量模式下单击添加测量点",
                            "Left-drag orbit · right/middle-drag pan · wheel zoom · click selects an atom · double-click focuses an atom · click adds measurement points in measure mode",
                        ))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t(
                            lang,
                            "拖放：把单个本地结构文件拖到窗口即可打开（只取第一个常规文件；有未保存修改时会先弹出保存/放弃/取消对话框，文件夹与缺失路径会被拒绝）。",
                            "Drag & drop: drop a single local structure file onto the window to open it (only the first regular file is used; unsaved changes show the Save / Discard / Cancel dialog first; folders and missing paths are rejected).",
                        ))
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(8.0);
                    widgets::divider_label(ui, lang, "命令行", "Command line");
                    ui.label(
                        RichText::new(
                            "crystal-for-mini [--scene <file>] [--screenshot <png>] [--size WxH] [--shot-ui] [--supercell NxNxN] [--style ball|fill|poly] [--tab <name>] [--library] [--list-library] [--diagnose <file>] [--smoke-test] [--help] [--version]",
                        )
                        .font(theme::mono(10.5))
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t(
                            lang,
                            "示例：crystal-for-mini --scene spinel.cif --style poly --screenshot spinel.png --size 1600x1000",
                            "Example: crystal-for-mini --scene spinel.cif --style poly --screenshot spinel.png --size 1600x1000",
                        ))
                        .font(theme::mono(10.5))
                        .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(8.0);
                    widgets::divider_label(ui, lang, "数据与隐私", "Data & privacy");
                    ui.label(
                        RichText::new(t(
                            lang,
                            "晶体库与示例全部内嵌于程序；拓扑示例只读取内嵌的 .clnet，不会自动读取磁盘同名文件。设置仅保存在 %APPDATA%\\crystal-for-mini。",
                            "The crystal library and examples are embedded; topology demos only read embedded .clnet data and never load same-named disk files automatically. Settings live only under %APPDATA%\\crystal-for-mini.",
                        ))
                        .size(11.0)
                        .color(theme::TEXT_MUTED),
                    );
                });
        });
        if close || resp.backdrop_response.clicked() {
            self.show_help = false;
        }
    }

    // ------------------------------------------------------------ toasts

    pub(crate) fn draw_toasts(&mut self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        let now = Instant::now();
        self.toasts
            .retain(|toast| now.duration_since(toast.born).as_secs_f32() < toast.lifetime());
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::new("cm-toasts"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-18.0, -44.0])
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                for toast in &self.toasts {
                    let age = now.duration_since(toast.born).as_secs_f32();
                    let remaining = toast.lifetime() - age;
                    let fade = (remaining / 0.6).clamp(0.0, 1.0);
                    let color = match toast.kind {
                        ToastKind::Info => theme::ACCENT,
                        ToastKind::Success => theme::SUCCESS,
                        ToastKind::Error => theme::DANGER,
                    };
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(
                            0x15,
                            0x1C,
                            0x26,
                            (242.0 * fade) as u8,
                        ))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(
                                color.to_array()[0],
                                color.to_array()[1],
                                color.to_array()[2],
                                (200.0 * fade) as u8,
                            ),
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(11, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::vec2(10.0, 10.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 4.0, color);
                                ui.label(
                                    RichText::new(widgets::clamp_text(&toast.text, 220))
                                        .size(11.5)
                                        .color(theme::TEXT),
                                );
                            });
                        });
                    ui.add_space(4.0);
                }
            });
    }
}

fn common_elements() -> [i32; 18] {
    [
        1, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 19, 20, 22, 26, 29,
    ]
}
