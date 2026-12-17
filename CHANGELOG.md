# Changelog

All notable changes to **crystal for mini** are recorded here. The product version starts at
`1.0.0` as requested (the C++ lineage it was ported from is `crystal++ 1.7.0`).

## [1.0.0] — 2026-12-17

### Initial Rust rewrite

- Ported the complete `crystal++ 1.7.0` crystallography kernel from C++20 to dependency-free safe
  Rust (`crystal-core`): 118-element table, 530 Hall settings / 230 space groups / 7388 symmetry
  operations, CIF/XYZ/VESTA/POSCAR/PDB readers, CIF/XYZ/POSCAR/PDB writers, symmetry expansion,
  chemistry-aware periodic bonding, periodic-net topology and ring analysis, `.clnet` exchange,
  PXRD, RDF, SAED, Miller planes, crystal metrics, polyhedra/ECoN/volume analysis, Wyckoff site
  multiplicities, 1×1×1–8×8×8 supercells, scene building with boundary atoms, complete-cell copies
  and coordination polyhedra.
- Rebuilt the desktop application in Rust with `eframe 0.31.1` (egui/glow): nine functional
  modules (Structure, Atoms, Bonds, Cell, Polyhedra, Analysis, Render, Performance, Settings), a
  7-tab analysis workspace (Measure, Topology, PXRD, RDF, SAED, Lattice plane, Coordination),
  263-entry embedded crystal library with search, editable atoms/cell/supercell with 50-step
  undo/redo, measurement, deterministic PNG/CIF/XYZ exports, Chinese/English UI, shortcut help,
  toast notifications, settings persistence, and a CLI with diagnostics, library listing and
  real-window smoke/capture modes.
- Added a deterministic CPU software renderer (1600×1000 PNG export, transparent background,
  super-sampling) and a CPU-projected interactive viewport. This removes the original hand-written
  WGL/GL function dispatch, GDI+ glyph cache and WIC encoder from the trusted-computing base.
- Embedded the 263 structure CIF files, `index.tsv`, example structures and `.clnet` tables at
  compile time (`include_dir!`); the release is a single portable executable.

### Security

- `#![forbid(unsafe_code)]` in both crates; `crystal-core` has zero dependencies; no network,
  process launch, scripting engine or implicit sidecar loading in application code.
- Hardened all untrusted input paths: 64 MiB file cap, CIF token/loop/block caps, 2048-symop cap
  with hash-based de-duplication, 100k site and 400k expansion caps, finite-number gates,
  parse-time metadata clamping.
- Path safety: plain-`.cif` basename validation for the library index (no separators, traversal,
  UNC/drive prefixes, control characters or Windows reserved device names); library data embedded,
  never joined at runtime; `.clnet` only from embedded examples or explicit in-memory APIs.
- Resource budgets for PXRD (120M scatterer evaluations, now pre-checked per h-slice), SAED (60M),
  RDF sampling, topology (500k edges), scene (2M atoms / 1.5M bonds, 4000 polyhedra), 8× supercell
  limit, plus renderer pixel budgets.
- Atomic, durable writes (same-directory `create_new` temp + `flush`/`sync_all` + rename) for
  CIF/XYZ/POSCAR/PDB, XRD CSV, PNG screenshots, UI screenshots and settings; failed exports leave
  existing targets untouched.
- Settings capped at 256 KiB and sanitised (finite/clamped window size); corrupt/oversized/missing
  settings fall back to defaults; stored only in `%APPDATA%\crystal-for-mini\settings.json`.
- Panic containment: bounded panic log under `%APPDATA%\crystal-for-mini\panic.log`, plus a
  `catch_unwind` frame wrapper that shows a dismissible recovery banner instead of crashing;
  capture/smoke modes still exit cleanly.
- `--smoke-test` without `--screenshot` writes `%TEMP%\crystal-for-mini-smoke.png`; explicit targets
  are no longer pre-deleted before capture.

### Verification

- C++ oracle baseline reproduced: all 21 lines of `docs/baseline-cpp-tests.txt`; 263/263 library
  CIFs parse, 263-row oracle comparison (`docs/baseline-library.tsv`) shows 0 differences.
- Independent test suite: 255 tests passing, 0 failed, 3 ignored diagnostics (core unit 95,
  parity 75, security-hardening 20, app unit 79, CLI contract 6, benchmark diagnostics 2 ignored),
  covering parity, security hardening (deterministic fuzzing, hostile inputs, path traversal,
  budgets), app logic, and the real-binary CLI contract. Release build is warning-free; formatting
  is clean; clippy has 0 deny errors.
- Independent Rust security review PASS (0 blocking / 0 High / 0 Medium open); all Medium findings
  from the C++ audit closed or reduced to documented low/accepted residuals.
- Real-window smoke (`SMOKE OK`) and full-UI screenshots verified from the release binary.

### Optimization rounds (after initial verification)

- **R1 — Data safety & UI polish**: unsaved-changes guard across window close, Open, library,
  drag-and-drop and topology demos (Save CIF… / Discard / Cancel), drag-and-drop local files,
  full cell-parameter grid in the Structure panel, 9 new state-machine tests.
- **R2 — Performance**: software renderer optimizations (fused tone-map/gamma LUT, scan-span
  rasterizers, pre-projected/depth-sorted atoms, coarse-grid background/vignette, fast lossless
  PNG encoding) cut in-process render time ~58–62% and PNG save time ~72–78%; interactive mesh
  build ~38–42% faster; CLI end-to-end final speedups ~32–36% after durable atomic writes.
  PXRD ~3.9× faster (halite→faujasite aggregate; 100k-atom/68 Å worst case 5.35 s → 3.9 ms via
  per-slice budget pre-check); RDF ~1.8× faster; atomic XRD CSV export. Parser test warning
  removed.
- **R3 — Security hardening**: settings cap/atomic/clamp, panic hook + frame containment, atomic
  UI screenshot and software PNG writes, robust parser temp writer (R-2b), `--smoke-test` temp
  default, `forbid(unsafe_code)`; independent security re-review PASS; final QA verification pass.

### Known limitations (documented in README §5.3/§9)

- Viewport is CPU-projected/rasterized, not the original OpenGL 4.6 PBR pipeline; GPU-only
  features (dynamic resolution, MSAA/SSAO/bloom, GPU timers) are not applicable.
- Single-threaded kernel; no TaskPool/SIMD/parallel PXRD; budgets bound worst-case runtimes.
- Not ported: `--script` automation, `--bench`, `--capture-window`, multi-window, `.clnet`
  import/export UI (kernel APIs and embedded demos exist), manual bond-editing UI.
- `opengl32.dll`/`libEGL.dll` are loaded by the GUI dependency stack (eframe/glow/glutin); run the
  portable binary from a trusted, non-user-writable directory (see README §5.3).
- `webbrowser` is linked transitively by `egui-winit` but has no call sites.
- Pixel output is not bit-identical to the C++ renderer (different rendering stack).
