> Historical development report. Executable hashes and timings below refer to pre-publication builds. For the public build see [v1.0.0](../RELEASE.md).

# Optimization Rounds — crystal for mini v1.0.0

**Rule of engagement**: optimization started only **after** the initial verification pass
(`docs/VERIFICATION.md`, 219 tests, 263/263 library structures, 21/21 C++ baseline items) had
passed, and every round had to keep the C++ parity tests, the security hardening tests, the
resource budgets and the “no `unsafe` / no network / no process / no scripting” rules intact.

**Machine and method**: local Windows 11 x64 desktop; release profile (thin LTO, `overflow-checks =
true`); Rust 1.100.1. Timings are medians unless stated otherwise; sizes are bytes. The rendering
benchmark script is `tools/bench_render.ps1` (reproducible); kernel numbers come from in-process A/B
harnesses built by the module owner and removed after measurement (values in the completion
reports and `target/bench-*` scratch JSON when present). Absolute numbers vary with CPU/AV/disk;
the ratio is the comparable result.

| Round | Theme | Owner(s) | Scope |
| --- | --- | --- | --- |
| R1 | Data safety & UI polish | ui-shell (t9) | dirty-document guard, drag-and-drop, structure panel |
| R2 | Rendering & kernel performance | viewport-render (t10), core-analysis (t11), core-parsers (t12) | software renderer, interactive viewport, PXRD/RDF |
| R3 | Security hardening | ui-shell (t13), viewport-render (t14), core-parsers (t12), security-auditor (t15), qa-verifier (t16) | settings, panic containment, atomic exports, PXRD budget, final re-review |

---

## Round 1 — Data safety and UI polish (t9)

**Problem found in review**: the first release could lose unsaved atom/cell/supercell edits on
window close, Open, library selection or topology demo replacement; the structure panel truncated
the six cell parameters at the default panel width; there was no drag-and-drop (a parity item in
the original app).

**Delivered**

- **Unsaved-changes guard** (`app.rs`, `panels.rs`): when the document is dirty, close requests use
  `ViewportCommand::CancelClose` and Open / library click / drag-and-drop / topology demo all go
  through one state machine. The modal offers **Save CIF… / Discard changes / Cancel**; Save uses
  the native save dialog and only continues the deferred action after a successful write. Capture
  runs (`--smoke-test`, `--shot-ui`) bypass the guard and never write settings.
- **Drag-and-drop** (`main.rs`, `app.rs`): `with_drag_and_drop(true)`; only the first dropped entry
  that resolves to a regular local file is loaded, through the same guard and parser caps; folders,
  missing paths and web-only entries are rejected with a toast.
- **Structure panel** (`panels.rs`): cell parameters now display as a full 4-column monospaced
  grid (`a/b/c` in Å and `α/β/γ` in °) plus volume, with no ellipsis.
- **Tests**: 9 new headless state-machine tests (guard cancel/discard/save-success/save-failure,
  close interception, dropped-file selection, capture bypass, demo guard). Mini-crate unit tests
  went **47 → 56**; the full workspace test suite stayed green.
- **E2E evidence**: a real-window run with a dirty document intercepted `WM_CLOSE` and stayed
  alive; a clean document exited 0. Screenshots: `screenshots/12-ui-guard.png` (new modal) and the
  structure-panel screenshot in `screenshots/`.

**Trade-off**: “Save CIF…” writes a CIF copy and then continues the requested action (close/open/
load). If the native save dialog is cancelled, the guard remains open with an explanation. The
document is not marked clean merely because a CIF copy was written; if the user cancels a deferred
Open afterwards, the in-memory document stays open and dirty (a CIF copy exists on disk).

---

## Round 2 — Performance

### 2.1 Rendering (t10 + t14)

The original interactive viewport is painted through egui on the CPU; native software PNG export
is the deterministic CLI path. Profiling found avoidable per-pixel `powf`/`sqrt`/`exp` work,
AABB-wide rasterization of thin capsules and lines, per-atom heap allocations in the interactive
mesh path, and per-pixel background/vignette evaluation.

**Key optimizations (safe Rust, no new dependencies)**

- Fused tone-mapping + gamma lookup table (replacing three `powf` calls per pixel); integer-power
  specular/Fresnel; scan-span-only capsule-bond and line rasterizers instead of full AABB loops.
- Atoms/bonds pre-projected, clipped and depth-sorted near-to-far (early-z rejection); background
  and vignette sampled on coarse grids through the shared palette helpers and streamed per row.
- Downsampling rewritten with direct slice writes and dedicated 1×/2× paths; lossless fast-deflate
  PNG encoding (13× faster encode; PNG files 12–18% larger, **pixels unchanged**).
- Interactive: stack ring buffers (no heap allocation per atom/highlight), precomputed unit-circle
  table, cheap specular/Fresnel approximations used only in the interactive path, accurate mesh
  reservation, `sort_unstable_by` + `total_cmp`.

**A. CLI end-to-end** (release binary, 1600×1000, 1 warm-up + 5 timed runs; baseline = pre-R2
binary; optimized = t10 non-durable write; t14 = final with atomic/durable write):

| Case | Atoms / bonds / polyhedra | Baseline ms | t10 optimized ms | Δ vs baseline | t14 final (atomic write) ms | Δ vs baseline |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| halite | 27 / 66 / 0 | 197.6 | 108.0 | −45.3% | 126.5 | −36.0% |
| spinel polyhedra | 89 / 128 / 8 | 183.2 | 107.1 | −41.5% | 125.0 | −31.8% |
| zsm-5 2×2×2 | 2624 / 3232 / 0 | 214.3 | 122.0 | −43.1% | 143.7 | −32.9% |
| faujasite 2×2×2 | 8215 / 17670 / 0 | 304.4 | 155.0 | −49.1% | 203.0 | −33.3% |

t14 adds durability required by security review R-2 (fresh temp file + `write_all` + `flush` +
`sync_all` + atomic rename + AV scan of the new temp name): +18–48 ms versus t10, which is why the
final gain is ~32–36% rather than ~42–49%. Fixed process startup is ~72–78 ms (`--version`), so
the halite CLI wall time is now dominated by startup. A lead replication run against the final
build measured 125–130 / 120–124 / 138–156 / 185–202 ms, consistent with the table.

**B. In-process renderer harness** (release, median; separate from process startup):

| Case | Render baseline → optimized | Δ | `save_png` baseline → optimized | Δ |
| --- | ---: | ---: | ---: | ---: |
| halite | 51.47 → 19.78 ms | −61.6% | 114.54 → 25.02 ms | −78.2% |
| spinel polyhedra | 43.16 → 18.01 ms | −58.3% | 93.60 → 23.19 ms | −75.2% |
| zsm-5 2×2×2 | 69.83 → 27.37 ms | −60.8% | 137.18 → 33.13 ms | −75.8% |
| faujasite 2×2×2 | 123.88 → 51.18 ms | −58.7% | 205.09 → 56.75 ms | −72.3% |

**C. Interactive headless** (viewport mesh build + egui tessellate, release, average of 12 frames):

| Case | Build baseline → optimized | Δ | Build + tessellate baseline → optimized | Δ |
| --- | ---: | ---: | ---: | ---: |
| halite | 0.10 → 0.11 ms | noise floor | 0.20 → 0.21 ms | noise floor |
| zsm-5 2×2×2 (2624 atoms) | 3.07 → 1.78 ms | −42.0% | 4.79 → 3.46 ms | −27.8% |
| faujasite 1×1×1 (1048 atoms) | 3.20 → 1.97 ms | −38.4% | 4.72 → 3.62 ms | −23.3% |

Real-window release smoke at 2624 atoms: `SMOKE OK`, 60 FPS / 16.8 ms (vsync-limited). Earlier
pre-LOD debug-build measurement was ~20 FPS on the same scene; the LOD and allocation work brought
the interactive path to vsync. Baseline vs optimized decoded-pixel means: |Δ| 0.020 / 0.017 / 0.166
/ 0.407 of 255 for halite / spinel / zsm5 / faujasite, with >2-level pixels only 0.02% / 0.02% /
0.90% / 2.55% — confined to 1-px anti-aliased silhouette fringes. Two identical runs produce
identical SHA-256 for each case (`deterministic=True` for all four); t10 and t14 outputs have
identical hashes, so the atomic-write change did not alter pixels.

**Result**: target “≥15% improvement on large cases, no regression on halite” met; quality and
determinism preserved. The only visual trade-off is ~12–18% larger PNG files (lossless, 13× faster
encoding).

### 2.2 PXRD, RDF and budget hardening (t11)

**R-4 closed — per-slice PXRD pre-check**: the 120M scatterer-evaluation budget was previously
checked at h-slice boundaries, so the 100k-atom / 68 Å test case could run ~5 s too long. Each
h-slice now computes its exact grid cost × scatterer count against the remaining budget **before**
starting; a slice that would exceed it is refused and `truncated=true` is set. A synthetic 100k
oxygen cell in a 68 Å cube now returns a finite, empty-but-truncated pattern in **~3.9 ms** (was
**5.35–5.56 s**, ≈1400× faster on this adversarial case); a 6000-atom partial case still computes
the h=0 slice and refuses h=1. Halite/diamond/corundum parity fingerprints are unchanged.

**R-2 closed — atomic XRD CSV**: the CSV is serialized in memory, written to a same-directory temp
file (`create_new`), flushed/`sync_all`ed and renamed; on any failure the temp is removed and a
pre-existing target is untouched. Tests cover overwrite, directory target, missing parent and
read-only target recovery.

**Hot-path optimizations (behavior-preserving; fingerprints byte-identical on six structures)**

| Path | Halite | Quartz | Corundum | zsm-5 | MOF-5 | Faujasite | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| PXRD baseline (ms) | 0.040 | 0.041 | 0.162 | 39.43 | 165.85 | 293.10 | 498.6 |
| PXRD optimized (ms) | 0.031 | 0.028 | 0.067 | 15.30 | 55.38 | 57.59 | **128.4** (3.88×) |
| RDF baseline (ms) | 0.023 | 0.043 | 0.215 | 5.48 | 10.00 | 19.08 | 34.85 |
| RDF optimized (ms) | 0.010 | 0.016 | 0.068 | 2.51 | 5.76 | 10.67 | **19.04** (1.83×) |

PXRD: coordinates pre-scaled to radians; along each l-row phases are advanced by rotation using
per-atom precomputed (cos, sin)(2πz) (one `sin_cos` per atom per k-row instead of two trig calls
per atom per reflection); only the analytic Ewald-sphere l range is evaluated, while out-of-range
grid points are still counted so `reflections_tested` / `max_reflections` semantics are unchanged.
RDF: inline lattice-shift enumeration with the same reciprocal margins, ±1e9 clamp and 4M-cell box
cap as `Cell::enumerate_shifts`, no per-pair Vec allocation/sort, plus a 20M candidate-shift
budget. Also hardened Miller-index bound conversion (clamp in f64 before integer cast).

**Parser cleanup (t12)**: removed the unused test-only `HALITE_CIF` constant; a forced recompile of
all `crystal-core` test targets is warning-free.

---

## Round 3 — Security hardening

Triggered by the independent Rust security review (`docs/SECURITY_RUST_REVIEW.md`, PASS with
low/accepted residuals and the recommendation to close R-1/R-2/R-4/R-5/R-8/R-9).

| Review item | Fix | Evidence |
| --- | --- | --- |
| **R-9** forbid `unsafe` | `#![forbid(unsafe_code)]` at both crate roots (`crystal-core/src/lib.rs`, `crystal-mini/src/main.rs`) | Builds/tests compile under the attribute; reviewer re-check |
| **R-1** settings robustness | 256 KiB cap enforced via metadata + `File::take(cap+1)`; `window_size` and other numeric fields clamped finite (NaN/Inf/huge/negative → defaults); JSON errors fall back to defaults; writes are atomic (same-dir `create_new` temp + fsync + rename); missing parent dirs created; **9** new settings tests incl. corrupt/non-UTF-8/oversized/huge JSON | `settings.rs` tests; t13 report |
| **R-5** panic containment | `panic::set_hook` writes one UTF-8-bounded single line (≤2048 B, control chars neutralised) to `%APPDATA%\crystal-for-mini\panic.log` (file capped at 64 KiB, append replaced atomically when full) and preserves stderr; eframe `update` runs inside `catch_unwind(AssertUnwindSafe)` and turns a caught panic into a dismissible recovery banner + rate-limited toast; capture state machine still advances so `--smoke-test`/`--shot-ui` still save/close/exit 0 | 7 main tests + 3 app tests; `run_contained` with a deliberately panicking body; real `PanicHookInfo` formatting tested |
| **R-2** atomic writes | UI screenshots use `write_file_atomic`; CLI/software PNG goes through `export::write_bytes_atomic`; XRD CSV and CIF/XYZ/POSCAR/PDB writers are atomic; destination directories/read-only/missing-parent failure paths tested and leave old targets untouched | 5 new export tests; 18 UI hardening tests; CLI directory-target E2E |
| **R-8** CLI side effects | `--smoke-test` without `--screenshot` now writes `%TEMP%\crystal-for-mini-smoke.png` (never CWD/install dir); existing capture targets are no longer pre-deleted (before/after snapshot detection); explicit `--screenshot` unchanged | main tests + release smoke |
| **R-4** PXRD budget | see Round 2.2 — per-slice pre-check, 5.35 s → 3.9 ms adversarial case | `analysis.rs` test `xrd_work_budget_is_prechecked_per_slice` |
| **R-2b** parser temp writer (t17) | shared CIF/XYZ/POSCAR/PDB writer now uses `OpenOptions::create_new` unique same-directory temp (`name.tmp-<pid>-<ns>-<counter>`, 32 collision retries, non-UTF-8-safe paths), `write_all` + `flush` + `sync_all`, then rename; temp removed and target untouched on failure; 2 new parser tests (atomic overwrite, all four writers, directory/missing-parent/read-only failure paths, no temp leftovers) | `parsers.rs` tests; security review Revision 3 — **CLOSED** |
| **R-3** single-threaded UI | accepted/documented (not changed in v1.0.0; resource budgets bound worst cases, ~4.1 s end-to-end at 100k atoms) | README / security review |
| **R-6/R-7** platform residuals | accepted/documented: `opengl32`/`libEGL` loading by eframe/glow/glutin; `webbrowser` linked but never called | README §5.3 / security review |

**Test growth after optimization**

| Target | Before optimization (t8) | After R1–R3 (final, t16) |
| --- | ---: | ---: |
| `crystal-core` unit tests | 91 | **95** |
| Core parity + security integration | 75 (+1 ignored) | **75 (+1 ignored)** |
| `bench_kernel` benchmark diagnostics | — | **0 passed, 2 ignored** |
| `crystal-for-mini` unit tests | 47 | **79** |
| `crystal-mini` CLI integration | 6 | **6** |
| **Total** | **219 (+1 ignored)** | **255 passed / 0 failed / 3 ignored** (258 total) |

**Final security re-review (t18 / Revision 3)**: **PASS** — 0 blocking / 0 High / 0 Medium open.
Cumulative closed findings: R-1, R-2, R-2b, R-4, R-5, R-8, R-9. Remaining: R-3 Low open
(single-threaded UI, no cancel/progress; documented and bounded), R-6/R-7 accepted platform/
dependency residuals, R-8-rem/R-10 informational.

**Final verification (t16)**: **PASS** on the post-optimization tree including t17. Release binary
`8,227,840 B`, SHA-256 `904c2641b5f8947000fdffe27767fdfe80e4e2a52c95b010b76f156a5fae54e3`; 255
passed / 0 failed / 3 ignored in debug and release; `cargo fmt --check` clean; release build
warning-free; C++ baseline 21/21; library 263/263 and 263-row oracle 0 differences; 12 `--demo`
and option-combination CLI cases exit 0; `SMOKE OK`; full details, screenshot hashes and residual
risks in `docs/VERIFICATION.md`. QA independently reproduced the rendering gains with its own
baseline/final run (halite 199.8→109.4 ms, spinel 184.6→109.0, zsm-5 2×2×2 251.1→136.3,
faujasite 2×2×2 358.6→169.6, median of 5, deterministic).

---

## Reproduce

```powershell
# Full test / build / formatting gates
cargo test --workspace
cargo build --release
cargo fmt --all -- --check
cargo clippy --workspace --all-targets   # 0 errors; style warnings only

# Rendering benchmark (baseline is preserved under artifacts/baseline/ before optimization)
powershell -NoProfile -File tools\bench_render.ps1 -Runs 5

# Kernel PXRD/RDF benchmarks and security probes are described in docs/VERIFICATION.md
powershell -NoProfile -File tools\verify_tests.ps1 -Suite all
```

Expected release executable: `target\release\crystal-for-mini.exe`.
