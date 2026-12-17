# Architecture and development notes

Developed on **dsh** · **Rewrite in Rust**. The C++ reference tree is external and optional.

## Repository map

- `source/crystalpp-1.7.0/` — extracted, read-only C++ reference (audited by QA/security).
- `docs/baseline-cpp-tests.txt` — result of the original C++ core test suite (oracle).
- `crates/crystal-core/` — dependency-free Rust kernel (safe Rust only).
- `crates/crystal-mini/` — `crystal-for-mini` GUI + CLI binary (eframe 0.31 / egui, Rust 1.100).
- `crates/crystal-mini/assets/` — copied `library/` (263 CIFs + index.tsv) and `examples/`.
- `tools/` — reproducible data conversion and verification scripts.
- `docs/` — audit, verification, parity and release documentation.

## Crystal kernel API

- `math`: `DVec3`, `IVec3`, `DMat3`, `Vec3`, `Color`, `Aabb`.
- `cell`: `Cell` (exact triclinic minimum image / shift enumeration), `canonical_bond_order`, `periodic_distance`.
- `elements`: 118-element table (Cordero covalent radii, CPK/Jmol colours, gem optics).
- `symmetry`: `SymOp`, `parse_symmetry_operation`, 530-setting / 230-group database generated in
  `spacegroup_data.rs` (bit-packed operation table; decode as in `Symmetry.cpp`). `symmetry.rs`
  functions must match the scaffolded signatures (`space_group_operations_for_setting`,
  `builtin_space_group_operations`, `space_group_number_from_symbol`, `space_group_setting_from_hall`, ...).
- `parsers`: `parse_{cif,xyz,vesta,poscar,pdb}_text(text, &ParseOptions) -> Result<Structure, ParseError>`,
  `load_structure_file(&Path, &ParseOptions)`, `save_structure_to_{cif,xyz,poscar,pdb}`, `read_text_file`,
  `resolve_element_token(raw) -> (i32, String)`. Keep the scaffolded signatures. Port every behavior
  exercised by `tests/core_tests.cpp`: CIF loops/uncertainties/quoted values/multi-block selection,
  H-M/Hall/IT resolution, explicit symops precedence, dual-origin choice, partial occupancy merging,
  disorder grouping, element token resolution, POSCAR/PDB/XYZ/VESTA readers, round-trip writers.
- `bonding`: `BondingOptions` (defaults equal C++), `build_periodic_bonds` (exact periodic candidates,
  tolerance window, valence saturation, ionic window, metal-metal rejection, oxo rules, H-bonds,
  disorder), `rebuild_bond_table`, manual bond editing helpers.
- `topology`: `analyze_topology`, `analyze_site` (1–5 shells + shortest ring), `.clnet` read/write,
  net colours; 7-fold `dia-c7-axial` and 5-fold `atc-dia-c5-centers` examples must report 7 and 5 nets.
- `analysis`: PXRD (`compute_powder_xrd`, `export_xrd_csv`), RDF, lattice planes, crystal metrics,
  reciprocal metrics, SAED, `analyze_polyhedra`, `compute_site_multiplicities`, `wrap_atoms_to_unit_cell`,
  `make_supercell_structure`, `center_molecule_structure`. Port all C++ tests for these (halite XRD
  31.69°/2.820 Å, systematic absences, diamond 111, RDF 2.82 Å, density 2.165, etc.).
- `scene`: `build_scene` with supercell, boundary atoms, complete-cell boundary copies, polyhedra with
  complete shells and multi-element centres, convex hull, AO baking. Must satisfy C++ tests: halite
  1×1×1 boundary ON gives every core atom degree 6; polyhedron vertices have displayed ligand atoms
  and bonds; spinel builds Mg and Al polyhedra.
- `library`: index parsing, safe file-name validation, search filtering.

Important details: the parser layer must enforce `ParseOptions.max_sites` (cap 100k), reject
oversized/non-finite inputs, and never panic on arbitrary text. File loaders cap input size
(64 MiB) and handle invalid UTF-8 lossily/safely. No `unsafe` anywhere in the workspace.

## GUI / viewport interface contract

The GUI is an egui desktop app (eframe 0.31.1, glow backend). The 3D scene is projected and painted on
the CPU through `egui::Painter` for the viewport, with a separate software renderer for deterministic
PNG exports. This avoids custom OpenGL/WGL unsafe code and works on every Windows desktop.

`viewport-render` provides these public items (keep names stable; coordinate changes via message):

```rust
// camera.rs
pub struct OrbitCamera { /* yaw, pitch, distance, target, fov_deg, orthographic, auto_rotate, rotate_speed */ }
impl OrbitCamera {
    pub fn new() -> Self;
    pub fn fit(&mut self, center: [f32; 3], radius: f32);
    pub fn reset(&mut self);
    pub fn orbit(&mut self, dx: f32, dy: f32);
    pub fn pan(&mut self, dx: f32, dy: f32);
    pub fn zoom(&mut self, factor: f32);
    pub fn rotate_step(&mut self, yaw_deg: f32, pitch_deg: f32);
    pub fn set_view_axis(&mut self, axis: usize); // 0 iso, 1..6 = +a,-a,+b,-b,+c,-c
    pub fn tick_auto_rotate(&mut self, dt: f32);
}

// viewport.rs
#[derive(Clone, Copy, PartialEq, Eq)] pub enum DisplayStyle { BallStick, SpaceFilling, Polyhedra }
#[derive(Clone, Copy, PartialEq, Eq)] pub enum BackgroundPreset { Obsidian, Paper, Sapphire, Gallery, Parchment }
pub struct ViewState { camera, style, atom_scale, bond_radius, show_bonds, show_cell, show_subcell,
    show_labels, show_legend, show_axes, gem_mode, show_ao, show_vignette, background, ... }
impl Default for ViewState { ... }
pub struct ViewOverlays {
    pub selected_site: Option<usize>,
    pub hovered_site: Option<usize>,
    pub measurement_points: Vec<[f32; 3]>,
    pub measurement_labels: Vec<([f32; 3], String)>,
    pub topology_lines: Vec<([f32; 3], [f32; 3], [u8; 3])>,
    pub lattice_plane: Option<crystal_core::LatticePlaneMesh>,
    pub show_measurement_points: bool,
}
#[derive(Default)]
pub struct ViewportOutput {
    pub hovered_site: Option<usize>,
    pub clicked_site: Option<usize>,
    pub double_clicked_site: Option<usize>,
    pub clicked_empty: bool,
    pub measure_clicked_site: Option<usize>,
    pub viewport_rect: egui::Rect,
}
/// Paints the scene into the available UI space, handles orbit/pan/zoom and hover/pick.
pub fn draw_viewport(ui: &mut egui::Ui, view: &mut ViewState, scene: &SceneModel,
    structure: &Structure, overlays: &mut ViewOverlays, measure_mode: bool) -> ViewportOutput;

// software_render.rs
pub fn render_rgba(scene: &SceneModel, structure: &Structure, view: &ViewState,
    overlays: &ViewOverlays, size: [u32; 2]) -> image::RgbaImage;
pub fn save_png(path: &std::path::Path, scene: &SceneModel, structure: &Structure,
    view: &ViewState, overlays: &ViewOverlays, size: [u32; 2]) -> Result<(), String>;
```

Scene atom picking maps scene atoms to `scene.atoms[i].site` (index into `structure.atoms`).
`ViewState` may expose extra fields with `pub`; UI accesses `view.camera` for toolbar fit/reset and
keyboard shortcuts. `software_render` must be deterministic, support transparent background and 1×/2×
supersampling, and render atoms/bonds/polyhedra/cell/axes/labels/measurements/lattice plane. Keep it
fast enough for 1600×1000 with ~1–5k atoms. Avoid panics on empty scenes.

`ui-shell` owns app state, all panels, library modal, editing/undo, measurement logic, topology/XRD/
RDF/SAED panel rendering, settings persistence, i18n (中文/English), shortcuts, error/toast UI, CLI
argument parsing, and embedded assets via `include_dir!`. CLI must support:
`--help`, `--version` ("crystal for mini 1.0.0"), `--scene <file>`, `--screenshot <png>`,
`--size WxH`, `--shot-ui` (best effort), `--supercell NxNxN`, `--style ball|fill|poly`,
`--tab <name>`, `--library`, `--smoke-test` (open the real window, run a few frames, save a UI
screenshot if possible, exit 0; print `SMOKE OK`), `--list-library`, `--diagnose <file>`.
`--screenshot` uses the deterministic software renderer and must exit 0 after writing a valid PNG.

Product identity: window title `crystal for mini v1.0.0`, brand `crystal for mini`, version `1.0.0`.
The UI should be polished, dark graphite + teal accent (see original `Theme.h`/README for tokens),
responsive, with clear empty/error states and no fake controls. Provide real functionality for every
visible control. For external file access use explicit user-selected paths or paths passed on the CLI;
never auto-launch browsers, shells, or other processes. No network code.

## UI feature checklist (v1.0.0 parity goals)

1. **Structure**: formula, space group, cell parameters, volume, density, atoms/sites, composition
   chips, source format/path, parse notes/warnings, copy summary, fit-to-view.
2. **Atoms**: display style, atom scale, labels, legend, axes, boundary atoms, AO toggle, element
   table (colour swatch, symbol, name, covalent/vdW radii, count in cell), per-element visibility/
   radius controls if feasible.
3. **Bonds**: tolerance, hydrogen bonds, recompute, visibility, thickness, statistics (count, mean,
   range), auto-bond state.
4. **Cell**: supercell n×n×n (1–4, or 1–8 with clamp), cell wireframe, subcell, axes, boundary copies,
   cell parameter editing (a/b/c/α/β/γ) with validation, apply, reset, full-cell fit.
5. **Polyhedra**: enable, opacity, edges, centre element selector, count, coordination summary,
   volume/ECoN metrics (from `analyze_polyhedra` if feasible).
6. **Analysis**: measurement mode (distance/angle, clear), topology analysis (net count, ring size,
   ring highlight, demo 7-fold/5-fold load buttons using embedded examples), PXRD (compute, plot,
   radiation choice, download CSV), RDF (compute, plot), SAED (compute, plot spots), lattice planes
   (hkl/offset/show), maximum coordination / bond stats.
7. **Render**: style, gemstone/scientific shading, AO, vignette, background preset, auto-rotation and
   speed, FOV 20–80°, reset view, orthographic toggle, PNG export (1×/2×), CIF/XYZ export.
8. **Performance**: live FPS/frame time, scene atom/bond/polyhedron counts, build time, display
   speed, memory-ish stats; honest values only.
9. **Settings**: language 中文/English, restore defaults, persisted settings in
   `%APPDATA%\crystal-for-mini\settings.json` (fail gracefully), version/build info, shortcut list.
10. **Editing/history**: 50-step undo/redo for cell edits, atom edits, supercell apply; dirty marker `*`
    in title; F2 atom edit, Ctrl+E cell edit, add/delete atoms in Atoms panel; modified structure
    rebuilds bonds/scene; CIF export uses P1 after atom edits.
11. **Library modal**: 263 embedded entries, search over names/formula/space group/COD, load on click,
    escape/close. No network calls.
12. **Keyboard**: programmatic + text-input-safe shortcuts: R/F fit, Home reset, 1–6 axes, 0 iso,
    T style cycle, P projection, B bonds, C cell, H labels, L language, M measurement, F2 edit, Ctrl+E
    cell edit, Ctrl+Z/Y undo/redo, Ctrl+O open, Ctrl+L library, F1 help, G legend, Esc cancel, Tab
    collapse panel.

## Quality bar

- `cargo build --release` succeeds with no warnings from our code (at minimum: build must succeed).
- `cargo test --workspace` passes; QA parity/security tests pass.
- No `unsafe`, no network, no process spawning, no eval; dependencies limited to the deliberate
  GUI/image/dialog/serialization crates in `crystal-mini`.
- `cargo fmt` run on changed files (rustfmt available).
- Screenshots: at least `artifacts/01-halite.png`, `02-quartz.png`, `03-spinel-polyhedra.png`,
  `04-topology.png`, `05-ui.png` produced and reviewed by the lead.
- All known deviations documented honestly in `docs/VERIFICATION.md` / README.
