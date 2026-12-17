> Historical development report. Executable hashes and timings below refer to pre-publication builds. For the public build see [v1.0.0](../RELEASE.md).

# Verification report — crystal for mini v1.0.0 (final, post-optimization)

| | |
| --- | --- |
| Product | **crystal for mini v1.0.0** — secure native Rust crystallography workstation |
| Workspace | `<project>` — git `779c478` plus the uncommitted Round 1–3 optimization/hardening tree (`analysis.rs`, `parsers.rs`, `scene.rs`, `lib.rs`, `app.rs`, `panels.rs`, `main.rs`, `settings.rs`, `export.rs`, `software_render.rs`, `viewport.rs`, `tools/package.ps1`, new `README.md`, docs, tests) |
| Verification owner | `qa-verifier` — task **t16** (final post-optimization pass), independent of all implementation owners; builds on t8 (initial pass), t6 (parity/security suites) |
| Date / window | 2026-12-17, ~09:22–09:42 (Asia/Shanghai) |
| Toolchain | `cargo 1.100.1 (3acc79c0c)`, `rustc 1.100.1 (20ddd0171 2026-11-25)`, `rustfmt 1.11.0-stable`, Windows 11 x64 |
| Final release binary | `target/release/crystal-for-mini.exe` — **8,227,840 bytes**, mtime 2026-12-17 09:25:55, **SHA-256 `904c2641b5f8947000fdffe27767fdfe80e4e2a52c95b010b76f156a5fae54e3`** (matches `docs/SECURITY_RUST_REVIEW.md` Revision 3). All results, benchmarks and screenshots below are from this final binary/tree. |
| Overall verdict | **PASS** — build, tests, formatting, lint gate, C++ parity, 263-file library oracle, CLI/smoke, screenshots, rendering/kernel benchmarks and security regression all pass. Known deviations and residual risks are listed in §8–§9. |

This report supersedes the initial-pass report of t8 (219 tests, pre-optimization
binary `21707a14…`). Logs of this pass are under `target/qa-*.log` (build scratch).
QA additions in this pass: `crates/crystal-core/tests/bench_kernel.rs` (ignored
diagnostic kernel benchmark), this report, and the regenerated deliverable
screenshots `artifacts/01-*.png … 05-*.png`. No production source was modified
by QA.

---

## 1. Commands and results (final tree, after t17)

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo test --workspace --no-fail-fast` | 0 | **255 passed, 0 failed, 3 ignored**; 0 compiler warnings |
| 2 | `cargo test --workspace --release --no-fail-fast` | 0 | **255 passed, 0 failed, 3 ignored** (release profile, `overflow-checks = true`) |
| 3 | `cargo build --release` | 0 | Finished; **0 warnings, 0 errors**; binary 8,227,840 bytes, SHA-256 above |
| 4 | `cargo fmt --all -- --check` | 0 | 0 formatting diffs workspace-wide |
| 5 | `cargo clippy --workspace --all-targets` | 0 | **0 deny-level errors**; 183 style warning lines (not a DESIGN gate) |
| 6 | `powershell -NoProfile -File tools/verify_tests.ps1 -Suite all` | 0 | PASS core (0.9 s), PASS workspace (2.1 s), PASS release build (0.3 s) → `RESULT: PASSED` |
| 7 | `tools/bench_render.ps1 -Runs 5` against `artifacts/baseline/crystal-for-mini-baseline.exe` and the final binary | 0 | baseline vs final medians (§5.2); all 4 cases `deterministic=True` |
| 8 | `cargo test -p crystal-core --release --test bench_kernel -- --ignored --nocapture` | 0 | current-tree PXRD/RDF timings + 100k-atom PXRD budget probe (§5.3) |
| 9 | `crystal-for-mini --version` / `--help` / `--list-library` | 0 | `crystal for mini 1.0.0`; help lists all flags incl. `--demo …|guard|dirty` and the `%TEMP%` smoke default; 263 numbered library rows |
| 10 | `crystal-for-mini --diagnose <file>` × 263 library CIFs | 0 | **263/263** exit 0 with `Format: CIF` and `Atoms:` line (20.4 s) |
| 11 | `--screenshot` deliverables 01–05 + repeated runs | 0 | valid PNGs; software renders byte-identical across runs; 05 re-captured live (§6) |
| 12 | `--smoke-test` default (no `--screenshot`, cwd = workspace root) | 0 | capture written to `%TEMP%\crystal-for-mini-smoke.png` (2,717,694 B); **no `smoke-ui.png` in CWD**; `SMOKE OK` |
| 13 | `--smoke-test --screenshot artifacts/05-ui.png --size 1600x1000` | 0 | `UI screenshot: artifacts/05-ui.png (4038297 bytes)` + `SMOKE OK` |
| 14 | `--smoke-test --demo guard --lang en --scene examples/quartz.cif --screenshot target/qa-cli/guard.png --size 1400x860` | 0 | Round 1 guard modal captured (2800×1720, 1,907,366 B) + `SMOKE OK` |
| 15 | CLI matrix: 12 `--demo` values, 2 option combos, 9 error paths | 0 / 1 / 2 | demos + combos exit 0 with PNGs; missing scene & directory-target exit 1; bad args exit 2 with `--help`; no stray outputs, 0 `.tmp-` leftovers |
| 16 | `cargo test -p crystal-core --test parity_library -- --nocapture` | 0 | `library corpus parsed=263 failures=0 empty=0`; `library oracle parity compared=263 rows, 0 differences` |

Notes:
* In the first pass of this task (before t17 landed) `scene.rs`/`analysis.rs`
  carried 3 deny-level clippy lints; core-analysis fixed them in t8 and t11/t17
  added the two parser-writer tests. All commands above were re-run **after**
  t17; the final binary was rebuilt at 09:25:55 and re-hashed.
* `cargo clippy` is not part of the `DESIGN.md` quality bar. It now exits 0
  with 0 errors; 183 warning lines remain (pre-existing style lints across
  lib/bin/test targets, e.g. `needless_range_loop`, `field_reassign_with_default`;
  10 distinct warnings sit in the QA test files — 9 pre-existing in the t6/t8
  suites plus 1 in the new `bench_kernel.rs` — none deny-level). The
  t12 cleanup removed the last test-only compiler warning (`HALITE_CIF`); the
  workspace test build now emits **0 warnings**.
* `docs/clippy.log`, `docs/fmt-check.log`, `docs/core-*.log`, `docs/mini-build.log`,
  `docs/release-build.log`, `docs/workspace-test.log`, `docs/resume-test.log`
  are historical owner snapshots; this report records the final state.
* Scripted GUI mouse automation is not part of this pass (see §9).

---

## 2. Test inventory (final)

| Target | Tests | Passed | Failed | Ignored | Purpose |
| --- | ---: | ---: | ---: | ---: | --- |
| `crystal-core` lib unit tests | 95 | 95 | 0 | 0 | kernel units (incl. 2 new t11 XRD budget/CSV-atomic tests, 2 new t17 parser-writer atomic tests) |
| `bench_kernel` (new, diagnostic) | 2 | 0 | 0 | 2 | ignored QA benchmark + 100k-atom PXRD budget probe |
| `parity_kernel` | 4 | 4 | 0 | 0 | elements, text helpers, cell geometry/validation vs C++ |
| `parity_spacegroup` | 5 | 5 | 0 | 0 | 530 settings, 230 closed groups, symbol/Hall/origin resolution |
| `parity_parsers` | 16 | 16 | 0 | 0 | baseline loads, CIF feature matrix, VESTA/POSCAR/PDB/XYZ, exports, element tokens |
| `parity_chemistry` | 8 | 8 | 0 | 0 | exact bond coordination oracle, disorder, manual bond editing |
| `parity_topology_scene` | 9 | 9 | 0 | 0 | topology nets/rings/clnet; scene baseline, connectivity, multi-element polyhedra, determinism |
| `parity_analysis` | 9 | 9 | 0 | 0 | PXRD, RDF, metrics, planes/dihedral, reciprocal, SAED, polyhedra, Wyckoff, transforms |
| `parity_library` | 5 | 4 | 0 | 1 | 263-CIF corpus, `baseline-library.tsv` oracle, index consistency; ignored = TSV dump diagnostic |
| `security_hardening` | 20 | 20 | 0 | 0 | deterministic fuzzing + hostile/non-finite/oversize/traversal/no-panic hardening |
| `crystal-for-mini` lib unit tests | 79 | 79 | 0 | 0 | app state/editing/undo/shortcuts/demos, **Round 1 guard/drop/close interception**, camera, renderer, viewport, export, **Round 3 settings/panic/atomic-screenshot**, export atomic tests |
| `crystal-mini` `tests/cli.rs` | 6 | 6 | 0 | 0 | real-binary CLI contract: text modes, screenshot determinism, option plumbing, error paths |
| doc-tests | 0 | 0 | 0 | 0 | — |
| **Total** | **258** | **255** | **0** | **3** | |

The same totals hold in the release test profile (command #2).

### 2.1 Test growth after the optimization rounds

| Target | Initial pass (t8) | Final (t16) | Delta | Source of new tests |
| --- | ---: | ---: | ---: | --- |
| `crystal-core` unit | 91 | **95** | +4 | t11: `xrd_work_budget_is_prechecked_per_slice`, `xrd_csv_export_is_atomic_and_cleans_up`; t17: `parser_writer_is_atomic_and_cleans_up`, `parser_temp_path_names_are_unique_and_same_directory` |
| Core parity + security integration | 75 (+1 ignored) | **75 (+1 ignored)** | 0 | unchanged, all re-run green |
| `bench_kernel` (diagnostic) | — | 0 (+2 ignored) | +2 ignored | QA t16 kernel benchmark + budget probe |
| `crystal-for-mini` unit | 47 | **79** | +32 | t9: 9 guard/drop/close/capture tests; t13: 18 settings/panic/atomic-capture/panic-log tests; t14: 5 atomic-export tests |
| `crystal-mini` CLI integration | 6 | **6** | 0 | QA t8 |
| **Total** | **219 (+1 ignored)** | **255 (+3 ignored)** | **+36** | |

---

## 3. C++ baseline parity matrix (no regression)

Oracle: `docs/baseline-cpp-tests.txt` (21 printed checks from the original
`crystal++ 1.7.0` `core_tests.cpp`). Every parity target in the table below was
re-run on the final post-optimization tree (debug and release) and passes; the
rendering/kernel optimizations preserved all results and fingerprints.

| # | Oracle line (`docs/baseline-cpp-tests.txt`) | Rust evidence (all green on final tree) | Status |
| --- | --- | --- | --- |
| 1 | `ok: halite (Na4Cl4) atoms=8 bonds=24 sg=F m -3 m` | `parity_parsers::structure_loads_match_cpp_baseline`; CLI `--diagnose halite.cif` → `Atoms: 8`, `Bonds: 24`, `F m -3 m (#225)` | PASS |
| 2 | `ok: quartz (Si3O6) atoms=9 bonds=12 sg=P 32 2 1` | `structure_loads_match_cpp_baseline`; diagnose → 9/12/`P 32 2 1 (#154)` | PASS |
| 3 | `ok: diamond (8 sites + IT 227) atoms=8 bonds=16 sg=F d -3 m` | `structure_loads_match_cpp_baseline` | PASS |
| 4 | `ok: water xyz atoms=3 bonds=2 sg=` | `structure_loads_match_cpp_baseline` | PASS |
| 5 | `ok: scene atoms=160 boundary=96 bonds=240 polyhedra=32` | `parity_topology_scene::scene_halite_supercell_matches_cpp_baseline`; CLI `--supercell 2x2x2 --boundary on` → `scene atoms=160, bonds=240` | PASS |
| 6 | `ok: anglesite Pb=12 S=4 PbS=0` | `parity_chemistry::anglesite_lead_sulfate_coordination` | PASS |
| 7 | `ok: rutile Ti=6 O=3 bonds=12` | `rutile_titanium_oxygen_coordination` (+ no Ti–Ti) | PASS |
| 8 | `ok: corundum Al=6 bonds=72` | `corundum_aluminium_coordination` | PASS |
| 9 | `ok: barite Ba=12 S=4` | `barite_and_celestine_coordination` | PASS |
| 10 | `ok: celestine Sr=12 S=4` | `barite_and_celestine_coordination` | PASS |
| 11 | `ok: spinel atoms=56 bonds=128 Mg=4 Al=6` | `spinel_partial_disorder_consolidated`; diagnose → 56/128 | PASS |
| 12 | `ok: export roundtrip cif=8 xyz=8 atoms` | `parity_parsers::structure_export_roundtrip_matches_cpp_oracle` (now routed through the atomic t17 writer); `security_hardening::export_functions_fail_gracefully_on_bad_paths` | PASS |
| 13 | `ok: topology diamond nets=1 ring=6 shells=4,12,24` | `parity_topology_scene::topology_diamond_matches_cpp_oracle` (clnet round-trip preserved) | PASS |
| 14 | `ok: topology cg-N nets=1 ring=10` | `topology_cg_n_matches_cpp_oracle` | PASS |
| 15 | `ok: topology dia-c7-axial.cif nets=7 ring=6` | `topology_interpenetration_examples_match_cpp_oracle`; CLI `--demo topology7` → 13 scene atoms | PASS |
| 16 | `ok: topology atc-dia-c5-centers.cif nets=5 ring=6` | `topology_interpenetration_examples_match_cpp_oracle`; CLI `--demo topology5` | PASS |
| 17 | `ok: review regressions` | Hall symbols (`parity_spacegroup`); element tokens, VESTA uppercase STRUC, non-periodic CIF round-trip (`parity_parsers`); strict text + primed comment + MinimumImage sign/WrapFractional (`parity_kernel`). TaskPool/ScenePipeline concurrency has no safe-Rust analogue; replaced by `scene_build_is_deterministic` and byte-identical CLI renders | PASS |
| 18 | `ok: CrystalMaker capabilities (XRD, planes, RDF, POSCAR/PDB, showcase COD)` | `parity_analysis::xrd_halite_matches_cpp_oracle` ((200) 31.69±0.25°, d 2.820±0.025 Å, (220) 45.45°, no F-forbidden (100), CSV >500 B), `xrd_diamond_matches_cpp_oracle` ((111) 43.92°, no (200)), `rdf_and_crystal_metrics_match_cpp_oracle`, `lattice_planes_and_dihedral_angles_match_cpp_oracle`, `parity_parsers::poscar_pdb_roundtrip_matches_cpp_oracle`; showcase files load via the corpus. **t11 kept halite/diamond/corundum PXRD fingerprints identical** (peaks/reflections unchanged) | PASS |
| 19 | `ok: v1.7.0 features (polyhedra connectivity, manual bonds, SIMD, SAED, ECoN, P1 supercell)` | `scene_halite_boundary_core_atoms_have_degree_six`, `scene_halite_polyhedra_have_connected_vertices`, `scene_spinel_multi_element_polyhedra`; `manual_bond_editing_matches_cpp_v170`; `saed_halite_matches_cpp_v170`; `polyhedra_metrics_match_cpp_v170`; `reciprocal_metrics_match_cpp_v170`; `wyckoff_site_multiplicities_match_cpp_v170`; `supercell_wrap_and_center_transforms`. SIMD/parallel not ported; determinism tests replace | PASS |
| 20 | `ok: library corpus parsed=263 failures=0 empty=0` | `parity_library::library_corpus_all_263_files_parse_cleanly`; QA CLI loop 263/263 | PASS |
| 21 | `ALL TESTS PASSED` | `cargo test --workspace` (debug + release): 255 passed, 0 failed, 3 ignored diagnostics | PASS |

---

## 4. Library oracle parity (`docs/baseline-library.tsv`)

Re-run on the final tree:

| Check | Result |
| --- | --- |
| `parity_library` corpus | `parsed=263 failures=0 empty=0` (3 rows legitimately have zero bonds) |
| TSV rows | 263 unique rows, same file list as the library directory, 17 columns |
| Exact columns (`atoms`, `sites`, `bonds`, `sg_number`, `sg_name`, `formula`, `cell_contents`, `periodic`, `truncated`) | **0 differences / 263 rows** |
| Tolerant columns (`a b c α β γ` ≤2e-4; `volume` ≤ max(1e-2, 1e-5·V)) | 0 differences |
| `index.tsv` | 263 safe entries, set-equal to the `.cif` files |
| CLI `--diagnose` on every library CIF | 263/263 exit 0, 20.4 s |
| CLI `--list-library` | 263 numbered rows + `263 entries` |

Diagnostic dump: `cargo test -p crystal-core --test parity_library -- --ignored --nocapture`.

---

## 5. Optimization rounds — independent verification

Optimization began only after the initial pass (219 tests, 263/263 library,
21/21 baseline). Owners' design/decision log: `docs/OPTIMIZATION_ROUNDS.md`.
QA independently re-ran the reproducible benchmarks and regression suites on the
final tree; owner-run in-process/interactive harnesses were removed after
measurement (scratch files `target/bench-baseline-*.txt`, `target/bench-final-*.txt`
and `target/bench-render-*` remain as evidence).

### 5.1 Round 1 — data safety and UI polish (t9)

| Feature | Verification | Status |
| --- | --- | --- |
| Unsaved-changes guard (dirty close / Open / library / topology demo / drag-and-drop) | Unit tests: `dirty_guard_cancel_keeps_document_and_cancels_action`, `dirty_guard_discard_continues_each_action`, `dirty_guard_save_writes_cif_then_continues`, `dirty_guard_save_cancel_or_failure_blocks_action`, `window_close_request_is_intercepted_only_when_dirty`, `capture_runs_bypass_the_guard`, `guard_demo_opens_modal_state_and_cancel_keeps_document` — 7 guard/close/capture tests from the t9 batch (plus the drop test below; mini unit 47 → 56 overall). QA live-window capture `target/qa-cli/guard.png` (release, `--smoke-test --demo guard --lang en --scene quartz.cif`, `SMOKE OK`): dirty title `quartz.cif *`, modal “Unsaved changes” with **Save CIF… / Discard changes / Cancel**, Esc/Enter/outside-click hints, structure panel behind. Owner E2E (t9): `WM_CLOSE` on dirty document kept the window alive; clean document exited 0 | PASS |
| Drag-and-drop | `with_drag_and_drop(true)`; state-machine tests `dropped_files_accept_only_the_first_regular_file`, guard gating; folders/missing/web entries rejected (code + tests). Real OS drag gesture not automated | PASS (unit/state-machine) |
| Structure panel cell parameters | `artifacts/05-ui.png` (final capture) shows the full 4-column grid `a/b/c` in Å + `α/β/γ` in ° plus volume, no ellipsis; visible again in `guard.png` | PASS |

Round 1 trade-off: “Save CIF…” writes a P1-expanded CIF copy and continues the
deferred action; the in-memory document is not marked clean merely because a
copy was written (documented in `docs/OPTIMIZATION_ROUNDS.md`).

### 5.2 Round 2 — rendering performance (t10 + t14)

**A. CLI end-to-end** — QA re-run today with `tools/bench_render.ps1 -Runs 5`
(1600×1000, one warm-up discarded, median of 5; baseline = preserved pre-R2
binary `artifacts/baseline/crystal-for-mini-baseline.exe`, SHA-256 `21707a14…`;
final = binary `904c2641…`):

| Case | Scene atoms/bonds/poly | Baseline median | Final median | Δ | Baseline PNG | Final PNG | Deterministic |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| halite | 27 / 66 / 0 | 199.8 ms | 109.4 ms | **−45.2%** | 431,990 B | 508,621 B | True (both) |
| spinel polyhedra | 89 / 128 / 8 | 184.6 ms | 109.0 ms | **−41.0%** | 410,295 B | 483,705 B | True (both) |
| zsm-5 2×2×2 | 2624 / 3232 / 0 | 251.1 ms | 136.3 ms | **−45.7%** | 762,812 B | 855,420 B | True (both) |
| faujasite 2×2×2 | 8215 / 17670 / 0 | 358.6 ms | 169.6 ms | **−52.7%** | 1,074,697 B | 1,214,306 B | True (both) |

The owner's recorded runs (`docs/OPTIMIZATION_ROUNDS.md` §2.1: baseline
197.6/183.2/214.3/304.4 ms → t10 108.0/107.1/122.0/155.0 ms → t14 final with
atomic/durable write 126.5/125.0/143.7/203.0 ms) show the same picture: ≥30%
end-to-end improvement, fixed process startup (~72–78 ms) dominating the halite
case. Absolute values vary with machine load; QA's run measured the baseline
higher on zsm-5/faujasite and the final lower, giving −41%…−53%.

**B. In-process renderer** (owner harness; scratch
`target/bench-baseline-inproc.txt` vs `target/bench-final-inproc.txt`, 1600×1000,
median of 7–9):

| Case | render baseline → final | Δ | `save_png` baseline → final | Δ | PNG encode baseline → final |
| --- | ---: | ---: | ---: | ---: | ---: |
| halite | 51.47 → 19.78 ms | −61.6% | 114.54 → 25.02 ms | −78.2% | 63.07 → 5.23 ms |
| spinel polyhedra | 43.16 → 18.01 ms | −58.3% | 93.60 → 23.19 ms | −75.2% | 50.44 → 5.17 ms |
| zsm-5 2×2×2 | 69.83 → 27.37 ms | −60.8% | 137.18 → 33.13 ms | −75.8% | 67.35 → 5.76 ms |
| faujasite 2×2×2 | 123.88 → 51.18 ms | −58.7% | 205.09 → 56.75 ms | −72.3% | 81.21 → 5.57 ms |

The t14 atomic/durable PNG write (`create_new` temp + `sync_all` + rename) adds
~18–48 ms to the CLI totals versus the t10 non-durable write; the in-process
`save_png` numbers above are from the final atomic implementation.

**C. Interactive headless viewport** (owner harness; scratch
`target/bench-baseline-viewport.txt` vs `target/bench-final-viewport.txt`,
average of 12 frames):

| Case | build baseline → final | Δ | tessellate baseline → final |
| --- | ---: | ---: | ---: |
| halite (27 atoms) | 0.10 → 0.11 ms (noise) | — | 0.10 → 0.10 ms |
| zsm-5 2×2×2 (2624 atoms) | 3.07 → 1.84 ms (best 2.91 → 1.60) | −40.1% | 1.72 → 1.73 ms |
| faujasite 1×1×1 (1048 atoms) | 3.20 → 1.97 ms (best 2.97 → 1.84) | −38.4% | 1.52 → 1.65 ms |

Owner real-window smoke at 2624 atoms: `SMOKE OK`, 60 FPS / 16.8 ms
(vsync-limited); QA's final `05-ui.png` status bar measured 42 FPS / 23.9 ms on
a low-load 27-atom scene (live values, vary per run).

**D. Visual parity and determinism** — QA independent check with Pillow on the
decoded PNGs of `target/qa-bench-baseline/*.png` vs `target/qa-bench-final/*.png`
(all 1600×1000):

| Case | mean \|Δ\| /255 | pixels >2 levels | pixels >8 levels | max \|Δ\| | any-diff pixels |
| --- | ---: | ---: | ---: | ---: | ---: |
| halite | 0.027 | 0.021% | 0.017% | 116 | 5.34% |
| spinel-poly | 0.023 | 0.020% | 0.017% | 129 | 3.84% |
| zsm5-2x2x2 | 0.222 | 0.900% | 0.705% | 150 | 6.94% |
| faujasite-2x2x2 | 0.542 | 2.550% | 2.002% | 151 | 9.38% |

This independently confirms the owner's claim: differences are small and
concentrated on 1-px anti-aliased silhouette/depth-order fringes (owner report:
mean |Δ| 0.020/0.017/0.166/0.407, >2-level 0.02%/0.02%/0.90%/2.55%); no
structural, colour or background change is visible in the reviewed final renders
(`artifacts/01-halite.png`, `03-spinel-polyhedra.png`, `04-topology.png`,
`target/qa-bench-final/faujasite-2x2x2.png`). Repeated runs produce identical
SHA-256 for every case (`deterministic=True`). PNG files are ~12–18% larger
because export switched to lossless fast-deflate encoding (pixels unchanged).

### 5.3 Round 2 — kernel performance and PXRD budget (t11)

**QA current-tree benchmark** (`cargo test -p crystal-core --release --test bench_kernel -- --ignored --nocapture`,
default CuKa PXRD + default RDF, median of 5–15 runs, release+lto):

| Case | atoms | PXRD median | PXRD peaks | RDF median | RDF bins |
| --- | ---: | ---: | ---: | ---: | ---: |
| halite | 8 | 0.057 ms | 9 | 0.016 ms | 150 |
| quartz | 9 | 0.046 ms | 28 | 0.015 ms | 150 |
| corundum | 30 | 0.065 ms | 25 | 0.093 ms | 150 |
| zsm-5 | 288 | 15.62 ms | 441 | 2.36 ms | 150 |
| mof-5 | 424 | 58.42 ms | 77 | 5.54 ms | 150 |
| faujasite | 1008 | 59.45 ms | 70 | 10.06 ms | 150 |
| **TOTAL** | | **133.66 ms** | | **18.09 ms** | |

Owner A/B (same-process vs `git HEAD` baseline, `docs/OPTIMIZATION_ROUNDS.md` §2.2):
PXRD total **498.6 → 128.4 ms (3.88×)**; per-case halite 0.040→0.031, quartz
0.041→0.028, corundum 0.162→0.067, zsm-5 39.43→15.30, mof-5 165.85→55.38,
faujasite 293.10→57.59 ms. RDF total **34.85 → 19.04 ms (1.83×)**. QA's
current-tree total (133.66 ms PXRD / 18.09 ms RDF) is consistent with the
owner's optimized column (small-case timer noise); the 3.7× PXRD speed-up over
the owner's baseline and ~1.9× RDF speed-up are corroborated. Halite/Diamond/
Corundum parity fingerprints are unchanged: QA `parity_analysis` stays green,
QA's benchmark prints 9/28/25 peak counts for halite/quartz/corundum, and the
owner reports `reflections_tested` 1098/665/1512 unchanged.

**R-4 budget probe** (QA, same ignored bench): synthetic 100,000-atom oxygen
cell in a 68 Å cube → **4.34 ms**, `truncated=true`, `reflections_tested=0`,
`peaks=0`, `profile_len=851` finite zeros. Owner baseline for the same
adversarial case was 5.35–5.56 s (≈1,200–1,400× faster); owner test
`xrd_work_budget_is_prechecked_per_slice` also covers the 6000-atom partial
case (h=0 computed, h=1 refused). **R-4 closed.**

### 5.4 Round 3 — security hardening (t12/t13/t14/t17 + t15 re-review)

| Item | Fix | QA verification on final tree |
| --- | --- | --- |
| **R-9** forbid `unsafe` | `#![forbid(unsafe_code)]` at `crystal-core/src/lib.rs:1` and `crystal-mini/src/main.rs:1` | Both attributes present; grep of `crates/*/src/*.rs` finds `unsafe` only in a doc comment and two UI disclaimer strings; 0 unsafe code; builds/tests compile under the attribute |
| **R-1** settings robustness | 256 KiB cap via metadata + `take(cap+1)`; corrupt/non-UTF-8/oversized → defaults; `window_size` finite clamp; atomic save (`create_new` temp + flush + `sync_all` + rename + cleanup); capped panic-log appender | 9 settings tests pass (`load_from_handles_corrupt_and_hostile_json`, `load_from_rejects_files_over_the_size_cap`, `sanitize_window_size_is_finite_and_bounded`, `write_file_atomic_overwrites_and_leaves_no_temp_files`, `write_file_atomic_failure_keeps_existing_target`, `append_capped_line_appends_and_caps_the_log`, …); `%APPDATA%\crystal-for-mini\panic.log` absent after all no-panic runs |
| **R-5** panic containment | `panic::set_hook` keeps the default stderr report + appends one ≤2048 B control-free line to a ≤64 KiB `panic.log`; eframe `update` wrapped in `run_contained` (`catch_unwind`) → dismissible recovery banner + rate-limited toast, window usable/closable, capture state advances | Tests `caught_panic_becomes_bounded_notice_and_is_rate_limited`, `frame_containment_converts_panic_into_recovery_state`, `panic_payload_message_is_printable_and_bounded`, `panic_hook_info_formats_through_panic_log_line`, `panic_log_appender_keeps_the_file_bounded`, `panic_log_line_is_single_bounded_line`, `panic_payload_text_handles_str_string_and_other`, `panic_log_path_is_under_the_user_directory` pass; live binary has no reachable panic path (banner not screenshotted — see §9) |
| **R-2** atomic writes | `export::write_bytes_atomic` (PNG), `settings::write_file_atomic` (UI screenshot/settings), `analysis::write_bytes_atomic` (XRD CSV), t17 `parsers::write_text_file` (CIF/XYZ/POSCAR/PDB) | 5 export tests incl. failure-keeps-target and multi-thread races; `xrd_csv_export_is_atomic_and_cleans_up`; `ui_screenshot_is_written_atomically`; t17 `parser_writer_is_atomic_and_cleans_up` (create/overwrite/dir-target/missing-parent/read-only target/no temp leftovers) and `parser_temp_path_names_are_unique_and_same_directory`; QA CLI: directory-target screenshot exits 1 with 0 `.tmp-` leftovers; bad export paths (`security_hardening::export_functions_fail_gracefully_on_bad_paths`) pass |
| **R-8** CLI side effects | `--smoke-test` without `--screenshot` writes `%TEMP%\crystal-for-mini-smoke.png`; no pre-delete of capture targets (before/after snapshot); `--help` documents it | QA live run: default smoke wrote `%TEMP%\crystal-for-mini-smoke.png` (2,717,694 B), **no `smoke-ui.png` in CWD**, `SMOKE OK`; explicit `--screenshot` unchanged; tests `smoke_default_path_is_in_the_temp_directory`, `capture_snapshot_detects_new_and_changed_files` pass |
| **R-2b** parser temp writer | t17: `write_text_file` now `create_new` same-dir temp `.<name>.tmp-<pid>-<ns>-<counter>` (32 attempts, `OsString`-safe), `write_all`+`flush`+`sync_all`, atomic rename, temp cleanup on failure; missing parent still errors before writing (contract preserved) | Code inspected (`parsers.rs:3930-4019`); 2 new tests pass (see R-2); full writer round-trips (`parity_parsers`) and bad-path security tests pass. **Closed.** |
| **t12** warning cleanup | removed unused test-only `HALITE_CIF` from `parsers.rs` | Forced test build: **0 compiler warnings** in `cargo test --workspace` (debug and release logs) |
| **R-4** PXRD budget | per-slice cost pre-check before each h-slice | §5.3 probe + `xrd_work_budget_is_prechecked_per_slice` |
| **R-3** single-threaded UI | accepted/documented (not changed) | §8–§9 |
| **R-6/R-7** platform/dependency residuals | accepted/documented (`opengl32`/`libEGL` loaded by eframe/glow/glutin; transitive `webbrowser` with no call site) | Dependency graph unchanged; no new dependencies (`Cargo.toml`/`Cargo.lock` untouched); `Command::new` only in `crates/crystal-mini/tests/cli.rs:24`; no network/DLL/URL/hyperlink code in production |

Independent security re-review: `docs/SECURITY_RUST_REVIEW.md` —
**Revision 3, PASS** (0 blocking / 0 High / 0 Medium; R-1, R-2, R-2b, R-4, R-5,
R-8, R-9 closed; remaining: R-3 Low open, R-6/R-7 accepted residuals,
R-8-rem/R-10 informational). The review's Revision 3 binary hash
(`904C2641…`) matches the final binary verified here.

### 5.5 Reproduce the benchmarks

```powershell
# Rendering end-to-end (baseline vs final), 1600x1000, median of 5:
powershell -NoProfile -File tools\bench_render.ps1 -Runs 5 `
  -Exe artifacts\baseline\crystal-for-mini-baseline.exe -OutDir target\qa-bench-baseline
powershell -NoProfile -File tools\bench_render.ps1 -Runs 5 `
  -Exe target\release\crystal-for-mini.exe -OutDir target\qa-bench-final

# Kernel PXRD/RDF benchmark + 100k-atom PXRD budget probe (release):
cargo test -p crystal-core --release --test bench_kernel -- --ignored --nocapture

# Owned/harness evidence retained as scratch files (harnesses removed after measurement):
#   target\bench-baseline-inproc.txt / bench-final-inproc.txt
#   target\bench-baseline-viewport.txt / bench-final-viewport.txt
#   target\bench-render-{baseline,optimized,optimized2,t14,t14b}\bench-render.json
```

---

## 6. CLI and artefact verification

### 6.1 Deliverable screenshots — regenerated from the final binary (09:26–09:33)

| File | Command | Size | SHA-256 | Content reviewed |
| --- | --- | --- | --- | --- |
| `artifacts/01-halite.png` | `--scene assets/library/halite.cif --screenshot artifacts/01-halite.png --size 1600x1000` | 1600×1000, 508,621 B | `b95f77864e7aa538076a43a52eb197bcbed87bb2baf8561f2c21f6742140ae6a` | Na₄Cl₄ ball-and-stick in cell wireframe; clean complete-cell boundary; legend (Na 14/Cl 13) + axes; byte-identical on second run |
| `artifacts/02-quartz.png` | `--scene assets/library/quartz.cif --screenshot artifacts/02-quartz.png --size 1600x1000` | 1600×1000, 321,714 B | `f03e8bf44947405a4465fda9b3c460845319d8207b065ffca2bdfacf4319b243` | α-quartz SiO₂ framework in hexagonal cell; Si/O legend |
| `artifacts/03-spinel-polyhedra.png` | `--scene assets/library/spinel.cif --style poly --screenshot artifacts/03-spinel-polyhedra.png --size 1600x1000` | 1600×1000, 483,705 B | `e2e6270d0065d540751693d249317e3260f25ea4568d1d3a7bb9e19f3f1545d6` | MgAl₂O₄ cell, 8 translucent Mg tetrahedra (auto centre), 128 bonds; identical SHA to benchmark `spinel-poly` run |
| `artifacts/04-topology.png` | `--demo topology7 --screenshot artifacts/04-topology.png --size 1600x1000` | 1600×1000, 303,524 B | `bc95fbfa4f113ad860e2532bf762c74e665199d7236b97229752114fcbcc0acc` | dia-c7-axial 7-fold nets in distinct colours + gold six-membered ring, cell wireframe, 13 scene atoms |
| `artifacts/05-ui.png` | `--smoke-test --screenshot artifacts/05-ui.png --size 1600x1000` | 2880×1800 (native 2× DPI of a 1600×1000 window), 4,038,297 B | `948ed499c6dfd5862ec2a3666f3818afde759904796eb1ca194656a950f8c7e4` | Live main window: brand `crystal for mini v1.0.0`; 9 tabs; structure overview with **full 4-column cell grid** (a/b/c Å + α/β/γ °), volume 179.416 Å³, density 2.1635 g/cm³, packing 52.6 %, atoms/sites 8/2, bonds 24, symmetry ops 192; composition chips; notes; viewport + axes + legend; status bar `27 原子 · 66 键 · 0 多面体 · 42 FPS · 23.9 ms` |

Validation: PNG signature + IHDR dimensions checked for all five; the four
software renders are byte-identical across repeated runs and after the t17
parser change (compile-time change only, renderer untouched); `05-ui.png` is a
live capture, so its status-bar timing text (and hence SHA-256/size) varies per
run — expected. `05-ui.png` diverges from the pre-optimization capture only in
the documented structure-panel cell grid, live FPS text and AA fringes.

The lead's packaging set `screenshots/` (13 captures: `01-overview`,
`02-halite`, `03-quartz-2x2x2`, `04-spinel-polyhedra`, `05-topology7`,
`06-ui-spinel-polyhedra`, `07-ui-topology7`, `08-ui-pxrd`, `09-ui-library`,
`10-ui-english`, `11-ui-settings`, `12-ui-guard`, `13-ui-atoms`) is curated for
`tools/package.ps1`; its software renders (`02`/`04`/`05`) are byte-identical to
QA's `01-halite`/`03-spinel-polyhedra`/`04-topology` above, and `12-ui-guard.png`
matches QA's guard-modal capture.

Supplementary UI evidence: `artifacts/final/` (12 captures incl.
`02-quartz-2x2x2`, `05-ui-structure` … `11-ui-settings`, `test-spinel-en`),
`artifacts/review/` (13 tab captures: atoms, bonds, cell, coordination, lattice,
measure, performance, polyhedra, rdf, render, saed, settings …),
`artifacts/ui-check/` (60 development captures incl. `r1-final-guard.png`,
`r1-final-smoke.png`, `r3-smoke.png`, `r3-shotui.png`, `r3-halite.png`,
`r3-guard.png`), plus QA's `target/qa-cli/guard.png`.

### 6.2 CLI matrix (final binary)

| Case | Exit | Observed |
| --- | --- | --- |
| `--demo xrd|rdf|saed|topology|topology7|topology5|measure|angle|lattice|polyhedra|coordination|cell` (640×400) | 0 | all 12 demos render a PNG; topology7 → 13 atoms; topology5 → 9 atoms |
| `--scene halite --supercell 2x2x2 --boundary on` | 0 | `scene atoms=160, bonds=240` (C++ scene oracle) |
| `--scene spinel --style fill --bg 1 --transparent` | 0 | `style=fill`, PNG written |
| 320×200 screenshot twice | 0 | PNG 320×200, byte-identical → deterministic |
| missing `--scene` file | 1 | `error: cannot load …`; no PNG written |
| `--screenshot <directory>` | 1 | clean error; directory intact; 0 `.tmp-` leftovers |
| unknown flag; `--screenshot` without value; bad `--size` / `--style` / `--supercell` / `--bg` / `--tab` | 2 | error + `Run crystal-for-mini --help`; no output files |
| `--smoke-test` (default) | 0 | `%TEMP%\crystal-for-mini-smoke.png`, no CWD file, `SMOKE OK` |
| `--smoke-test --demo guard --lang en` | 0 | guard modal captured, `SMOKE OK` |

`crates/crystal-mini/tests/cli.rs` locks version/help/list-library(263)/diagnose/
screenshot determinism/scene-oracle option plumbing/error paths in 6 tests.

---

## 7. Requirement checklist (`DESIGN.md`) — no regression

### 7.1 Kernel and API

All items of §5.1 of the initial report still hold and were re-run on the final
tree: dependency-free safe-Rust kernel (plus `#![forbid(unsafe_code)]`);
`parity_spacegroup` 5; `parity_parsers` 16; `parity_chemistry` 8;
`parity_topology_scene` 9; `parity_analysis` 9; `parity_library` 4 (+1 ignored);
`security_hardening` 20; core unit 95. New hardening constants since the initial
pass: PXRD 120M scatterer budget with per-slice pre-check, SAED `max_index` clamp
32 + 60M budget, RDF 2M pair budget + 20M candidate-shift budget, settings
256 KiB cap, panic-log 64 KiB / line 2048 B, 20M internal-pixel renderer budget,
all writer temp files `create_new` + fsync + atomic rename.

### 7.2 UI feature checklist (12 items) + Round 1 additions

| # | Feature | Evidence (final) | Status |
| --- | --- | --- | --- |
| 1 | Structure | `05-ui.png`: formula, SG, full cell grid, volume, density, packing, atoms/sites, bonds, symmetry ops, source, notes, 复制摘要/适应视图; `artifacts/final/05-ui-structure.png` | PASS |
| 2 | Atoms | `ui-check/ui-atoms.png`, `review/atoms*.png`; viewport visibility/legend tests | PASS |
| 3 | Bonds | `ui-check/ui-bonds.png`, `review/bonds.png`; bonding parity tests; diagnose stats | PASS |
| 4 | Cell | `ui-check/ui-cell.png`, `ui-check/ui-srtio3.png`, `artifacts/final/02-quartz-2x2x2.png`; `cell_edit_validates_applies_and_undoes`, `supercell_bake_is_undoable`; CLI supercell scene oracle | PASS |
| 5 | Polyhedra | `03-spinel-polyhedra.png` (8 Mg polyhedra, 128 bonds), `ui-check/ui-polyhedra.png`, `review/polyhedra.png`; ECoN/D/volume parity test | PASS |
| 6 | Analysis | `ui-check/ui-xrd.png` (computed (2 0 0) ×6 31.70° d 2.820 Å I 100.0; 9 peaks; 1098 reflections), `ui-rdf`, `ui-saed`, `ui-topology7/5`, `ui-measure`, `ui-angle`, `ui-lattice`, `review/{rdf,saed,lattice,measure,coordination}.png`; `analysis_demos_compute_real_results`, `topology_demos_report_seven_and_five_nets`; 12 CLI demos exit 0 | PASS |
| 7 | Render | `ui-check/ui-render.png`, `review/render.png`; renderer/camera unit tests; CLI styles/backgrounds/transparent; deterministic renders | PASS |
| 8 | Performance | `ui-check/ui-performance.png`, `review/performance.png`; live status bar (FPS/frame ms + scene counts); benchmark §5.2 | PASS |
| 9 | Settings | `ui-check/ui-settings.png`, `review/settings.png`, `ui-en-settings.png`, `artifacts/final/11-ui-settings.png`; 9 settings tests incl. 256 KiB cap, finite clamp, atomic write | PASS |
| 10 | Editing/history | undo cap 50; tests `atom_edit_validation_rejects_bad_input`, `atom_editing_undo_redo_round_trip`, `cell_edit_validates_applies_and_undoes`, `supercell_bake_is_undoable`, `title_tracks_structure_and_dirty_state`; P1 export before atom edits | PASS |
| 11 | Library modal | `ui-check/ui-library.png`, `artifacts/final/09-ui-library.png` (263 entries, search, load on click); `embedded_library_has_263_entries`, `library_entry_loads_from_embedded_assets`; CLI list 263 | PASS |
| 12 | Keyboard | `keyboard_shortcuts_are_programmatic_and_modal_safe`; shortcut list in Settings/help; `--help` flag set | PASS |
| R1-a | Unsaved-changes guard | `target/qa-cli/guard.png` (live, `--demo guard`), `ui-check/r1-final-guard.png`; 7 guard unit tests; owner WM_CLOSE E2E; capture bypass | PASS |
| R1-b | Drag-and-drop | `with_drag_and_drop(true)`; `dropped_files_accept_only_the_first_regular_file` + guard gating; folders/missing/web rejected | PASS (state machine; real drag gesture not automated) |
| R1-c | Full structure-panel cell grid | visible in `05-ui.png` and `guard.png` | PASS |

### 7.3 CLI contract

All DESIGN flags remain (`--help`, `--version`, `--scene`, `--screenshot`,
`--size`, `--shot-ui`, `--supercell`, `--style`, `--tab`, `--library`,
`--smoke-test`, `--list-library`, `--diagnose`) plus extras (`--bg`,
`--boundary`, `--polyhedra`, `--transparent`, `--demo`, `--lang`). Changes this
round: `--demo` list extended with `xrd|rdf|saed|polyhedra|coordination|cell|guard|dirty`;
`--smoke-test` default capture path is now `%TEMP%\crystal-for-mini-smoke.png`
(documented in `--help`); pre-existing capture targets are no longer deleted
before capture. §6.2 verifies the matrix.

### 7.4 Quality bar

| Item | Status | Evidence |
| --- | --- | --- |
| `cargo build --release` succeeds, no warnings from our code | PASS | 0 warnings/0 errors; binary 8,227,840 B, SHA-256 `904c2641…` |
| `cargo test --workspace` passes; QA parity/security tests pass | PASS | 255 passed / 0 failed / 3 ignored in debug and release; test build 0 warnings |
| No `unsafe`, no network, no process spawning, no eval | PASS | `#![forbid(unsafe_code)]` in both crate roots; 0 unsafe code; no production network/process/DLL/URL calls (`Command::new` only in `tests/cli.rs`); `eval` in `analysis.rs` is a local plane-equation closure |
| Dependencies limited to deliberate GUI/image/dialog/serialization crates | PASS | `crystal-core`: none; `crystal-for-mini`: `eframe 0.31.1`, `image 0.25.10` (png), `rfd 0.15.4`, `serde`, `serde_json`, `include_dir 0.7`; `Cargo.toml`/`Cargo.lock` unchanged since the initial pass |
| `cargo fmt` clean | PASS | `cargo fmt --all -- --check` exit 0 (includes the new `bench_kernel.rs`) |
| Screenshots 01–05 produced and reviewed | PASS | regenerated from final binary, hashes in §6.1; visual review by QA; lead review pending |
| Known deviations documented honestly | PASS | §8–§9; plus `docs/OPTIMIZATION_ROUNDS.md`, `docs/SECURITY_RUST_REVIEW.md`, `README.md` |

---

## 8. Deviations from the C++ reference

| # | Area | Deviation | Impact / justification |
| --- | --- | --- | --- |
| 1 | Concurrency / SIMD | `TaskPool`/`ScenePipeline` concurrency+cancellation and `HardwareCaps` SIMD/parallel-XRD are not ported: the kernel stays single-threaded and deterministic; PXRD/RDF were optimized algorithmically instead. Equivalence asserted by `scene_build_is_deterministic` and byte-identical repeated renders. | No functional parity loss; no multi-core speed-up claimed. Resource budgets bound worst cases. |
| 2 | `Quat::Slerp` | Not a kernel API; Rust uses an orbit camera (yaw/pitch/distance) with 8 camera unit tests. | Behavioural coverage instead of a quaternion API. |
| 3 | Writer branding | Exports use “crystal for mini” literals instead of `crystal++`. | Cosmetic; round-trip parity passes. |
| 4 | `compute_site_multiplicities` fallback | `site_index = usize::MAX` instead of C++ `-1`. | Only for atoms without an asymmetric site. |
| 5 | Dangling half-bonds | `build_scene` emits stubs (`atom = -1`) like C++ `allowDanglingStubs`; viewport clips them to the cell (`dangling_half_bonds_are_clipped_to_the_cell`). | Rendered images show no dangling stubs; scene bond counts match the oracle. |
| 6 | Hardening caps | Deliberate budgets beyond C++: 64 MiB file cap (C++ 512 MB), 100k sites, CIF token/block/symop caps, PXRD 120M scatterer evals with per-slice pre-check, SAED `max_index` clamp 32 + 60M budget, RDF 2M pair / 20M shift budgets, topology 500k edges, polyhedra 64 directions, scene 2M atoms / 1.5M bonds, 8× supercell clamp, metadata clamps, settings 256 KiB cap, panic log 64 KiB / 2048 B line. | Legitimate files above 64 MiB or exotic lists are rejected/truncated with warnings; 263 library files unaffected. |
| 7 | CLI extras / omissions | Added `--demo` (incl. `xrd|rdf|saed|…|guard|dirty`), `--lang`, `--bg`, `--boundary`, `--polyhedra`, `--transparent`; drag-and-drop now implemented; `--smoke-test` default capture path is `%TEMP%\crystal-for-mini-smoke.png`. Not ported: `--script`, `--bench`, `--capture-window`; no manual bond-editing UI; SAED spot labels only when ≤ 40 spots. | Outside the DESIGN CLI contract; documented in README/OPTIMIZATION_ROUNDS. |
| 8 | POSCAR crystal-system label | `P 1` POSCAR → Triclinic by SG-number classification even for a cubic cell (identical to C++). | C++ parity quirk preserved; cell/density correct. |
| 9 | `--style poly` centre | Auto centre (least electronegative) → spinel screenshot shows Mg tetrahedra only; Mg+Al verified by `scene_spinel_multi_element_polyhedra` and selectable in the UI. | Screenshot shows a subset; not a functional gap. |
| 10 | PNG encoding | Export switched to lossless Fast/Adaptive deflate: PNG files 12–18% larger, encode 50–81 → ~5–6 ms, pixels unchanged. | Documented performance/size trade-off (t10/t14). |
| 11 | Renderer AA fringes | Optimized renderer differs from pre-R2 pixels only on 1-px anti-aliased silhouette/depth fringes: mean \|Δ\| ≤ 0.54/255, >2-level pixels ≤ 2.55% (QA reproduction, §5.2 D). | No structural/colour/background change; deterministic output preserved. |
| 12 | Single-threaded UI compute | Accepted residual R-3: parse/scene/PXRD/RDF/SAED/topology run on the UI thread without cancel/progress; budgets bound worst cases. | Documented in README §9 / security review; post-1.0 recommendation. |
| 13 | Writer parent-directory policy | `export`/`settings`/UI capture helpers create missing parent directories; the t17 parser `write_text_file` still fails before writing if the parent is missing (contract preserved). | Explicit-path CLI semantics; GUI save dialogs choose existing folders. |
| 14 | Guard “Save CIF…” semantics | Saving writes a P1-expanded CIF copy and then continues the deferred action; the in-memory document is not marked clean. Cancelling the native Open dialog afterwards leaves the document open and dirty. | Explicitly documented Round 1 trade-off; avoids silently discarding edits. |

---

## 9. Residual risks and open items

1. **Security review** — `docs/SECURITY_RUST_REVIEW.md` **Revision 3: PASS**
   (0 blocking / 0 High / 0 Medium). Remaining, all non-blocking:
   **R-3 Low open** (single-threaded UI compute, no cancel/progress; budgets
   bound it); **R-6 accepted** (eframe/glow/glutin load `opengl32.dll`/`libEGL.dll`
   with the application directory in the search path — run from a trusted,
   non-user-writable folder); **R-7 accepted** (transitive `webbrowser` crate
   linked, no call site); **R-8-rem/R-10 informational** (`--screenshot` creates
   missing parent directories; fixed OS font paths; `panic.log` content/append
   semantics). No crate-source audit of third-party dependencies beyond graph/
   feature inspection.
2. **GUI interaction coverage** — real-window startup, live capture and a
   Round 1 dirty-guard modal were verified via `--smoke-test` (`SMOKE OK`); 12
   tabs and analysis views were captured and reviewed (`artifacts/final`,
   `review`, `ui-check`). Mouse paths (orbit/pan/pick/double-click, library
   click, radio edits, native file dialogs) and a real OS drag-and-drop gesture
   are covered by unit tests of the state machines + headless viewport tests,
   not by a scripted click/drag robot. The panic recovery banner is asserted by
   `run_contained` tests but was not screenshotted in the shipped binary (no
   reachable panic path was injected — keeping production free of panic code).
3. **Benchmark methodology** — rendering CLI numbers are reproducible with
   `tools/bench_render.ps1`; kernel current-tree numbers are reproducible with
   `tests/bench_kernel.rs`; the owner's A/B baseline harnesses (in-process
   renderer, interactive viewport, kernel before/after) were removed after
   measurement, so before/after ratios for those come from the owner reports and
   retained scratch files (`target/bench-*-inproc.txt`, `bench-*-viewport.txt`).
   Absolute timings vary with CPU load/AV; ratios are the comparable result.
   QA independently reproduced: CLI before/after (baseline binary preserved),
   pixel diff, determinism, PXRD/RDF current timings, and the 100k-atom PXRD
   budget case.
4. **Screenshot `05-ui.png`** — live window capture at native 2× DPI
   (2880×1800 for a 1600×1000 logical window); its SHA-256/size vary per run
   because the status bar shows live FPS/frame time. Software renders 01–04 are
   exactly 1600×1000 and byte-identical across runs.
5. **`--shot-ui`** — best-effort window capture with automatic fallback to the
   deterministic software renderer; the capture path succeeded via
   `--smoke-test`; forced fallback was not exercised in this pass.
6. **Settings / panic-log side effects** — settings and panic-log writers live
   under `%APPDATA%\crystal-for-mini\`; capture runs do not persist settings.
   Unit tests cover corrupt/oversized/hostile settings and log caps; a real GUI
   restart to observe persisted settings end-to-end was not repeated in this
   pass (the security review's Revision 3 probes re-ran hostile/oversize settings
   and smoke cases on the final binary). `panic.log` was absent after all QA
   runs.
7. **Clippy style warnings** — 183 warning lines remain (pre-existing style lints
   across lib/bin/test targets; 10 distinct in QA test files — 9 pre-existing in
   the t6/t8 suites plus 1 in `bench_kernel.rs` — none in
   `crates/crystal-mini/tests/cli.rs`). None is deny-level; clippy is not part of
   the DESIGN quality gate; `cargo clippy --workspace --all-targets` exits 0.
8. **Documentation** — `README.md` (lead), `docs/OPTIMIZATION_ROUNDS.md`,
   `docs/SECURITY_RUST_REVIEW.md` and this report now cover the final tree; the
   older `docs/*.log` snapshots (`clippy.log`, `fmt-check.log`, `core-*.log`,
   `mini-build.log`, `release-build.log`, `workspace-test.log`, `resume-test.log`)
   are historical and superseded by §1.
9. **Working tree / packaging** — the optimization tree is uncommitted in git
   (modified sources, `tools/package.ps1`, new `README.md`, `CHANGELOG.md`,
   `CHANGELOG`/`screenshots/` set, `tools/make_screenshots.ps1`, docs,
   `tools/bench_render.ps1`, `crates/crystal-mini/tests/`,
   `crates/crystal-core/tests/bench_kernel.rs`); `artifacts/` and `dist/` are
   gitignored. Lead owns the final commit, the `dist/` bundle
   (`tools/package.ps1`, which now packages the lead-curated `screenshots/`
   set — 13 captures — and falls back to `artifacts/` if absent) and the final
   screenshot review.
10. **Test-count note** — the final tally is **255 passed / 3 ignored** (the 3
    ignored are diagnostics: library TSV dump, kernel benchmark, PXRD budget
    probe). `docs/OPTIMIZATION_ROUNDS.md`'s growth table (written before the QA
    benchmark file existed) lists 253 (+1 ignored); adding the 2 ignored
    `bench_kernel` tests gives 255 passed / 3 ignored as already recorded in
    `docs/SECURITY_RUST_REVIEW.md` Revision 3. This report is the authoritative
    final tally.

---

## 10. Evidence index

| Path | Purpose |
| --- | --- |
| `crates/crystal-core/tests/*.rs`, `crates/crystal-core/tests/common/mod.rs` | QA parity, library-oracle and security suites (t6) |
| `crates/crystal-core/tests/bench_kernel.rs` | QA diagnostic kernel benchmark + 100k-atom PXRD budget probe (t16, ignored by default) |
| `crates/crystal-mini/tests/cli.rs` | QA CLI contract tests (t8) |
| `tools/verify_tests.ps1` | Reproducible runner: `-Suite core|workspace|all`, `-Release`, `-LibraryOracle` |
| `tools/bench_render.ps1` | Reproducible rendering benchmark (baseline/final, determinism) |
| `docs/baseline-cpp-tests.txt`, `docs/baseline-library.tsv` | C++ oracles (read-only) |
| `docs/SECURITY_AUDIT.md` | Audit of the original C++ 1.7.0 (t1) |
| `docs/SECURITY_RUST_REVIEW.md` | Independent Rust security review — Revision 3, PASS (t7/t15/t18) |
| `docs/OPTIMIZATION_ROUNDS.md` | Round 1–3 design, owner measurements, trade-offs |
| `docs/VERIFICATION.md` | This final report |
| `artifacts/01-halite.png` … `05-ui.png` | DESIGN deliverable screenshots (final binary, QA-regenerated) |
| `screenshots/01-overview.png` … `13-ui-atoms.png` | Lead-curated packaging screenshot set (13 captures; `02-halite`/`04-spinel-polyhedra`/`05-topology7` are byte-identical to the QA software renders above) |
| `artifacts/final/*.png` (12), `artifacts/review/*.png` (13), `artifacts/ui-check/*.png` (60) | Supplementary UI captures (tabs, analyses, Round 1 guard, Round 3 smoke) |
| `artifacts/baseline/crystal-for-mini-baseline.exe` + `baseline.sha256` | Preserved pre-optimization binary used for A/B benchmark/visual diff |
| `target/qa-bench-baseline/`, `target/qa-bench-final/` | QA benchmark outputs (PNGs + `bench-render.json`) |
| `target/bench-*-inproc.txt`, `target/bench-*-viewport.txt`, `target/bench-render-*/` | Owner benchmark scratch data |
| `target/qa-*.log` | Raw logs of this verification pass (build scratch) |

**Verification conclusion:** the final post-optimization tree builds cleanly in
release mode (`904c2641…`, 8,227,840 bytes, 0 warnings), passes **255 tests in
both debug and release profiles with 0 failures** (3 ignored diagnostics), is
rustfmt-clean and clippy-clean (0 deny-level lints), reproduces **all 21 C++
baseline checks** and **all 263 library oracle rows with 0 differences**,
preserves the CLI contract and deterministic rendering, delivers the required
screenshots, and demonstrates the optimization-round gains independently
(rendering CLI −41%…−53%; PXRD ~3.7× and RDF ~1.9× on the current tree with the
100k-atom budget case at 4.34 ms vs 5.35–5.56 s baseline; Round 1 guard/drag-drop/
structure-panel features and Round 3 settings/panic/atomic-export hardening
verified). Residual items are R-3 (Low, single-threaded UI compute), R-6/R-7
accepted platform/dependency residuals and informational notes — no blocking
findings. Lead-owned remaining: final commit, `dist/` packaging and final
screenshot review.
