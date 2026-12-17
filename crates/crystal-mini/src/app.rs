//! Application state, document lifecycle, editing history and analysis
//! orchestration for **crystal for mini v1.0.0**.
//!
//! Rendering of panels lives in `panels.rs`; reusable widgets in `widgets.rs`;
//! camera/viewport/software rendering are owned by the `viewport-render`
//! modules and accessed strictly through their public contract.

use crate::i18n::{t, Lang};
use crate::library_ui::{asset_text, library_cif_text, LibraryUi};
use crate::settings::Settings;
use crate::theme;
use crate::viewport::{BackgroundPreset, DisplayStyle, ViewOverlays, ViewState, ViewportOutput};
use crystal_core::{
    analyze_polyhedra, analyze_site, analyze_topology, atomic_number_from_text,
    build_lattice_plane_mesh, build_scene, compute_powder_xrd, compute_rdf, compute_saed_pattern,
    default_polyhedron_center_z, element_symbol, expand_structure_symmetry, get_element,
    load_structure_file, make_supercell_structure, parse_cif_text, read_net_edges,
    rebuild_bond_table, refresh_structure, xrd_wavelength, Atom, AtomSite, Bond, BondingOptions,
    BondingReport, Cell, DVec3, IVec3, LatticePlaneSpec, LocalTopology, ParseOptions,
    PeriodicTopology, PolyhedronMetrics, RdfResult, SaedPattern, SceneModel, SceneParams,
    Structure, SymOp, XrdParams, XrdPattern, XrdRadiation,
};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::Instant;

// ---------------------------------------------------------------- tabs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Structure,
    Atoms,
    Bonds,
    Cell,
    Polyhedra,
    Analysis,
    Render,
    Performance,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 9] = [
        Tab::Structure,
        Tab::Atoms,
        Tab::Bonds,
        Tab::Cell,
        Tab::Polyhedra,
        Tab::Analysis,
        Tab::Render,
        Tab::Performance,
        Tab::Settings,
    ];

    /// CLI / settings argument name.
    pub fn arg(self) -> &'static str {
        match self {
            Tab::Structure => "structure",
            Tab::Atoms => "atoms",
            Tab::Bonds => "bonds",
            Tab::Cell => "cell",
            Tab::Polyhedra => "polyhedra",
            Tab::Analysis => "analysis",
            Tab::Render => "render",
            Tab::Performance => "performance",
            Tab::Settings => "settings",
        }
    }

    pub fn from_arg(text: &str) -> Option<Tab> {
        match text.trim().to_ascii_lowercase().as_str() {
            "structure" | "overview" => Some(Tab::Structure),
            "atoms" | "appearance" => Some(Tab::Atoms),
            "bonds" => Some(Tab::Bonds),
            "cell" => Some(Tab::Cell),
            "polyhedra" | "poly" => Some(Tab::Polyhedra),
            "analysis" | "measure" => Some(Tab::Analysis),
            "render" => Some(Tab::Render),
            "performance" | "perf" => Some(Tab::Performance),
            "settings" | "setting" => Some(Tab::Settings),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- analysis sub-tabs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisTab {
    Measure,
    Topology,
    Xrd,
    Rdf,
    Saed,
    Lattice,
    Coordination,
}

impl AnalysisTab {
    pub const ALL: [AnalysisTab; 7] = [
        AnalysisTab::Measure,
        AnalysisTab::Topology,
        AnalysisTab::Xrd,
        AnalysisTab::Rdf,
        AnalysisTab::Saed,
        AnalysisTab::Lattice,
        AnalysisTab::Coordination,
    ];
}

// ---------------------------------------------------------------- launch options

/// Options parsed from the command line (see `main.rs`).
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub scene: Option<PathBuf>,
    pub tab: Option<Tab>,
    pub open_library: bool,
    pub supercell: Option<[i32; 3]>,
    pub style: Option<String>,
    pub background: Option<u8>,
    pub boundary: Option<bool>,
    pub polyhedra: Option<bool>,
    pub transparent: bool,
    pub smoke: bool,
    pub shot_ui: bool,
    pub screenshot: Option<PathBuf>,
    pub size: Option<[u32; 2]>,
    /// `--demo <name>`: precompute a real analysis view for screenshots/QA
    /// (`xrd`, `rdf`, `saed`, `topology`, `topology7`, `topology5`, `measure`,
    /// `angle`, `lattice`, `polyhedra`, `coordination`, `cell`).
    pub demo: Option<String>,
    /// `--lang zh|en`: override the interface language for this run.
    pub lang: Option<String>,
}

// ---------------------------------------------------------------- helper state

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureKind {
    Distance,
    Angle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub born: Instant,
}

impl Toast {
    pub fn lifetime(&self) -> f32 {
        match self.kind {
            ToastKind::Error => 8.0,
            ToastKind::Success => 4.0,
            ToastKind::Info => 4.5,
        }
    }
}

pub struct HistoryEntry {
    pub label: String,
    pub structure: Structure,
    pub supercell: [i32; 3],
    pub p1_mode: bool,
}

pub struct CellEditState {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    pub focus: bool,
}

impl CellEditState {
    pub fn from_cell(cell: &Cell) -> Self {
        Self {
            a: cell.a,
            b: cell.b,
            c: cell.c,
            alpha: cell.alpha,
            beta: cell.beta,
            gamma: cell.gamma,
            focus: false,
        }
    }
}

impl Default for CellEditState {
    fn default() -> Self {
        Self::from_cell(&Cell::default())
    }
}

pub struct AtomEditState {
    pub index: usize,
    pub element: String,
    pub fx: f64,
    pub fy: f64,
    pub fz: f64,
    pub occupancy: f64,
    pub error: Option<String>,
    pub focus: bool,
}

impl AtomEditState {
    pub fn from_atom(index: usize, atom: &Atom) -> Self {
        Self {
            index,
            element: element_symbol(atom.z).to_string(),
            fx: atom.frac.x,
            fy: atom.frac.y,
            fz: atom.frac.z,
            occupancy: atom.occupancy as f64,
            error: None,
            focus: true,
        }
    }
}

#[derive(Default)]
pub struct TopologyUi {
    pub graph: Option<PeriodicTopology>,
    pub edges: Vec<Bond>,
    pub supplied: bool,
    pub demo: Option<&'static str>,
    pub atom: i32,
    pub local: Option<LocalTopology>,
    pub show_lines: bool,
    pub show_rings: bool,
    pub error: Option<String>,
}

pub struct LatticeUi {
    pub h: i32,
    pub k: i32,
    pub l: i32,
    pub offset: f32,
    pub show: bool,
}

impl Default for LatticeUi {
    fn default() -> Self {
        Self {
            h: 1,
            k: 0,
            l: 0,
            offset: 0.5,
            show: false,
        }
    }
}

pub struct SaedUi {
    pub h: i32,
    pub k: i32,
    pub l: i32,
    pub pattern: Option<SaedPattern>,
    pub error: Option<String>,
}

impl Default for SaedUi {
    fn default() -> Self {
        Self {
            h: 0,
            k: 0,
            l: 1,
            pattern: None,
            error: None,
        }
    }
}

#[derive(Default)]
pub struct PerfStats {
    pub frame_ms: f32,
    pub last_frame_ms: f32,
    pub fps: f32,
    pub frames: u64,
    pub max_frame_ms: f32,
}

impl PerfStats {
    pub fn record(&mut self, dt: f32) {
        let ms = (dt * 1000.0).clamp(0.01, 5000.0);
        self.last_frame_ms = ms;
        self.frame_ms = if self.frames == 0 {
            ms
        } else {
            self.frame_ms * 0.85 + ms * 0.15
        };
        self.max_frame_ms = self.max_frame_ms.max(ms);
        self.fps = if self.frame_ms > 0.001 {
            1000.0 / self.frame_ms
        } else {
            0.0
        };
        self.frames += 1;
    }
}

#[derive(Default)]
pub struct CaptureState {
    pub active: bool,
    pub is_smoke: bool,
    pub path: Option<PathBuf>,
    pub frames: u32,
    pub started: Option<Instant>,
    pub requested: bool,
    pub saved: bool,
    pub failed: bool,
    pub finished: bool,
    pub error: Option<String>,
}

// ---------------------------------------------------------------- unsaved-changes guard

/// An action that closes or replaces the current document. When the document
/// has unsaved changes the action is deferred behind the guard modal instead
/// of running immediately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingAction {
    /// Close the application window.
    Close,
    /// Open the native file picker for another structure.
    OpenDialog,
    /// Load an explicit path (a dropped file).
    LoadPath(PathBuf),
    /// Load an entry from the embedded crystal library.
    LibraryEntry(crystal_core::LibraryEntry),
    /// Load one of the embedded topology demo structures ("7" or "5").
    TopologyDemo(&'static str),
}

/// The user's answer to the unsaved-changes guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardDecision {
    /// Save the current structure to a CIF chosen in the native dialog, then
    /// continue with the pending action (only when the save succeeds).
    Save,
    /// Throw the unsaved edits away and continue with the pending action.
    Discard,
    /// Keep the document and cancel the pending action.
    Cancel,
}

/// State of the unsaved-changes modal while it waits for a decision.
#[derive(Clone, Debug)]
pub struct GuardState {
    pub action: PendingAction,
    /// Last save error / cancellation note shown inside the modal.
    pub error: Option<String>,
}

/// Picks the first dropped entry that is a regular file on disk. Empty drops,
/// folders, missing paths and web-only entries (name/bytes without a local
/// path) are ignored. Only the local `path` is ever used; nothing is read
/// implicitly beyond the metadata check.
pub fn first_regular_dropped_file(files: &[egui::DroppedFile]) -> Option<PathBuf> {
    for file in files {
        let Some(path) = &file.path else {
            continue;
        };
        if path.as_os_str().is_empty() {
            continue;
        }
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => return Some(path.clone()),
            _ => continue,
        }
    }
    None
}

// ---------------------------------------------------------------- conversions

pub fn style_from_settings(text: &str) -> DisplayStyle {
    match text {
        "fill" => DisplayStyle::SpaceFilling,
        "poly" => DisplayStyle::Polyhedra,
        _ => DisplayStyle::BallStick,
    }
}

pub fn style_to_settings(style: DisplayStyle) -> &'static str {
    match style {
        DisplayStyle::BallStick => "ball",
        DisplayStyle::SpaceFilling => "fill",
        DisplayStyle::Polyhedra => "poly",
    }
}

pub fn background_index(background: BackgroundPreset) -> u8 {
    match background {
        BackgroundPreset::Obsidian => 0,
        BackgroundPreset::Paper => 1,
        BackgroundPreset::Sapphire => 2,
        BackgroundPreset::Gallery => 3,
        BackgroundPreset::Parchment => 4,
    }
}

pub fn background_from_index(index: u8) -> BackgroundPreset {
    match index {
        1 => BackgroundPreset::Paper,
        2 => BackgroundPreset::Sapphire,
        3 => BackgroundPreset::Gallery,
        4 => BackgroundPreset::Parchment,
        _ => BackgroundPreset::Obsidian,
    }
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn shift_cart(cell: &Cell, shift: IVec3) -> DVec3 {
    cell.av * shift.x as f64 + cell.bv * shift.y as f64 + cell.cv * shift.z as f64
}

fn cell_vertex_pos(
    structure: &Structure,
    cell: &Cell,
    atom: i32,
    lattice: [i64; 3],
) -> Option<[f32; 3]> {
    let a = structure.atoms.get(usize::try_from(atom).ok()?)?;
    let shift = DVec3::new(lattice[0] as f64, lattice[1] as f64, lattice[2] as f64);
    let cart = a.cart + cell.av * shift.x + cell.bv * shift.y + cell.cv * shift.z;
    Some(cart.as_f32().to_array())
}

/// Angle ∠ABC in degrees, computed from world-space positions.
pub fn angle_degrees(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let u = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let v = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
    let lu = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let lv = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if lu < 1e-6 || lv < 1e-6 {
        return 0.0;
    }
    let dot = (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (lu * lv);
    dot.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Distance between two world-space positions.
pub fn distance_angstrom(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Fits `view` so that every finite point fits with `padding` Å of extra
/// margin (for atom radii). Non-finite points are ignored. Returns `false`
/// when there was nothing to fit.
pub fn fit_view_to_points(view: &mut ViewState, points: &[[f32; 3]], padding: f32) -> bool {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in points {
        if p.iter().all(|v| v.is_finite()) {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
    }
    if !lo[0].is_finite() || !hi[0].is_finite() {
        return false;
    }
    let center = [
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    ];
    let mut radius = 0.5f32;
    for p in points {
        if p.iter().all(|v| v.is_finite()) {
            let d = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
            radius = radius.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
        }
    }
    view.camera.fit(center, radius + padding.max(0.0));
    true
}

/// Default UI-capture path for `--smoke-test` when no `--screenshot` is given
/// (review R-8): `%TEMP%\crystal-for-mini-smoke.png`, never the working
/// directory or the install directory.
pub fn default_smoke_path() -> PathBuf {
    std::env::temp_dir().join("crystal-for-mini-smoke.png")
}

/// Converts an egui screenshot into a PNG on disk.
///
/// The PNG is encoded in memory first and then written atomically (temp file
/// in the same directory + fsync + rename), so an existing target file is
/// never truncated if encoding or writing fails (review R-2).
pub fn save_color_image(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    let [w, h] = image.size;
    if w == 0 || h == 0 || image.pixels.len() != w * h {
        return Err("invalid screenshot buffer".to_string());
    }
    let mut bytes = Vec::with_capacity(w * h * 4);
    for px in &image.pixels {
        let [r, g, b, a] = px.to_srgba_unmultiplied();
        bytes.extend_from_slice(&[r, g, b, a]);
    }
    let rgba = image::RgbaImage::from_raw(w as u32, h as u32, bytes)
        .ok_or_else(|| "invalid screenshot buffer".to_string())?;
    let mut png: Vec<u8> = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut png);
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .map_err(|e| format!("cannot encode screenshot PNG: {e}"))?;
    }
    crate::settings::write_file_atomic(path, &png)
}

/// Bytes of panic payload text shown in the UI banner / written as the
/// one-line in-app diagnostic (review R-5). Kept short and printable.
pub const PANIC_MESSAGE_MAX_CHARS: usize = 160;

/// Converts a caught panic payload into one bounded, printable line. Control
/// characters (including newlines) are replaced by spaces so the message can
/// never break the banner layout or forge extra log lines.
pub fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    let raw: String = if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "unknown panic payload".to_string()
    };
    let mut out = String::new();
    let mut count = 0usize;
    for ch in raw.chars() {
        if count >= PANIC_MESSAGE_MAX_CHARS {
            out.push('…');
            break;
        }
        count += 1;
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "unknown panic".to_string()
    } else {
        trimmed.to_string()
    }
}

fn view_from_settings(settings: &Settings) -> ViewState {
    let mut view = ViewState::default();
    view.style = style_from_settings(&settings.style);
    view.background = background_from_index(settings.background);
    view.atom_scale = settings.atom_scale;
    view.bond_radius = settings.bond_radius;
    view.show_bonds = settings.show_bonds;
    view.show_cell = settings.show_cell;
    view.show_subcell = settings.show_subcell;
    view.show_labels = settings.show_labels;
    view.show_legend = settings.show_legend;
    view.show_axes = settings.show_axes;
    view.gem_mode = settings.gem_mode;
    view.show_ao = settings.show_ao;
    view.show_vignette = settings.show_vignette;
    view.auto_rotate = settings.auto_rotate;
    view.rotate_speed = settings.rotate_speed;
    view.fov_deg = settings.fov_deg;
    view.camera.fov_deg = settings.fov_deg;
    view.camera.orthographic = settings.orthographic;
    view.camera.auto_rotate = settings.auto_rotate;
    view.camera.rotate_speed = settings.rotate_speed;
    view.show_polyhedra = settings.show_polyhedra;
    view.polyhedron_opacity = settings.polyhedron_opacity;
    view.show_polyhedron_edges = settings.show_polyhedron_edges;
    view
}

// ---------------------------------------------------------------- app

pub struct CrystalApp {
    pub launch: LaunchOptions,
    pub cjk_font: Option<&'static str>,

    // settings
    pub settings: Settings,
    pub settings_dirty: bool,
    pub settings_error: Option<String>,
    pub last_settings_save: Instant,
    pub lang: Lang,

    // document
    pub structure: Structure,
    pub source_label: String,
    pub source_path: Option<PathBuf>,
    pub from_library: bool,
    pub p1_mode: bool,
    pub scene: SceneModel,
    pub view: ViewState,
    pub overlays: ViewOverlays,
    pub last_build_ms: f64,
    pub structure_generation: u64,
    pub pending_rebond: bool,
    pub scene_dirty: bool,

    // bonding
    pub bonding: BondingOptions,
    pub bond_report: BondingReport,
    pub auto_bond: bool,

    // scene parameters
    pub supercell: [i32; 3],
    pub include_boundary: bool,
    pub complete_cell: bool,
    pub build_polyhedra: bool,
    pub poly_center_zs: Vec<i32>,
    pub poly_metrics: Vec<PolyhedronMetrics>,

    // panels
    pub tab: Tab,
    pub analysis_tab: AnalysisTab,
    pub panel_collapsed: bool,
    pub focus_cell_edit: bool,

    // selection and editing
    pub selected_atom: Option<usize>,
    pub hovered_atom: Option<usize>,
    pub atom_edit: Option<AtomEditState>,
    pub cell_edit: CellEditState,
    pub cell_edit_error: Option<String>,
    pub new_atom_z: i32,
    pub undo_stack: Vec<HistoryEntry>,
    pub redo_stack: Vec<HistoryEntry>,
    pub dirty: bool,

    // measurement
    pub measure_mode: bool,
    pub measure_kind: MeasureKind,
    pub measure_points: Vec<[f32; 3]>,
    pub measure_sites: Vec<usize>,

    // analysis
    pub xrd_radiation: XrdRadiation,
    pub xrd_pattern: Option<XrdPattern>,
    pub rdf_result: Option<RdfResult>,
    pub saed: SaedUi,
    pub lattice: LatticeUi,
    pub topology: TopologyUi,

    // library / dialogs
    pub library: LibraryUi,
    pub show_help: bool,
    pub toasts: Vec<Toast>,

    // performance
    pub perf: PerfStats,
    pub startup_ms: f64,
    pub last_build_time: Instant,

    // window / capture
    pub frame_count: u64,
    pub title_cache: String,
    pub pending_title: Option<String>,
    pub capture: CaptureState,

    // unsaved-changes guard / deferred window actions
    pub close_guard: Option<GuardState>,
    pub pending_close: bool,
    pub pending_open_dialog: bool,

    // panic containment (review R-5)
    /// Number of frame-boundary panics caught since startup.
    pub panic_count: u64,
    /// When the last panic toast was emitted (rate limit against spam).
    pub last_panic_toast: Option<Instant>,
    /// Message shown in the dismissible "recovered from an internal error"
    /// banner; `None` when there is nothing to show.
    pub panic_notice: Option<String>,
}

impl CrystalApp {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: LaunchOptions) -> Self {
        let cjk_font = theme::install_fonts(&cc.egui_ctx);
        theme::install(&cc.egui_ctx);
        let settings = Settings::load();
        Self::from_parts(launch, cjk_font, settings)
    }

    /// Headless construction for unit tests (no egui context, no font/theme
    /// installation); exercises the real document pipeline.
    #[cfg(test)]
    fn new_headless(launch: LaunchOptions) -> Self {
        Self::from_parts(launch, None, Settings::default())
    }

    fn from_parts(
        launch: LaunchOptions,
        cjk_font: Option<&'static str>,
        settings: Settings,
    ) -> Self {
        let started = Instant::now();
        let lang = launch
            .lang
            .as_deref()
            .map(Lang::from_code)
            .unwrap_or_else(|| Lang::from_code(&settings.lang));
        let tab = launch
            .tab
            .unwrap_or_else(|| Tab::from_arg(&settings.tab).unwrap_or(Tab::Structure));
        let view = view_from_settings(&settings);
        let bonding = BondingOptions {
            tolerance: settings.bonding_tolerance,
            include_hydrogen_bonds: settings.include_hydrogen_bonds,
            ..BondingOptions::default()
        };

        let mut app = Self {
            launch: launch.clone(),
            cjk_font,
            settings: settings.clone(),
            settings_dirty: false,
            settings_error: None,
            last_settings_save: Instant::now(),
            lang,
            structure: Structure::default(),
            source_label: String::new(),
            source_path: None,
            from_library: false,
            p1_mode: false,
            scene: SceneModel::default(),
            view,
            overlays: ViewOverlays::default(),
            last_build_ms: 0.0,
            structure_generation: 0,
            pending_rebond: false,
            scene_dirty: false,
            bonding,
            bond_report: BondingReport::default(),
            auto_bond: true,
            supercell: settings.supercell,
            include_boundary: settings.include_boundary,
            complete_cell: settings.complete_cell,
            build_polyhedra: settings.show_polyhedra,
            poly_center_zs: Vec::new(),
            poly_metrics: Vec::new(),
            tab,
            analysis_tab: AnalysisTab::Measure,
            panel_collapsed: false,
            focus_cell_edit: false,
            selected_atom: None,
            hovered_atom: None,
            atom_edit: None,
            cell_edit: CellEditState::default(),
            cell_edit_error: None,
            new_atom_z: 6,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
            measure_mode: false,
            measure_kind: MeasureKind::Distance,
            measure_points: Vec::new(),
            measure_sites: Vec::new(),
            xrd_radiation: XrdRadiation::CuKa,
            xrd_pattern: None,
            rdf_result: None,
            saed: SaedUi::default(),
            lattice: LatticeUi::default(),
            topology: TopologyUi::default(),
            library: LibraryUi::new(),
            show_help: false,
            toasts: Vec::new(),
            perf: PerfStats::default(),
            startup_ms: 0.0,
            last_build_time: Instant::now(),
            frame_count: 0,
            title_cache: String::new(),
            pending_title: None,
            capture: CaptureState::default(),
            close_guard: None,
            pending_close: false,
            pending_open_dialog: false,
            panic_count: 0,
            last_panic_toast: None,
            panic_notice: None,
        };

        // Load the initial structure first (this resets per-document state),
        // then apply launch overrides on top of it.
        app.load_initial();

        let mut override_needs_rebuild = false;
        if let Some(style) = launch.style.as_deref() {
            let style = style_from_settings(style);
            app.set_style(style, false);
            override_needs_rebuild = true;
        }
        if let Some(bg) = launch.background {
            app.view.background = background_from_index(bg);
        }
        if let Some(poly) = launch.polyhedra {
            app.build_polyhedra = poly;
            app.view.show_polyhedra = poly;
            override_needs_rebuild = true;
        }
        if let Some(boundary) = launch.boundary {
            app.include_boundary = boundary;
            override_needs_rebuild = true;
        }
        if launch.transparent {
            app.view.transparent_background = true;
        }
        if let Some(sc) = launch.supercell {
            app.supercell = [sc[0].clamp(1, 8), sc[1].clamp(1, 8), sc[2].clamp(1, 8)];
            override_needs_rebuild = true;
        }
        if override_needs_rebuild {
            app.rebuild_scene(true);
        }
        if let Some(demo) = launch.demo.clone() {
            app.apply_demo(&demo);
        }
        if launch.open_library {
            app.library.open_modal();
        }
        if !override_needs_rebuild && launch.demo.is_none() {
            app.fit_view();
        }
        app.sync_cell_edit();

        app.startup_ms = started.elapsed().as_secs_f64() * 1000.0;

        // Capture modes: --smoke-test and --shot-ui (with --screenshot).
        // Without an explicit --screenshot the smoke capture goes to the
        // system temp directory, never to the working/install directory.
        if launch.smoke {
            let path = launch.screenshot.clone().unwrap_or_else(default_smoke_path);
            app.capture = CaptureState {
                active: true,
                is_smoke: true,
                path: Some(path),
                ..CaptureState::default()
            };
        } else if launch.shot_ui {
            if let Some(path) = launch.screenshot.clone() {
                app.capture = CaptureState {
                    active: true,
                    is_smoke: false,
                    path: Some(path),
                    ..CaptureState::default()
                };
            }
        }
        app
    }

    // ------------------------------------------------------------ setup / load

    fn load_initial(&mut self) {
        if let Some(path) = self.launch.scene.clone() {
            match load_structure_file(&path, &ParseOptions::default()) {
                Ok(structure) => {
                    let label = file_name_of(&path);
                    self.set_structure(structure, label, Some(path), false);
                    return;
                }
                Err(err) => {
                    self.toast(
                        ToastKind::Error,
                        format!(
                            "{}: {err}",
                            t(self.lang, "无法加载结构文件", "Cannot load structure file")
                        ),
                    );
                }
            }
        }
        // Built-in welcome structure so the viewport is never empty.
        if let Some(text) = library_cif_text("halite.cif") {
            match parse_cif_text(text, &ParseOptions::default()) {
                Ok(structure) => {
                    self.set_structure(structure, "halite.cif".to_string(), None, true);
                }
                Err(err) => {
                    self.toast(ToastKind::Error, format!("embedded halite.cif: {err}"));
                }
            }
        } else {
            self.toast(
                ToastKind::Error,
                "embedded asset library/halite.cif is missing".to_string(),
            );
        }
    }

    pub fn load_path(&mut self, path: &Path) {
        match load_structure_file(path, &ParseOptions::default()) {
            Ok(structure) => {
                let label = file_name_of(path);
                self.set_structure(structure, label, Some(path.to_path_buf()), false);
                self.toast(
                    ToastKind::Success,
                    format!("{} {}", t(self.lang, "已加载", "Loaded"), path.display()),
                );
            }
            Err(err) => {
                self.toast(
                    ToastKind::Error,
                    format!(
                        "{} {}: {err}",
                        t(self.lang, "无法加载", "Cannot load"),
                        path.display()
                    ),
                );
            }
        }
    }

    pub fn load_library_entry(&mut self, entry: &crystal_core::LibraryEntry) {
        let Some(text) = library_cif_text(&entry.file) else {
            self.toast(
                ToastKind::Error,
                format!(
                    "{}: {}",
                    t(self.lang, "库文件缺失", "Library file missing"),
                    entry.file
                ),
            );
            return;
        };
        match parse_cif_text(text, &ParseOptions::default()) {
            Ok(structure) => {
                let lang = self.lang;
                let display = match lang {
                    Lang::Zh if !entry.zh.is_empty() => format!("{} ({})", entry.zh, entry.en),
                    _ => entry.en.clone(),
                };
                let label = if display.trim().is_empty() {
                    entry.file.clone()
                } else {
                    format!("{display} · {}", entry.file)
                };
                self.set_structure(structure, label, None, true);
                self.toast(
                    ToastKind::Success,
                    format!(
                        "{} {} · {}",
                        t(self.lang, "已从晶体库加载", "Loaded from library"),
                        entry.en,
                        entry.formula
                    ),
                );
            }
            Err(err) => self.toast(
                ToastKind::Error,
                format!(
                    "{} {}: {err}",
                    t(self.lang, "无法解析", "Cannot parse"),
                    entry.file
                ),
            ),
        }
    }

    pub fn set_structure(
        &mut self,
        mut structure: Structure,
        label: String,
        path: Option<PathBuf>,
        from_library: bool,
    ) {
        if structure.atoms.is_empty() && !structure.sites.is_empty() {
            expand_structure_symmetry(&mut structure, 1e-3);
        }
        refresh_structure(&mut structure);
        let report = rebuild_bond_table(&mut structure, &self.bonding);
        self.bond_report = report;
        self.auto_bond = true;

        self.structure = structure;
        self.source_label = label;
        self.source_path = path;
        self.from_library = from_library;
        self.p1_mode = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dirty = false;
        self.selected_atom = None;
        self.overlays.selected_site = None;
        self.overlays.hovered_site = None;
        self.hovered_atom = None;
        self.atom_edit = None;
        self.measure_mode = false;
        self.measure_kind = MeasureKind::Distance;
        self.measure_points.clear();
        self.measure_sites.clear();
        self.overlays.measurement_points.clear();
        self.overlays.measurement_labels.clear();
        self.overlays.show_measurement_points = false;
        self.topology = TopologyUi::default();
        self.overlays.topology_lines.clear();
        self.xrd_pattern = None;
        self.rdf_result = None;
        self.saed.pattern = None;
        self.saed.error = None;
        self.lattice.show = false;
        self.overlays.lattice_plane = None;
        self.supercell = [1, 1, 1];
        self.poly_center_zs.clear();
        self.poly_metrics.clear();
        self.structure_generation += 1;
        self.sync_cell_edit();
        self.cell_edit_error = None;
        self.rebuild_scene(true);
        self.update_title();
    }

    /// Rebuilds the display scene from the current structure and scene options.
    pub fn rebuild_scene(&mut self, fit: bool) {
        self.scene_dirty = false;
        if self.structure.is_empty() {
            self.scene = SceneModel::default();
            self.last_build_ms = 0.0;
            self.poly_metrics.clear();
            self.update_lattice_plane();
            return;
        }
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(
            self.supercell[0].clamp(1, 8),
            self.supercell[1].clamp(1, 8),
            self.supercell[2].clamp(1, 8),
        );
        params.include_boundary = self.include_boundary;
        params.complete_cell = self.complete_cell;
        params.bonding = self.bonding.clone();
        params.auto_bond_if_empty = true;
        params.build_polyhedra = self.build_polyhedra;
        params.polyhedron_center_z = 0;
        params.polyhedron_center_zs = self.poly_center_zs.clone();
        params.compute_ambient_occlusion = self.view.show_ao;

        self.last_build_time = Instant::now();
        match build_scene(&self.structure, &params) {
            Ok(scene) => self.scene = scene,
            Err(err) => {
                self.scene = SceneModel::default();
                self.toast(
                    ToastKind::Error,
                    format!(
                        "{}: {err}",
                        t(self.lang, "场景构建失败", "Scene build failed")
                    ),
                );
            }
        }
        self.last_build_ms = self.last_build_time.elapsed().as_secs_f64() * 1000.0;
        self.sync_poly_metrics();
        self.update_lattice_plane();
        if self.topology.graph.is_some() {
            self.rebuild_topology_lines();
        }
        if fit {
            self.fit_view();
        }
    }

    pub fn sync_poly_metrics(&mut self) {
        if !self.build_polyhedra || self.structure.is_empty() {
            self.poly_metrics.clear();
            return;
        }
        let centers: Vec<i32> = if self.poly_center_zs.is_empty() {
            let z = default_polyhedron_center_z(&self.structure);
            if z > 0 {
                vec![z]
            } else {
                Vec::new()
            }
        } else {
            self.poly_center_zs.clone()
        };
        if centers.is_empty() {
            self.poly_metrics.clear();
            return;
        }
        self.poly_metrics = analyze_polyhedra(&self.structure, &centers);
    }

    pub fn apply_bonding(&mut self) {
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.auto_bond = true;
        self.rebuild_scene(false);
        self.mark_settings_dirty();
    }

    pub fn fit_view(&mut self) {
        // Structure-aware fit: atoms + display radii AND the cell/supercell
        // wireframe corners, so boundary atoms cannot push the cell off-screen.
        self.view
            .fit_to_scene_and_structure(&self.scene, &self.structure);
        // When overlays extend past the cell (topology nets, lattice plane),
        // include them so the highlighted ring / plane stays in frame.
        let has_topology = !self.overlays.topology_lines.is_empty();
        let has_plane = self.overlays.lattice_plane.is_some();
        if !has_topology && !has_plane {
            return;
        }
        let mut points: Vec<[f32; 3]> = Vec::new();
        for atom in &self.scene.atoms {
            points.push(atom.pos.to_array());
        }
        if self.structure.cell.valid {
            for corner in self.structure.cell.corners() {
                points.push(corner.as_f32().to_array());
            }
        }
        for (a, b, _) in &self.overlays.topology_lines {
            points.push(*a);
            points.push(*b);
        }
        if let Some(mesh) = &self.overlays.lattice_plane {
            for v in &mesh.polygon {
                points.push(v.to_array());
            }
        }
        fit_view_to_points(&mut self.view, &points, 1.0);
    }

    pub fn reset_view(&mut self) {
        self.fit_view();
        self.view.reset_view();
    }

    pub fn set_style(&mut self, style: DisplayStyle, rebuild: bool) {
        let needs_polyhedra = style == DisplayStyle::Polyhedra;
        self.view.style = style;
        if needs_polyhedra && !self.build_polyhedra {
            self.build_polyhedra = true;
            self.view.show_polyhedra = true;
            if rebuild {
                self.rebuild_scene(false);
            }
        }
        self.mark_settings_dirty();
    }

    pub fn cycle_style(&mut self) {
        let next = self.view.style.next();
        self.set_style(next, true);
    }

    pub fn toggle_language(&mut self) {
        self.lang = self.lang.toggle();
        self.mark_settings_dirty();
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
    }

    pub fn collect_settings(&self) -> Settings {
        let mut s = self.settings.clone();
        s.lang = self.lang.code().to_string();
        s.tab = self.tab.arg().to_string();
        s.style = style_to_settings(self.view.style).to_string();
        s.background = background_index(self.view.background);
        s.atom_scale = self.view.atom_scale;
        s.bond_radius = self.view.bond_radius;
        s.show_bonds = self.view.show_bonds;
        s.show_cell = self.view.show_cell;
        s.show_subcell = self.view.show_subcell;
        s.show_labels = self.view.show_labels;
        s.show_legend = self.view.show_legend;
        s.show_axes = self.view.show_axes;
        s.gem_mode = self.view.gem_mode;
        s.show_ao = self.view.show_ao;
        s.show_vignette = self.view.show_vignette;
        s.auto_rotate = self.view.auto_rotate || self.view.camera.auto_rotate;
        s.rotate_speed = self.view.rotate_speed;
        s.fov_deg = self.view.fov_deg;
        s.orthographic = self.view.camera.orthographic;
        s.show_polyhedra = self.view.show_polyhedra;
        s.polyhedron_opacity = self.view.polyhedron_opacity;
        s.show_polyhedron_edges = self.view.show_polyhedron_edges;
        s.bonding_tolerance = self.bonding.tolerance;
        s.include_hydrogen_bonds = self.bonding.include_hydrogen_bonds;
        s.include_boundary = self.include_boundary;
        s.complete_cell = self.complete_cell;
        s.supercell = self.supercell;
        s
    }

    pub fn save_settings_now(&mut self) {
        self.settings = self.collect_settings();
        match self.settings.save() {
            Ok(()) => {
                self.settings_error = None;
            }
            Err(err) => {
                if self.settings_error.as_deref() != Some(err.as_str()) {
                    eprintln!("settings not saved: {err}");
                }
                self.settings_error = Some(err);
            }
        }
        self.settings_dirty = false;
        self.last_settings_save = Instant::now();
    }

    pub fn restore_defaults(&mut self) {
        let defaults = Settings::default();
        self.lang = Lang::from_code(&defaults.lang);
        self.view = view_from_settings(&defaults);
        self.bonding = BondingOptions {
            tolerance: defaults.bonding_tolerance,
            include_hydrogen_bonds: defaults.include_hydrogen_bonds,
            ..BondingOptions::default()
        };
        self.supercell = [1, 1, 1];
        self.include_boundary = defaults.include_boundary;
        self.complete_cell = defaults.complete_cell;
        self.build_polyhedra = defaults.show_polyhedra;
        self.poly_center_zs.clear();
        self.mark_settings_dirty();
        self.apply_bonding();
        self.rebuild_scene(true);
    }

    // ------------------------------------------------------------ title

    pub fn desired_title(&self) -> String {
        let name = if self.source_label.is_empty() {
            t(self.lang, "未命名", "untitled")
        } else {
            self.source_label.as_str()
        };
        let dirty = if self.dirty { " *" } else { "" };
        format!(
            "crystal for mini v{} — {}{}",
            crystal_core::PRODUCT_VERSION,
            name,
            dirty
        )
    }

    pub fn update_title(&mut self) {
        let title = self.desired_title();
        if title != self.title_cache {
            self.title_cache = title.clone();
            self.pending_title = Some(title);
        }
    }

    // ------------------------------------------------------------ toasts

    pub fn toast(&mut self, kind: ToastKind, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.toasts.push(Toast {
            text,
            kind,
            born: Instant::now(),
        });
        if self.toasts.len() > 5 {
            let overflow = self.toasts.len() - 5;
            self.toasts.drain(0..overflow);
        }
    }

    // ------------------------------------------------------------ history

    pub fn push_history(&mut self, label: &str) {
        self.undo_stack.push(HistoryEntry {
            label: label.to_string(),
            structure: self.structure.clone(),
            supercell: self.supercell,
            p1_mode: self.p1_mode,
        });
        if self.undo_stack.len() > 50 {
            let overflow = self.undo_stack.len() - 50;
            self.undo_stack.drain(0..overflow);
        }
        self.redo_stack.clear();
        self.dirty = true;
        self.update_title();
    }

    pub fn undo(&mut self) {
        let Some(entry) = self.undo_stack.pop() else {
            self.toast(
                ToastKind::Info,
                t(self.lang, "没有可撤销的操作", "Nothing to undo").to_string(),
            );
            return;
        };
        let current = HistoryEntry {
            label: entry.label.clone(),
            structure: self.structure.clone(),
            supercell: self.supercell,
            p1_mode: self.p1_mode,
        };
        self.redo_stack.push(current);
        if self.redo_stack.len() > 50 {
            let overflow = self.redo_stack.len() - 50;
            self.redo_stack.drain(0..overflow);
        }
        let label = entry.label.clone();
        self.restore_history(entry);
        self.toast(
            ToastKind::Info,
            format!("{}: {label}", t(self.lang, "已撤销", "Undid")),
        );
    }

    pub fn redo(&mut self) {
        let Some(entry) = self.redo_stack.pop() else {
            self.toast(
                ToastKind::Info,
                t(self.lang, "没有可重做的操作", "Nothing to redo").to_string(),
            );
            return;
        };
        let current = HistoryEntry {
            label: entry.label.clone(),
            structure: self.structure.clone(),
            supercell: self.supercell,
            p1_mode: self.p1_mode,
        };
        self.undo_stack.push(current);
        if self.undo_stack.len() > 50 {
            let overflow = self.undo_stack.len() - 50;
            self.undo_stack.drain(0..overflow);
        }
        let label = entry.label.clone();
        self.restore_history(entry);
        self.toast(
            ToastKind::Info,
            format!("{}: {label}", t(self.lang, "已重做", "Redid")),
        );
    }

    fn restore_history(&mut self, entry: HistoryEntry) {
        self.structure = entry.structure;
        self.supercell = entry.supercell;
        self.p1_mode = entry.p1_mode;
        self.dirty = true;
        self.selected_atom = None;
        self.overlays.selected_site = None;
        self.atom_edit = None;
        self.clear_measurement();
        self.clear_analysis_caches();
        self.sync_cell_edit();
        self.cell_edit_error = None;
        self.structure_generation += 1;
        self.rebuild_scene(false);
        self.update_title();
    }

    fn clear_analysis_caches(&mut self) {
        self.xrd_pattern = None;
        self.rdf_result = None;
        self.saed.pattern = None;
        self.saed.error = None;
        self.topology.graph = None;
        self.topology.edges.clear();
        self.topology.local = None;
        self.topology.demo = None;
        self.overlays.topology_lines.clear();
        self.overlays.lattice_plane = None;
    }

    // ------------------------------------------------------------ editing

    /// Rewrites the structure as P1 (every expanded atom becomes an explicit
    /// site) so atom edits are unambiguous and CIF export stays correct.
    fn make_p1(&mut self) {
        if self.p1_mode {
            return;
        }
        let mut sites = Vec::with_capacity(self.structure.atoms.len());
        let mut atoms = Vec::with_capacity(self.structure.atoms.len());
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            let info = get_element(atom.z);
            sites.push(AtomSite {
                label: format!("{}{}", info.symbol, i + 1),
                element: info.symbol.to_string(),
                z: atom.z,
                frac: atom.frac,
                cart: atom.cart,
                occupancy: atom.occupancy as f64,
                uiso: 0.0,
                has_uiso: false,
                disorder_group: String::new(),
                disorder_assembly: String::new(),
                has_cartesian: true,
            });
            atoms.push(Atom {
                frac: atom.frac,
                cart: atom.cart,
                z: atom.z,
                site: i,
                sym_op: 0,
                occupancy: atom.occupancy,
                generated: false,
            });
        }
        self.structure.sites = sites;
        self.structure.atoms = atoms;
        self.structure.symmetry_ops = vec![SymOp::identity()];
        self.structure.symmetry_op_count = 1;
        self.structure.symmetry_expanded = false;
        self.structure.space_group_name = "P 1".to_string();
        self.structure.space_group_number = 1;
        self.structure.hall_name.clear();
        self.p1_mode = true;
    }

    pub fn begin_atom_edit_selected(&mut self) {
        let Some(index) = self.selected_atom else {
            self.toast(
                ToastKind::Info,
                t(self.lang, "请先选择一个原子", "Select an atom first").to_string(),
            );
            return;
        };
        self.begin_atom_edit(index);
    }

    pub fn begin_atom_edit(&mut self, index: usize) {
        let Some(atom) = self.structure.atoms.get(index) else {
            self.toast(
                ToastKind::Info,
                t(self.lang, "请先选择一个原子", "Select an atom first").to_string(),
            );
            return;
        };
        self.atom_edit = Some(AtomEditState::from_atom(index, atom));
    }

    /// Validates and applies the atom editor contents.
    pub fn commit_atom_edit(&mut self, edit: &AtomEditState) {
        let z = atomic_number_from_text(&edit.element);
        if !(1..=118).contains(&z) {
            self.atom_edit = Some(AtomEditState {
                error: Some(t(
                    self.lang,
                    "元素无效：请输入元素符号（如 Fe）、英文名或原子序数 1–118",
                    "Invalid element: enter a symbol (e.g. Fe), English name or atomic number 1–118",
                ).to_string()),
                ..clone_atom_edit(edit)
            });
            return;
        }
        if !(edit.fx.is_finite() && edit.fy.is_finite() && edit.fz.is_finite()) {
            self.atom_edit = Some(AtomEditState {
                error: Some(
                    t(
                        self.lang,
                        "分数坐标必须是有限数值",
                        "Fractional coordinates must be finite",
                    )
                    .to_string(),
                ),
                ..clone_atom_edit(edit)
            });
            return;
        }
        if !(edit.occupancy > 0.0 && edit.occupancy <= 1.0) {
            self.atom_edit = Some(AtomEditState {
                error: Some(
                    t(
                        self.lang,
                        "占有率必须在 (0, 1] 范围内",
                        "Occupancy must lie in (0, 1]",
                    )
                    .to_string(),
                ),
                ..clone_atom_edit(edit)
            });
            return;
        }
        if edit.index >= self.structure.atoms.len() {
            self.atom_edit = None;
            self.toast(
                ToastKind::Error,
                t(self.lang, "原子索引已失效", "Atom index is stale").to_string(),
            );
            return;
        }

        self.push_history("Edit atom");
        self.make_p1();
        let frac = DVec3::new(edit.fx, edit.fy, edit.fz);
        let cart = self.structure.cell.to_cart(frac);
        let info = get_element(z);
        if let Some(atom) = self.structure.atoms.get_mut(edit.index) {
            atom.z = z;
            atom.frac = frac;
            atom.cart = cart;
            atom.occupancy = edit.occupancy as f32;
            atom.site = edit.index;
        }
        if let Some(site) = self.structure.sites.get_mut(edit.index) {
            site.z = z;
            site.element = info.symbol.to_string();
            site.frac = frac;
            site.cart = cart;
            site.occupancy = edit.occupancy;
        }
        self.structure.formula = self.structure.cell_contents.clone();
        refresh_structure(&mut self.structure);
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.structure_generation += 1;
        self.clear_analysis_caches();
        self.rebuild_scene(false);
        self.sync_cell_edit();
        self.atom_edit = None;
        self.update_title();
        self.toast(
            ToastKind::Success,
            t(
                self.lang,
                "原子已更新（结构已转为 P1 展开）",
                "Atom updated (structure expanded to P1)",
            )
            .to_string(),
        );
    }

    pub fn add_atom(&mut self) {
        let z = if (1..=118).contains(&self.new_atom_z) {
            self.new_atom_z
        } else {
            6
        };
        self.push_history("Add atom");
        self.make_p1();
        let index = self.structure.atoms.len();
        let frac = DVec3::new(0.5, 0.5, 0.5);
        let cart = self.structure.cell.to_cart(frac);
        let info = get_element(z);
        self.structure.sites.push(AtomSite {
            label: format!("{}{}", info.symbol, index + 1),
            element: info.symbol.to_string(),
            z,
            frac,
            cart,
            occupancy: 1.0,
            uiso: 0.0,
            has_uiso: false,
            disorder_group: String::new(),
            disorder_assembly: String::new(),
            has_cartesian: true,
        });
        self.structure.atoms.push(Atom {
            frac,
            cart,
            z,
            site: index,
            sym_op: 0,
            occupancy: 1.0,
            generated: false,
        });
        self.structure.formula = self.structure.cell_contents.clone();
        refresh_structure(&mut self.structure);
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.structure_generation += 1;
        self.clear_analysis_caches();
        self.selected_atom = Some(index);
        self.overlays.selected_site = Some(index);
        self.begin_atom_edit(index);
        self.rebuild_scene(false);
        self.sync_cell_edit();
        self.update_title();
        self.toast(
            ToastKind::Success,
            t(
                self.lang,
                "已添加原子（编辑窗口已打开）",
                "Atom added (editor opened)",
            )
            .to_string(),
        );
    }

    pub fn delete_selected_atom(&mut self) {
        let Some(index) = self.selected_atom else {
            return;
        };
        if index >= self.structure.atoms.len() {
            self.selected_atom = None;
            self.overlays.selected_site = None;
            return;
        }
        self.push_history("Delete atom");
        self.make_p1();
        if index < self.structure.atoms.len() {
            self.structure.atoms.remove(index);
        }
        if index < self.structure.sites.len() {
            self.structure.sites.remove(index);
        }
        for (i, atom) in self.structure.atoms.iter_mut().enumerate() {
            atom.site = i;
        }
        self.structure.formula = self.structure.cell_contents.clone();
        refresh_structure(&mut self.structure);
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.structure_generation += 1;
        self.clear_analysis_caches();
        self.selected_atom = None;
        self.overlays.selected_site = None;
        self.atom_edit = None;
        self.rebuild_scene(false);
        self.sync_cell_edit();
        self.update_title();
        self.toast(
            ToastKind::Success,
            t(
                self.lang,
                "已删除原子（结构已转为 P1 展开）",
                "Atom deleted (structure expanded to P1)",
            )
            .to_string(),
        );
    }

    pub fn sync_cell_edit(&mut self) {
        self.cell_edit = CellEditState::from_cell(&self.structure.cell);
        self.cell_edit.focus = false;
    }

    pub fn reset_cell_edit(&mut self) {
        self.cell_edit = CellEditState::from_cell(&self.structure.cell);
        self.cell_edit_error = None;
    }

    pub fn apply_cell_edit(&mut self) {
        let old = self.structure.cell;
        let mut cell = old;
        if let Err(err) = cell.set_from_parameters(
            self.cell_edit.a,
            self.cell_edit.b,
            self.cell_edit.c,
            self.cell_edit.alpha,
            self.cell_edit.beta,
            self.cell_edit.gamma,
        ) {
            self.cell_edit_error = Some(err.clone());
            self.toast(
                ToastKind::Error,
                format!(
                    "{}: {err}",
                    t(self.lang, "晶胞参数无效", "Invalid cell parameters")
                ),
            );
            return;
        }
        let unchanged = (cell.a - old.a).abs() < 1e-10
            && (cell.b - old.b).abs() < 1e-10
            && (cell.c - old.c).abs() < 1e-10
            && (cell.alpha - old.alpha).abs() < 1e-10
            && (cell.beta - old.beta).abs() < 1e-10
            && (cell.gamma - old.gamma).abs() < 1e-10;
        if unchanged {
            self.cell_edit_error = None;
            self.toast(
                ToastKind::Info,
                t(self.lang, "晶胞参数未改变", "Cell parameters unchanged").to_string(),
            );
            return;
        }
        self.push_history("Edit cell");
        self.structure.cell = cell;
        let c = self.structure.cell;
        for atom in &mut self.structure.atoms {
            atom.cart = c.to_cart(atom.frac);
        }
        for site in &mut self.structure.sites {
            site.cart = c.to_cart(site.frac);
            site.has_cartesian = true;
        }
        refresh_structure(&mut self.structure);
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.structure_generation += 1;
        self.clear_analysis_caches();
        self.cell_edit_error = None;
        self.sync_cell_edit();
        self.rebuild_scene(true);
        self.update_title();
        self.toast(
            ToastKind::Success,
            format!(
                "{} · V = {:.2} Å³",
                t(self.lang, "晶胞已更新", "Cell updated"),
                self.structure.cell.volume
            ),
        );
    }

    /// Bakes the current display supercell into the structure (undoable).
    pub fn bake_supercell(&mut self) {
        let reps = IVec3::new(
            self.supercell[0].clamp(1, 8),
            self.supercell[1].clamp(1, 8),
            self.supercell[2].clamp(1, 8),
        );
        if reps.x <= 1 && reps.y <= 1 && reps.z <= 1 {
            self.toast(
                ToastKind::Info,
                t(
                    self.lang,
                    "当前超胞为 1×1×1，无需应用",
                    "Supercell is already 1×1×1",
                )
                .to_string(),
            );
            return;
        }
        if self.structure.is_empty() {
            return;
        }
        let factor = reps.x as i64 * reps.y as i64 * reps.z as i64;
        if self.structure.atoms.len() as i64 * factor > 200_000 {
            self.toast(
                ToastKind::Error,
                t(
                    self.lang,
                    "超胞过大，已取消",
                    "Supercell is too large; cancelled",
                )
                .to_string(),
            );
            return;
        }
        let mut new_structure = make_supercell_structure(&self.structure, reps);
        if new_structure.atoms.is_empty() {
            self.toast(
                ToastKind::Error,
                t(self.lang, "超胞构建失败", "Supercell construction failed").to_string(),
            );
            return;
        }
        self.push_history("Apply supercell");
        // `make_supercell_structure` returns a fully expanded cell; normalise
        // it to P1 so later edits and CIF export stay unambiguous.
        self.structure = std::mem::take(&mut new_structure);
        self.p1_mode = false;
        self.make_p1();
        refresh_structure(&mut self.structure);
        let report = rebuild_bond_table(&mut self.structure, &self.bonding);
        self.bond_report = report;
        self.supercell = [1, 1, 1];
        self.structure_generation += 1;
        self.clear_analysis_caches();
        self.selected_atom = None;
        self.overlays.selected_site = None;
        self.sync_cell_edit();
        self.rebuild_scene(true);
        self.update_title();
        self.toast(
            ToastKind::Success,
            format!(
                "{} · {} {}",
                t(
                    self.lang,
                    "超胞已写入结构",
                    "Supercell applied to structure"
                ),
                self.structure.atoms.len(),
                t(self.lang, "个原子", "atoms")
            ),
        );
    }

    // ------------------------------------------------------------ measurement

    pub fn toggle_measure_mode(&mut self) {
        self.measure_mode = !self.measure_mode;
        self.overlays.show_measurement_points =
            self.measure_mode || !self.measure_points.is_empty();
        if self.measure_mode {
            self.toast(
                ToastKind::Info,
                t(
                    self.lang,
                    "测量模式：依次点击原子（Esc 取消上一点）",
                    "Measure mode: click atoms in order (Esc cancels the last point)",
                )
                .to_string(),
            );
        }
    }

    pub fn set_measure_kind(&mut self, kind: MeasureKind) {
        if self.measure_kind != kind {
            self.measure_kind = kind;
            self.clear_measurement();
        }
    }

    pub fn clear_measurement(&mut self) {
        self.measure_points.clear();
        self.measure_sites.clear();
        self.overlays.measurement_points.clear();
        self.overlays.measurement_labels.clear();
        self.overlays.show_measurement_points = self.measure_mode;
    }

    fn measure_click_at(&mut self, site: usize) {
        let max_points = match self.measure_kind {
            MeasureKind::Distance => 2,
            MeasureKind::Angle => 3,
        };
        if self.measure_points.len() >= max_points {
            self.measure_points.clear();
            self.measure_sites.clear();
        }
        if let Some(atom) = self.structure.atoms.get(site) {
            self.measure_points.push(atom.cart.as_f32().to_array());
            self.measure_sites.push(site);
        }
        self.refresh_measurement();
    }

    pub fn refresh_measurement(&mut self) {
        let mut labels: Vec<([f32; 3], String)> = Vec::new();
        let pts = &self.measure_points;
        for i in 0..pts.len().saturating_sub(1) {
            let d = distance_angstrom(pts[i], pts[i + 1]);
            let mid = [
                (pts[i][0] + pts[i + 1][0]) * 0.5,
                (pts[i][1] + pts[i + 1][1]) * 0.5,
                (pts[i][2] + pts[i + 1][2]) * 0.5,
            ];
            labels.push((mid, format!("{d:.3} Å")));
        }
        if pts.len() == 3 {
            let angle = angle_degrees(pts[0], pts[1], pts[2]);
            labels.push((pts[1], format!("{angle:.1}°")));
        }
        self.overlays.measurement_points = self.measure_points.clone();
        self.overlays.measurement_labels = labels;
        self.overlays.show_measurement_points =
            self.measure_mode || !self.measure_points.is_empty();
    }

    // ------------------------------------------------------------ analysis

    pub fn compute_xrd(&mut self) {
        if self.structure.is_empty() {
            return;
        }
        self.tab = Tab::Analysis;
        self.analysis_tab = AnalysisTab::Xrd;
        let mut params = XrdParams::default();
        params.wavelength = xrd_wavelength(self.xrd_radiation);
        let pattern = compute_powder_xrd(&self.structure, &params);
        let peaks = pattern.peaks.len();
        let truncated = pattern.truncated;
        self.xrd_pattern = Some(pattern);
        self.toast(
            if peaks == 0 {
                ToastKind::Info
            } else {
                ToastKind::Success
            },
            if peaks == 0 {
                t(
                    self.lang,
                    "PXRD：没有满足条件的衍射峰",
                    "PXRD: no reflections matched the limits",
                )
                .to_string()
            } else {
                format!(
                    "{}: {peaks} {}",
                    t(self.lang, "PXRD 已计算", "PXRD computed"),
                    t(self.lang, "个衍射峰", "reflections")
                )
            },
        );
        if truncated {
            self.toast(
                ToastKind::Info,
                t(
                    self.lang,
                    "倒易空间搜索达到上限，结果已截断",
                    "Reciprocal-space search hit its limit; pattern truncated",
                )
                .to_string(),
            );
        }
    }

    pub fn compute_rdf(&mut self) {
        if self.structure.is_empty() {
            return;
        }
        self.tab = Tab::Analysis;
        self.analysis_tab = AnalysisTab::Rdf;
        let params = crystal_core::RdfParams::default();
        let result = compute_rdf(&self.structure, &params);
        let first = result.first_peak_r;
        self.rdf_result = Some(result);
        self.toast(
            ToastKind::Success,
            format!(
                "{} · {} {:.2} Å",
                t(self.lang, "RDF 已计算", "RDF computed"),
                t(self.lang, "第一峰", "first peak"),
                first
            ),
        );
    }

    pub fn compute_saed(&mut self) {
        if self.structure.is_empty() {
            return;
        }
        self.tab = Tab::Analysis;
        self.analysis_tab = AnalysisTab::Saed;
        if self.saed.h == 0 && self.saed.k == 0 && self.saed.l == 0 {
            self.saed.error = Some(
                t(
                    self.lang,
                    "晶带轴不能为 [0 0 0]",
                    "Zone axis cannot be [0 0 0]",
                )
                .to_string(),
            );
            return;
        }
        let params = crystal_core::SaedParams {
            zone_axis: IVec3::new(self.saed.h, self.saed.k, self.saed.l),
            ..crystal_core::SaedParams::default()
        };
        let pattern = compute_saed_pattern(&self.structure, &params);
        let count = pattern.spots.len();
        self.saed.error = None;
        self.saed.pattern = Some(pattern);
        self.toast(
            ToastKind::Success,
            format!(
                "{} · {count} {}",
                t(self.lang, "SAED 已计算", "SAED computed"),
                t(self.lang, "个斑点", "spots")
            ),
        );
    }

    pub fn update_lattice_plane(&mut self) {
        let valid = self.structure.cell.valid;
        let nonzero = !(self.lattice.h == 0 && self.lattice.k == 0 && self.lattice.l == 0);
        if self.lattice.show && valid && nonzero {
            let spec = LatticePlaneSpec {
                h: self.lattice.h,
                k: self.lattice.k,
                l: self.lattice.l,
                offset: self.lattice.offset,
                ..LatticePlaneSpec::default()
            };
            let sc = IVec3::new(
                self.supercell[0].clamp(1, 8),
                self.supercell[1].clamp(1, 8),
                self.supercell[2].clamp(1, 8),
            );
            self.overlays.lattice_plane = build_lattice_plane_mesh(&self.structure.cell, sc, &spec);
        } else {
            self.overlays.lattice_plane = None;
        }
    }

    /// Runs periodic-net topology analysis on the structure's bonds.
    pub fn analyze_topology(&mut self) {
        let edges = self.structure.bonds.clone();
        self.analyze_topology_with(Some(edges), false);
    }

    fn analyze_topology_with(&mut self, edges: Option<Vec<Bond>>, supplied: bool) {
        if self.structure.is_empty() {
            return;
        }
        let edges_vec = match edges {
            Some(edges) => edges,
            None => self.structure.bonds.clone(),
        };
        let graph = analyze_topology(&self.structure, &edges_vec);
        let nets = graph.full_nets.max(graph.families.len() as i64);
        self.tab = Tab::Analysis;
        self.analysis_tab = AnalysisTab::Topology;
        self.topology.error = None;
        self.topology.edges = edges_vec;
        self.topology.graph = Some(graph);
        self.topology.supplied = supplied;
        self.topology.show_lines = true;
        self.topology.show_rings = true;
        let atom_count = self.structure.atoms.len();
        if atom_count == 0 {
            self.topology.atom = 0;
        } else {
            let preferred = self.selected_atom.unwrap_or(0).min(atom_count - 1);
            self.topology.atom = preferred as i32;
        }
        self.analyze_topology_site();
        // Reframe so the net lines and highlighted ring are fully visible.
        self.fit_view();
        self.toast(
            if nets > 0 {
                ToastKind::Success
            } else {
                ToastKind::Info
            },
            format!(
                "{} · {nets} {}",
                t(self.lang, "拓扑分析完成", "Topology analysed"),
                t(self.lang, "个独立网络", "independent nets")
            ),
        );
    }

    /// Recomputes shells and shortest ring for `topology.atom`.
    pub fn analyze_topology_site(&mut self) {
        let atom_count = self.structure.atoms.len();
        if atom_count == 0 {
            self.topology.local = None;
            return;
        }
        let atom = self
            .topology
            .atom
            .clamp(0, atom_count.saturating_sub(1) as i32);
        self.topology.atom = atom;
        let local = self
            .topology
            .graph
            .as_ref()
            .map(|graph| analyze_site(graph, atom));
        self.topology.local = local;
        self.rebuild_topology_lines();
    }

    pub fn load_topology_demo(&mut self, which: &'static str) {
        let base = if which == "7" {
            "dia-c7-axial"
        } else {
            "atc-dia-c5-centers"
        };
        let cif_path = format!("examples/topology/{base}.cif");
        let clnet_path = format!("examples/topology/{base}.clnet");
        let Some(cif) = asset_text(&cif_path) else {
            self.toast(
                ToastKind::Error,
                format!("embedded asset {cif_path} is missing"),
            );
            return;
        };
        let Some(clnet) = asset_text(&clnet_path) else {
            self.toast(
                ToastKind::Error,
                format!("embedded asset {clnet_path} is missing"),
            );
            return;
        };
        match parse_cif_text(cif, &ParseOptions::default()) {
            Ok(structure) => {
                self.set_structure(structure, format!("{base}.cif"), None, false);
            }
            Err(err) => {
                self.toast(
                    ToastKind::Error,
                    format!(
                        "{} {base}: {err}",
                        t(self.lang, "无法解析示例", "Cannot parse example")
                    ),
                );
                return;
            }
        }
        match read_net_edges(clnet, &self.structure) {
            Ok(edges) => {
                self.analyze_topology_with(Some(edges), true);
                self.topology.demo = Some(which);
                self.tab = Tab::Analysis;
                self.analysis_tab = AnalysisTab::Topology;
                self.panel_collapsed = false;
                let nets = self
                    .topology
                    .graph
                    .as_ref()
                    .map(|g| g.full_nets.max(g.families.len() as i64))
                    .unwrap_or(0);
                self.toast(
                    ToastKind::Success,
                    format!(
                        "{} {} · {nets} {}",
                        t(self.lang, "拓扑示例已加载", "Topology demo loaded"),
                        if which == "7" {
                            "7-fold dia-c7-axial"
                        } else {
                            "5-fold atc-dia-c5-centers"
                        },
                        t(self.lang, "个独立网络", "independent nets")
                    ),
                );
            }
            Err(err) => {
                self.toast(
                    ToastKind::Error,
                    format!(
                        "{} {base}.clnet: {err}",
                        t(self.lang, "无法读取网络边", "Cannot read net edges")
                    ),
                );
            }
        }
    }

    /// `--demo <name>`: prepares a real, fully computed view (no fake state)
    /// so screenshots and QA runs can exercise analysis flows without clicks.
    pub fn apply_demo(&mut self, name: &str) {
        self.panel_collapsed = false;
        let key = name.trim().to_ascii_lowercase();
        match key.as_str() {
            "xrd" => {
                self.compute_xrd();
            }
            "rdf" => {
                self.compute_rdf();
            }
            "saed" => {
                self.compute_saed();
            }
            "topology" => {
                self.analyze_topology();
            }
            "topology7" | "7" | "7fold" => {
                self.load_topology_demo("7");
            }
            "topology5" | "5" | "5fold" => {
                self.load_topology_demo("5");
            }
            "measure" | "distance" => {
                self.tab = Tab::Analysis;
                self.analysis_tab = AnalysisTab::Measure;
                self.run_measure_demo(false);
            }
            "angle" => {
                self.tab = Tab::Analysis;
                self.analysis_tab = AnalysisTab::Measure;
                self.run_measure_demo(true);
            }
            "lattice" | "plane" => {
                self.tab = Tab::Analysis;
                self.analysis_tab = AnalysisTab::Lattice;
                self.lattice.show = true;
                self.update_lattice_plane();
            }
            "coordination" | "stats" => {
                self.tab = Tab::Analysis;
                self.analysis_tab = AnalysisTab::Coordination;
            }
            "polyhedra" | "poly" => {
                self.tab = Tab::Polyhedra;
                self.build_polyhedra = true;
                self.view.show_polyhedra = true;
                self.rebuild_scene(false);
            }
            "cell" => {
                self.tab = Tab::Cell;
            }
            "guard" | "unsaved" => {
                // UI-state demo for screenshots: dirty document + open guard.
                self.dirty = true;
                self.update_title();
                self.close_guard = Some(GuardState {
                    action: PendingAction::OpenDialog,
                    error: None,
                });
            }
            "dirty" => {
                self.dirty = true;
                self.update_title();
            }
            other => {
                self.toast(
                    ToastKind::Error,
                    format!(
                        "unknown --demo '{other}' (use xrd|rdf|saed|topology|topology7|topology5|measure|angle|lattice|polyhedra|coordination|cell|guard|dirty)"
                    ),
                );
            }
        }
    }

    fn run_measure_demo(&mut self, angle: bool) {
        self.measure_kind = if angle {
            MeasureKind::Angle
        } else {
            MeasureKind::Distance
        };
        self.measure_mode = true;
        self.measure_points.clear();
        self.measure_sites.clear();
        let atom_count = self.structure.atoms.len();
        if atom_count == 0 {
            return;
        }
        let mut sites: Vec<usize> = Vec::new();
        if let Some(bond) = self.structure.bonds.first() {
            let a = bond.a;
            let b = bond.b;
            if a < atom_count && b < atom_count && a != b {
                if angle {
                    let third = self.structure.bonds.iter().find_map(|other| {
                        if other.a == b && other.b != a && other.b < atom_count && other.b != b {
                            Some(other.b)
                        } else if other.b == b
                            && other.a != a
                            && other.a < atom_count
                            && other.a != b
                        {
                            Some(other.a)
                        } else {
                            None
                        }
                    });
                    if let Some(c) = third {
                        sites = vec![a, b, c];
                    }
                }
                if sites.is_empty() {
                    sites = vec![a, b];
                }
            }
        }
        if sites.is_empty() {
            if angle && atom_count >= 3 {
                sites = vec![0, 1, 2];
            } else if atom_count >= 2 {
                sites = vec![0, 1];
            } else {
                sites = vec![0];
            }
        }
        for site in sites {
            if let Some(atom) = self.structure.atoms.get(site) {
                self.measure_points.push(atom.cart.as_f32().to_array());
                self.measure_sites.push(site);
            }
        }
        self.refresh_measurement();
    }

    pub fn rebuild_topology_lines(&mut self) {
        let mut lines: Vec<([f32; 3], [f32; 3], [u8; 3])> = Vec::new();
        {
            let cell = self.structure.cell;
            if let Some(graph) = &self.topology.graph {
                if self.topology.show_lines {
                    for edge in &self.topology.edges {
                        let Some(pa) = self.structure.atoms.get(edge.a).map(|a| a.cart) else {
                            continue;
                        };
                        let Some(pb_atom) = self.structure.atoms.get(edge.b) else {
                            continue;
                        };
                        let pb = pb_atom.cart + shift_cart(&cell, edge.shift);
                        let net = graph.family.get(edge.a).copied().unwrap_or(0);
                        let packed = crystal_core::net_color(net as i64);
                        let color = [
                            ((packed >> 16) & 0xFF) as u8,
                            ((packed >> 8) & 0xFF) as u8,
                            (packed & 0xFF) as u8,
                        ];
                        lines.push((pa.as_f32().to_array(), pb.as_f32().to_array(), color));
                    }
                }
                if self.topology.show_rings {
                    if let Some(local) = &self.topology.local {
                        let ring = &local.ring_path;
                        if ring.len() >= 2 {
                            for i in 0..ring.len() {
                                let v0 = ring[i];
                                let v1 = ring[(i + 1) % ring.len()];
                                let p0 = cell_vertex_pos(&self.structure, &cell, v0.atom, v0.cell);
                                let p1 = cell_vertex_pos(&self.structure, &cell, v1.atom, v1.cell);
                                if let (Some(a), Some(b)) = (p0, p1) {
                                    lines.push((a, b, [0xF4, 0xC2, 0x6B]));
                                }
                            }
                        }
                    }
                }
            }
        }
        self.overlays.topology_lines = lines;
    }

    // ------------------------------------------------------------ selection and input

    pub fn select_atom(&mut self, site: Option<usize>) {
        let valid = site.filter(|&i| i < self.structure.atoms.len());
        self.selected_atom = valid;
        self.overlays.selected_site = valid;
        if let Some(index) = valid {
            if self.topology.graph.is_some() {
                self.topology.atom = index as i32;
                self.analyze_topology_site();
            }
        }
    }

    pub fn handle_viewport_output(&mut self, out: &ViewportOutput) {
        self.hovered_atom = out.hovered_site;
        self.overlays.hovered_site = out.hovered_site;

        if self.measure_mode {
            if let Some(site) = out.measure_clicked_site {
                self.measure_click_at(site);
            }
        } else if let Some(site) = out.clicked_site {
            self.select_atom(Some(site));
        } else if out.clicked_empty && self.selected_atom.is_some() {
            self.select_atom(None);
        }

        if let Some(site) = out.double_clicked_site {
            let pos = self
                .structure
                .atoms
                .get(site)
                .map(|atom| atom.cart.as_f32().to_array());
            if let Some(pos) = pos {
                if !self.measure_mode {
                    self.select_atom(Some(site));
                    self.view.camera.fit(pos, 4.0);
                }
            }
        }
    }

    fn handle_escape(&mut self) {
        if self.close_guard.is_some() {
            // Esc = Cancel: keep the document and drop the pending action.
            self.resolve_guard(GuardDecision::Cancel, None);
            return;
        }
        if self.library.open {
            self.library.close();
            return;
        }
        if self.atom_edit.is_some() {
            self.atom_edit = None;
            return;
        }
        if self.show_help {
            self.show_help = false;
            return;
        }
        if !self.measure_points.is_empty() {
            self.measure_points.pop();
            self.measure_sites.pop();
            self.refresh_measurement();
            return;
        }
        if self.measure_mode {
            self.measure_mode = false;
            self.overlays.show_measurement_points = false;
            return;
        }
        if self.selected_atom.is_some() {
            self.select_atom(None);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.wants_keyboard_input();
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape {
            self.handle_escape();
            return;
        }
        if typing {
            return;
        }
        // While a modal is open, only Escape applies.
        if self.library.open
            || self.atom_edit.is_some()
            || self.show_help
            || self.close_guard.is_some()
        {
            return;
        }
        let consume = |ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key| {
            ctx.input_mut(|i| i.consume_key(modifiers, key))
        };
        let cmd = egui::Modifiers::COMMAND;
        let none = egui::Modifiers::NONE;

        if consume(ctx, cmd, egui::Key::Z) {
            self.undo();
        }
        if consume(ctx, cmd, egui::Key::Y) {
            self.redo();
        }
        if consume(ctx, cmd | egui::Modifiers::SHIFT, egui::Key::Z) {
            self.redo();
        }
        if consume(ctx, cmd, egui::Key::O) {
            self.request_document_action(PendingAction::OpenDialog);
        }
        if consume(ctx, cmd, egui::Key::L) {
            self.library.open_modal();
        }
        if consume(ctx, cmd, egui::Key::E) {
            self.tab = Tab::Cell;
            self.panel_collapsed = false;
            self.focus_cell_edit = true;
        }
        if consume(ctx, cmd, egui::Key::S) {
            self.export_png_dialog(1);
        }

        if consume(ctx, none, egui::Key::F1) {
            self.show_help = !self.show_help;
        }
        if consume(ctx, none, egui::Key::F2) {
            self.begin_atom_edit_selected();
        }

        let mut handled_key = false;
        if consume(ctx, none, egui::Key::R) || consume(ctx, none, egui::Key::F) {
            self.fit_view();
            handled_key = true;
        }
        if consume(ctx, none, egui::Key::Home) {
            self.reset_view();
            handled_key = true;
        }
        for (key, axis) in [
            (egui::Key::Num0, 0usize),
            (egui::Key::Num1, 1),
            (egui::Key::Num2, 2),
            (egui::Key::Num3, 3),
            (egui::Key::Num4, 4),
            (egui::Key::Num5, 5),
            (egui::Key::Num6, 6),
        ] {
            if consume(ctx, none, key) {
                self.view.camera.set_view_axis(axis);
                handled_key = true;
                break;
            }
        }
        if consume(ctx, none, egui::Key::T) {
            self.cycle_style();
        }
        if consume(ctx, none, egui::Key::P) {
            self.view.camera.orthographic = !self.view.camera.orthographic;
            self.mark_settings_dirty();
        }
        if consume(ctx, none, egui::Key::B) {
            self.view.show_bonds = !self.view.show_bonds;
            self.mark_settings_dirty();
        }
        if consume(ctx, none, egui::Key::C) {
            self.view.show_cell = !self.view.show_cell;
            self.mark_settings_dirty();
        }
        if consume(ctx, none, egui::Key::H) {
            self.view.show_labels = !self.view.show_labels;
            self.mark_settings_dirty();
        }
        if consume(ctx, none, egui::Key::G) {
            self.view.show_legend = !self.view.show_legend;
            self.mark_settings_dirty();
        }
        if consume(ctx, none, egui::Key::L) {
            self.toggle_language();
        }
        if consume(ctx, none, egui::Key::M) {
            self.toggle_measure_mode();
        }
        if consume(ctx, none, egui::Key::Tab) {
            self.panel_collapsed = !self.panel_collapsed;
        }
        let _ = handled_key;
    }

    pub fn pick_and_load_file(&mut self) {
        let dialog = rfd::FileDialog::new()
            .add_filter(
                t(self.lang, "结构文件", "Structure files"),
                &["cif", "xyz", "vesta", "vasp", "poscar", "pdb"],
            )
            .add_filter(t(self.lang, "所有文件", "All files"), &["*"]);
        if let Some(path) = dialog.pick_file() {
            self.load_path(&path);
        }
    }

    // ------------------------------------------------------------ document guard

    /// True for `--smoke-test` / `--shot-ui` runs, which must never block on the
    /// unsaved-changes guard and must never write user settings.
    pub fn capture_run(&self) -> bool {
        self.launch.smoke || self.launch.shot_ui
    }

    /// Entry point for every action that closes or replaces the document
    /// (window close, Open, library entry, dropped file, topology demo).
    ///
    /// Clean documents and capture runs execute the action immediately and
    /// return `true`. A dirty document opens the guard modal with the action
    /// attached and returns `false` (the action is deferred until the user
    /// chooses Save / Discard / Cancel).
    pub fn request_document_action(&mut self, action: PendingAction) -> bool {
        if self.close_guard.is_some() {
            return false;
        }
        if !self.dirty || self.capture_run() {
            self.execute_action(action);
            true
        } else {
            self.close_guard = Some(GuardState {
                action,
                error: None,
            });
            false
        }
    }

    /// Handles a window-close request. Returns `true` when the close must be
    /// cancelled (dirty document outside a capture run) and the guard modal is
    /// shown instead; the guard keeps any action that was already pending.
    pub fn handle_close_request(&mut self, capture_run: bool) -> bool {
        if !self.dirty || capture_run {
            return false;
        }
        if self.close_guard.is_none() {
            self.close_guard = Some(GuardState {
                action: PendingAction::Close,
                error: None,
            });
        }
        true
    }

    /// Runs a deferred action after the guard has been resolved.
    fn execute_action(&mut self, action: PendingAction) {
        match action {
            PendingAction::Close => self.pending_close = true,
            PendingAction::OpenDialog => self.pending_open_dialog = true,
            PendingAction::LoadPath(path) => self.load_path(&path),
            PendingAction::LibraryEntry(entry) => self.load_library_entry(&entry),
            PendingAction::TopologyDemo(which) => self.load_topology_demo(which),
        }
    }

    /// Resolves the open guard with the user's decision.
    ///
    /// For `GuardDecision::Save`, `save_path` is the destination chosen in the
    /// native save dialog (`None` when that dialog was cancelled). The pending
    /// action runs only after a successful CIF write; on cancellation or write
    /// failure the guard stays open with an explanatory message and the
    /// document is left untouched. Returns `true` when the guard was resolved.
    pub fn resolve_guard(&mut self, decision: GuardDecision, save_path: Option<&Path>) -> bool {
        let Some(mut guard) = self.close_guard.take() else {
            return false;
        };
        match decision {
            GuardDecision::Cancel => true,
            GuardDecision::Discard => {
                self.execute_action(guard.action);
                true
            }
            GuardDecision::Save => {
                let Some(path) = save_path else {
                    guard.error = Some(
                        t(
                            self.lang,
                            "已取消保存：操作未执行，当前结构保持不变。",
                            "Save cancelled: the action was not performed and the structure is unchanged.",
                        )
                        .to_string(),
                    );
                    self.close_guard = Some(guard);
                    return false;
                };
                match crate::export::export_structure_cif(&self.structure, path) {
                    Ok(()) => {
                        self.toast(
                            ToastKind::Success,
                            format!(
                                "{}: {}{}",
                                t(self.lang, "已保存 CIF", "Saved CIF"),
                                path.display(),
                                if self.p1_mode {
                                    t(self.lang, "（P1 展开）", " (expanded to P1)")
                                } else {
                                    ""
                                }
                            ),
                        );
                        self.execute_action(guard.action);
                        true
                    }
                    Err(err) => {
                        guard.error = Some(format!(
                            "{}: {err}",
                            t(
                                self.lang,
                                "保存失败：操作未执行，当前结构保持不变。",
                                "Save failed: the action was not performed and the structure is unchanged.",
                            )
                        ));
                        self.close_guard = Some(guard);
                        false
                    }
                }
            }
        }
    }

    /// Default file name offered by the guard's "Save CIF…" dialog.
    pub fn default_cif_name(&self) -> String {
        let base = if !self.structure.block_name.is_empty() {
            self.structure.block_name.as_str()
        } else if !self.structure.title.is_empty() {
            self.structure.title.as_str()
        } else {
            "structure"
        };
        format!("{}.cif", crate::export::safe_file_stem(base))
    }

    /// Reads egui's raw dropped-file list for this frame (explicit user drop;
    /// the path is never guessed or derived from the document).
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<egui::DroppedFile> = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        self.handle_dropped_files_list(&dropped);
    }

    /// Core of drag-and-drop: accepts exactly the first dropped regular file
    /// and routes it through the same guard + loader path as Open. Folders,
    /// missing paths and web-only entries are rejected with a clear toast;
    /// when several files are dropped the first regular file is used and a
    /// toast says so.
    pub fn handle_dropped_files_list(&mut self, dropped: &[egui::DroppedFile]) {
        if self.close_guard.is_some() {
            self.toast(
                ToastKind::Info,
                t(
                    self.lang,
                    "请先处理“未保存的修改”对话框，再拖放文件。",
                    "Resolve the unsaved-changes dialog before dropping another file.",
                )
                .to_string(),
            );
            return;
        }
        let Some(path) = first_regular_dropped_file(dropped) else {
            self.toast(
                ToastKind::Error,
                t(
                    self.lang,
                    "只能拖放单个本地结构文件（文件夹、缺失路径和网页条目会被忽略）。",
                    "Drop a single local structure file (folders, missing paths and web-only entries are ignored).",
                )
                .to_string(),
            );
            return;
        };
        if dropped.len() > 1 {
            self.toast(
                ToastKind::Info,
                format!(
                    "{}{}",
                    t(
                        self.lang,
                        "一次只加载第一个拖放的文件：",
                        "Only the first dropped file is loaded: ",
                    ),
                    crate::widgets::clamp_text(&file_name_of(&path), 64)
                ),
            );
        }
        self.request_document_action(PendingAction::LoadPath(path));
    }

    // ------------------------------------------------------------ exports

    pub fn export_png_dialog(&mut self, scale: u32) {
        let base = crate::export::default_screenshot_name(&self.structure, "crystal-for-mini");
        let default_name = if scale >= 2 {
            base.replace(".png", "-2x.png")
        } else {
            base
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        self.export_png_to(&path, scale);
    }

    pub fn export_png_to(&mut self, path: &Path, scale: u32) {
        let scale = scale.clamp(1, 2);
        let mut view = self.view.clone();
        view.supersample = scale;
        let size = [1600u32, 1000u32];
        match crate::export::export_png(
            path,
            &self.scene,
            &self.structure,
            &view,
            &self.overlays,
            size,
        ) {
            Ok(()) => self.toast(
                ToastKind::Success,
                format!(
                    "{}: {} ({}×{}, {}×)",
                    t(self.lang, "已导出 PNG", "PNG exported"),
                    path.display(),
                    size[0],
                    size[1],
                    scale
                ),
            ),
            Err(err) => self.toast(
                ToastKind::Error,
                format!(
                    "{}: {err}",
                    t(self.lang, "PNG 导出失败", "PNG export failed")
                ),
            ),
        }
    }

    pub fn export_cif_dialog(&mut self) {
        let default_name = self.default_cif_name();
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CIF", &["cif"])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        self.export_cif_to(&path);
    }

    pub fn export_cif_to(&mut self, path: &Path) {
        match crate::export::export_structure_cif(&self.structure, path) {
            Ok(()) => self.toast(
                ToastKind::Success,
                format!(
                    "{}: {}{}",
                    t(self.lang, "已导出 CIF", "CIF exported"),
                    path.display(),
                    if self.p1_mode {
                        t(self.lang, "（P1 展开）", " (expanded to P1)")
                    } else {
                        ""
                    }
                ),
            ),
            Err(err) => self.toast(
                ToastKind::Error,
                format!(
                    "{}: {err}",
                    t(self.lang, "CIF 导出失败", "CIF export failed")
                ),
            ),
        }
    }

    pub fn export_xyz_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("XYZ", &["xyz"])
            .set_file_name("structure.xyz")
            .save_file()
        else {
            return;
        };
        self.export_xyz_to(&path);
    }

    pub fn export_xyz_to(&mut self, path: &Path) {
        match crate::export::export_structure_xyz(&self.structure, path) {
            Ok(()) => self.toast(
                ToastKind::Success,
                format!(
                    "{}: {}",
                    t(self.lang, "已导出 XYZ", "XYZ exported"),
                    path.display()
                ),
            ),
            Err(err) => self.toast(
                ToastKind::Error,
                format!(
                    "{}: {err}",
                    t(self.lang, "XYZ 导出失败", "XYZ export failed")
                ),
            ),
        }
    }

    pub fn export_xrd_csv_dialog(&mut self) {
        let Some(pattern) = self.xrd_pattern.clone() else {
            self.toast(
                ToastKind::Info,
                t(
                    self.lang,
                    "请先计算 PXRD 图谱",
                    "Compute the PXRD pattern first",
                )
                .to_string(),
            );
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("pxrd-pattern.csv")
            .save_file()
        else {
            return;
        };
        match crate::export::export_xrd_csv(&pattern, &path) {
            Ok(()) => self.toast(
                ToastKind::Success,
                format!(
                    "{}: {}",
                    t(self.lang, "已导出 PXRD CSV", "PXRD CSV exported"),
                    path.display()
                ),
            ),
            Err(err) => self.toast(
                ToastKind::Error,
                format!(
                    "{}: {err}",
                    t(self.lang, "CSV 导出失败", "CSV export failed")
                ),
            ),
        }
    }

    // ------------------------------------------------------------ capture

    fn handle_capture(&mut self, ctx: &egui::Context) {
        if !self.capture.active {
            return;
        }
        let started = *self.capture.started.get_or_insert_with(Instant::now);
        self.capture.frames += 1;

        let shot = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            if !self.capture.saved && !self.capture.failed {
                if let Some(path) = self.capture.path.clone() {
                    match save_color_image(&path, &image) {
                        Ok(()) => {
                            self.capture.saved = true;
                            eprintln!("UI screenshot saved: {}", path.display());
                        }
                        Err(err) => {
                            self.capture.failed = true;
                            self.capture.error = Some(err.clone());
                            eprintln!("UI screenshot failed: {err}");
                        }
                    }
                } else {
                    self.capture.saved = true;
                }
            }
        }

        if !self.capture.requested
            && self.capture.frames >= 8
            && started.elapsed().as_millis() >= 250
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            self.capture.requested = true;
        }

        let timed_out = started.elapsed().as_secs_f32() > 12.0 || self.capture.frames > 900;
        let settled = self.capture.saved || self.capture.failed;
        let close_now = if self.capture.is_smoke {
            (settled && self.capture.frames >= 14) || timed_out
        } else {
            settled || timed_out
        };
        if close_now {
            if !self.capture.finished {
                self.capture.finished = true;
                self.capture.active = false;
                if timed_out && !settled {
                    eprintln!("UI screenshot timed out; closing window");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else {
            ctx.request_repaint();
        }
    }

    // ------------------------------------------------------------ panic containment

    /// Records a panic caught at the frame boundary (review R-5).
    ///
    /// The panic hook in `main.rs` (or the test harness's default hook) has
    /// already reported the panic; this turns it into user-visible state: a
    /// bounded, dismissible recovery banner plus an error toast. The first
    /// panic always toasts; afterwards at most one toast every two seconds so
    /// a per-frame panic cannot spam the UI. The banner is always refreshed
    /// with the newest message and occurrence count so the user sees that
    /// something happened. Returns `true` when a new toast was emitted.
    pub fn handle_caught_panic(&mut self, payload: &(dyn std::any::Any + Send)) -> bool {
        self.panic_count = self.panic_count.saturating_add(1);
        let message = panic_payload_message(payload);
        self.panic_notice = Some(message.clone());
        let now = Instant::now();
        let recently_toasted = self
            .last_panic_toast
            .map(|prev| now.duration_since(prev).as_secs_f32() < 2.0)
            .unwrap_or(false);
        // The first panic always toasts; afterwards at most one toast every
        // two seconds, so a per-frame panic cannot flood the toast stack.
        if recently_toasted {
            return false;
        }
        self.last_panic_toast = Some(now);
        let text = format!(
            "{} · {} (#{})",
            t(
                self.lang,
                "界面遇到内部错误，已恢复并继续运行",
                "The interface hit an internal error and recovered"
            ),
            crate::widgets::clamp_text(&message, 96),
            self.panic_count
        );
        self.toast(ToastKind::Error, text);
        true
    }

    /// Dismisses the recovery banner (the user acknowledged the error).
    pub fn clear_panic_notice(&mut self) {
        self.panic_notice = None;
    }

    /// Runs `body` with the same panic containment used at the frame boundary:
    /// a panic is caught, converted into recovery state via
    /// [`Self::handle_caught_panic`] and never unwinds into egui/eframe.
    /// Returns `true` when a panic was caught. This is the exact mechanism the
    /// `eframe::App::update` wrapper uses, exposed so the caught-panic path can
    /// be unit-tested with a deliberately panicking body.
    pub fn run_contained(app: &mut Self, body: impl FnOnce(&mut Self)) -> bool {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(app))) {
            Ok(()) => false,
            Err(payload) => {
                app.handle_caught_panic(payload.as_ref());
                true
            }
        }
    }
}

fn clone_atom_edit(edit: &AtomEditState) -> AtomEditState {
    AtomEditState {
        index: edit.index,
        element: edit.element.clone(),
        fx: edit.fx,
        fy: edit.fy,
        fz: edit.fz,
        occupancy: edit.occupancy,
        error: None,
        focus: false,
    }
}

// ---------------------------------------------------------------- eframe::App

impl eframe::App for CrystalApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Panic containment (review R-5): a panic anywhere in the frame body is
        // caught here. egui's own frame stays consistent because the unwind is
        // contained inside the closure passed to `ctx.run`, so the next frame
        // (and the window close button) keeps working. The panic hook in
        // `main.rs` has already written the diagnostic to panic.log/stderr.
        if Self::run_contained(self, |app| app.update_inner(ctx, frame)) {
            ctx.request_repaint();
            // Keep capture runs robust: if the fallible body panicked before
            // reaching the capture state machine, advance it here so a
            // --smoke-test / --shot-ui run still saves its screenshot and exits.
            if self.capture.active {
                self.handle_capture(ctx);
            }
        }
        if self.panic_notice.is_some() {
            // Drawn outside the fallible body so the recovery banner is visible
            // even if the same frame panics again.
            self.panic_banner_ui(ctx);
        }
    }
}

impl CrystalApp {
    /// Fallible frame body: toolbar, panels, viewport, modals and capture.
    /// Only ever called from the `eframe::App::update` wrapper above, which
    /// contains panics raised here.
    fn update_inner(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_count += 1;
        let dt = ctx.input(|i| i.stable_dt).clamp(1e-4, 1.0);
        self.perf.record(dt);

        // Smoke tests and UI-capture runs must never block on the unsaved-
        // changes guard and must never scribble over the user's persisted
        // settings, so those runs bypass the guard and skip settings writes.
        let capture_run = self.capture_run();
        if ctx.input(|i| i.viewport().close_requested()) {
            if capture_run {
                // Let eframe close the window (capture runs exit 0).
            } else if self.handle_close_request(capture_run) {
                // Unsaved edits: cancel this close and ask what to do.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.request_repaint();
            } else {
                self.save_settings_now();
            }
        }

        // Explicit user drop of a local file (first regular file only).
        self.handle_dropped_files(ctx);

        self.handle_shortcuts(ctx);

        egui::TopBottomPanel::top("cm-topbar")
            .frame(theme::toolbar_frame())
            .exact_height(theme::TOPBAR_HEIGHT)
            .show(ctx, |ui| self.top_bar(ui));

        egui::TopBottomPanel::bottom("cm-statusbar")
            .frame(theme::status_frame())
            .exact_height(theme::STATUSBAR_HEIGHT)
            .show(ctx, |ui| self.status_bar(ui));

        if self.panel_collapsed {
            egui::SidePanel::left("cm-rail-collapsed")
                .exact_width(28.0)
                .resizable(false)
                .frame(theme::rail_frame())
                .show(ctx, |ui| self.rail_collapsed(ui));
        } else {
            egui::SidePanel::left("cm-rail")
                .exact_width(theme::RAIL_WIDTH)
                .resizable(false)
                .frame(theme::rail_frame())
                .show(ctx, |ui| self.rail(ui));
            egui::SidePanel::left("cm-panel")
                .resizable(true)
                .default_width(352.0)
                .width_range(304.0..=500.0)
                .frame(theme::panel_frame())
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("cm-panel-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.panel_content(ui));
                });
        }

        // Coalesced rebuilds requested while dragging a slider.
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        if self.pending_rebond && !pointer_down {
            self.pending_rebond = false;
            self.apply_bonding();
        }
        if self.scene_dirty && !pointer_down {
            self.rebuild_scene(false);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::INK))
            .show(ctx, |ui| {
                let out = crate::viewport::draw_viewport(
                    ui,
                    &mut self.view,
                    &self.scene,
                    &self.structure,
                    &mut self.overlays,
                    self.measure_mode,
                );
                self.handle_viewport_output(&out);
                self.paint_viewport_chrome(ui, &out);
            });

        // Modals on top of everything.
        self.atom_edit_modal(ctx);
        self.help_modal(ctx);
        if let Some(entry) = self.library.show(ctx, self.lang) {
            // Library loads go through the guard: a dirty document is never
            // silently replaced.
            self.request_document_action(PendingAction::LibraryEntry(entry));
        }
        self.close_guard_modal(ctx);
        self.draw_toasts(ctx);

        // Deferred window actions resolved by the guard (or executed directly).
        if self.pending_close {
            self.pending_close = false;
            if !capture_run {
                self.save_settings_now();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.pending_open_dialog {
            self.pending_open_dialog = false;
            // Native picker runs after this frame's UI; only an explicit user
            // choice in the dialog can load a file.
            self.pick_and_load_file();
        }

        if let Some(title) = self.pending_title.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        self.handle_capture(ctx);

        if self.settings_dirty
            && !capture_run
            && self.last_settings_save.elapsed().as_millis() > 700
            && !ctx.input(|i| i.pointer.any_down())
        {
            self.save_settings_now();
        }

        if self.view.auto_rotate || self.view.camera.auto_rotate {
            ctx.request_repaint();
        }
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angle_and_distance_are_euclidean() {
        let d = distance_angstrom([0.0, 0.0, 0.0], [3.0, 4.0, 0.0]);
        assert!((d - 5.0).abs() < 1e-5);
        let a = angle_degrees([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((a - 90.0).abs() < 1e-4);
        let b = angle_degrees([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        assert!((b - 180.0).abs() < 1e-3);
    }

    #[test]
    fn tab_args_round_trip() {
        for tab in Tab::ALL {
            assert_eq!(Tab::from_arg(tab.arg()), Some(tab));
        }
        assert_eq!(Tab::from_arg("appearance"), Some(Tab::Atoms));
        assert_eq!(Tab::from_arg("measure"), Some(Tab::Analysis));
        assert_eq!(Tab::from_arg("nope"), None);
    }

    #[test]
    fn settings_style_background_round_trip() {
        for style in [
            DisplayStyle::BallStick,
            DisplayStyle::SpaceFilling,
            DisplayStyle::Polyhedra,
        ] {
            assert_eq!(style_from_settings(style_to_settings(style)), style);
        }
        for index in 0..=4u8 {
            assert_eq!(background_index(background_from_index(index)), index);
        }
    }

    // ------------------------------------------------------------ headless app tests

    fn asset_path(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(rel)
    }

    fn headless_with(rel: &str) -> CrystalApp {
        CrystalApp::new_headless(LaunchOptions {
            scene: Some(asset_path(rel)),
            ..LaunchOptions::default()
        })
    }

    fn library_entry(file: &str) -> crystal_core::LibraryEntry {
        crate::library_ui::library_entries()
            .into_iter()
            .find(|e| e.file == file)
            .unwrap_or_else(|| panic!("library entry {file} not found"))
    }

    #[test]
    fn atom_editing_undo_redo_round_trip() {
        let mut app = headless_with("examples/quartz.cif");
        assert_eq!(app.structure.atoms.len(), 9, "quartz expands to 9 atoms");
        assert!(!app.p1_mode);
        assert!(!app.dirty);

        // Add atom: expands to P1, selects it and opens the editor.
        app.add_atom();
        assert_eq!(app.structure.atoms.len(), 10);
        assert!(app.p1_mode);
        assert!(app.dirty);
        assert!(app.atom_edit.is_some());
        assert_eq!(app.selected_atom, Some(9));
        app.atom_edit = None;

        // Edit the new atom into Fe at (0.25, 0.25, 0.25).
        let edit = AtomEditState {
            index: 9,
            element: "Fe".into(),
            fx: 0.25,
            fy: 0.25,
            fz: 0.25,
            occupancy: 1.0,
            error: None,
            focus: false,
        };
        app.commit_atom_edit(&edit);
        assert_eq!(app.structure.atoms[9].z, 26);
        assert_eq!(app.structure.atoms[9].site, 9);
        assert_eq!(app.structure.sites[9].element, "Fe");
        assert!(app.structure.element_counts.contains_key(&26));
        assert!(app.atom_edit.is_none());
        assert_eq!(app.undo_stack.len(), 2);

        // Delete it again.
        app.select_atom(Some(9));
        app.delete_selected_atom();
        assert_eq!(app.structure.atoms.len(), 9);
        assert!(app.selected_atom.is_none());
        assert_eq!(app.undo_stack.len(), 3);

        // Undo delete -> edit -> add.
        app.undo();
        assert_eq!(app.structure.atoms.len(), 10);
        assert_eq!(app.structure.atoms[9].z, 26);
        app.undo();
        assert_eq!(app.structure.atoms.len(), 10);
        assert_eq!(app.structure.atoms[9].z, 6);
        app.undo();
        assert_eq!(app.structure.atoms.len(), 9);
        assert!(!app.p1_mode);
        assert!(app.undo_stack.is_empty());

        // Redo the add.
        app.redo();
        assert_eq!(app.structure.atoms.len(), 10);
        assert!(app.p1_mode);
        assert!(!app.redo_stack.is_empty());
    }

    #[test]
    fn atom_edit_validation_rejects_bad_input() {
        let mut app = headless_with("examples/quartz.cif");
        app.begin_atom_edit(0);
        let mut edit = app.atom_edit.take().expect("editor state");
        edit.element = "NotAnElement".into();
        app.commit_atom_edit(&edit);
        assert!(app
            .atom_edit
            .as_ref()
            .and_then(|e| e.error.as_ref())
            .is_some());
        assert!(!app.p1_mode, "invalid edit must not touch the structure");
        assert_eq!(app.undo_stack.len(), 0);

        let mut edit = app.atom_edit.take().unwrap();
        edit.element = "Si".into();
        edit.occupancy = 0.0;
        app.commit_atom_edit(&edit);
        assert!(app.atom_edit.is_some());
        assert!(!app.p1_mode);

        let mut edit = app.atom_edit.take().unwrap();
        edit.occupancy = 1.0;
        edit.fx = f64::NAN;
        app.commit_atom_edit(&edit);
        assert!(app.atom_edit.is_some());
        assert!(!app.p1_mode);
        app.atom_edit = None;
    }

    #[test]
    fn cell_edit_validates_applies_and_undoes() {
        let mut app = headless_with("examples/quartz.cif");
        let old_volume = app.structure.cell.volume;
        let old_cart = app.structure.atoms[0].cart;
        app.cell_edit = CellEditState {
            a: 5.5,
            b: 5.5,
            c: 5.5,
            alpha: 90.0,
            beta: 90.0,
            gamma: 90.0,
            focus: false,
        };
        app.apply_cell_edit();
        assert!(app.cell_edit_error.is_none());
        assert!((app.structure.cell.a - 5.5).abs() < 1e-9);
        assert!((app.structure.cell.gamma - 90.0).abs() < 1e-9);
        assert!((app.structure.cell.volume - old_volume).abs() > 1.0);
        assert_ne!(app.structure.atoms[0].cart, old_cart);
        assert_eq!(app.undo_stack.len(), 1);
        assert!(app.dirty);

        // Invalid edit is rejected and leaves the structure untouched.
        app.cell_edit = CellEditState {
            a: 5.5,
            b: 5.5,
            c: 5.5,
            alpha: 90.0,
            beta: 90.0,
            gamma: 200.0,
            focus: false,
        };
        app.apply_cell_edit();
        assert!(app.cell_edit_error.is_some());
        assert!((app.structure.cell.gamma - 90.0).abs() < 1e-9);
        assert_eq!(app.undo_stack.len(), 1);

        // Undo restores the original cell and Cartesian positions.
        app.undo();
        assert!((app.structure.cell.a - 4.9134).abs() < 1e-6);
        assert!((app.structure.cell.volume - old_volume).abs() < 1e-6);
        assert!(app.cell_edit_error.is_none());
    }

    #[test]
    fn supercell_bake_is_undoable() {
        let mut app = headless_with("library/halite.cif");
        let base_atoms = app.structure.atoms.len();
        let base_a = app.structure.cell.a;
        assert!(base_atoms >= 8);
        app.supercell = [2, 1, 1];
        app.bake_supercell();
        assert_eq!(app.structure.atoms.len(), base_atoms * 2);
        assert!((app.structure.cell.a - base_a * 2.0).abs() < 1e-6);
        assert!(app.p1_mode);
        assert_eq!(app.supercell, [1, 1, 1]);
        assert_eq!(app.undo_stack.len(), 1);
        app.undo();
        assert_eq!(app.structure.atoms.len(), base_atoms);
        assert!((app.structure.cell.a - base_a).abs() < 1e-6);
        assert_eq!(app.supercell, [2, 1, 1]);
        assert!(!app.p1_mode);
    }

    #[test]
    fn topology_demos_report_seven_and_five_nets() {
        let mut app = headless_with("library/halite.cif");
        app.apply_demo("topology7");
        let graph = app.topology.graph.as_ref().expect("topology graph");
        assert_eq!(graph.full_nets.max(graph.families.len() as i64), 7);
        assert!(app.topology.supplied);
        assert!(!app.overlays.topology_lines.is_empty());
        assert_eq!(app.tab, Tab::Analysis);
        assert_eq!(app.analysis_tab, AnalysisTab::Topology);
        let local = app.topology.local.as_ref().expect("local topology");
        assert_eq!(local.ring, 6, "dia shortest ring is 6");
        assert_eq!(local.shells.first().copied(), Some(4));

        app.apply_demo("topology5");
        let graph = app.topology.graph.as_ref().unwrap();
        assert_eq!(graph.full_nets.max(graph.families.len() as i64), 5);
        assert!(!app.overlays.topology_lines.is_empty());

        // Bond-derived analysis on a normal crystal must not panic.
        app.load_library_entry(&library_entry("halite.cif"));
        app.analyze_topology();
        assert!(app.topology.graph.is_some());
        assert!(!app.topology.supplied);
    }

    #[test]
    fn analysis_demos_compute_real_results() {
        let mut app = headless_with("library/halite.cif");

        app.apply_demo("xrd");
        let xrd = app.xrd_pattern.as_ref().expect("xrd pattern");
        let reflection = xrd
            .peaks
            .iter()
            .find(|p| (p.two_theta - 31.69).abs() < 0.1)
            .expect("halite 200 reflection near 31.69 deg");
        assert!(
            (reflection.d_spacing - 2.820).abs() < 0.01,
            "d(200) = {}",
            reflection.d_spacing
        );
        assert_eq!(app.analysis_tab, AnalysisTab::Xrd);

        app.apply_demo("rdf");
        let rdf = app.rdf_result.as_ref().expect("rdf result");
        assert!(
            (rdf.first_peak_r - 2.82).abs() < 0.1,
            "RDF first peak {}",
            rdf.first_peak_r
        );
        assert_eq!(app.analysis_tab, AnalysisTab::Rdf);

        app.apply_demo("saed");
        let saed = app.saed.pattern.as_ref().expect("saed pattern");
        assert!(saed.spots.len() > 5);
        assert_eq!(app.analysis_tab, AnalysisTab::Saed);

        app.apply_demo("measure");
        assert_eq!(app.measure_points.len(), 2);
        let d = distance_angstrom(app.measure_points[0], app.measure_points[1]);
        assert!((d - 2.82).abs() < 0.05, "first halite bond = {d}");
        assert!(!app.overlays.measurement_labels.is_empty());

        app.apply_demo("angle");
        assert_eq!(app.measure_points.len(), 3);
        let labels = &app.overlays.measurement_labels;
        assert!(labels.iter().any(|(_, s)| s.ends_with('°')));
        assert!(labels.iter().any(|(_, s)| s.ends_with('Å')));
        app.clear_measurement();
        assert!(app.measure_points.is_empty());
        assert!(app.overlays.measurement_labels.is_empty());

        app.apply_demo("lattice");
        assert!(app.overlays.lattice_plane.is_some());
        assert_eq!(app.analysis_tab, AnalysisTab::Lattice);

        app.apply_demo("polyhedra");
        assert!(app.build_polyhedra);
        assert!(
            !app.poly_metrics.is_empty(),
            "halite has octahedral Na/Cl polyhedra"
        );
        assert!(app.scene.stats.polyhedra > 0);
    }

    #[test]
    fn library_entry_loads_from_embedded_assets() {
        let mut app = headless_with("examples/quartz.cif");
        let entry = library_entry("spinel.cif");
        app.load_library_entry(&entry);
        assert!(app.from_library);
        assert!(
            app.structure.atoms.len() > 20,
            "spinel atoms: {}",
            app.structure.atoms.len()
        );
        assert!(app.source_label.contains("spinel.cif"));
        assert!(!app.dirty);
        assert!(app.undo_stack.is_empty());
        assert!(app.scene.atoms.len() >= app.structure.atoms.len());

        // Every embedded library entry must parse through the same code path.
        for e in crate::library_ui::library_entries() {
            let text = crate::library_ui::library_cif_text(&e.file)
                .unwrap_or_else(|| panic!("missing embedded {}", e.file));
            let parsed = parse_cif_text(text, &ParseOptions::default());
            assert!(
                parsed.is_ok(),
                "library entry {} failed to parse: {:?}",
                e.file,
                parsed.err()
            );
        }
    }

    #[test]
    fn title_tracks_structure_and_dirty_state() {
        let mut app = headless_with("examples/quartz.cif");
        let title = app.desired_title();
        assert!(title.starts_with("crystal for mini v1.0.0 — "), "{title}");
        assert!(title.ends_with("quartz.cif"), "{title}");
        assert!(!title.ends_with('*'));
        app.add_atom();
        assert!(app.desired_title().ends_with(" *"));
        app.atom_edit = None;
        app.undo();
        // Undo keeps the dirty marker: the document history diverged from disk.
        assert!(app.desired_title().ends_with(" *"));
        assert!(
            app.pending_title.is_some() || app.title_cache.starts_with("crystal for mini v1.0.0")
        );
    }

    #[test]
    fn keyboard_shortcuts_are_programmatic_and_modal_safe() {
        let mut app = headless_with("examples/quartz.cif");
        let ctx = egui::Context::default();
        let press = |ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |_| {});
        };

        let before = app.view.show_bonds;
        press(&ctx, egui::Key::B, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.view.show_bonds, !before);

        let before = app.view.style;
        press(&ctx, egui::Key::T, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.view.style, before.next());

        let before = app.view.show_cell;
        press(&ctx, egui::Key::C, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.view.show_cell, !before);

        let before = app.view.show_labels;
        press(&ctx, egui::Key::H, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.view.show_labels, !before);

        // Ctrl+Z / Ctrl+Y after an edit.
        app.add_atom();
        app.atom_edit = None;
        assert_eq!(app.structure.atoms.len(), 10);
        press(&ctx, egui::Key::Z, egui::Modifiers::COMMAND);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.structure.atoms.len(), 9);
        press(&ctx, egui::Key::Y, egui::Modifiers::COMMAND);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.structure.atoms.len(), 10);

        // Plain "Z" without Ctrl must not undo.
        press(&ctx, egui::Key::Z, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.structure.atoms.len(), 10);

        // Language, measurement mode and panel collapse.
        assert_eq!(app.lang, Lang::Zh);
        press(&ctx, egui::Key::L, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.lang, Lang::En);
        press(&ctx, egui::Key::M, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert!(app.measure_mode);
        press(&ctx, egui::Key::Tab, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert!(app.panel_collapsed);

        // F1 opens help; while a modal is open, other shortcuts are ignored.
        press(&ctx, egui::Key::F1, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert!(app.show_help);
        let before = app.view.show_bonds;
        press(&ctx, egui::Key::B, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert_eq!(app.view.show_bonds, before);
        // Escape closes the modal first.
        press(&ctx, egui::Key::Escape, egui::Modifiers::NONE);
        app.handle_shortcuts(&ctx);
        assert!(!app.show_help);
    }

    #[test]
    fn settings_capture_and_language_toggle() {
        let mut app = headless_with("library/halite.cif");
        assert_eq!(app.lang, Lang::Zh);
        app.toggle_language();
        assert_eq!(app.lang, Lang::En);
        app.view.atom_scale = 0.5;
        app.view.show_labels = true;
        app.bonding.tolerance = 1.3;
        app.include_boundary = true;
        app.supercell = [2, 2, 1];
        app.tab = Tab::Render;
        let captured = app.collect_settings();
        assert_eq!(captured.lang, "en");
        assert_eq!(captured.tab, "render");
        assert!((captured.atom_scale - 0.5).abs() < 1e-6);
        assert!(captured.show_labels);
        assert!((captured.bonding_tolerance - 1.3).abs() < 1e-6);
        assert!(captured.include_boundary);
        assert_eq!(captured.supercell, [2, 2, 1]);
        let mut sanitized = captured.clone();
        sanitized.sanitize();
        assert_eq!(sanitized, captured);
    }

    // ------------------------------------------------------------ unsaved-changes guard + drops

    /// A dirty document (one added atom, editor state cleared).
    fn dirty_app() -> CrystalApp {
        let mut app = headless_with("examples/quartz.cif");
        app.add_atom();
        app.atom_edit = None;
        assert!(app.dirty);
        assert_eq!(app.structure.atoms.len(), 10);
        app
    }

    fn drop_entry(path: Option<PathBuf>) -> egui::DroppedFile {
        egui::DroppedFile {
            path,
            ..egui::DroppedFile::default()
        }
    }

    /// Unique path inside the system temp directory (the UI test crate has no
    /// external temp-dir dependency).
    fn unique_temp_path(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("crystal-mini-ui-tests-{}-{n}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir.join(format!("{label}.cif"))
    }

    #[test]
    fn clean_document_actions_execute_immediately() {
        let mut app = headless_with("examples/quartz.cif");
        assert!(!app.dirty);
        assert!(!app.capture_run());

        // Dropped-file load on a clean document: immediate, no guard.
        let halite = asset_path("library/halite.cif");
        assert!(app.request_document_action(PendingAction::LoadPath(halite)));
        assert!(app.close_guard.is_none());
        assert_eq!(app.source_label, "halite.cif");
        assert_eq!(app.structure.atoms.len(), 8);
        assert!(!app.dirty);

        // Library entry on a clean document: immediate, no guard.
        let entry = library_entry("spinel.cif");
        assert!(app.request_document_action(PendingAction::LibraryEntry(entry)));
        assert!(app.close_guard.is_none());
        assert!(app.from_library);
        assert!(app.source_label.contains("spinel.cif"));
        assert!(app.structure.atoms.len() > 20);

        // Close on a clean document: immediate request, no guard.
        assert!(app.request_document_action(PendingAction::Close));
        assert!(app.pending_close);
        assert!(app.close_guard.is_none());
    }

    #[test]
    fn dirty_guard_cancel_keeps_document_and_cancels_action() {
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::Close));
        let guard = app.close_guard.as_ref().expect("guard modal state");
        assert_eq!(guard.action, PendingAction::Close);
        assert!(guard.error.is_none());
        assert!(!app.pending_close, "close must be deferred");
        // Cancel keeps the document and drops the pending action.
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert!(app.close_guard.is_none());
        assert!(!app.pending_close);
        assert_eq!(app.structure.atoms.len(), 10);
        assert_eq!(app.source_label, "quartz.cif");
        assert!(app.dirty);

        // Cancel for a dropped-file load keeps the current document too.
        let halite = asset_path("library/halite.cif");
        assert!(!app.request_document_action(PendingAction::LoadPath(halite.clone())));
        assert!(matches!(
            app.close_guard.as_ref().map(|g| &g.action),
            Some(PendingAction::LoadPath(_))
        ));
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert!(app.close_guard.is_none());
        assert_eq!(app.source_label, "quartz.cif");
        assert_eq!(app.structure.atoms.len(), 10);

        // While the guard is open, further requests are ignored.
        assert!(!app.request_document_action(PendingAction::LoadPath(halite.clone())));
        assert!(!app.request_document_action(PendingAction::OpenDialog));
        let guard = app.close_guard.as_ref().expect("guard still open");
        assert!(matches!(guard.action, PendingAction::LoadPath(_)));
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert!(app.close_guard.is_none());
    }

    #[test]
    fn dirty_guard_discard_continues_each_action() {
        // Close.
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::Close));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert!(app.pending_close);

        // Dropped file.
        let mut app = dirty_app();
        let halite = asset_path("library/halite.cif");
        assert!(!app.request_document_action(PendingAction::LoadPath(halite)));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert_eq!(app.source_label, "halite.cif");
        assert_eq!(app.structure.atoms.len(), 8);
        assert!(!app.dirty, "loading a new document clears the dirty state");
        assert!(
            app.undo_stack.is_empty(),
            "history belongs to the old document"
        );

        // Library entry.
        let mut app = dirty_app();
        let entry = library_entry("spinel.cif");
        assert!(!app.request_document_action(PendingAction::LibraryEntry(entry)));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert!(app.from_library);
        assert!(app.source_label.contains("spinel.cif"));
        assert!(!app.dirty);

        // Topology demo.
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::TopologyDemo("7")));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert_eq!(
            app.topology.graph.as_ref().map(|g| g.full_nets),
            Some(7),
            "discarding the guard continues with the 7-fold demo"
        );
        assert!(!app.dirty);

        // Open dialog: discarding only requests the native dialog; the current
        // document stays loaded until a file is actually chosen.
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::OpenDialog));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert!(app.pending_open_dialog);
        assert_eq!(app.structure.atoms.len(), 10);
        assert_eq!(app.source_label, "quartz.cif");
    }

    #[test]
    fn dirty_guard_save_writes_cif_then_continues() {
        // Save + close.
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::Close));
        let path = unique_temp_path("close-save");
        assert!(app.resolve_guard(GuardDecision::Save, Some(&path)));
        assert!(path.is_file(), "CIF written to {}", path.display());
        let text = std::fs::read_to_string(&path).expect("read saved CIF");
        assert!(
            text.starts_with("data_") || text.contains("data_"),
            "saved file must be a CIF data block, got: {}",
            text.lines().next().unwrap_or("")
        );
        assert!(
            text.contains("_cell_length_a"),
            "saved CIF carries the unit cell"
        );
        assert!(app.close_guard.is_none());
        assert!(app.pending_close);
        assert!(
            app.dirty,
            "saving a copy does not silently clean the document"
        );
        let _ = std::fs::remove_file(&path);

        // Save + continue with a dropped-file load.
        let mut app = dirty_app();
        let halite = asset_path("library/halite.cif");
        assert!(!app.request_document_action(PendingAction::LoadPath(halite)));
        let path = unique_temp_path("load-save");
        assert!(app.resolve_guard(GuardDecision::Save, Some(&path)));
        assert!(path.is_file());
        assert!(app.close_guard.is_none());
        assert_eq!(app.source_label, "halite.cif");
        assert_eq!(app.structure.atoms.len(), 8);
        assert!(!app.dirty);
        let _ = std::fs::remove_file(&path);

        // Save + continue with a library entry.
        let mut app = dirty_app();
        let entry = library_entry("halite.cif");
        assert!(!app.request_document_action(PendingAction::LibraryEntry(entry)));
        let path = unique_temp_path("library-save");
        assert!(app.resolve_guard(GuardDecision::Save, Some(&path)));
        assert!(path.is_file());
        assert!(app.from_library);
        assert_eq!(app.structure.atoms.len(), 8);
        assert!(app.close_guard.is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dirty_guard_save_cancel_or_failure_blocks_action() {
        // Native save dialog cancelled: no save, no action, guard stays open.
        let mut app = dirty_app();
        assert!(!app.request_document_action(PendingAction::Close));
        assert!(!app.resolve_guard(GuardDecision::Save, None));
        let guard = app.close_guard.as_ref().expect("guard stays open");
        assert!(
            guard.error.is_some(),
            "cancellation is explained in the modal"
        );
        assert_eq!(guard.action, PendingAction::Close);
        assert!(!app.pending_close);
        assert_eq!(app.structure.atoms.len(), 10);

        // Failed save (target directory does not exist): action not executed.
        let bad_dir = std::env::temp_dir().join(format!(
            "crystal-mini-ui-missing-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&bad_dir);
        let bad = bad_dir.join("nested").join("out.cif");
        assert!(!app.resolve_guard(GuardDecision::Save, Some(&bad)));
        let guard = app.close_guard.as_ref().expect("guard stays open");
        let message = guard.error.as_deref().unwrap_or("");
        assert!(
            message.contains("保存失败") || message.contains("Save failed"),
            "failure is explained in the modal: {message}"
        );
        assert!(!app.pending_close);
        assert!(!bad.exists(), "no partial CIF is left behind");

        // The user can still discard afterwards and continue.
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.close_guard.is_none());
        assert!(app.pending_close);
        assert_eq!(app.structure.atoms.len(), 10);
    }

    #[test]
    fn dropped_files_accept_only_the_first_regular_file() {
        let dir = std::env::temp_dir().join(format!("crystal-mini-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create drop test dir");
        let file_a = dir.join("a.cif");
        let file_b = dir.join("b.cif");
        std::fs::write(&file_a, "data_a\n").expect("write a");
        std::fs::write(&file_b, "data_b\n").expect("write b");

        // Pure selection helper.
        assert!(first_regular_dropped_file(&[]).is_none());
        assert_eq!(
            first_regular_dropped_file(&[drop_entry(Some(file_a.clone()))]),
            Some(file_a.clone())
        );
        assert_eq!(
            first_regular_dropped_file(&[
                drop_entry(Some(dir.clone())),
                drop_entry(Some(file_a.clone()))
            ]),
            Some(file_a.clone()),
            "folders are skipped in favour of the first regular file"
        );
        assert_eq!(
            first_regular_dropped_file(&[
                drop_entry(Some(file_a.clone())),
                drop_entry(Some(file_b.clone()))
            ]),
            Some(file_a.clone()),
            "the first regular file wins"
        );
        assert!(
            first_regular_dropped_file(&[drop_entry(Some(dir.join("missing.cif")))]).is_none(),
            "missing paths are rejected"
        );
        assert!(
            first_regular_dropped_file(&[drop_entry(None)]).is_none(),
            "web-only entries without a local path are rejected"
        );

        // Clean document: first regular file is loaded directly.
        let halite = asset_path("library/halite.cif");
        let mut app = headless_with("examples/quartz.cif");
        app.handle_dropped_files_list(&[drop_entry(Some(dir.clone())), drop_entry(Some(halite))]);
        assert_eq!(app.source_label, "halite.cif");
        assert_eq!(app.structure.atoms.len(), 8);
        assert!(app.close_guard.is_none());

        // Multiple dropped files: the first regular file wins, with a toast note.
        let mut app = headless_with("examples/quartz.cif");
        app.handle_dropped_files_list(&[
            drop_entry(Some(asset_path("library/halite.cif"))),
            drop_entry(Some(asset_path("library/spinel.cif"))),
        ]);
        assert_eq!(app.source_label, "halite.cif");
        assert!(app
            .toasts
            .iter()
            .any(|toast| toast.text.contains("第一个") || toast.text.contains("first dropped")));

        // Nothing droppable: clear error toast, document untouched.
        let mut app = headless_with("examples/quartz.cif");
        let before = app.source_label.clone();
        app.handle_dropped_files_list(&[drop_entry(None)]);
        assert_eq!(app.source_label, before);
        assert!(app
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error));
        app.toasts.clear();
        app.handle_dropped_files_list(&[]);
        assert_eq!(app.source_label, before);
        assert!(app
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error));

        // Dirty document: drop is deferred behind the guard; cancel keeps it.
        let mut app = dirty_app();
        app.handle_dropped_files_list(&[drop_entry(Some(asset_path("library/halite.cif")))]);
        assert!(matches!(
            app.close_guard.as_ref().map(|g| &g.action),
            Some(PendingAction::LoadPath(_))
        ));
        assert_eq!(app.source_label, "quartz.cif");
        // A second drop while the guard is open is ignored with a toast.
        app.handle_dropped_files_list(&[drop_entry(Some(asset_path("library/spinel.cif")))]);
        assert_eq!(
            app.close_guard.as_ref().map(|g| &g.action),
            Some(&PendingAction::LoadPath(asset_path("library/halite.cif")))
        );
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert_eq!(app.source_label, "quartz.cif");
        assert_eq!(app.structure.atoms.len(), 10);
        // Discard continues with the dropped file.
        app.handle_dropped_files_list(&[drop_entry(Some(asset_path("library/halite.cif")))]);
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert_eq!(app.source_label, "halite.cif");
        assert_eq!(app.structure.atoms.len(), 8);

        // A dropped file that cannot be parsed is rejected without losing the
        // current (clean) document.
        let mut app = headless_with("examples/quartz.cif");
        app.handle_dropped_files_list(&[drop_entry(Some(file_a.clone()))]);
        assert_eq!(app.source_label, "quartz.cif");
        assert!(app
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_close_request_is_intercepted_only_when_dirty() {
        // Clean document: close proceeds normally, no guard.
        let mut app = headless_with("examples/quartz.cif");
        assert!(!app.handle_close_request(false));
        assert!(app.close_guard.is_none());

        // Dirty document: close is cancelled and the guard asks what to do.
        let mut app = dirty_app();
        assert!(app.handle_close_request(false));
        let guard = app.close_guard.as_ref().expect("guard opened for close");
        assert_eq!(guard.action, PendingAction::Close);
        assert!(!app.pending_close, "the window must not close yet");
        // A second close request while the guard is open does not replace it.
        assert!(app.handle_close_request(false));
        assert_eq!(
            app.close_guard.as_ref().map(|g| &g.action),
            Some(&PendingAction::Close)
        );
        // Cancel keeps the window and the document.
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert!(app.close_guard.is_none());
        assert!(!app.pending_close);
        assert_eq!(app.structure.atoms.len(), 10);

        // A close request while another guarded action is pending keeps that action.
        let halite = asset_path("library/halite.cif");
        assert!(!app.request_document_action(PendingAction::LoadPath(halite)));
        assert!(app.handle_close_request(false));
        assert!(matches!(
            app.close_guard.as_ref().map(|g| &g.action),
            Some(PendingAction::LoadPath(_))
        ));
        assert!(app.resolve_guard(GuardDecision::Cancel, None));

        // Discard resolves the close: the window is asked to close.
        assert!(app.handle_close_request(false));
        assert!(app.resolve_guard(GuardDecision::Discard, None));
        assert!(app.pending_close);
        assert!(app.close_guard.is_none());

        // Capture runs never intercept the close request.
        let mut capture = CrystalApp::new_headless(LaunchOptions {
            scene: Some(asset_path("examples/quartz.cif")),
            smoke: true,
            ..LaunchOptions::default()
        });
        capture.add_atom();
        capture.atom_edit = None;
        assert!(capture.dirty);
        assert!(!capture.handle_close_request(true));
        assert!(capture.close_guard.is_none());
    }

    #[test]
    fn capture_runs_bypass_the_guard() {
        let mut app = CrystalApp::new_headless(LaunchOptions {
            scene: Some(asset_path("examples/quartz.cif")),
            smoke: true,
            ..LaunchOptions::default()
        });
        assert!(app.capture_run());
        app.add_atom();
        app.atom_edit = None;
        assert!(app.dirty);
        assert!(app.request_document_action(PendingAction::Close));
        assert!(app.close_guard.is_none());
        assert!(app.pending_close);

        let mut app = CrystalApp::new_headless(LaunchOptions {
            scene: Some(asset_path("examples/quartz.cif")),
            shot_ui: true,
            ..LaunchOptions::default()
        });
        assert!(app.capture_run());
        app.add_atom();
        app.atom_edit = None;
        let halite = asset_path("library/halite.cif");
        assert!(app.request_document_action(PendingAction::LoadPath(halite)));
        assert!(app.close_guard.is_none());
        assert_eq!(app.source_label, "halite.cif");
    }

    #[test]
    fn caught_panic_becomes_bounded_notice_and_is_rate_limited() {
        let mut app = headless_with("examples/quartz.cif");
        assert_eq!(app.panic_count, 0);
        assert!(app.panic_notice.is_none());

        // First panic: banner + one error toast, payload sanitised and bounded.
        let payload: Box<dyn std::any::Any + Send> = Box::new("boom\ncontrol\u{0007}chars");
        assert!(
            app.handle_caught_panic(payload.as_ref()),
            "first panic emits a toast + banner"
        );
        assert_eq!(app.panic_count, 1);
        let notice = app.panic_notice.clone().expect("banner message");
        assert!(notice.contains("boom"));
        assert!(!notice.contains('\n') && !notice.contains('\u{0007}'));
        assert!(notice.chars().count() <= PANIC_MESSAGE_MAX_CHARS + 1);
        assert_eq!(
            app.toasts
                .iter()
                .filter(|toast| toast.kind == ToastKind::Error)
                .count(),
            1
        );
        assert!(app.toasts.iter().any(|toast| toast.text.contains("boom")));

        // Immediate repeats update the banner/count but are rate-limited.
        for _ in 0..5 {
            let payload: Box<dyn std::any::Any + Send> = Box::new("repeat");
            assert!(
                !app.handle_caught_panic(payload.as_ref()),
                "repeated panics are rate-limited"
            );
        }
        assert_eq!(app.panic_count, 6);
        assert_eq!(app.panic_notice.as_deref(), Some("repeat"));
        assert_eq!(
            app.toasts
                .iter()
                .filter(|toast| toast.kind == ToastKind::Error)
                .count(),
            1,
            "no toast spam during the rate-limit window"
        );

        // Non-string payloads still produce a usable message.
        let payload: Box<dyn std::any::Any + Send> = Box::new(42u32);
        let _ = app.handle_caught_panic(payload.as_ref());
        assert_eq!(app.panic_notice.as_deref(), Some("unknown panic payload"));
        assert_eq!(app.panic_count, 7);

        // After the rate-limit window another toast is allowed.
        app.last_panic_toast = Some(Instant::now() - std::time::Duration::from_secs(5));
        let payload: Box<dyn std::any::Any + Send> = Box::new(String::from("later"));
        assert!(app.handle_caught_panic(payload.as_ref()));
        assert_eq!(
            app.toasts
                .iter()
                .filter(|toast| toast.kind == ToastKind::Error)
                .count(),
            2
        );

        // The banner can be dismissed and the document stays usable.
        app.clear_panic_notice();
        assert!(app.panic_notice.is_none());
        assert_eq!(app.structure.atoms.len(), 9);
        assert_eq!(app.panic_count, 8);
    }

    #[test]
    fn frame_containment_converts_panic_into_recovery_state() {
        let mut app = headless_with("examples/quartz.cif");
        // A panicking body is contained; valid state changes made before the
        // panic survive, and the recovery banner/counter/toast are set.
        let caught = CrystalApp::run_contained(&mut app, |app| {
            app.tab = Tab::Atoms;
            panic!("contained frame panic");
        });
        assert!(caught);
        assert_eq!(app.panic_count, 1);
        assert!(app
            .panic_notice
            .as_deref()
            .unwrap_or("")
            .contains("contained frame panic"));
        assert_eq!(app.tab, Tab::Atoms);
        assert!(app
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error));

        // A normal body is untouched: nothing caught, no extra recovery state.
        let caught = CrystalApp::run_contained(&mut app, |app| {
            app.tab = Tab::Cell;
        });
        assert!(!caught);
        assert_eq!(app.panic_count, 1);
        assert_eq!(app.tab, Tab::Cell);
        // The app still works for real document actions afterwards.
        assert!(app.request_document_action(PendingAction::Close));
        assert!(app.pending_close);
    }

    #[test]
    fn panic_payload_message_is_printable_and_bounded() {
        let long = format!("{}\n\t{}", "a".repeat(1000), "b".repeat(1000));
        let message = panic_payload_message(&long);
        assert!(!message.contains('\n') && !message.contains('\t'));
        assert!(message.chars().count() <= PANIC_MESSAGE_MAX_CHARS + 1);
        let empty = String::new();
        assert_eq!(panic_payload_message(&empty), "unknown panic");
        let number: u32 = 5;
        assert_eq!(panic_payload_message(&number), "unknown panic payload");
    }

    #[test]
    fn ui_screenshot_is_written_atomically() {
        let path = unique_temp_path("ui-shot");
        // An existing target survives a failed capture (no truncation).
        std::fs::write(&path, b"previous content").unwrap();
        let bad = egui::ColorImage {
            size: [2, 2],
            pixels: Vec::new(),
        };
        assert!(save_color_image(&path, &bad).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"previous content",
            "failed capture must not truncate the existing target"
        );

        // A valid image atomically replaces the target with a valid PNG.
        let image = egui::ColorImage::new([4, 3], egui::Color32::from_rgb(10, 20, 30));
        save_color_image(&path, &image).expect("save screenshot");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(
            u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            4
        );
        assert_eq!(
            u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
            3
        );
        let dir = path.parent().expect("temp dir");
        let leftovers: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "no temp leftovers: {leftovers:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn guard_demo_opens_modal_state_and_cancel_keeps_document() {
        let mut app = headless_with("examples/quartz.cif");
        app.apply_demo("guard");
        assert!(app.dirty);
        let guard = app
            .close_guard
            .as_ref()
            .expect("guard demo opens the modal");
        assert_eq!(guard.action, PendingAction::OpenDialog);
        assert!(app.desired_title().ends_with(" *"));
        assert_eq!(app.structure.atoms.len(), 9);
        assert!(!app.request_document_action(PendingAction::Close));
        assert!(app.resolve_guard(GuardDecision::Cancel, None));
        assert!(app.close_guard.is_none());
        assert_eq!(app.structure.atoms.len(), 9);
        // Missing-blocking escape path: Escape resolves the guard as Cancel.
        app.apply_demo("guard");
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |_| {});
        app.handle_shortcuts(&ctx);
        assert!(app.close_guard.is_none());
        assert!(app.dirty);
        assert_eq!(app.structure.atoms.len(), 9);
    }
}
