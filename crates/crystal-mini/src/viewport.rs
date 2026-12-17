//! Interactive CPU viewport painted through `egui::Painter`, plus the shared
//! display model (styles, palettes, atom radii, cell wireframe, picking) used by
//! both the interactive view and the deterministic software renderer.
//!
//! The viewport never touches OpenGL directly: spheres are shaded triangle fans
//! in a single egui mesh, bonds are gradient quads, polyhedra are translucent
//! triangles, and all of it is depth-sorted back-to-front before painting.

use std::cmp::Ordering;

use crystal_core::elements::get_element;
use crystal_core::math::{DVec3, Vec3};
use crystal_core::scene::SceneModel;
use crystal_core::structure::Structure;
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Pos2, Rect, Stroke, StrokeKind, TextureId,
};

use crate::camera::{CameraFrame, OrbitCamera};

// ------------------------------------------------------------------ styles

/// How the scene is represented in the viewport.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DisplayStyle {
    BallStick,
    SpaceFilling,
    Polyhedra,
}

impl DisplayStyle {
    /// Cycle to the next display style (keyboard `T` / toolbar button).
    pub fn next(self) -> Self {
        match self {
            DisplayStyle::BallStick => DisplayStyle::SpaceFilling,
            DisplayStyle::SpaceFilling => DisplayStyle::Polyhedra,
            DisplayStyle::Polyhedra => DisplayStyle::BallStick,
        }
    }
}

/// Studio background presets. Names follow the DESIGN.md contract.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackgroundPreset {
    Obsidian,
    Paper,
    Sapphire,
    Gallery,
    Parchment,
}

/// Every background preset in display order (used by tests and docs).
#[cfg(test)]
pub(crate) const ALL_BACKGROUNDS: [BackgroundPreset; 5] = [
    BackgroundPreset::Obsidian,
    BackgroundPreset::Paper,
    BackgroundPreset::Sapphire,
    BackgroundPreset::Gallery,
    BackgroundPreset::Parchment,
];

#[cfg(test)]
pub(crate) const ALL_STYLES: [DisplayStyle; 3] = [
    DisplayStyle::BallStick,
    DisplayStyle::SpaceFilling,
    DisplayStyle::Polyhedra,
];

/// Complete colour script for a background preset, shared by both renderers.
#[derive(Clone, Copy, Debug)]
pub struct BgPalette {
    pub center: [f32; 3],
    pub edge: [f32; 3],
    pub bottom: [f32; 3],
    pub glow: [f32; 3],
    pub glow_strength: f32,
    pub light: bool,
    pub vignette: f32,
    pub text: [f32; 3],
    pub text_soft: [f32; 3],
    pub cell_outer: [f32; 3],
    pub cell_outer_alpha: f32,
    pub cell_inner: [f32; 3],
    pub cell_inner_alpha: f32,
    pub axis: [[f32; 3]; 3],
    pub legend_bg: [f32; 4],
    pub legend_border: [f32; 4],
    pub pill_bg: [f32; 4],
    pub accent: [f32; 3],
    pub hover: [f32; 3],
    pub measure: [f32; 3],
}

const ACCENT: [f32; 3] = [0.275, 0.741, 0.816];
const HOVER: [f32; 3] = [0.66, 0.92, 0.97];
const GOLD: [f32; 3] = [0.98, 0.78, 0.38];

pub fn palette(preset: BackgroundPreset) -> BgPalette {
    let dark_axes = [[1.0, 0.44, 0.42], [0.48, 0.88, 0.55], [0.44, 0.68, 1.0]];
    let light_axes = [[0.80, 0.22, 0.20], [0.13, 0.56, 0.26], [0.16, 0.38, 0.80]];
    match preset {
        BackgroundPreset::Obsidian => BgPalette {
            center: [0.043, 0.062, 0.082],
            edge: [0.008, 0.012, 0.018],
            bottom: [0.004, 0.006, 0.010],
            glow: [0.10, 0.32, 0.42],
            glow_strength: 0.20,
            light: false,
            vignette: 0.62,
            text: [0.90, 0.93, 0.96],
            text_soft: [0.62, 0.69, 0.77],
            cell_outer: [0.64, 0.76, 0.86],
            cell_outer_alpha: 0.62,
            cell_inner: [0.50, 0.60, 0.72],
            cell_inner_alpha: 0.30,
            axis: dark_axes,
            legend_bg: [0.040, 0.055, 0.075, 0.82],
            legend_border: [0.28, 0.36, 0.46, 0.75],
            pill_bg: [0.030, 0.040, 0.055, 0.88],
            accent: ACCENT,
            hover: HOVER,
            measure: GOLD,
        },
        BackgroundPreset::Paper => BgPalette {
            center: [0.985, 0.988, 0.992],
            edge: [0.882, 0.905, 0.932],
            bottom: [0.845, 0.872, 0.905],
            glow: [1.0, 1.0, 1.0],
            glow_strength: 0.16,
            light: true,
            vignette: 0.28,
            text: [0.09, 0.115, 0.15],
            text_soft: [0.32, 0.37, 0.44],
            cell_outer: [0.18, 0.26, 0.36],
            cell_outer_alpha: 0.62,
            cell_inner: [0.30, 0.38, 0.48],
            cell_inner_alpha: 0.30,
            axis: light_axes,
            legend_bg: [0.99, 0.995, 1.0, 0.88],
            legend_border: [0.62, 0.68, 0.75, 0.78],
            pill_bg: [0.99, 0.995, 1.0, 0.92],
            accent: [0.11, 0.52, 0.62],
            hover: [0.05, 0.38, 0.48],
            measure: [0.72, 0.47, 0.06],
        },
        BackgroundPreset::Sapphire => BgPalette {
            center: [0.055, 0.13, 0.29],
            edge: [0.010, 0.028, 0.085],
            bottom: [0.006, 0.016, 0.050],
            glow: [0.18, 0.42, 0.85],
            glow_strength: 0.28,
            light: false,
            vignette: 0.58,
            text: [0.90, 0.94, 0.99],
            text_soft: [0.62, 0.72, 0.88],
            cell_outer: [0.72, 0.82, 0.98],
            cell_outer_alpha: 0.62,
            cell_inner: [0.55, 0.68, 0.90],
            cell_inner_alpha: 0.30,
            axis: dark_axes,
            legend_bg: [0.030, 0.060, 0.140, 0.82],
            legend_border: [0.32, 0.46, 0.72, 0.75],
            pill_bg: [0.020, 0.040, 0.100, 0.88],
            accent: ACCENT,
            hover: HOVER,
            measure: GOLD,
        },
        BackgroundPreset::Gallery => BgPalette {
            center: [0.155, 0.122, 0.095],
            edge: [0.040, 0.032, 0.026],
            bottom: [0.024, 0.019, 0.016],
            glow: [0.52, 0.38, 0.20],
            glow_strength: 0.24,
            light: false,
            vignette: 0.62,
            text: [0.97, 0.94, 0.89],
            text_soft: [0.78, 0.72, 0.63],
            cell_outer: [0.86, 0.80, 0.70],
            cell_outer_alpha: 0.58,
            cell_inner: [0.74, 0.68, 0.58],
            cell_inner_alpha: 0.28,
            axis: dark_axes,
            legend_bg: [0.070, 0.055, 0.042, 0.82],
            legend_border: [0.42, 0.35, 0.26, 0.75],
            pill_bg: [0.050, 0.040, 0.032, 0.88],
            accent: [0.42, 0.78, 0.82],
            hover: [0.72, 0.93, 0.95],
            measure: GOLD,
        },
        BackgroundPreset::Parchment => BgPalette {
            center: [0.972, 0.935, 0.842],
            edge: [0.838, 0.762, 0.628],
            bottom: [0.770, 0.690, 0.550],
            glow: [1.0, 0.95, 0.80],
            glow_strength: 0.16,
            light: true,
            vignette: 0.30,
            text: [0.17, 0.12, 0.07],
            text_soft: [0.38, 0.30, 0.20],
            cell_outer: [0.36, 0.26, 0.16],
            cell_outer_alpha: 0.62,
            cell_inner: [0.46, 0.36, 0.25],
            cell_inner_alpha: 0.28,
            axis: light_axes,
            legend_bg: [0.985, 0.955, 0.880, 0.88],
            legend_border: [0.62, 0.52, 0.38, 0.78],
            pill_bg: [0.985, 0.960, 0.900, 0.92],
            accent: [0.13, 0.48, 0.55],
            hover: [0.08, 0.36, 0.42],
            measure: [0.70, 0.44, 0.05],
        },
    }
}

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Studio backdrop colour at normalised coordinates `nx, ny` in `[-0.5, 0.5]`
/// (`nx = x / width - 0.5`, `ny = y / height - 0.5`).
pub fn background_color(p: &BgPalette, nx: f32, ny: f32) -> [f32; 3] {
    let rx = nx * 1.08;
    let ry = ny * 1.12;
    let r = (rx * rx + ry * ry).sqrt();
    let t = (r * 1.72).clamp(0.0, 1.0);
    let s = t * t * (3.0 - 2.0 * t);
    let mut c = lerp3(p.center, p.edge, s);
    let bottom = smoothstep(0.0, 0.5, ny) * 0.58;
    c = lerp3(c, p.bottom, bottom);
    let gx = nx - 0.11;
    let gy = ny + 0.10;
    let g = (-(gx * gx * 11.0 + gy * gy * 13.0)).exp() * p.glow_strength;
    c[0] += p.glow[0] * g;
    c[1] += p.glow[1] * g;
    c[2] += p.glow[2] * g;
    [
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
    ]
}

/// Multiplicative vignette factor at normalised coordinates `nx, ny`.
pub fn vignette_factor(p: &BgPalette, nx: f32, ny: f32) -> f32 {
    let x = nx * 2.0;
    let y = ny * 2.0;
    let r = (x * x * 0.85 + y * y * 0.95).sqrt();
    1.0 - p.vignette * smoothstep(0.45, 1.35, r)
}

// ------------------------------------------------------------------ state

/// Everything the Render panel controls. All fields are public; the UI keeps
/// `camera.fov_deg/auto_rotate/rotate_speed` in sync with the state fields.
#[derive(Clone, Debug)]
pub struct ViewState {
    pub camera: OrbitCamera,
    pub style: DisplayStyle,
    /// Multiplier on the van der Waals radius for ball-and-stick / polyhedra.
    pub atom_scale: f32,
    /// Bond radius in Å.
    pub bond_radius: f32,
    pub show_bonds: bool,
    pub show_cell: bool,
    pub show_subcell: bool,
    pub show_labels: bool,
    pub show_legend: bool,
    pub show_axes: bool,
    pub gem_mode: bool,
    pub show_ao: bool,
    pub show_vignette: bool,
    pub background: BackgroundPreset,
    // ---- additive fields (coordinate with ui-shell) ----
    /// Vertical field of view (degrees, 20..80). Authoritative over `camera.fov_deg`.
    pub fov_deg: f32,
    /// Auto-rotation toggle. Authoritative over `camera.auto_rotate`.
    pub auto_rotate: bool,
    /// Auto-rotation speed in degrees per second.
    pub rotate_speed: f32,
    /// Opacity of polyhedron faces (0.03..0.95).
    pub polyhedron_opacity: f32,
    /// Draw polyhedra built into the scene (also drawn in Polyhedra style).
    pub show_polyhedra: bool,
    /// Draw polyhedron edges.
    pub show_polyhedron_edges: bool,
    /// Draw measurement markers and labels from `ViewOverlays`.
    pub show_measurements: bool,
    /// Transparent background for software PNG export (ignored interactively).
    pub transparent_background: bool,
    /// 1 = off, 2 = 2x2 supersampling (software renderer only).
    pub supersample: u32,
    /// Per-element visibility, indexed by `z - 1`.
    pub element_visible: [bool; 119],
    /// Per-element radius multiplier, indexed by `z - 1`; `<= 0` hides the element.
    pub element_radius_scale: [f32; 119],
    /// Maximum number of atom labels drawn at once.
    pub label_max_count: usize,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            camera: OrbitCamera::new(),
            style: DisplayStyle::BallStick,
            atom_scale: 0.32,
            bond_radius: 0.07,
            show_bonds: true,
            show_cell: true,
            show_subcell: true,
            show_labels: false,
            show_legend: true,
            show_axes: true,
            gem_mode: false,
            show_ao: true,
            show_vignette: true,
            background: BackgroundPreset::Obsidian,
            fov_deg: crate::camera::DEFAULT_FOV_DEG,
            auto_rotate: false,
            rotate_speed: crate::camera::DEFAULT_ROTATE_SPEED,
            polyhedron_opacity: 0.26,
            show_polyhedra: true,
            show_polyhedron_edges: true,
            show_measurements: true,
            transparent_background: false,
            supersample: 1,
            element_visible: [true; 119],
            element_radius_scale: [1.0; 119],
            label_max_count: 240,
        }
    }
}

impl ViewState {
    /// Copy the authoritative state fields into the camera (and clamp them).
    pub fn sync_camera(&mut self) {
        self.fov_deg = if self.fov_deg.is_finite() {
            self.fov_deg
                .clamp(crate::camera::MIN_FOV_DEG, crate::camera::MAX_FOV_DEG)
        } else {
            crate::camera::DEFAULT_FOV_DEG
        };
        self.camera.set_fov(self.fov_deg);
        self.camera.auto_rotate = self.auto_rotate;
        if self.rotate_speed.is_finite() {
            self.camera.rotate_speed = self.rotate_speed.clamp(-360.0, 360.0);
        }
        self.auto_rotate = self.camera.auto_rotate;
        self.rotate_speed = self.camera.rotate_speed;
        self.atom_scale = if self.atom_scale.is_finite() {
            self.atom_scale.clamp(0.02, 1.5)
        } else {
            0.32
        };
        self.bond_radius = if self.bond_radius.is_finite() {
            self.bond_radius.clamp(0.008, 0.8)
        } else {
            0.07
        };
        self.polyhedron_opacity = if self.polyhedron_opacity.is_finite() {
            self.polyhedron_opacity.clamp(0.02, 0.96)
        } else {
            0.26
        };
        self.supersample = self.supersample.clamp(1, 2);
    }

    /// Set the field of view on both the state and the camera.
    pub fn set_fov(&mut self, fov_deg: f32) {
        self.fov_deg = if fov_deg.is_finite() {
            fov_deg.clamp(crate::camera::MIN_FOV_DEG, crate::camera::MAX_FOV_DEG)
        } else {
            crate::camera::DEFAULT_FOV_DEG
        };
        self.camera.set_fov(self.fov_deg);
    }

    /// Fit the camera to the visible atoms, including their display radii so
    /// spheres are never clipped at the border. Empty scenes fall back to a
    /// sensible default frame.
    pub fn fit_to_scene(&mut self, scene: &SceneModel) {
        let mut bounds = crystal_core::math::Aabb::default();
        for atom in &scene.atoms {
            let r = atom_radius_world(self, atom.z, self.style);
            if r > 0.0 && atom.pos.x.is_finite() && atom.pos.y.is_finite() && atom.pos.z.is_finite()
            {
                bounds.expand_radius(atom.pos, r);
            }
        }
        if !bounds.is_valid() {
            if scene.bounds.is_valid() {
                bounds = scene.bounds;
            } else {
                self.camera.fit([0.0; 3], 8.0);
                return;
            }
        }
        let center = bounds.center();
        let radius = bounds.radius().max(0.5);
        self.camera.fit(center.to_array(), radius);
    }

    /// Fit the camera to everything that is drawn: visible atoms with their
    /// display radii, plus the unit-cell / supercell wireframe block when the
    /// cell is shown. This is the fit the UI "Fit view" button and the CLI
    /// screenshot path should use so boundary atoms never push the cell
    /// out of frame.
    pub fn fit_to_scene_and_structure(&mut self, scene: &SceneModel, structure: &Structure) {
        let mut bounds = crystal_core::math::Aabb::default();
        for atom in &scene.atoms {
            let r = atom_radius_world(self, atom.z, self.style);
            if r > 0.0 && atom.pos.x.is_finite() && atom.pos.y.is_finite() && atom.pos.z.is_finite()
            {
                bounds.expand_radius(atom.pos, r);
            }
        }
        if self.show_cell && structure.cell.valid {
            let n = supercell_dims(scene);
            let av = structure.cell.av.as_f32();
            let bv = structure.cell.bv.as_f32();
            let cv = structure.cell.cv.as_f32();
            if av.length() > 1e-6 && bv.length() > 1e-6 && cv.length() > 1e-6 {
                // The kernel centres the supercell block on the origin.
                let block =
                    av * (n[0] as f32 * 0.5) + bv * (n[1] as f32 * 0.5) + cv * (n[2] as f32 * 0.5);
                for i in 0..=n[0] {
                    for j in 0..=n[1] {
                        for k in 0..=n[2] {
                            bounds.expand(
                                av * (i as f32) + bv * (j as f32) + cv * (k as f32) - block,
                            );
                        }
                    }
                }
            }
        }
        if !bounds.is_valid() {
            self.fit_to_scene(scene);
            return;
        }
        let center = bounds.center();
        let radius = bounds.radius().max(0.5);
        self.camera.fit(center.to_array(), radius);
    }

    /// Reset orientation and zoom to the fitted scene.
    pub fn reset_view(&mut self) {
        self.camera.reset();
    }

    /// Whether an element is visible (hidden elements are skipped everywhere:
    /// rendering, picking, legend).
    pub fn atom_visible(&self, z: i32) -> bool {
        if (1..=119).contains(&z) {
            self.element_visible[(z - 1) as usize]
        } else {
            true
        }
    }

    fn element_scale(&self, z: i32) -> f32 {
        if (1..=119).contains(&z) {
            let s = self.element_radius_scale[(z - 1) as usize];
            if s.is_finite() {
                s.max(0.0)
            } else {
                1.0
            }
        } else {
            1.0
        }
    }

    fn ao_factor(&self, atom_ao: f32) -> f32 {
        if self.show_ao && atom_ao.is_finite() && atom_ao > 0.0 {
            atom_ao.clamp(0.25, 1.0)
        } else {
            1.0
        }
    }
}

/// Optional overlays owned by the UI (selection, measurements, topology, planes).
#[derive(Clone, Debug, Default)]
pub struct ViewOverlays {
    pub selected_site: Option<usize>,
    pub hovered_site: Option<usize>,
    pub measurement_points: Vec<[f32; 3]>,
    pub measurement_labels: Vec<([f32; 3], String)>,
    pub topology_lines: Vec<([f32; 3], [f32; 3], [u8; 3])>,
    pub lattice_plane: Option<crystal_core::LatticePlaneMesh>,
    pub show_measurement_points: bool,
}

/// Result of one interactive viewport frame. Site indices refer to
/// `structure.atoms` (the scene atom `site` field).
#[derive(Clone, Debug)]
pub struct ViewportOutput {
    pub hovered_site: Option<usize>,
    pub clicked_site: Option<usize>,
    pub double_clicked_site: Option<usize>,
    pub clicked_empty: bool,
    pub measure_clicked_site: Option<usize>,
    pub viewport_rect: Rect,
}

impl Default for ViewportOutput {
    fn default() -> Self {
        Self {
            hovered_site: None,
            clicked_site: None,
            double_clicked_site: None,
            clicked_empty: false,
            measure_clicked_site: None,
            viewport_rect: Rect::NOTHING,
        }
    }
}

// ------------------------------------------------------------------ shared model helpers

/// Element colour as sRGB `[0..1]` from the CPK/Jmol table.
pub(crate) fn element_rgb(z: i32) -> [f32; 3] {
    let cpk = get_element(z).cpk_color;
    [
        ((cpk >> 24) & 0xff) as f32 / 255.0,
        ((cpk >> 16) & 0xff) as f32 / 255.0,
        ((cpk >> 8) & 0xff) as f32 / 255.0,
    ]
}

#[inline]
pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub(crate) fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// World-space display radius for an atom. Returns `0.0` when the element is
/// hidden or its radius scale is non-positive.
pub(crate) fn atom_radius_world(view: &ViewState, z: i32, style: DisplayStyle) -> f32 {
    if !view.atom_visible(z) {
        return 0.0;
    }
    let scale = view.element_scale(z);
    if scale <= 1e-4 {
        return 0.0;
    }
    let vdw = get_element(z).vdw_radius as f32;
    let base = match style {
        DisplayStyle::BallStick => vdw * view.atom_scale.clamp(0.02, 1.5),
        DisplayStyle::SpaceFilling => vdw,
        DisplayStyle::Polyhedra => vdw * view.atom_scale.min(0.22).max(0.02),
    };
    (base * scale).max(0.0)
}

/// Unit lattice axis directions and gizmo labels (cell a/b/c, or x/y/z for
/// non-periodic structures).
pub(crate) fn axis_directions(structure: &Structure) -> [(Vec3, &'static str); 3] {
    let cell = &structure.cell;
    if cell.valid {
        let a = cell.av.as_f32();
        let b = cell.bv.as_f32();
        let c = cell.cv.as_f32();
        if a.length() > 1e-6 && b.length() > 1e-6 && c.length() > 1e-6 {
            return [
                (a.normalized(), "a"),
                (b.normalized(), "b"),
                (c.normalized(), "c"),
            ];
        }
    }
    [
        (Vec3::new(1.0, 0.0, 0.0), "x"),
        (Vec3::new(0.0, 1.0, 0.0), "y"),
        (Vec3::new(0.0, 0.0, 1.0), "z"),
    ]
}

/// One wireframe line of the unit-cell / supercell block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellSegment {
    pub a: Vec3,
    pub b: Vec3,
    pub outer: bool,
}

/// Supercell repetition counts derived from the scene statistics (clamped 1..=8).
pub(crate) fn supercell_dims(scene: &SceneModel) -> [i32; 3] {
    let s = &scene.stats;
    [
        s.supercell_x.clamp(1, 8),
        s.supercell_y.clamp(1, 8),
        s.supercell_z.clamp(1, 8),
    ]
}

/// Cell wireframe: the 12 outer edges of the supercell block plus, when
/// `show_subcell` is set, all internal cell divisions.
pub(crate) fn cell_segments(
    structure: &Structure,
    scene: &SceneModel,
    show_subcell: bool,
) -> Vec<CellSegment> {
    let cell = &structure.cell;
    if !cell.valid {
        return Vec::new();
    }
    let av = cell.av.as_f32();
    let bv = cell.bv.as_f32();
    let cv = cell.cv.as_f32();
    if !(av.length() > 1e-6 && bv.length() > 1e-6 && cv.length() > 1e-6) {
        return Vec::new();
    }
    let n = supercell_dims(scene);
    // The kernel centres the supercell block on the origin (scene atoms live
    // in `-block/2 ..= block/2`), so the wireframe must be centred the same way.
    let block = av * (n[0] as f32 * 0.5) + bv * (n[1] as f32 * 0.5) + cv * (n[2] as f32 * 0.5);
    let mut out = Vec::new();
    let pos = |i: i32, j: i32, k: i32| -> Vec3 {
        av * (i as f32) + bv * (j as f32) + cv * (k as f32) - block
    };
    // Lines parallel to a.
    for j in 0..=n[1] {
        for k in 0..=n[2] {
            let outer = (j == 0 || j == n[1]) && (k == 0 || k == n[2]);
            if !outer && (!show_subcell || n[0] <= 1) {
                continue;
            }
            out.push(CellSegment {
                a: pos(0, j, k),
                b: pos(n[0], j, k),
                outer,
            });
        }
    }
    // Lines parallel to b.
    for i in 0..=n[0] {
        for k in 0..=n[2] {
            let outer = (i == 0 || i == n[0]) && (k == 0 || k == n[2]);
            if !outer && (!show_subcell || n[1] <= 1) {
                continue;
            }
            out.push(CellSegment {
                a: pos(i, 0, k),
                b: pos(i, n[1], k),
                outer,
            });
        }
    }
    // Lines parallel to c.
    for i in 0..=n[0] {
        for j in 0..=n[1] {
            let outer = (i == 0 || i == n[0]) && (j == 0 || j == n[1]);
            if !outer && (!show_subcell || n[2] <= 1) {
                continue;
            }
            out.push(CellSegment {
                a: pos(i, j, 0),
                b: pos(i, j, n[2]),
                outer,
            });
        }
    }
    out
}

/// Resolve the displayed endpoints of a scene bond.
///
/// Mirrors crystal++ `Renderer::RebuildBondInstances`: when the cell is valid
/// and no boundary atoms are shown (`stats.boundary_atoms == 0`), dangling
/// half-bonds (`atom_a < 0 || atom_b < 0`) are clipped against the supercell
/// box so bond stubs never poke out into empty space. Bonds between two
/// displayed atoms are never clipped. Returns `None` when the clipped segment
/// is empty.
pub(crate) fn displayed_bond_endpoints(
    bond: &crystal_core::scene::SceneBond,
    structure: &Structure,
    scene: &SceneModel,
) -> Option<(Vec3, Vec3)> {
    let cell = &structure.cell;
    let clip = cell.valid && scene.stats.boundary_atoms == 0;
    if !(clip && (bond.atom_a < 0 || bond.atom_b < 0)) {
        return Some((bond.a, bond.b));
    }
    let n = supercell_dims(scene);
    let av = cell.av;
    let bv = cell.bv;
    let cv = cell.cv;
    // The kernel centres the supercell block on the origin.
    let block = DVec3::new(
        0.5 * (n[0] as f64 * av.x + n[1] as f64 * bv.x + n[2] as f64 * cv.x),
        0.5 * (n[0] as f64 * av.y + n[1] as f64 * bv.y + n[2] as f64 * cv.y),
        0.5 * (n[0] as f64 * av.z + n[1] as f64 * bv.z + n[2] as f64 * cv.z),
    );
    let fa = cell.to_frac(bond.a.as_f64() + block);
    let fb = cell.to_frac(bond.b.as_f64() + block);
    let eps = 1e-4;
    let lo = [-eps, -eps, -eps];
    let hi = [n[0] as f64 + eps, n[1] as f64 + eps, n[2] as f64 + eps];
    let f0 = [fa.x, fa.y, fa.z];
    let d = [fb.x - fa.x, fb.y - fa.y, fb.z - fa.z];
    let mut t0 = 0.0f64;
    let mut t1 = 1.0f64;
    for axis in 0..3 {
        if d[axis].abs() < 1e-9 {
            if f0[axis] < lo[axis] || f0[axis] > hi[axis] {
                return None;
            }
        } else {
            let mut ta = (lo[axis] - f0[axis]) / d[axis];
            let mut tb = (hi[axis] - f0[axis]) / d[axis];
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 >= t1 {
                return None;
            }
        }
    }
    if t1 - t0 < 1e-6 {
        return None;
    }
    let ca = DVec3::new(f0[0] + d[0] * t0, f0[1] + d[1] * t0, f0[2] + d[2] * t0);
    let cb = DVec3::new(f0[0] + d[0] * t1, f0[1] + d[1] * t1, f0[2] + d[2] * t1);
    let wa = cell.to_cart(ca) - block;
    let wb = cell.to_cart(cb) - block;
    Some((wa.as_f32(), wb.as_f32()))
}

/// Visible element counts for the legend, ordered by `structure.element_order`
/// then by atomic number. Hidden elements are excluded.
pub(crate) fn legend_entries(
    view: &ViewState,
    scene: &SceneModel,
    structure: &Structure,
) -> Vec<(i32, usize)> {
    let mut counts: std::collections::BTreeMap<i32, usize> = std::collections::BTreeMap::new();
    for atom in &scene.atoms {
        if view.atom_visible(atom.z) {
            *counts.entry(atom.z).or_insert(0) += 1;
        }
    }
    let mut out = Vec::with_capacity(counts.len());
    for &z in &structure.element_order {
        if let Some(c) = counts.remove(&z) {
            out.push((z, c));
        }
    }
    for (z, c) in counts {
        out.push((z, c));
    }
    out
}

/// Pick the nearest visible atom under a pointer position given in viewport
/// coordinates (`0..width`, `0..height`). Returns the `structure.atoms` site index.
pub fn pick_site(
    frame: &CameraFrame,
    view: &ViewState,
    scene: &SceneModel,
    structure: &Structure,
    pointer: [f32; 2],
) -> Option<usize> {
    let px = pointer[0];
    let py = pointer[1];
    let mut best: Option<(f32, usize)> = None;
    for atom in &scene.atoms {
        if atom.site < 0 {
            continue;
        }
        let site = atom.site as usize;
        if site >= structure.atoms.len() {
            continue;
        }
        let radius_w = atom_radius_world(view, atom.z, view.style);
        if radius_w <= 0.0 {
            continue;
        }
        let Some(p) = frame.project(atom.pos) else {
            continue;
        };
        let r = (radius_w * p.scale).max(3.0) + 3.0;
        let dx = px - p.x;
        let dy = py - p.y;
        if dx * dx + dy * dy <= r * r {
            let better = match best {
                None => true,
                Some((bd, _)) => p.depth < bd,
            };
            if better {
                best = Some((p.depth, site));
            }
        }
    }
    best.map(|(_, site)| site)
}

// ------------------------------------------------------------------ colour helpers

#[inline]
fn c32(rgb: [f32; 3], a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

#[inline]
fn c32a(rgba: [f32; 4]) -> Color32 {
    let a = rgba[3].clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
}

// ------------------------------------------------------------------ mesh primitives

#[inline]
fn vert(mesh: &mut Mesh, x: f32, y: f32, color: Color32) -> u32 {
    let idx = mesh.vertices.len() as u32;
    mesh.vertices.push(egui::epaint::Vertex {
        pos: Pos2::new(x, y),
        uv: Pos2::new(0.0, 0.0),
        color,
    });
    idx
}

#[inline]
fn tri(mesh: &mut Mesh, a: u32, b: u32, c: u32) {
    mesh.indices.push(a);
    mesh.indices.push(b);
    mesh.indices.push(c);
}

/// Number of precomputed unit-circle directions shared by all sphere/point
/// tessellation (120 is divisible by 5, 6, 8, 10, 12, 15, 20 and 24).
const CIRCLE_TABLE_LEN: usize = 120;

type CircleTable = [(f32, f32); CIRCLE_TABLE_LEN];

/// Precomputed `(cos, sin)` directions; avoids tens of thousands of `sin_cos`
/// calls per frame when thousands of atoms are visible.
fn circle_table() -> &'static CircleTable {
    static TABLE: std::sync::OnceLock<CircleTable> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [(0.0f32, 0.0f32); CIRCLE_TABLE_LEN];
        for (i, slot) in t.iter_mut().enumerate() {
            let a = i as f32 * std::f32::consts::TAU / CIRCLE_TABLE_LEN as f32;
            let (s, c) = a.sin_cos();
            *slot = (c, s);
        }
        t
    })
}

/// Direction on the unit circle for segment `i` of `segs`, using the lookup
/// table when `segs` divides [`CIRCLE_TABLE_LEN`].
#[inline]
fn circle_dir(circle: &CircleTable, i: usize, segs: usize) -> (f32, f32) {
    if CIRCLE_TABLE_LEN % segs == 0 {
        circle[i * (CIRCLE_TABLE_LEN / segs)]
    } else {
        let a = i as f32 * std::f32::consts::TAU / segs as f32;
        let (s, c) = a.sin_cos();
        (c, s)
    }
}

/// Soft-edged flat disc (higher alpha at the centre, fading to zero at `r + feather`).
#[allow(clippy::too_many_arguments)]
fn push_flat_disc(
    mesh: &mut Mesh,
    circle: &CircleTable,
    x: f32,
    y: f32,
    r: f32,
    rgb: [f32; 3],
    alpha: f32,
    feather: f32,
) {
    if r <= 0.0 || alpha <= 0.0 {
        return;
    }
    let segs: usize = if r < 3.0 {
        6
    } else if r < 8.0 {
        8
    } else {
        10
    };
    let c = vert(mesh, x, y, c32(rgb, alpha));
    // Stack arrays: no heap allocation per disc (thousands of atoms per frame).
    let mut ring = [0u32; 10];
    let mut outer = [0u32; 10];
    let inner_col = c32(rgb, alpha);
    let outer_col = c32(rgb, 0.0);
    for i in 0..segs {
        let (co, s) = circle_dir(circle, i, segs);
        ring[i] = vert(mesh, x + co * r, y + s * r, inner_col);
        outer[i] = vert(
            mesh,
            x + co * (r + feather),
            y + s * (r + feather),
            outer_col,
        );
    }
    for i in 0..segs {
        let j = (i + 1) % segs;
        tri(mesh, c, ring[i], ring[j]);
        tri(mesh, ring[i], outer[i], outer[j]);
        tri(mesh, ring[i], outer[j], ring[j]);
    }
}

/// Shaded sphere impostor. `base` is the sRGB element colour, `ao` in `0..=1`.
#[allow(clippy::too_many_arguments)]
fn push_atom_mesh(
    mesh: &mut Mesh,
    circle: &CircleTable,
    x: f32,
    y: f32,
    r: f32,
    base: [f32; 3],
    ao: f32,
    gem: bool,
    seg_bias: usize,
) {
    if r <= 0.0 {
        return;
    }
    // Segment counts trade smoothness for vertex count: large scenes drawn at
    // small on-screen radii only need a dozen segments per sphere.
    let segs_base: usize = if r < 2.2 {
        6
    } else if r < 5.0 {
        9
    } else if r < 12.0 {
        12
    } else if r < 24.0 {
        16
    } else {
        22
    };
    let segs = segs_base.saturating_sub(seg_bias).max(5);
    let ao = ao.clamp(0.0, 1.0);
    let dim = 0.70 + 0.30 * ao;
    // Centre colour: lit, slightly desaturated highlight.
    let hi_k = 0.84 + 0.08 * ao;
    let white_hi = if gem { 0.24 } else { 0.15 };
    let center_rgb = [
        (base[0] * hi_k + white_hi).clamp(0.0, 1.0),
        (base[1] * hi_k + white_hi).clamp(0.0, 1.0),
        (base[2] * hi_k + white_hi).clamp(0.0, 1.0),
    ];
    let c = vert(mesh, x, y, c32(center_rgb, 1.0));
    let feather = 1.0;
    let mut ring = [0u32; 24];
    let mut outer = [0u32; 24];
    for i in 0..segs {
        let (co, s) = circle_dir(circle, i, segs);
        // Screen-space light from the upper-left (y down): L2 = (-0.45, -0.62).
        let ndl = ((-0.45 * co) + (-0.62 * s)) / 0.766;
        let lit = ndl.clamp(0.0, 1.0);
        // lit^0.85 ≈ sqrt(lit) * (0.30 + 0.70 * sqrt(lit)) — accurate to a few
        // percent and avoids a per-vertex `powf`.
        let u = lit.sqrt();
        let litp = u * (0.30 + 0.70 * u);
        let k = (0.30 + 0.80 * litp) * dim;
        let mut col = [
            base[0] * k + 0.12 * lit * lit,
            base[1] * k + 0.12 * lit * lit,
            base[2] * k + 0.12 * lit * lit,
        ];
        if gem {
            let t = 1.0 - lit;
            let fres = t * t * (0.55 + 0.45 * t);
            col[0] += 0.55 * fres * 0.42;
            col[1] += 0.72 * fres * 0.42;
            col[2] += 0.85 * fres * 0.42;
        }
        let col = [
            col[0].clamp(0.0, 1.0),
            col[1].clamp(0.0, 1.0),
            col[2].clamp(0.0, 1.0),
        ];
        ring[i] = vert(mesh, x + co * r, y + s * r, c32(col, 1.0));
        outer[i] = vert(
            mesh,
            x + co * (r + feather),
            y + s * (r + feather),
            c32(col, 0.0),
        );
    }
    for i in 0..segs {
        let j = (i + 1) % segs;
        tri(mesh, c, ring[i], ring[j]);
        tri(mesh, ring[i], outer[i], outer[j]);
        tri(mesh, ring[i], outer[j], ring[j]);
    }
    // Soft glossy highlight (kept subtle so it reads as a sheen, not a dot).
    // Very large scenes skip highlights on small atoms to save triangles.
    if r >= 4.5 && !(seg_bias >= 4 && r < 8.0) {
        let hx = x - 0.33 * r;
        let hy = y - 0.39 * r;
        let sr = (r * if gem { 0.16 } else { 0.15 }).clamp(0.9, 48.0);
        push_flat_disc(
            mesh,
            circle,
            hx,
            hy,
            sr,
            [1.0, 1.0, 1.0],
            if gem { 0.78 } else { 0.30 },
            (r * 0.14).clamp(1.0, 5.0),
        );
        if gem {
            let sr2 = (sr * 0.45).max(0.6);
            push_flat_disc(
                mesh,
                circle,
                x + 0.30 * r,
                y - 0.26 * r,
                sr2,
                [0.85, 0.95, 1.0],
                0.55,
                0.7,
            );
        }
    }
}

/// Shaded two-tone bond rod with a cylindrical cross-section gradient.
#[allow(clippy::too_many_arguments)]
fn push_bond_mesh(
    mesh: &mut Mesh,
    circle: &CircleTable,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    r: f32,
    ca: [f32; 3],
    cb: [f32; 3],
    caps: bool,
) {
    let dx = bx - ax;
    let dy = by - ay;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.05 || r <= 0.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let feather = 0.9;
    // Cross-section offsets and brightness (highlight slightly left of centre).
    let offs: [f32; 6] = [-1.0, -0.62, -0.18, 0.34, 0.78, 1.0];
    let brights: [f32; 6] = [0.0, 0.46, 1.02, 0.78, 0.40, 0.0];
    let mut a_idx = [0u32; 6];
    let mut b_idx = [0u32; 6];
    for k in 0..6 {
        let o = if k == 0 || k == 5 {
            offs[k] * (r + feather)
        } else {
            offs[k] * r
        };
        let br = brights[k];
        let alpha = if k == 0 || k == 5 { 0.0 } else { 1.0 };
        let mut col_a = [0.0f32; 3];
        let mut col_b = [0.0f32; 3];
        for ch in 0..3 {
            let lit = 0.12 * br * br;
            col_a[ch] = (ca[ch] * br + lit).clamp(0.0, 1.0);
            col_b[ch] = (cb[ch] * br + lit).clamp(0.0, 1.0);
        }
        a_idx[k] = vert(mesh, ax + px * o, ay + py * o, c32(col_a, alpha));
        b_idx[k] = vert(mesh, bx + px * o, by + py * o, c32(col_b, alpha));
    }
    for k in 0..5 {
        tri(mesh, a_idx[k], b_idx[k], b_idx[k + 1]);
        tri(mesh, a_idx[k], b_idx[k + 1], a_idx[k + 1]);
    }
    // Round caps are only needed for dangling half-bonds: for bonds between two
    // displayed atoms the ends are buried inside the atom spheres, so skipping
    // the caps roughly halves the vertex count of large scenes.
    if caps {
        let cap_rgb_a = [ca[0] * 0.72, ca[1] * 0.72, ca[2] * 0.72];
        let cap_rgb_b = [cb[0] * 0.72, cb[1] * 0.72, cb[2] * 0.72];
        push_flat_disc(mesh, circle, ax, ay, r * 0.96, cap_rgb_a, 1.0, feather);
        push_flat_disc(mesh, circle, bx, by, r * 0.96, cap_rgb_b, 1.0, feather);
    }
}

/// Soft anti-aliased 2D line (flat core, feathered edges).
fn push_line_mesh(mesh: &mut Mesh, ax: f32, ay: f32, bx: f32, by: f32, width: f32, rgba: [f32; 4]) {
    let dx = bx - ax;
    let dy = by - ay;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 || width <= 0.0 || rgba[3] <= 0.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let half = width * 0.5;
    let feather = 0.85;
    let offs: [f32; 5] = [-(half + feather), -half, 0.0, half, half + feather];
    let alphas: [f32; 5] = [0.0, rgba[3], rgba[3], rgba[3], 0.0];
    let mut a_idx = [0u32; 5];
    let mut b_idx = [0u32; 5];
    for k in 0..5 {
        let o = offs[k];
        let col = [rgba[0], rgba[1], rgba[2], alphas[k]];
        a_idx[k] = vert(mesh, ax + px * o, ay + py * o, c32a(col));
        b_idx[k] = vert(mesh, bx + px * o, by + py * o, c32a(col));
    }
    for k in 0..4 {
        tri(mesh, a_idx[k], b_idx[k], b_idx[k + 1]);
        tri(mesh, a_idx[k], b_idx[k + 1], a_idx[k + 1]);
    }
}

fn push_face_mesh(mesh: &mut Mesh, x: [f32; 3], y: [f32; 3], color: [f32; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let a = vert(mesh, x[0], y[0], c32(color, alpha));
    let b = vert(mesh, x[1], y[1], c32(color, alpha));
    let c = vert(mesh, x[2], y[2], c32(color, alpha));
    tri(mesh, a, b, c);
}

// ------------------------------------------------------------------ draw items

enum Item {
    Atom {
        depth: f32,
        x: f32,
        y: f32,
        r: f32,
        base: [f32; 3],
        ao: f32,
        gem: bool,
    },
    Bond {
        depth: f32,
        ax: f32,
        ay: f32,
        bx: f32,
        by: f32,
        r: f32,
        ca: [f32; 3],
        cb: [f32; 3],
        caps: bool,
    },
    Face {
        depth: f32,
        x: [f32; 3],
        y: [f32; 3],
        color: [f32; 3],
        alpha: f32,
    },
    Line {
        depth: f32,
        ax: f32,
        ay: f32,
        bx: f32,
        by: f32,
        width: f32,
        rgba: [f32; 4],
    },
}

impl Item {
    #[inline]
    fn depth(&self) -> f32 {
        match self {
            Item::Atom { depth, .. }
            | Item::Bond { depth, .. }
            | Item::Face { depth, .. }
            | Item::Line { depth, .. } => *depth,
        }
    }
}

// ------------------------------------------------------------------ painter helpers

fn paint_background(painter: &egui::Painter, rect: Rect, pal: &BgPalette, vignette: bool) {
    let cols = 18usize;
    let rows = 11usize;
    let mut mesh = Mesh::default();
    mesh.texture_id = TextureId::default();
    for j in 0..=rows {
        let fy = j as f32 / rows as f32;
        let ny = fy - 0.5;
        for i in 0..=cols {
            let fx = i as f32 / cols as f32;
            let nx = fx - 0.5;
            let mut rgb = background_color(pal, nx, ny);
            if vignette {
                let v = vignette_factor(pal, nx, ny);
                rgb = [rgb[0] * v, rgb[1] * v, rgb[2] * v];
            }
            let x = rect.left() + fx * rect.width();
            let y = rect.top() + fy * rect.height();
            vert(&mut mesh, x, y, c32(rgb, 1.0));
        }
    }
    let stride = (cols + 1) as u32;
    for j in 0..rows as u32 {
        for i in 0..cols as u32 {
            let a = j * stride + i;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            tri(&mut mesh, a, b, d);
            tri(&mut mesh, a, d, c);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn atom_ao(view: &ViewState, atom_ao: f32) -> f32 {
    view.ao_factor(atom_ao)
}

fn draw_site_ring(
    painter: &egui::Painter,
    frame: &CameraFrame,
    view: &ViewState,
    scene: &SceneModel,
    structure: &Structure,
    site: usize,
    rect: Rect,
    rgb: [f32; 3],
    width: f32,
    pad: f32,
    glow: bool,
) {
    if site >= structure.atoms.len() {
        return;
    }
    let ox = rect.left();
    let oy = rect.top();
    for atom in &scene.atoms {
        if atom.site < 0 || atom.site as usize != site {
            continue;
        }
        let radius_w = atom_radius_world(view, atom.z, view.style);
        if radius_w <= 0.0 {
            continue;
        }
        let Some(p) = frame.project(atom.pos) else {
            continue;
        };
        let r = (radius_w * p.scale).max(1.0);
        let c = Pos2::new(ox + p.x, oy + p.y);
        let ring_r = r + pad;
        if c.x + ring_r < rect.left() - 4.0
            || c.x - ring_r > rect.right() + 4.0
            || c.y + ring_r < rect.top() - 4.0
            || c.y - ring_r > rect.bottom() + 4.0
        {
            continue;
        }
        if glow {
            painter.circle_stroke(c, ring_r, Stroke::new(width * 3.2, c32(rgb, 0.16)));
        }
        painter.circle_stroke(c, ring_r, Stroke::new(width, c32(rgb, 0.96)));
    }
}

fn draw_axes(
    painter: &egui::Painter,
    rect: Rect,
    frame: &CameraFrame,
    structure: &Structure,
    view: &ViewState,
    pal: &BgPalette,
) {
    if !view.show_axes {
        return;
    }
    let radius = (rect.height() * 0.055).clamp(22.0, 40.0);
    let margin = 16.0;
    let center = Pos2::new(
        rect.left() + margin + radius + 6.0,
        rect.bottom() - margin - radius - 4.0,
    );
    let bg = [pal.legend_bg[0], pal.legend_bg[1], pal.legend_bg[2], 0.58];
    painter.circle_filled(center, radius + 8.0, c32a(bg));
    painter.circle_stroke(
        center,
        radius + 8.0,
        Stroke::new(1.0_f32, c32a(pal.legend_border)),
    );
    let axes = axis_directions(structure);
    // Draw the axis pointing away from the camera first.
    let mut order: Vec<(usize, f32)> = axes
        .iter()
        .enumerate()
        .map(|(i, (dir, _))| (i, frame.direction_basis(*dir).z))
        .collect();
    order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    for (i, bz) in order {
        let (dir, label) = axes[i];
        let b = frame.direction_basis(dir);
        let v = egui::vec2(b.x, -b.y);
        let len = v.length();
        if len < 0.06 {
            continue;
        }
        let alpha = if bz > 0.15 { 0.58 } else { 1.0 };
        let color = pal.axis[i % 3];
        let tip = center + v * (radius * 0.92);
        painter.line_segment([center, tip], Stroke::new(2.4_f32, c32(color, alpha)));
        painter.circle_filled(tip, 2.6, c32(color, alpha));
        let lpos = center + v * (radius * 0.92 + 11.0);
        painter.text(
            lpos,
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.5),
            c32(pal.text_soft, 0.95 * alpha + 0.2),
        );
    }
}

struct LegendRow {
    symbol: String,
    name: String,
    count: String,
    color: [f32; 3],
    symbol_w: f32,
    name_w: f32,
    count_w: f32,
}

fn draw_legend(
    painter: &egui::Painter,
    rect: Rect,
    scene: &SceneModel,
    structure: &Structure,
    view: &ViewState,
    pal: &BgPalette,
) {
    if !view.show_legend || rect.width() < 240.0 || rect.height() < 120.0 {
        return;
    }
    let entries = legend_entries(view, scene, structure);
    if entries.is_empty() {
        return;
    }
    let font = FontId::proportional(12.0);
    let font_small = FontId::proportional(11.0);
    let mut rows: Vec<LegendRow> = Vec::with_capacity(entries.len());
    let mut content_w = 0.0f32;
    for (z, count) in entries {
        let info = get_element(z);
        let symbol = info.symbol.to_string();
        let name = info.name_en.to_string();
        let count_s = count.to_string();
        let symbol_w = painter
            .layout_no_wrap(symbol.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let name_w = painter
            .layout_no_wrap(name.clone(), font_small.clone(), Color32::WHITE)
            .size()
            .x;
        let count_w = painter
            .layout_no_wrap(count_s.clone(), font_small.clone(), Color32::WHITE)
            .size()
            .x;
        let row_w = 11.0 + symbol_w + 7.0 + name_w + 16.0 + count_w;
        content_w = content_w.max(row_w);
        rows.push(LegendRow {
            symbol,
            name,
            count: count_s,
            color: element_rgb(z),
            symbol_w,
            name_w,
            count_w,
        });
    }
    let pad_x = 11.0;
    let pad_y = 8.0;
    let row_h = 21.0;
    let panel_w = (content_w + pad_x * 2.0)
        .max(150.0)
        .min(rect.width() - 28.0);
    let panel_h = rows.len() as f32 * row_h + pad_y * 2.0;
    let prect = Rect::from_min_size(
        Pos2::new(rect.right() - 14.0 - panel_w, rect.top() + 14.0),
        egui::vec2(panel_w, panel_h),
    );
    painter.rect_filled(prect, 9.0, c32a(pal.legend_bg));
    painter.rect_stroke(
        prect,
        9.0,
        Stroke::new(1.0_f32, c32a(pal.legend_border)),
        StrokeKind::Inside,
    );
    for (i, row) in rows.iter().enumerate() {
        let cy = prect.top() + pad_y + row_h * (i as f32 + 0.5);
        let sx = prect.left() + pad_x + 5.0;
        let swatch = Pos2::new(sx, cy);
        painter.circle_filled(swatch, 4.6, c32(row.color, 1.0));
        painter.circle_stroke(
            swatch,
            4.6,
            Stroke::new(0.8_f32, c32a([1.0, 1.0, 1.0, 0.32])),
        );
        painter.text(
            Pos2::new(sx + 11.0, cy),
            Align2::LEFT_CENTER,
            &row.symbol,
            font.clone(),
            c32(pal.text, 1.0),
        );
        let name_x = sx + 11.0 + row.symbol_w + 7.0;
        let name_text = if name_x + row.name_w + 14.0 + row.count_w <= prect.right() - pad_x + 0.5 {
            row.name.as_str()
        } else {
            ""
        };
        painter.text(
            Pos2::new(name_x, cy),
            Align2::LEFT_CENTER,
            name_text,
            font_small.clone(),
            c32(pal.text_soft, 0.92),
        );
        painter.text(
            Pos2::new(prect.right() - pad_x, cy),
            Align2::RIGHT_CENTER,
            &row.count,
            font_small.clone(),
            c32(pal.text_soft, 0.95),
        );
    }
}

fn draw_measurements(
    painter: &egui::Painter,
    rect: Rect,
    frame: &CameraFrame,
    overlays: &ViewOverlays,
    pal: &BgPalette,
) {
    let ox = rect.left();
    let oy = rect.top();
    let proj = |p: [f32; 3]| -> Option<Pos2> {
        frame
            .project(Vec3::new(p[0], p[1], p[2]))
            .map(|q| Pos2::new(ox + q.x, oy + q.y))
    };
    let points: Vec<Option<Pos2>> = overlays
        .measurement_points
        .iter()
        .map(|p| proj(*p))
        .collect();
    // Connecting lines for a single distance (2 points) or angle (3 points).
    if points.len() == 2 || points.len() == 3 {
        for w in points.windows(2) {
            if let (Some(a), Some(b)) = (w[0], w[1]) {
                painter.line_segment([a, b], Stroke::new(3.4_f32, c32([0.0, 0.0, 0.0], 0.35)));
                painter.line_segment([a, b], Stroke::new(1.8_f32, c32(pal.measure, 0.92)));
            }
        }
    }
    if overlays.show_measurement_points {
        for p in points.iter().flatten() {
            painter.circle_filled(*p, 5.4, c32([0.03, 0.04, 0.05], 0.72));
            painter.circle_filled(*p, 3.7, c32(pal.measure, 0.98));
            painter.circle_filled(*p, 1.4, c32([1.0, 1.0, 1.0], 0.95));
        }
    }
    let font = FontId::proportional(12.0);
    for (anchor, text) in &overlays.measurement_labels {
        let Some(a) = proj(*anchor) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let galley = painter.layout_no_wrap(text.clone(), font.clone(), c32(pal.text, 1.0));
        let sz = galley.size();
        let pad_x = 7.0;
        let pad_y = 4.0;
        let w = sz.x + pad_x * 2.0;
        let h = sz.y + pad_y * 2.0;
        let mut x = a.x - w * 0.5;
        let mut y = a.y - h - 12.0;
        x = x.clamp(
            rect.left() + 4.0,
            (rect.right() - w - 4.0).max(rect.left() + 4.0),
        );
        y = y.clamp(
            rect.top() + 4.0,
            (rect.bottom() - h - 4.0).max(rect.top() + 4.0),
        );
        let lrect = Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h));
        painter.rect_filled(lrect, 6.0, c32a(pal.pill_bg));
        painter.rect_stroke(
            lrect,
            6.0,
            Stroke::new(1.0_f32, c32(pal.measure, 0.62)),
            StrokeKind::Inside,
        );
        painter.galley(Pos2::new(x + pad_x, y + pad_y), galley, c32(pal.text, 1.0));
        // Small leader from the pill to the anchor.
        painter.line_segment(
            [
                Pos2::new(
                    a.x.clamp(lrect.left() + 8.0, lrect.right() - 8.0),
                    lrect.bottom(),
                ),
                Pos2::new(a.x, a.y),
            ],
            Stroke::new(1.0_f32, c32(pal.measure, 0.55)),
        );
    }
}

fn draw_empty_hint(painter: &egui::Painter, rect: Rect, pal: &BgPalette) {
    let c = Pos2::new(rect.center().x, rect.center().y - 10.0);
    painter.text(
        c,
        Align2::CENTER_CENTER,
        "No structure loaded",
        FontId::proportional(18.0),
        c32(pal.text, 0.82),
    );
    painter.text(
        Pos2::new(c.x, c.y + 24.0),
        Align2::CENTER_CENTER,
        "Open a structure file or pick one from the Library",
        FontId::proportional(12.0),
        c32(pal.text_soft, 0.78),
    );
}

// ------------------------------------------------------------------ main entry point

/// Paint the scene into the available UI space, handle orbit / pan / zoom and
/// hover / pick. Returns the interaction result for this frame.
pub fn draw_viewport(
    ui: &mut egui::Ui,
    view: &mut ViewState,
    scene: &SceneModel,
    structure: &Structure,
    overlays: &mut ViewOverlays,
    measure_mode: bool,
) -> ViewportOutput {
    view.sync_camera();
    let avail = ui.available_size();
    let want = egui::vec2(avail.x.max(1.0), avail.y.max(1.0));
    let (rect, response) = ui.allocate_exact_size(want, egui::Sense::click_and_drag());
    let mut out = ViewportOutput {
        viewport_rect: rect,
        ..Default::default()
    };
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return out;
    }
    let w = rect.width();
    let h = rect.height();
    view.camera.set_viewport(w, h);

    // Automatic rotation.
    if view.auto_rotate {
        let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
        view.camera.tick_auto_rotate(dt);
        ui.ctx().request_repaint();
    }

    // Pointer interaction: drag orbits, shift/right/middle drag pans, wheel zooms.
    let shift = ui.input(|i| i.modifiers.shift);
    let primary_drag = response.dragged_by(egui::PointerButton::Primary);
    let aux_drag = response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle);
    if primary_drag || aux_drag {
        let d = response.drag_delta();
        if aux_drag || shift {
            view.camera.pan(d.x, d.y);
        } else {
            view.camera.orbit(d.x, d.y);
        }
        ui.ctx().request_repaint();
    }
    if response.hovered() {
        let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        if scroll.y.abs() > 0.005 {
            view.camera.zoom((scroll.y * 0.0022).exp());
        }
        if (zoom - 1.0).abs() > 0.001 {
            view.camera.zoom(zoom);
        }
    }
    if response.hovered() || response.dragged() {
        let icon = if measure_mode {
            egui::CursorIcon::Crosshair
        } else if response.dragged() {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        };
        ui.ctx().set_cursor_icon(icon);
    }

    let frame = view.camera.frame(w, h);
    let ox = rect.left();
    let oy = rect.top();
    let pal = palette(view.background);
    let painter = ui.painter_at(rect);

    paint_background(&painter, rect, &pal, view.show_vignette);

    // ---------------------------------------------------------------- items
    let mut items: Vec<Item> = Vec::with_capacity(
        scene.atoms.len() + scene.bonds.len() * 2 + scene.polyhedra.len() * 12 + 48,
    );

    // Polyhedra (faces + edges).
    let show_poly = !scene.polyhedra.is_empty()
        && (view.show_polyhedra || view.style == DisplayStyle::Polyhedra);
    if show_poly {
        let alpha_base = view.polyhedron_opacity.clamp(0.02, 0.96);
        let light = frame.key_light_world();
        let eye = frame.eye;
        for poly in &scene.polyhedra {
            if !view.atom_visible(poly.center_z) {
                continue;
            }
            let n = poly.vertices.len();
            if n < 3 {
                continue;
            }
            let proj: Vec<Option<crate::camera::Projected>> =
                poly.vertices.iter().map(|&v| frame.project(v)).collect();
            let base = element_rgb(poly.center_z);
            let faces = &poly.faces;
            for f in faces.chunks_exact(3) {
                let (ia, ib, ic) = (f[0] as usize, f[1] as usize, f[2] as usize);
                if ia >= n || ib >= n || ic >= n {
                    continue;
                }
                let (Some(pa), Some(pb), Some(pc)) = (proj[ia], proj[ib], proj[ic]) else {
                    continue;
                };
                let a = poly.vertices[ia];
                let b = poly.vertices[ib];
                let c = poly.vertices[ic];
                let mut nrm = (b - a).cross(c - a);
                let len = nrm.length();
                if len < 1e-9 {
                    continue;
                }
                nrm = nrm / len;
                let centroid = (a + b + c) / 3.0;
                let to_eye = eye - centroid;
                let front = nrm.dot(to_eye) >= 0.0;
                let nn = if front { nrm } else { -nrm };
                let ndl = nn.dot(light).max(0.0);
                let shade = 0.48 + 0.62 * ndl;
                let color = [
                    (base[0] * shade + 0.05).clamp(0.0, 1.0),
                    (base[1] * shade + 0.05).clamp(0.0, 1.0),
                    (base[2] * shade + 0.05).clamp(0.0, 1.0),
                ];
                let alpha = alpha_base * if front { 1.0 } else { 0.52 };
                items.push(Item::Face {
                    depth: (pa.depth + pb.depth + pc.depth) / 3.0,
                    x: [ox + pa.x, ox + pb.x, ox + pc.x],
                    y: [oy + pa.y, oy + pb.y, oy + pc.y],
                    color,
                    alpha,
                });
            }
            if view.show_polyhedron_edges {
                let edge_rgb = [
                    (base[0] * 0.58 + 0.38).clamp(0.0, 1.0),
                    (base[1] * 0.58 + 0.38).clamp(0.0, 1.0),
                    (base[2] * 0.58 + 0.38).clamp(0.0, 1.0),
                ];
                for e in poly.edges.chunks_exact(2) {
                    let (ia, ib) = (e[0] as usize, e[1] as usize);
                    if ia >= n || ib >= n {
                        continue;
                    }
                    let (Some(pa), Some(pb)) = (proj[ia], proj[ib]) else {
                        continue;
                    };
                    items.push(Item::Line {
                        depth: (pa.depth + pb.depth) * 0.5,
                        ax: ox + pa.x,
                        ay: oy + pa.y,
                        bx: ox + pb.x,
                        by: oy + pb.y,
                        width: 1.15,
                        rgba: [edge_rgb[0], edge_rgb[1], edge_rgb[2], 0.82],
                    });
                }
            }
        }
    }

    // Lattice plane.
    if let Some(plane) = &overlays.lattice_plane {
        let poly = &plane.polygon;
        if poly.len() >= 3 {
            let proj: Vec<Option<crate::camera::Projected>> =
                poly.iter().map(|&v| frame.project(v)).collect();
            let base = [
                plane.color.r.clamp(0.0, 1.0),
                plane.color.g.clamp(0.0, 1.0),
                plane.color.b.clamp(0.0, 1.0),
            ];
            let alpha = plane.color.a.clamp(0.0, 1.0);
            let light = frame.key_light_world();
            for i in 1..poly.len() - 1 {
                let (Some(p0), Some(p1), Some(p2)) = (proj[0], proj[i], proj[i + 1]) else {
                    continue;
                };
                let a = poly[0];
                let b = poly[i];
                let c = poly[i + 1];
                let mut nrm = (b - a).cross(c - a);
                let len = nrm.length();
                if len < 1e-9 {
                    continue;
                }
                nrm = nrm / len;
                let centroid = (a + b + c) / 3.0;
                let front = nrm.dot(frame.eye - centroid) >= 0.0;
                let nn = if front { nrm } else { -nrm };
                let ndl = nn.dot(light).max(0.0);
                let shade = 0.62 + 0.50 * ndl;
                items.push(Item::Face {
                    depth: (p0.depth + p1.depth + p2.depth) / 3.0,
                    x: [ox + p0.x, ox + p1.x, ox + p2.x],
                    y: [oy + p0.y, oy + p1.y, oy + p2.y],
                    color: [
                        (base[0] * shade).clamp(0.0, 1.0),
                        (base[1] * shade).clamp(0.0, 1.0),
                        (base[2] * shade).clamp(0.0, 1.0),
                    ],
                    alpha: alpha * if front { 1.0 } else { 0.72 },
                });
            }
            let outline = [
                (base[0] * 0.55 + 0.42).clamp(0.0, 1.0),
                (base[1] * 0.55 + 0.42).clamp(0.0, 1.0),
                (base[2] * 0.55 + 0.42).clamp(0.0, 1.0),
            ];
            let oa = (alpha * 2.4).clamp(0.35, 0.92);
            let n = poly.len();
            for i in 0..n {
                let j = (i + 1) % n;
                let (Some(pa), Some(pb)) = (proj[i], proj[j]) else {
                    continue;
                };
                items.push(Item::Line {
                    depth: (pa.depth + pb.depth) * 0.5,
                    ax: ox + pa.x,
                    ay: oy + pa.y,
                    bx: ox + pb.x,
                    by: oy + pb.y,
                    width: 1.35,
                    rgba: [outline[0], outline[1], outline[2], oa],
                });
            }
        } else if poly.len() == 2 {
            if let (Some(pa), Some(pb)) = (frame.project(poly[0]), frame.project(poly[1])) {
                let rgb = [
                    plane.color.r.clamp(0.0, 1.0),
                    plane.color.g.clamp(0.0, 1.0),
                    plane.color.b.clamp(0.0, 1.0),
                ];
                items.push(Item::Line {
                    depth: (pa.depth + pb.depth) * 0.5,
                    ax: ox + pa.x,
                    ay: oy + pa.y,
                    bx: ox + pb.x,
                    by: oy + pb.y,
                    width: 1.4,
                    rgba: [
                        rgb[0],
                        rgb[1],
                        rgb[2],
                        plane.color.a.clamp(0.0, 1.0).max(0.5),
                    ],
                });
            }
        }
    }

    // Bonds.
    if view.show_bonds && view.style == DisplayStyle::BallStick && !scene.bonds.is_empty() {
        let r_world = view.bond_radius;
        for bond in &scene.bonds {
            if !view.atom_visible(bond.za) || !view.atom_visible(bond.zb) {
                continue;
            }
            let Some((wa, wb)) = displayed_bond_endpoints(bond, structure, scene) else {
                continue;
            };
            let (Some(pa), Some(pb)) = (frame.project(wa), frame.project(wb)) else {
                continue;
            };
            let ax = ox + pa.x;
            let ay = oy + pa.y;
            let bx = ox + pb.x;
            let by = oy + pb.y;
            let dx = bx - ax;
            let dy = by - ay;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 0.4 {
                continue;
            }
            let depth = (pa.depth + pb.depth) * 0.5;
            let scale = 0.5 * (pa.scale + pb.scale);
            let r = (r_world * scale).max(0.55);
            let ca = element_rgb(bond.za);
            let cb = element_rgb(bond.zb);
            let caps = bond.atom_a < 0 || bond.atom_b < 0;
            let px = -dy / len;
            let py = dx / len;
            match bond.order.clamp(1, 3) {
                1 => items.push(Item::Bond {
                    depth,
                    ax,
                    ay,
                    bx,
                    by,
                    r,
                    ca,
                    cb,
                    caps,
                }),
                2 => {
                    let off = r * 0.68;
                    let rr = (r * 0.62).max(0.45);
                    for sgn in [-1.0f32, 1.0] {
                        items.push(Item::Bond {
                            depth,
                            ax: ax + px * off * sgn,
                            ay: ay + py * off * sgn,
                            bx: bx + px * off * sgn,
                            by: by + py * off * sgn,
                            r: rr,
                            ca,
                            cb,
                            caps,
                        });
                    }
                }
                _ => {
                    let off = r * 1.18;
                    let rr = (r * 0.48).max(0.4);
                    for sgn in [-1.0f32, 0.0, 1.0] {
                        items.push(Item::Bond {
                            depth,
                            ax: ax + px * off * sgn,
                            ay: ay + py * off * sgn,
                            bx: bx + px * off * sgn,
                            by: by + py * off * sgn,
                            r: rr,
                            ca,
                            cb,
                            caps,
                        });
                    }
                }
            }
        }
    }

    // Atoms.
    for atom in &scene.atoms {
        let radius_w = atom_radius_world(view, atom.z, view.style);
        if radius_w <= 0.0 {
            continue;
        }
        let Some(p) = frame.project(atom.pos) else {
            continue;
        };
        let r = (radius_w * p.scale).max(0.8);
        let sx = ox + p.x;
        let sy = oy + p.y;
        if sx + r < rect.left() - 2.0
            || sx - r > rect.right() + 2.0
            || sy + r < rect.top() - 2.0
            || sy - r > rect.bottom() + 2.0
        {
            continue;
        }
        items.push(Item::Atom {
            depth: p.depth,
            x: sx,
            y: sy,
            r,
            base: element_rgb(atom.z),
            ao: atom_ao(view, atom.ao),
            gem: view.gem_mode,
        });
    }

    // Painter's algorithm: far to near.
    items.sort_unstable_by(|a, b| b.depth().total_cmp(&a.depth()));

    // Large scenes trade a few sphere segments for frame time (the atoms are
    // tiny on screen when thousands are visible at once).
    let seg_bias: usize = if scene.atoms.len() > 1500 {
        4
    } else if scene.atoms.len() > 800 {
        2
    } else {
        0
    };
    let circle = circle_table();
    // Reserve close to the real vertex/index counts so large scenes do not
    // reallocate and copy the mesh while it is being built.
    let atom_n = scene.atoms.len();
    let bond_n = if view.show_bonds && view.style == DisplayStyle::BallStick {
        scene.bonds.len()
    } else {
        0
    };
    let mut mesh = Mesh::default();
    mesh.texture_id = TextureId::default();
    mesh.vertices.reserve(atom_n * 22 + bond_n * 14 + 512);
    mesh.indices.reserve(atom_n * 80 + bond_n * 38 + 1536);
    for item in &items {
        match item {
            Item::Atom {
                x,
                y,
                r,
                base,
                ao,
                gem,
                ..
            } => push_atom_mesh(&mut mesh, circle, *x, *y, *r, *base, *ao, *gem, seg_bias),
            Item::Bond {
                ax,
                ay,
                bx,
                by,
                r,
                ca,
                cb,
                caps,
                ..
            } => push_bond_mesh(&mut mesh, circle, *ax, *ay, *bx, *by, *r, *ca, *cb, *caps),
            Item::Face {
                x, y, color, alpha, ..
            } => push_face_mesh(&mut mesh, *x, *y, *color, *alpha),
            Item::Line {
                ax,
                ay,
                bx,
                by,
                width,
                rgba,
                ..
            } => push_line_mesh(&mut mesh, *ax, *ay, *bx, *by, *width, *rgba),
        }
    }
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }

    // ---------------------------------------------------------------- overlays
    // Cell wireframe: drawn above atoms and bonds (like crystal++), with a
    // faint dark casing so the frame stays readable across bright atoms.
    if view.show_cell {
        let segs = cell_segments(structure, scene, view.show_subcell);
        if !segs.is_empty() {
            let mut overlay = Mesh::default();
            overlay.texture_id = TextureId::default();
            let casing_alpha = if pal.light { 0.20 } else { 0.44 };
            let outer_alpha = (pal.cell_outer_alpha * 1.3).clamp(0.55, 0.92);
            let inner_alpha = (pal.cell_inner_alpha * 1.15).clamp(0.20, 0.50);
            overlay.vertices.reserve(segs.len() * 20 + 16);
            overlay.indices.reserve(segs.len() * 28 + 24);
            // Pass 1: casing under the outer edges.
            for seg in &segs {
                if !seg.outer {
                    continue;
                }
                let (Some(pa), Some(pb)) = (frame.project(seg.a), frame.project(seg.b)) else {
                    continue;
                };
                push_line_mesh(
                    &mut overlay,
                    ox + pa.x,
                    oy + pa.y,
                    ox + pb.x,
                    oy + pb.y,
                    3.8,
                    [0.0, 0.0, 0.0, casing_alpha],
                );
            }
            // Pass 2: the lines themselves (subcell first, then outer edges).
            for seg in &segs {
                let (Some(pa), Some(pb)) = (frame.project(seg.a), frame.project(seg.b)) else {
                    continue;
                };
                let (rgb, alpha, width) = if seg.outer {
                    (pal.cell_outer, outer_alpha, 1.5)
                } else {
                    (pal.cell_inner, inner_alpha, 1.0)
                };
                push_line_mesh(
                    &mut overlay,
                    ox + pa.x,
                    oy + pa.y,
                    ox + pb.x,
                    oy + pb.y,
                    width,
                    [rgb[0], rgb[1], rgb[2], alpha],
                );
            }
            if !overlay.is_empty() {
                painter.add(egui::Shape::mesh(overlay));
            }
        }
    }

    // Topology network lines on top of the scene.
    for (a, b, color) in &overlays.topology_lines {
        let (Some(pa), Some(pb)) = (
            frame.project(Vec3::from_array(*a)),
            frame.project(Vec3::from_array(*b)),
        ) else {
            continue;
        };
        let p1 = Pos2::new(ox + pa.x, oy + pa.y);
        let p2 = Pos2::new(ox + pb.x, oy + pb.y);
        let rgb = [
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
        ];
        painter.line_segment([p1, p2], Stroke::new(5.2_f32, c32(rgb, 0.20)));
        painter.line_segment([p1, p2], Stroke::new(2.2_f32, c32(rgb, 0.92)));
    }

    // Selection / hover rings.
    if let Some(sel) = overlays.selected_site {
        draw_site_ring(
            &painter, &frame, view, scene, structure, sel, rect, pal.accent, 2.2, 4.0, true,
        );
    }
    let hover_now = if response.dragged() {
        None
    } else {
        response
            .hover_pos()
            .and_then(|p| pick_site(&frame, view, scene, structure, [p.x - ox, p.y - oy]))
    };
    overlays.hovered_site = hover_now;
    out.hovered_site = hover_now;
    if let Some(hov) = overlays.hovered_site {
        if Some(hov) != overlays.selected_site {
            draw_site_ring(
                &painter, &frame, view, scene, structure, hov, rect, pal.hover, 1.4, 2.6, false,
            );
        }
    }

    // Measurements.
    if view.show_measurements {
        draw_measurements(&painter, rect, &frame, overlays, &pal);
    }

    // Measurement click / selection clicks.
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let hit = pick_site(&frame, view, scene, structure, [pos.x - ox, pos.y - oy]);
            if measure_mode {
                out.measure_clicked_site = hit;
                if hit.is_none() {
                    out.clicked_empty = true;
                }
            } else if let Some(site) = hit {
                out.clicked_site = Some(site);
            } else {
                out.clicked_empty = true;
            }
        }
    }
    if response.double_clicked() && !measure_mode {
        if let Some(pos) = response.interact_pointer_pos() {
            out.double_clicked_site =
                pick_site(&frame, view, scene, structure, [pos.x - ox, pos.y - oy]);
        }
    }

    // Atom labels.
    if view.show_labels && !scene.atoms.is_empty() {
        let mut labels: Vec<(f32, Pos2, String, f32)> = Vec::new();
        for atom in &scene.atoms {
            let radius_w = atom_radius_world(view, atom.z, view.style);
            if radius_w <= 0.0 {
                continue;
            }
            let Some(p) = frame.project(atom.pos) else {
                continue;
            };
            let r = radius_w * p.scale;
            if r < 0.9 {
                continue;
            }
            let sx = ox + p.x;
            let sy = oy + p.y;
            if sx < rect.left() - 10.0
                || sx > rect.right() + 10.0
                || sy < rect.top() - 10.0
                || sy > rect.bottom() + 10.0
            {
                continue;
            }
            let size = (r * 0.82).clamp(9.0, 15.0);
            labels.push((
                p.depth,
                Pos2::new(sx, sy),
                get_element(atom.z).symbol.to_string(),
                size,
            ));
        }
        labels.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let max_labels = view.label_max_count.max(1);
        for (_, pos, symbol, size) in labels.into_iter().take(max_labels) {
            let font = FontId::proportional(size);
            let galley = painter.layout_no_wrap(symbol, font, c32(pal.text, 1.0));
            let sz = galley.size();
            let lrect = Rect::from_center_size(pos, egui::vec2(sz.x + 6.0, sz.y + 2.0));
            painter.rect_filled(lrect, 4.0, c32a(pal.pill_bg));
            painter.galley(
                Pos2::new(lrect.center().x - sz.x * 0.5, lrect.center().y - sz.y * 0.5),
                galley,
                c32(pal.text, 1.0),
            );
        }
    }

    // Axes gizmo + legend + empty hint.
    draw_axes(&painter, rect, &frame, structure, view, &pal);
    draw_legend(&painter, rect, scene, structure, view, &pal);
    if scene.atoms.is_empty() {
        draw_empty_hint(&painter, rect, &pal);
    }

    out
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crystal_core::cell::Cell;
    use crystal_core::math::{DVec3, IVec3};
    use crystal_core::scene::{SceneAtom, SceneBond, ScenePolyhedron, SceneStats};
    use crystal_core::structure::{Atom, AtomSite, Structure};

    fn test_structure() -> Structure {
        let mut s = Structure::default();
        let mut cell = Cell::default();
        cell.set_orthogonal(5.64, 5.64, 5.64);
        s.cell = cell;
        s.periodic = true;
        let placements: [(i32, [f64; 3]); 2] = [(11, [0.0, 0.0, 0.0]), (17, [0.5, 0.5, 0.5])];
        for (z, frac) in placements {
            let site = AtomSite {
                element: crystal_core::elements::element_symbol(z).to_string(),
                z,
                frac: DVec3::from_array(frac),
                cart: cell.to_cart(DVec3::from_array(frac)),
                occupancy: 1.0,
                ..Default::default()
            };
            let atom = Atom {
                frac: site.frac,
                cart: site.cart,
                z,
                site: s.sites.len(),
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            };
            s.sites.push(site);
            s.atoms.push(atom);
        }
        s.element_order = vec![11, 17];
        s.element_counts.insert(11, 1);
        s.element_counts.insert(17, 1);
        s
    }

    fn test_scene() -> SceneModel {
        let s = test_structure();
        let mut scene = SceneModel::default();
        for (i, atom) in s.atoms.iter().enumerate() {
            scene.atoms.push(SceneAtom {
                pos: atom.cart.as_f32(),
                z: atom.z,
                site: i as i32,
                cell: IVec3::ZERO,
                flags: 0,
                occupancy: 1.0,
                ao: 1.0,
            });
        }
        let a = scene.atoms[0].pos;
        let b = scene.atoms[1].pos;
        scene.bonds.push(SceneBond {
            a,
            b,
            atom_a: 0,
            atom_b: 1,
            za: 11,
            zb: 17,
            length: (b - a).length(),
            order: 1,
            flags: 0,
            ..Default::default()
        });
        scene.polyhedra.push(ScenePolyhedron {
            center_atom: 0,
            center_z: 11,
            center: a,
            ligand_atoms: vec![1, 1, 1, 1],
            vertices: vec![
                a + Vec3::new(1.0, 0.0, 0.0),
                a + Vec3::new(0.0, 1.0, 0.0),
                a + Vec3::new(0.0, 0.0, 1.0),
                a + Vec3::new(-1.0, -1.0, -1.0),
            ],
            faces: vec![0, 1, 2, 0, 1, 3, 0, 2, 3, 1, 2, 3],
            edges: vec![0, 1, 0, 2, 0, 3, 1, 2, 1, 3, 2, 3],
        });
        scene.center = Vec3::new(2.82, 2.82, 2.82);
        scene.radius = 5.0;
        scene.stats = SceneStats {
            atoms: 2,
            bonds: 1,
            polyhedra: 1,
            supercell_x: 1,
            supercell_y: 1,
            supercell_z: 1,
            ..Default::default()
        };
        scene
    }

    #[test]
    fn style_and_background_cycle() {
        assert_eq!(DisplayStyle::BallStick.next(), DisplayStyle::SpaceFilling);
        assert_eq!(DisplayStyle::SpaceFilling.next(), DisplayStyle::Polyhedra);
        assert_eq!(DisplayStyle::Polyhedra.next(), DisplayStyle::BallStick);
        assert_eq!(ALL_BACKGROUNDS.len(), 5);
        assert_eq!(ALL_STYLES.len(), 3);
        assert!(palette(BackgroundPreset::Paper).light);
        assert!(!palette(BackgroundPreset::Sapphire).light);
    }

    #[test]
    fn palettes_are_in_range() {
        for preset in ALL_BACKGROUNDS {
            let p = palette(preset);
            for c in [p.center, p.edge, p.bottom, p.glow, p.text, p.text_soft] {
                for v in c {
                    assert!(
                        (0.0..=1.0).contains(&v),
                        "{preset:?} colour {v} out of range"
                    );
                }
            }
            for alpha in [
                p.cell_outer_alpha,
                p.cell_inner_alpha,
                p.legend_bg[3],
                p.pill_bg[3],
            ] {
                assert!((0.0..=1.0).contains(&alpha));
            }
            let bg = background_color(&p, 0.0, 0.0);
            for v in bg {
                assert!((0.0..=1.0).contains(&v));
            }
            let v = vignette_factor(&p, 0.5, 0.5);
            assert!(v > 0.0 && v <= 1.0);
            assert!(vignette_factor(&p, 0.0, 0.0) > v);
        }
    }

    #[test]
    fn default_view_state_is_sane() {
        let v = ViewState::default();
        assert_eq!(v.style, DisplayStyle::BallStick);
        assert_eq!(v.background, BackgroundPreset::Obsidian);
        assert!(v.show_bonds && v.show_cell && v.show_axes && v.show_legend);
        assert!(!v.show_labels && !v.gem_mode);
        assert_eq!(v.element_visible.len(), 119);
        assert!(v.element_visible.iter().all(|&b| b));
        assert!(v
            .element_radius_scale
            .iter()
            .all(|&s| (s - 1.0).abs() < 1e-6));
        let mut v2 = v.clone();
        v2.fov_deg = 500.0;
        v2.sync_camera();
        assert_eq!(v2.fov_deg, 80.0);
        assert_eq!(v2.camera.fov_deg, 80.0);
    }

    #[test]
    fn cell_wireframe_segment_counts() {
        let s = test_structure();
        let mut scene = SceneModel::default();
        scene.stats.supercell_x = 1;
        scene.stats.supercell_y = 1;
        scene.stats.supercell_z = 1;
        let segs = cell_segments(&s, &scene, true);
        assert_eq!(segs.len(), 12, "a single cell has 12 edges");
        assert!(segs.iter().all(|seg| seg.outer));
        // The wireframe is centred on the origin, matching the kernel scene.
        let avg = segs.iter().fold(Vec3::ZERO, |acc, seg| acc + seg.a + seg.b)
            / (segs.len() as f32 * 2.0);
        assert!(
            avg.length() < 1e-3,
            "cell centre {:?} should be at the origin",
            avg
        );

        scene.stats.supercell_x = 2;
        scene.stats.supercell_y = 2;
        scene.stats.supercell_z = 2;
        let segs = cell_segments(&s, &scene, true);
        let outer = segs.iter().filter(|s| s.outer).count();
        assert_eq!(outer, 12);
        assert_eq!(segs.len(), 12 + 15, "outer edges plus internal divisions");
        let only_outer = cell_segments(&s, &scene, false);
        assert_eq!(only_outer.len(), 12);

        let mut empty = Structure::default();
        empty.cell = Cell::default();
        assert!(cell_segments(&empty, &scene, true).is_empty());
    }

    #[test]
    fn picking_respects_visibility_and_site_mapping() {
        let s = test_structure();
        let scene = test_scene();
        let mut view = ViewState::default();
        view.camera.set_viewport(800.0, 600.0);
        view.camera.fit(scene.center.to_array(), scene.radius);
        let frame = view.camera.frame(800.0, 600.0);
        // The first atom (site 0) sits at the origin; project it and pick there.
        let p = frame.project(scene.atoms[0].pos).unwrap();
        let hit = pick_site(&frame, &view, &scene, &s, [p.x, p.y]);
        // Either atom can win if they overlap on screen; both are valid sites.
        assert!(hit == Some(0) || hit == Some(1));
        // Pointer far away hits nothing.
        assert_eq!(pick_site(&frame, &view, &scene, &s, [-50.0, -50.0]), None);
        // Hiding the element makes it unpickable.
        let p1 = frame.project(scene.atoms[1].pos).unwrap();
        view.element_visible[17 - 1] = false;
        let only_other = pick_site(&frame, &view, &scene, &s, [p1.x, p1.y]);
        assert_ne!(only_other, Some(1));
        // Out-of-range site indices are ignored safely.
        let mut bad = scene.clone();
        bad.atoms[0].site = 999;
        let _ = pick_site(&frame, &view, &bad, &s, [p.x, p.y]);
    }

    #[test]
    fn legend_entries_follow_order_and_hide_elements() {
        let s = test_structure();
        let mut scene = test_scene();
        let mut view = ViewState::default();
        let entries = legend_entries(&view, &scene, &s);
        assert_eq!(entries, vec![(11, 1), (17, 1)]);
        view.element_visible[17 - 1] = false;
        let entries = legend_entries(&view, &scene, &s);
        assert_eq!(entries, vec![(11, 1)]);
        scene.atoms.clear();
        assert!(legend_entries(&view, &scene, &s).is_empty());
    }

    #[test]
    fn bondless_non_periodic_structure_is_safe() {
        let mut s = Structure::default();
        s.periodic = false;
        let scene = SceneModel::default();
        let mut view = ViewState::default();
        view.camera.fit([0.0; 3], 8.0);
        let frame = view.camera.frame(640.0, 480.0);
        assert_eq!(pick_site(&frame, &view, &scene, &s, [320.0, 240.0]), None);
        assert!(cell_segments(&s, &scene, true).is_empty());
        assert_eq!(legend_entries(&view, &scene, &s), Vec::new());
        // Structure with a cell but no atoms still draws the cell box.
        let mut s2 = Structure::default();
        let mut cell = Cell::default();
        cell.set_orthogonal(4.0, 4.0, 4.0);
        s2.cell = cell;
        assert_eq!(cell_segments(&s2, &scene, true).len(), 12);
    }

    #[test]
    fn bonding_helpers_are_nan_safe() {
        let mut s = test_structure();
        let mut scene = test_scene();
        let mut view = ViewState::default();
        view.camera.fit([f32::NAN, 0.0, 0.0], f32::NAN);
        let frame = view.camera.frame(f32::NAN, 0.0);
        let _ = pick_site(&frame, &view, &scene, &s, [f32::NAN, 0.0]);
        view.atom_scale = f32::NAN;
        view.bond_radius = f32::NAN;
        view.sync_camera();
        assert!(view.atom_scale.is_finite());
        assert!(view.bond_radius.is_finite());
        scene.atoms[0].pos = Vec3::new(f32::NAN, 0.0, 0.0);
        let _ = pick_site(&frame, &view, &scene, &s, [0.0, 0.0]);
        s.element_order.clear();
    }

    #[test]
    fn dangling_half_bonds_are_clipped_to_the_cell() {
        let mut s = Structure::default();
        let mut cell = Cell::default();
        cell.set_orthogonal(4.0, 4.0, 4.0);
        s.cell = cell;
        s.periodic = true;
        let mut scene = SceneModel::default();
        scene.stats.supercell_x = 1;
        scene.stats.supercell_y = 1;
        scene.stats.supercell_z = 1;
        let block = DVec3::new(2.0, 2.0, -2.0);
        let mut bond = SceneBond::default();
        bond.atom_a = 0;
        bond.atom_b = -1;
        bond.a = (cell.to_cart(DVec3::new(0.25, 0.25, 0.25)) - block).as_f32();
        bond.b = (cell.to_cart(DVec3::new(1.25, 0.25, 0.25)) - block).as_f32();
        let (ca, cb) = displayed_bond_endpoints(&bond, &s, &scene).expect("clipped stub");
        assert!(
            (ca.x + 1.0).abs() < 1e-4 && (ca.y + 1.0).abs() < 1e-4 && (ca.z - 1.0).abs() < 1e-4
        );
        assert!(
            (cb.x - 2.0).abs() < 1e-3 && (cb.y + 1.0).abs() < 1e-4 && (cb.z - 1.0).abs() < 1e-4,
            "clipped endpoint {:?} should sit on the +x cell face",
            cb
        );
        // Boundary atoms displayed: never clip.
        scene.stats.boundary_atoms = 4;
        let (_, ub) = displayed_bond_endpoints(&bond, &s, &scene).unwrap();
        assert!((ub.x - bond.b.x).abs() < 1e-5);
        scene.stats.boundary_atoms = 0;
        // Segments completely outside the block are dropped.
        let mut outside = SceneBond::default();
        outside.atom_a = 0;
        outside.atom_b = -1;
        outside.a = Vec3::new(10.0, 0.0, 0.0);
        outside.b = Vec3::new(12.0, 0.0, 0.0);
        assert!(displayed_bond_endpoints(&outside, &s, &scene).is_none());
        // Bonds between two displayed atoms are never clipped.
        bond.atom_b = 1;
        let (_, nb) = displayed_bond_endpoints(&bond, &s, &scene).unwrap();
        assert!((nb.x - bond.b.x).abs() < 1e-5);
        // Invalid cell: no clipping.
        s.cell.valid = false;
        bond.atom_b = -1;
        let (_, raw_b) = displayed_bond_endpoints(&bond, &s, &scene).unwrap();
        assert!((raw_b.x - bond.b.x).abs() < 1e-5);
    }

    fn run_frame(
        ctx: &egui::Context,
        view: &mut ViewState,
        scene: &SceneModel,
        structure: &Structure,
        overlays: &mut ViewOverlays,
        measure: bool,
        time: f64,
        events: Vec<egui::Event>,
    ) -> ViewportOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 700.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ViewportOutput::default();
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    out = draw_viewport(ui, view, scene, structure, overlays, measure);
                });
        });
        out
    }

    fn press(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn interactive_viewport_headless_hover_click_and_measure() {
        let s = test_structure();
        let scene = test_scene();
        let ctx = egui::Context::default();
        let mut view = ViewState::default();
        view.camera.set_viewport(1000.0, 700.0);
        view.fit_to_scene(&scene);
        let mut overlays = ViewOverlays::default();

        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.0,
            vec![],
        );
        let rect = out.viewport_rect;
        assert!(
            rect.width() > 800.0 && rect.height() > 500.0,
            "rect={rect:?}"
        );
        assert_eq!(out.hovered_site, None);
        assert!(!out.clicked_empty && out.clicked_site.is_none());

        let frame = view.camera.frame(rect.width(), rect.height());
        let atom0 = frame.project(scene.atoms[0].pos).unwrap();
        let pos0 = Pos2::new(rect.left() + atom0.x, rect.top() + atom0.y);
        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.02,
            vec![egui::Event::PointerMoved(pos0)],
        );
        assert_eq!(
            out.hovered_site,
            Some(0),
            "hovering atom 0 must pick site 0"
        );
        assert_eq!(overlays.hovered_site, Some(0));
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.04,
            vec![press(pos0, true)],
        );
        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.06,
            vec![press(pos0, false)],
        );
        assert_eq!(out.clicked_site, Some(0), "clicking atom 0 selects site 0");
        assert!(!out.clicked_empty);

        // Click on empty space.
        let empty = Pos2::new(rect.left() + 8.0, rect.top() + 8.0);
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.08,
            vec![egui::Event::PointerMoved(empty)],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.10,
            vec![press(empty, true)],
        );
        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.12,
            vec![press(empty, false)],
        );
        assert!(out.clicked_empty && out.clicked_site.is_none());

        // Measure mode: atom 1 click is reported as measure_clicked_site only.
        let frame = view.camera.frame(rect.width(), rect.height());
        let atom1 = frame.project(scene.atoms[1].pos).unwrap();
        let pos1 = Pos2::new(rect.left() + atom1.x, rect.top() + atom1.y);
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            true,
            0.14,
            vec![egui::Event::PointerMoved(pos1)],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            true,
            0.16,
            vec![press(pos1, true)],
        );
        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            true,
            0.18,
            vec![press(pos1, false)],
        );
        assert_eq!(out.measure_clicked_site, Some(1));
        assert!(out.clicked_site.is_none());
        // Hover is still reported in measure mode.
        assert_eq!(out.hovered_site, Some(1));
    }

    #[test]
    fn interactive_viewport_headless_drag_zoom_and_auto_rotate() {
        let s = test_structure();
        let scene = test_scene();
        let ctx = egui::Context::default();
        let mut view = ViewState::default();
        view.camera.set_viewport(1000.0, 700.0);
        view.fit_to_scene(&scene);
        let mut overlays = ViewOverlays::default();
        let out = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.0,
            vec![],
        );
        let rect = out.viewport_rect;
        let center = rect.center();

        // Drag to orbit.
        let yaw0 = view.camera.yaw;
        let pitch0 = view.camera.pitch;
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.02,
            vec![egui::Event::PointerMoved(center), press(center, true)],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.04,
            vec![egui::Event::PointerMoved(center + egui::vec2(60.0, 20.0))],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.06,
            vec![press(center + egui::vec2(60.0, 20.0), false)],
        );
        assert!(
            (view.camera.yaw - yaw0).abs() > 0.05,
            "drag should orbit: yaw {} -> {}",
            yaw0,
            view.camera.yaw
        );
        assert!((view.camera.pitch - pitch0).abs() > 0.01);

        // Let the pointer settle after the drag (releases any active drag state).
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.08,
            vec![],
        );

        // Wheel zoom.
        let dist0 = view.camera.distance;
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.12,
            vec![egui::Event::PointerMoved(center)],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.14,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 60.0),
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            0.16,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 60.0),
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            view.camera.distance < dist0 * 0.98,
            "wheel up should zoom in: {} -> {}",
            dist0,
            view.camera.distance
        );

        // Auto rotation advances yaw and ticks the camera.
        view.auto_rotate = true;
        view.rotate_speed = 60.0;
        let yaw2 = view.camera.yaw;
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            1.0,
            vec![egui::Event::PointerMoved(Pos2::new(
                rect.left() + 4.0,
                rect.top() + 4.0,
            ))],
        );
        let _ = run_frame(
            &ctx,
            &mut view,
            &scene,
            &s,
            &mut overlays,
            false,
            1.1,
            vec![],
        );
        assert!(
            (view.camera.yaw - yaw2).abs() > 1e-3,
            "auto rotation should advance yaw: {} -> {}",
            yaw2,
            view.camera.yaw
        );
        assert!(view.camera.auto_rotate);
    }

    #[test]
    fn interactive_viewport_headless_renders_every_style_and_overlay() {
        let s = test_structure();
        let scene = test_scene();
        let ctx = egui::Context::default();
        let mut view = ViewState::default();
        view.camera.set_viewport(1000.0, 700.0);
        view.fit_to_scene(&scene);
        view.show_labels = true;
        view.gem_mode = true;
        let mut overlays = ViewOverlays::default();
        overlays.selected_site = Some(0);
        overlays.measurement_points = vec![
            scene.atoms[0].pos.to_array(),
            scene.atoms[1].pos.to_array(),
            [1.0, 0.0, 0.0],
        ];
        overlays
            .measurement_labels
            .push(([0.5, 0.0, 0.0], "1.000 Å · 90.0°".to_string()));
        overlays
            .topology_lines
            .push(([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [255, 200, 80]));
        overlays.show_measurement_points = true;
        overlays.lattice_plane = Some(crystal_core::LatticePlaneMesh {
            polygon: vec![
                Vec3::new(-2.0, -2.0, 0.0),
                Vec3::new(2.0, -2.0, 0.0),
                Vec3::new(2.0, 2.0, 0.0),
                Vec3::new(-2.0, 2.0, 0.0),
            ],
            normal: Vec3::new(0.0, 0.0, 1.0),
            d_spacing: 2.0,
            color: crystal_core::math::Color::new(0.24, 0.72, 0.86, 0.34),
        });
        let mut t = 0.0;
        for preset in ALL_BACKGROUNDS {
            for style in ALL_STYLES {
                view.background = preset;
                view.style = style;
                t += 0.02;
                let out = run_frame(&ctx, &mut view, &scene, &s, &mut overlays, false, t, vec![]);
                assert!(out.viewport_rect.width() > 800.0);
            }
        }
        // Hidden elements and tiny viewport paths.
        view.element_visible[11 - 1] = false;
        view.element_radius_scale[17 - 1] = 0.0;
        view.show_legend = true;
        view.show_axes = true;
        t += 0.02;
        let _ = run_frame(&ctx, &mut view, &scene, &s, &mut overlays, false, t, vec![]);
        view.element_visible = [true; 119];
        view.element_radius_scale = [1.0; 119];
        // Empty scene: no panic and no pick.
        let empty_scene = SceneModel::default();
        let empty_struct = Structure::default();
        t += 0.02;
        let out = run_frame(
            &ctx,
            &mut view,
            &empty_scene,
            &empty_struct,
            &mut overlays,
            false,
            t,
            vec![egui::Event::PointerMoved(Pos2::new(500.0, 350.0))],
        );
        assert_eq!(out.hovered_site, None);
    }
}
