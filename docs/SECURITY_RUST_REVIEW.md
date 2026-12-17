> Historical development report. Executable hashes and timings below refer to pre-publication builds. For the public build see [v1.0.0](../RELEASE.md).

# Security Review — Rust rewrite (`crystal for mini v1.0.0`)

| Field | Value |
| --- | --- |
| Review ID | SEC-REVIEW-RUST-1.0.0 |
| Date | 2026-12-17 |
| Reviewer | security-auditor (AgentTeams member, `crystal-mini-rewrite`); independent of the implementation owners |
| Target | Working tree `<project>` at review time: `crates/crystal-core` and `crates/crystal-mini`; release binary `target/release/crystal-for-mini.exe` (8,119,808 bytes at Revision 1; rebuilt from current sources during that review) |
| Final binary (Revision 3) | `target/release/crystal-for-mini.exe` — **8,227,840 bytes**, mtime 2026-12-17 09:25:55, SHA-256 `904C2641B5F8947000FDFFE27767FDFE80E4E2A52C95B010B76F156A5FAE54E3`, rebuilt after the t17 parser-writer change (§11) |
| Basis | `docs/SECURITY_AUDIT.md` (Revision 2 — C++ audit, 44 findings + §6 guarantees), `DESIGN.md`, dependency graph, test suite |
| Method | Static source review + pattern scans; `cargo test --workspace`; `cargo tree`/`Cargo.lock` inspection; CLI contract probes; adversarial file probes; GUI `--smoke-test` and timing probes. Read-only: **no production code was edited**; probe files were created only under `%TEMP%\crystal-audit-*`; the only workspace write is `target/audit-cargo-test.log` (build tree). |
| **Overall verdict** | **PASS (final, Revision 3)** — all 11 Medium findings of the C++ audit are closed or reduced to accepted residual risk; **0 open memory-safety findings**; **0 `unsafe` in our source**; **no network or process-launch code in our source**; parser/path/resource guarantees are enforced in code, covered by tests and confirmed by runtime probes. The first review pass (Revision 1) recorded 5 low residual deviations and 3 accepted dependency/platform residuals (§5); **Revision 2 (§10, t15)** re-reviewed the post-optimization tree (t9–t14): R-1, R-4, R-5, R-9 and the targeted writers of R-2 were **closed**, R-8 was closed except minor explicit-path notes, R-2b and R-3 remained Low; **Revision 3 (§11, t18)** records the **t17 closure of R-2b** (shared parser writer now `create_new` + `sync_all` + rename). **Remaining: R-3 (Low, single-threaded UI compute), R-6/R-7 (accepted platform/dependency residuals), R-8-rem/R-10 (informational).** No blocking, High or Medium findings. |
| Revision | **3** (2026-12-17, t18 addendum: R-2b closed by t17; final binary rebuilt and re-hashed) — see §11. Revision 2 = Round 3 post-hardening re-review (§10, t15). Revision 1 = first review of the pre-optimization tree. |

## 1. Verdict summary by area

| Area | Verdict | Basis |
| --- | --- | --- |
| Memory safety (MS-01…MS-05) | **PASS** | No `unsafe` anywhere in `crates/`; no raw pointers/FFI; UI text through egui/epaint (no custom glyph cache); `RgbaImage`-typed image APIs; no CPUID/asm; no hand-written GL dispatch. |
| Parser hardening / file formats (PF-*, IN-01/02/05/06/07/08/09) | **PASS** | Token/block/loop/symop caps enforced before growth; 64 MiB read cap with `take(cap+1)`; O(n) hash-based symop set capped at 2048; single fallback parse; metadata clamps on code-point boundaries; non-finite gates; adversarial probes bounded (0.07–0.38 s). |
| Resource budgets (IN-03, TH-04) | **PASS with low residual (R-3, R-4)** | Budgets exist and fire (XRD 120 M scatterer evals, SAED 60 M, RDF 2 M pairs, topology 500 k edges, scene 2 M atoms / 1.5 M bonds, supercell 1..8); computation is **single-threaded on the UI thread** and the XRD budget is checked per h-slice, so a 100 k-atom / 68 Å cell freezes the UI ≈ 5–6 s before truncation (measured). Bounded, not a crash. |
| Filesystem / path policy (FS-*) | **PASS with low residual (R-1, R-2)** | Library assets embedded + name-validated; no script engine; exports only via explicit path/dialog; CIF/XYZ/POSCAR/PDB writes are temp+rename; settings under `%APPDATA%\crystal-for-mini`; nothing written beside the EXE. Residual: settings load has no size cap and settings/PNG/CSV/UI-screenshot writes are not atomic. |
| DLL loading / native deps (DL-*) | **PASS for own code; accepted residual (R-6, R-7)** | No `LoadLibrary`/`libloading`/`dlopen` in our code; no GDI+/WIC/DbgHelp. Residual: `eframe`/`glow`/`glutin` statically import `opengl32.dll` and load `libEGL.dll` via `libloading` with the application directory in the search path (same app-dir planting class as DL-01; cannot be removed without unsafe calls or replacing the renderer backend). |
| Process launching (PR-*) | **PASS** | No `Command`/`system`/`popen`/`ShellExecute`/open-folder action; `--script` is rejected as an unknown option (exit 2, verified). Transitive `webbrowser` crate linked via `egui-winit` has no call site (grep: no `OpenUrl`/`hyperlink`, verified). |
| Diagnostics / crash handling (DG-*) | **PASS with low residual (R-5)** | Deadlock-prone DbgHelp crash handler and crash file are gone; diagnostics go to stderr only; `--diagnose` prints clamped metadata. Residual: no `panic::set_hook` / `catch_unwind` at frame boundaries, so a latent panic ends the app with the default panic report and no app-level diagnostic. |
| Concurrency (TH-*) | **PASS** | Production code contains no threads, shared mutable state, or locks (grep: no `thread::spawn`/`Arc`/`Mutex`/atomics outside tests and the egui `Galley` `Arc`); data races are eliminated by construction. The original's worker-pool/pipeline race surface is simply not ported. |
| UI / text (UI-*) | **PASS** | Parse-time metadata clamps (title 200, formula 200, block 64, label 64, group 128, note/warnings 2000 chars) + display-side `clamp_text`/`clamp_multiline`; labels drawn by viewport are element symbols, capped at `label_max_count` (240); egui handles full Unicode input; clipboard via `ctx.copy_text`. |
| Image export (IM-*) | **PASS with low residual (R-2)** | Deterministic pure-Rust `render_rgba`/`save_png`; size ≤ 8192 and 20 M internal-pixel budget enforced before allocation, clean errors (8192×8192 rejected, no file); 800×600 PNG verified valid; transparency/supersampling tests deterministic. Residual: direct-to-target write rather than temp+rename. |
| Dependencies | **PASS with notes (R-6, R-7)** | Only the deliberate crates; 127 crates in the actual Windows build graph; no network/async-runtime/process crates in that graph; lockfile (419 packages) contains other-platform/optional entries only. Transitive `webbrowser`/`libloading`/`arboard`/`accesskit` are the expected UI-stack surface and are documented. |

**Post-Round 3 status (Revision 2, §10; Revision 3 addendum, §11).** The verdict table above reflects the first review pass on the pre-optimization tree (213 tests). After the Round 1–3 optimization and hardening tasks (t9–t14), §10 recorded the re-review: 253 tests passed; R-1, R-4, R-5, R-9 and the targeted writers of R-2 were closed; R-2b (parser temp writer) and R-3 (single-threaded UI compute) remained Low; R-6/R-7 accepted residuals unchanged. **Revision 3 (§11, t18)** records the **t17 closure of R-2b** (shared parser writer now `create_new` + `sync_all` + rename; 255 tests pass; final binary SHA-256 `904C2641…5FAE54E3`). At Revision 3 only **R-3 (Low)**, **R-6/R-7 (accepted)** and **R-10/R-8-rem (informational)** remain; **final verdict: PASS**. The detailed residual entries in §5 are superseded by §10.6/§11.6 where they differ.

## 2. Method, commands and results

### 2.1 Build and tests

| Command | Result |
| --- | --- |
| `cargo test --workspace` (debug) | **exit 0** — `crystal-core` lib **91** passed; `parity_analysis` 9; `parity_chemistry` 8; `parity_kernel` 4; `parity_library` 4 passed + 1 ignored; `parity_parsers` 16; `parity_spacegroup` 5; `parity_topology_scene` 9; `security_hardening` **20**; `crystal-for-mini` **47**; doc-tests 0. **Total 213 passed, 0 failed, 1 ignored.** Log: `target/audit-cargo-test.log`. |
| `cargo build --release` | **exit 0** ("Compiling crystal-for-mini … Finished release profile"); binary `target/release/crystal-for-mini.exe` 8,119,808 bytes. All runtime probes below were re-run against this freshly built binary. |

### 2.2 Static environment inventory (whole `crates/` tree)

| Pattern | Hits in production code | Disposition |
| --- | --- | --- |
| `unsafe` | **0 code occurrences** across `crates/` (including tests). The word appears only in one test comment (`tests/security_hardening.rs:1083`) and two UI description strings (`panels.rs:3341-3342`, "no unsafe") | PASS. No `unsafe` block/fn/impl, raw pointers, FFI, inline asm or custom allocators. Recommendation R-9: add `#![forbid(unsafe_code)]` to both crate roots to make this compiler-enforced. |
| `std::process::Command`, `system(`, `popen`, `ShellExecute`, `WinExec` | **0** (`std::process::ExitCode` only at `main.rs:37`; `std::process::id()` in tests/temp names) | PASS. |
| `std::net`, `TcpStream`, `UdpSocket`, sockets, HTTP | **0** | PASS. |
| `LoadLibrary`, `GetProcAddress`, `libloading`, `dlopen` | **0** in our source | PASS; dependency-level loading is R-6. |
| `.unwrap()`, `.expect(`, `panic!`, `todo!`, `unimplemented!` in production (before the first `#[cfg(test)]` of each file) | only `crates/crystal-core/src/math.rs:173,185,470,481` — `Index` impls that panic on an out-of-range axis | PASS for untrusted input: no parsed/file-derived value reaches these without a length-checked axis. No production `assert!`/`debug_assert!` either. |
| `std::env::var` / `var_os` | `settings.rs:88,92,97` only (`APPDATA`, `HOME`, `USERPROFILE`) | Expected: settings location discovery. |
| `temp_dir` / temp files | tests only (`software_render.rs:2277,2291`, `analysis.rs:2869`, `parsers.rs:3945,4713`, `tests/`) | PASS; production export temp files are created next to the target (`parsers.rs:3943-3955`). |
| Direct collection indexing (`atoms[`, `bonds[`, `sites[`, `peaks[`…) in `crystal-mini/src` | **0 in production** — every hit is inside `#[cfg(test)]` (e.g. `viewport.rs:2349+`, `app.rs:2811+`) | PASS: UI code uses `.get()`/iterators; viewport labels are `get_element(z).symbol`, capped. |

### 2.3 Static environment inventory (file I/O and path construction)

| Location | Operation | Verdict |
| --- | --- | --- |
| `crystal-core/src/parsers.rs:3963-4009` | `read_text_file`: metadata pre-check + `take(64 MiB + 1)` + post-check; UTF-8 lossy / UTF-16 decode; single pass | PASS |
| `crystal-core/src/parsers.rs:3930-3957` | `write_text_file`: same-directory temp file + `rename`; removes temp on failure | PASS (CIF/XYZ/POSCAR/PDB) |
| `crystal-core/src/analysis.rs:1080-1122` | `export_xrd_csv`: `File::create(path)` then buffered write | Non-atomic (R-2) |
| `crystal-mini/src/software_render.rs:1987-2042` | `save_png`: size/pixel-budget validation, then `File::create` + PNG encode + flush | Non-atomic (R-2); deterministic, bounded |
| `crystal-mini/src/app.rs:439-459` | `save_color_image` (UI screenshot): validates buffer length, `RgbaImage::save` | Non-atomic (R-2); explicit capture path |
| `crystal-mini/src/settings.rs:87-106,109-123,126-139` | settings path from `%APPDATA%`; `read_to_string`; `fs::write` | No size cap on read, non-atomic write (R-1) |
| `crystal-mini/src/app.rs:2366-2376,2387-2394,2432-2439,2468-2475,2511-2518` | all structure/PNG/CSV IO goes through `rfd::FileDialog::{pick_file,save_file}` | PASS (explicit user choice) |
| `crystal-mini/src/library_ui.rs:17-36` | assets via `include_dir!`; `safe_library_file_name` before `ASSETS.get_file` | PASS |
| `crystal-mini/src/app.rs:1940-2014`, `main.rs:499-522` | topology demos read only `examples/topology/*` from embedded assets; `read_net_edges(&str, …)` has no file I/O | PASS (PF-01) |
| `crystal-core/src/parsers.rs:4047-4146` | loader: extension-first, content sniff, **at most one fallback**, no sidecar reads | PASS |
| `crystal-mini/src/theme.rs:108-150` | reads first available font from a fixed list of OS font paths (`%WINDIR%\Fonts\msyh.ttc`, …) in full | Accepted (trusted OS path; see R-8) |

### 2.4 CLI contract probes (release binary, run from a scratch directory, not the install dir)

| Probe | Result |
| --- | --- |
| `--version` | prints `crystal for mini 1.0.0`, exit 0 |
| `--help` | usage printed, exit 0 |
| `--list-library` | `263 entries`, exit 0 |
| `--bogus-flag` | `error: unknown option '--bogus-flag'` + usage hint, **exit 2** |
| `--script whatever.txt` (C++ automation option) | `error: unknown option '--script'`, **exit 2** — automation engine not ported |
| `--screenshot ok.png --size 800x600` | exit 0 in 0.14 s; valid PNG (signature `89 50 4E 47 0D 0A 1A 0A`, IHDR 800×600, 198,821 bytes) |
| `--screenshot big.png --size 8192x8192` | exit **1** with `image size 8192x8192 at 1x supersampling exceeds the 20000000 output pixel budget`; **no file created** |
| `--screenshot bad.png --size 0x100` | `invalid --size`, exit 2 |
| `--supercell 999x-3x2` | accepted and clamped (1..8 per axis), sane screenshot rendered, exit 0 |
| `--diagnose <missing>` | exit 1, `cannot load … could not open the file` |
| `--diagnose <file>` / `--screenshot` | **no files created beside the executable**; outputs only at the explicit path (and `smoke-ui.png` in CWD for `--smoke-test`) |
| `--smoke-test` (with `APPDATA` redirected to a scratch directory) | exit 0 in 0.79 s, `SMOKE OK`, UI screenshot written; `%APPDATA%` untouched (no settings written because nothing changed) |

### 2.5 Adversarial corpus probes (`--diagnose`, release binary; all bounded, no panic)

| File | Content | Result |
| --- | --- | --- |
| `tokenbomb.cif` | 6 MB of `a ` = 3,000,000 single-char tokens | exit 1 in **0.35–0.38 s**; `the CIF file contains no _atom_site loop with coordinates`; tokenizer stopped at the 2 M token cap |
| `symopbomb.cif` | 3000 distinct valid symmetry operations in one loop | exit 0 in **0.09 s**; `Symmetry ops: 2048`; warning `the symmetry operation list exceeds the supported limit of 2048 operations; extra operations were ignored`; `truncated` flag surfaced |
| `longtitle.cif` | `_chemical_name_common` with 5000 chars | exit 0 in 0.07 s; title shown as 120-char clamped (`--diagnose` clamp; parsed to 200 chars) + note `long text fields were truncated.` |
| `huge.cif` | 65 MiB sparse file | exit 1 in **0.07 s**; `the file exceeds the maximum supported size (64 MiB)` |
| `binary.cif` | 64 KiB pseudo-random bytes | exit 1 in 0.08 s; clean parse error, no panic |
| `nan.cif` | `nan`/`inf` cell lengths and coordinates | exit 1 in 0.08 s; `the CIF atom table contains no usable atom site`; no non-finite value reached geometry |
| `sidecar.cif` + `sidecar.clnet` | halite.cif with a garbage sibling `.clnet` | exit 0; loads halite (8 atoms, 24 bonds); sidecar ignored (no mention, no error) |
| `bigxrd.cif` | 20,000 atoms, 68 Å cubic cell (0.59 MB) | exit 0 in **0.18 s**; 20,000 sites/atoms, 80,000 bonds |
| `bigxrd100k.cif` | 100,000 atoms, 68 Å cubic cell (2.99 MB) | exit 0 in **0.64 s**; 100,000 atoms; 400,000 bonds (parser/bond caps hold) |

### 2.6 GUI and resource-timing probes (release binary)

| Probe | Result |
| --- | --- |
| `--smoke-test` | exit 0, `SMOKE OK`, real window opened, screenshot saved (confirms `eframe`/`glow`/`glutin` initializes on this machine) |
| `--shot-ui --screenshot base100k.png --scene bigxrd100k.cif --size 640x480` | exit 0 in **6.9 s** (parse + 100 k-atom scene build + render + window) |
| same with `--demo xrd` | exit 0 in **12.1 s** → the PXRD computation alone ≈ **5.2 s** on the UI thread (measured twice: 11.5 s / 12.1 s) |
| `--shot-ui --demo xrd --scene bigxrd.cif` (20 k atoms) | exit 0 in 4.1 s |
| Hostile `settings.json` in redirected `APPDATA` (`lang:"xx"`, `style:"hologram"`, `background:250`, `atom_scale:1e39`, `supercell:[99,-4,3]`, `fov_deg:-50`) | `--smoke-test` exit 0, `SMOKE OK`, no panic — settings sanitized to defaults/clamps |
| Corrupt `settings.json` | exit 0, defaults used |
| 5 MB `settings.json` | exit 0 in 0.64 s (read in full — no size cap; see R-1) |

These measurements are evidence for the residual items R-3/R-4 below, not failures of the parser/resource guarantees.

## 3. Design-guarantee checklist (`SECURITY_AUDIT.md` §6)

| # | Guarantee | Verdict | Evidence |
| --- | --- | --- | --- |
| 1 | No `unsafe` anywhere | **PASS** | `grep '\bunsafe\b' crates/` → 0; no build scripts (`build.rs` absent); no raw FFI in our crates. Recommendation R-9: `#![forbid(unsafe_code)]`. |
| 2 | No network crates, no process spawning, no automation engine | **PASS (note R-7)** | Own code: 0 hits. `--script` → exit 2. Dependency graph contains no network/async crates; transitive `webbrowser` (egui-winit) has no call site (`open_url`/`OpenUrl`/`hyperlink` grep → 0; only `visuals.hyperlink_color`). |
| 3 | All reads bounded (64 MiB, `take(cap+1)`, single pass, no second reader) | **PASS except settings (R-1)** | `parsers.rs:32,3963-4009`; 65 MiB probe rejected in 0.07 s; `read_text_file` is the only general reader. `Settings::load` (`settings.rs:113`) uses an uncapped `read_to_string` on the user-scoped settings file. |
| 4 | Parsers total and bounded; `max_sites` before growth; token/loop/symop caps; O(n) dedup; depth limit; `Result`, no panics | **PASS** | Constants `parsers.rs:32-60,77-86`; `out.sites.reserve(rows.min(max_sites))` at `:1748-1750`; hard cap `options.max_sites.min(MAX_PARSE_SITES)` at `:1740,2296,2599,3306,3478`; `SymOpSet` hash buckets + 2048 cap at `:977-1067`; `MAX_EXPR_DEPTH` 64 at `symmetry.rs:393,530`; 4134 no implicit sidecars; tests `max_sites_is_enforced` (`tests/security_hardening.rs:606`), `cif_operation_bomb_is_bounded` (`:689`), `file_loader_rejects_oversized_input` (`:865`); probes in §2.5. |
| 5 | Metadata clamped at parse time and before layout | **PASS** | `parsers.rs:77-135` (`clamp_string` on char boundaries, `clamp_structure_metadata`), applied in every parser (`:2143,2466,3010,3391,3741,4144`); test `metadata_is_clamped_on_code_point_boundaries` (`parsers.rs:5491`); display-side `widgets.rs:576-617`; viewport labels = element symbols only, capped at 240 (`viewport.rs:2112-2132`); probe `longtitle.cif`. |
| 6 | Library index validation + embedded assets | **PASS** | `library.rs:33-64,67-98`; `library_ui.rs:17-36`; tests `library_file_names_and_index_rows_are_sanitized` (`security_hardening.rs:981`), `embedded_library_has_263_entries` (`library_ui.rs:311-321`). |
| 7 | No implicit sidecar loads; explicit caps/off-thread if any | **PASS** | `parsers.rs:4133-4135,5573-5618` (test: sibling `.clnet` never read); `topology.rs:545,644-664` (pure `&str` reader, index/shift validation, edge cap); `crystal-mini`: `.clnet` only from `include_dir!` (`app.rs:1940-2014`, `main.rs:499-522`); probe `sidecar.cif`. |
| 8 | Write path policy; temp+rename; `%APPDATA%` only | **PASS with R-1/R-2** | Explicit paths only; CIF/XYZ/POSCAR/PDB atomic (`parsers.rs:3927-3957`); settings path `settings.rs:87-106`; no writes beside the EXE (probes); `--screenshot` creates missing parent dirs and removes a pre-existing target before UI capture (explicit path; observation R-8). PNG/CSV/UI-screenshot/settings are direct writes (R-1, R-2). |
| 9 | Settings JSON defensive, size-capped, atomic | **PARTIAL (R-1)** | `#[serde(default)]` (`settings.rs:15`), `sanitize()` (`:143-179`), corrupt→defaults (`:116-122`), non-fatal save errors (`app.rs:1085-1100`); verified end-to-end (§2.6). Missing: 256 KiB load cap, temp+rename, `clamp_finite` guard for `window_size` (NaN unreachable through serde_json). |
| 10 | Work budgets and off-thread compute with cancel/progress; supercell caps; checked products | **PARTIAL (R-3, R-4)** | Budgets: `analysis.rs:660-669` (XRD 120 M / SAED 60 M / RDF 2 M / classify 64), `:818,1180-1189,1808,1942`; `topology.rs:205,212-213` (500 k edges); `scene.rs:158-159,1020-1035` (2 M atoms, 1.5 M bonds, supercell budget error); `structure.rs:9,309,330` (400 k expansion); `analysis.rs:2521-2533` (supercell 1..8 + 400 k cap); UI/CLI clamps `app.rs:920-923,1599-1603`, `main.rs:78-107`, `settings.rs:162-164`. **No worker threads/cancel/progress** in production (grep: no `thread::spawn`); XRD budget checked at h-slice boundaries (overshoot measured ≈ 5 s on 100 k atoms). |
| 11 | UI/panic containment: no panics on bad state; `catch_unwind`; panic hook; no DbgHelp | **PARTIAL (R-5)** | No production `unwrap`/`expect`/`panic`/`assert` (except defensive `Index` in `math.rs`), no direct indexing in the UI; empty/degenerate/NaN tests pass; DbgHelp and the crash log are gone. Missing: `catch_unwind` at the frame/event boundary and `panic::set_hook`. |
| 12 | Image export bounded, deterministic, `RgbaImage` APIs, valid PNG, clean errors | **PASS with R-2** | `software_render.rs:31-51` (8192 dim, 20 M internal-pixel budget, aspect-preserving clamp for internal use, error for `save_png`), `:1987-2042` (validation before allocation, `image` PNG encoder); `app.rs:439-459` validates the screenshot buffer; tests `oversized_requests_are_bounded`, `png_roundtrip_is_valid`, `empty_scene_renders_and_is_deterministic`, `supersampling_is_deterministic_and_matches_size`; probes in §2.4. |
| 13 | CLI strictness (typed, range-checked, unknown flag → error, version, smoke, no shell) | **PASS** | `main.rs:70-107,109-203` (all flags typed; unknown/`--script` → exit 2; supercell clamp 1..8; size clamp 64..8192 then pixel budget; background 0..4; style/tab/lang validated); probes in §2.4. `--diagnose` clamps all printed metadata (`main.rs:334-393`). |
| 14 | Dependencies deliberate; no build scripts; residual GL risk documented | **PASS with R-6/R-7** | `crystal-core`: zero dependencies; `crystal-mini`: only `eframe`, `image` (png), `rfd`, `serde`, `serde_json`, `include_dir`; Windows normal graph 127 crates; no `tokio`/`async-process`/`wgpu`/`reqwest`/`hyper`/`ureq`/`rustls`/`native-tls`; no `build.rs`; residual GL loading documented in R-6. |
| 15 | Adversarial test evidence | **PASS** | `security_hardening.rs` (20 tests, §7); corpus probes §2.5; all under `catch_unwind` where relevant; 213 workspace tests pass. |

## 4. C++ audit findings — disposition

Verdict legend: **Mitigated** = the risk is removed in the Rust code and covered by code/tests/probes; **Partially mitigated** = main risk removed, residual item referenced; **Removed** = the feature/code path no longer exists; **Accepted residual** = documented residual risk.

### 4.1 Memory safety

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| MS-01 dangling `Glyph*` on atlas reset | Medium | **Mitigated** | No custom glyph cache or borrowed glyph handles. Interactive viewport uses egui `Painter::layout_no_wrap` on short element symbols with a 240-label cap (`viewport.rs:2112-2132`); software renderer uses epaint galleys; text derived from files is clamped at parse time and again at display. |
| MS-02 PNG encoder trusts caller buffer sizes | Low | **Mitigated** | `save_png` takes `[u32;2]` + scene, renders to `RgbaImage`, validates size/budget before allocation (`software_render.rs:1995-2020`); `save_color_image` checks `pixels.len() == w*h` (`app.rs:441-450`). |
| MS-03 unaligned CPUID brand write (UB) | Low | **Removed** | No CPUID, no `unsafe`, no `std::arch`/asm anywhere in `crates/`. |
| MS-04 GL dispatch table only validated 3 of ~80 pointers | Low | **Mitigated by design** | No hand-written GL loader/table; GL is wholly inside `eframe`/`glow`/`glutin` (accepted dependency surface R-6). |
| MS-05 `SaveDebugAtlas` dead code | Info | **Removed** | No equivalent code. |

### 4.2 Integer handling and resource exhaustion

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| IN-01 CIF tokenizer/loop memory amplification; `reserve(rows)` before cap | Medium | **Mitigated** | `MAX_CIF_TOKENS` 2 M, `MAX_CIF_TOKEN_BYTES` 64 KiB, `MAX_CIF_BLOCKS` 256, `MAX_CIF_LOOP_HEADERS` 256, `MAX_CIF_LOOP_VALUES` 1 M (`parsers.rs:41-49`), enforced in `tokenize_cif`/`capped_token` (`:516-547`) and block/loop parse (`:1286-1465`); `sites.reserve(rows.min(max_sites))` (`:1748-1750`); probes `tokenbomb.cif` 0.35 s, memory bounded by 2 M tokens (≈ 80–100 MB worst case). |
| IN-02 O(n²) symop dedup, no op cap | Medium | **Mitigated** | `SymOpSet` hash buckets on rotation + quantised translation, 3×3×3 neighbour check, exact tolerance verify, `MAX_SYMOPS` 2048 (`parsers.rs:977-1067`); warning + `truncated` (`:1711-1734`); VESTA uses the same set (`:2771`); probe: 3000 ops → 0.09 s, capped at 2048. |
| IN-03 PXRD O(reflections × atoms) | Medium | **Partially mitigated — R-4, R-3** | Budget `XRD_WORK_BUDGET` 120 M scatterer evals (`analysis.rs:660,818`), SAED 60 M (`:664,1942`), RDF 2 M pairs via stride widening (`:667,1180-1189`), SAED index clamp 32 (`:1808`), classify ≤64 directions (`:669`). Residual: budget tested at h-slice boundaries → first slice can overshoot; measured ≈ 5 s UI-thread work for 100 k atoms / 68 Å before truncation. |
| IN-04 unvalidated CLI numbers, oversized allocations | Low | **Mitigated** | Strict typed CLI (`main.rs:70-203`); size 64..8192 + pixel-budget rejection with clean exit 1 (probe 8192×8192 → error, no file, no abort); `--frames`/`--capture-delay` do not exist. |
| IN-05 VESTA `long→int` narrowing | Low | **Mitigated** | VESTA ints via range-checked parse (`parsers.rs:2504` `i32::MIN..=i32::MAX`, `:3071` `0..=1_000_000`); `text::parse_int` returns `Option<i32>` (i32 overflow rejected). |
| IN-06 PDB expansion ignores `max_sites` | Low | **Mitigated** | Every parser caps expansion at `max_sites` (`parsers.rs:2128-2133,2457-2462,3001-3006,3379-3384,3729-3734`); `min(max_sites, MAX_PARSE_SITES)` at `:1740,2296,2599,3306,3478`. |
| IN-07 topology reserve int product / unclamped supercell | Low | **Mitigated** | Supercell clamped 1..8 at every entry (`main.rs:103-105`, `app.rs:920-923`, `settings.rs:162-164`, `scene.rs:1011-1035`); `make_supercell_structure` clamps + 400 k atom cap (`analysis.rs:2521-2533`); topology overlay draws one line per edge with no cell multiplier (`app.rs:2139-2182`); edges capped at 500 k (`topology.rs:205,212-213`). |
| IN-08 512 MB cap + up to 6 parser retries | Medium | **Mitigated** | 64 MiB cap, metadata pre-check + `take(cap+1)` (`parsers.rs:32,3963-4009`); loader picks extension (or 64 KiB sniff) and tries **at most one fallback** (`:4068-4106`); test `loader_tries_at_most_one_fallback_and_ignores_sidecars` (`:5573`). |
| IN-09 numeric token rebuilt into second string | Low | **Mitigated** | `MAX_NUMBER_TOKEN_BYTES` 512 (`parsers.rs:53,406`) rejects oversized numeric tokens before numeric parsing; token cap 64 KiB applies earlier. |

### 4.3 File parsing

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| PF-01 auto-loaded `.clnet` sidecar | Medium | **Mitigated** | No filesystem sidecar access at all: `read_net_edges(&str, &Structure)` (`topology.rs:545`, pure string cursor `:492-522`, shift ±10000 `:644-648`, edge cap `:664`); loader comment `parsers.rs:4133-4135`; demos read embedded assets (`app.rs:1946-1977`, `main.rs:509-520`); test `parsers.rs:5573-5618`; probe `sidecar.cif` ignored. |
| PF-02 six-format fallback retries | Low | **Mitigated** | One fallback max (`parsers.rs:4068-4090`); tests `loader_content_sniffing_matches_cpp`. |
| PF-03 positive parsing controls | Info | **Preserved** | `is_finite` gates (`parsers.rs` numeric helpers; tests `cif_nonfinite_*`), recursion depth 64 (`symmetry.rs:393,530`), caps, bounds-checked `.clnet`, single-pass decode. |

### 4.4 File-system / path handling

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| FS-01 library index path escape | Medium | **Mitigated** | `safe_library_file_name` (`library.rs:33-64`: plain `.cif` basename, ≤160, rejects separators/drive/UNC/`..`/control/reserved chars/leading-trailing dot/device names) applied by `parse_library_index` (`:67-98`); assets embedded via `include_dir!` so no runtime join at all (`library_ui.rs:17-36`); tests `library.rs:122-145`, `security_hardening.rs:981` (20 hostile names), `library_ui.rs:311-321` (`../Cargo.toml` → `None`). |
| FS-02 automation script arbitrary paths | Medium | **Removed** | No automation engine: `--script` → unknown option exit 2 (probe); no `--script-out`, no `Shot/State/SaveCif` script kinds; all writes are explicit CLI/dialog paths. |
| FS-03 non-atomic writes; no reparse policy | Low | **Partially mitigated — R-2** | CIF/XYZ/POSCAR/PDB: temp + `rename` in same directory (`parsers.rs:3927-3957`). PNG (`software_render.rs:2021`), UI screenshot (`app.rs:457`), XRD CSV (`analysis.rs:1084`), settings (`settings.rs:138`) write the target directly. |
| FS-04 fixed-name artifacts beside EXE | Low | **Mitigated** | No bench/log/crash files; diagnostics to stderr; settings in `%APPDATA%\crystal-for-mini` (`settings.rs:87-106`); probes created nothing beside the executable; `--smoke-test` default output is `smoke-ui.png` in CWD (documented CLI artifact, R-8). |
| FS-05 dialog constraints | Info | **Preserved** | All file access via `rfd::FileDialog` (`app.rs:2366-2376` and export dialogs) or explicit CLI paths. |
| FS-06 unused unbounded `ReadTextFileUtf8` | Low | **Mitigated** | Single `read_text_file` with 64 MiB cap; no second reader in the workspace. |

### 4.5 DLL loading, native dependencies, process launch

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| DL-01 bare-name `LoadLibraryA("opengl32.dll")` | Medium | **Accepted residual — R-6** | Our code has no DLL loading. The binary does contain `opengl32.dll` and `libEGL.dll` strings; `glutin_wgl_sys-0.6.1` declares `#[link(name = "opengl32")]` (static import → loader resolves by default search order, app dir first) and `glutin-0.32.3/src/lib_loading.rs:9,29` loads EGL libs via `libloading` with `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (includes the application directory); `eframe-0.31.1/src/native/glow_integration.rs:955-959` selects WGL with EGL fallback. Same app-dir DLL-planting class; not introduced by our code and not removable without `unsafe` (disallowed) or replacing the GL backend. |
| DL-02 `GetProcAddress(user32)` | Info | **Removed** | No manual dynamic API resolution. |
| DL-03 GDI+/WIC/DbgHelp in-process parsers | Low | **Mitigated** | No GDI+, WIC or DbgHelp linkage/calls; text via egui/epaint (`ab_glyph`/`ttf-parser`, safe Rust); PNG via `image` pure Rust (no `zlib` C; uses `png`/`fdeflate`/`miniz_oxide`/`zlib-rs`); file dialogs via `rfd` (COM) only; clipboard via egui/`arboard`. System font files are read from fixed OS paths (`theme.rs:108-118`) and parsed by `ttf-parser` — accepted (trusted path; R-8). |
| DL-04 build hardening | Low | **Mitigated** | Rust release profile: `opt-level=3`, `lto="thin"`, `codegen-units=1`, `strip=true`, **`overflow-checks=true`** (`Cargo.toml:20-27`); no `build.rs`; no build-time PowerShell; `cargo build --release` clean. |
| PR-01 `ShellExecuteW("open", library dir)` | Low | **Removed** | No open-folder button / `ShellExecute` / `open` call; library is embedded and shown in-app. |
| PR-02 no runtime subprocess execution | Info | **Preserved (note R-7)** | Own code: 0 process APIs. Transitive `webbrowser` v1.2.8 is in the binary via `egui-winit` but has no call site (`open_url`/`OpenUrl`/`hyperlink` grep → 0). |

### 4.6 Diagnostics, concurrency, UI, image export

| ID | Sev | Disposition | Rust evidence |
| --- | --- | --- | --- |
| DG-01 non-async-safe crash handler with DbgHelp | Medium | **Partially mitigated — R-5** | `SetUnhandledExceptionFilter`/DbgHelp/crash file are gone (no deadlock-prone handler, no symbol I/O). Residual: no `panic::set_hook`/`catch_unwind`; a latent panic ends the app with Rust's default report on stderr and no app diagnostic file. |
| DG-02 crash log leaks symbols/source paths | Low | **Mitigated** | No crash log; `--diagnose` prints clamped, user-requested fields; no absolute source paths or offsets are emitted. |
| DG-03 GL debug callback | Info | **Removed** | No custom GL layer. |
| TH-01/02/03 pool/pipeline/worker correctness | Info | **Removed (single-threaded)** | Production code has no threads/atomics/locks (`grep`); races are eliminated by construction. |
| TH-04 synchronous heavy work on UI thread | Low | **Partially mitigated — R-3** | Budgets bound worst-case work; no worker threads/cancel/progress. Measured: 100 k-atom scene ≈ 6.9 s total (incl. startup/window), +XRD ≈ 5.2 s more, all on the UI thread. |
| UI-01 unbounded file metadata measured/rasterized | Medium | **Mitigated** | Parse-time clamps (`parsers.rs:77-135`, applied in all parsers and loader); display clamps (`widgets.rs:576-617`); egui galley caching; viewport labels element symbols ≤ 240; probe `longtitle.cif`; test `parsers.rs:5491`. |
| UI-02 non-BMP input broken | Low | **Mitigated** | egui `TextEdit` handles Unicode scalars/IME; no `wchar_t`-based editing; test-independent (framework). |
| UI-03 clipboard arithmetic | Low | **Mitigated** | `ctx.copy_text(summary)` (`panels.rs:868`) via egui/arboard; no manual `GlobalAlloc`/size math in our code. |
| UI-04 `WndProc`/drop bounds | Info | **Removed/N.A.** | winit/egui own the window procedure; dropped files arrive as `egui::Event::DroppedFile` and go through the same validated `load_structure_file`. |
| UI-05 atlas reset UV invalidation | Info | **Removed/N.A.** | egui's epaint atlas manages growth incrementally; no fixed-size custom atlas. |
| IM-01 WIC PNG writer details | Low | **Mitigated (R-2 applies)** | `image` PNG encoder + `RgbaImage` (`software_render.rs:1987-2042`); size/budget checks; deterministic tests; non-atomic target write is R-2. |
| IM-02 oversized screenshot allocations | Low | **Mitigated** | 20 M internal-pixel budget + 8192 dimension cap; clean `Err` (probe: 8192×8192 rejected, exit 1, no allocation of 1 GiB); CLI clamps 64..8192; UI export clamp 1–2× at 1600×1000. |
| IM-03 no deterministic software PNG path | Info | **Mitigated** | `render_rgba`/`save_png` are the CLI screenshot path (`main.rs:682-819`, `export.rs:21-30`); tests `empty_scene_renders_and_is_deterministic`, `supersampling_is_deterministic_and_matches_size`, `transparent_background_keeps_corners_clear`. |

## 5. Residual risks and low findings

Severity: all items below are **Low** or **Accepted residual**; none is a memory-safety or path-escape defect. They are deviations from the stricter wording of `SECURITY_AUDIT.md` §6 or inherent platform/dependency risks.

> **Status after Round 3 (Revision 2 — see §10.6) and final addendum (Revision 3 — see §11).** R-1 **closed**; R-2 **closed** for PNG, UI screenshot, XRD CSV and settings; **R-2b closed by t17** (the shared parser writer for CIF/XYZ/POSCAR/PDB now uses `create_new` + `sync_all` + rename; §11); R-4 **closed**; R-5 **closed**; R-8 **closed** except minor explicit-path notes; R-9 **closed**. R-3 remains open (Low). R-6/R-7 remain accepted residuals. The entries below are retained as the Revision 1 record; §10–§11 contain the verified final status and evidence.

### R-1 — Low — Settings load has no size cap; settings write is not atomic; `window_size` is not NaN-guarded
- **Evidence**: `crates/crystal-mini/src/settings.rs:113` (`std::fs::read_to_string(&path)` on an arbitrary-size file), `:126-139` (`std::fs::write`, direct truncate, no temp+rename), `:147-151` (`window_size` compared/clamped without `clamp_finite`; a NaN would pass through — unreachable via serde_json, which cannot produce NaN/Inf).
- **Impact**: A multi-gigabyte `%APPDATA%\crystal-for-mini\settings.json` would be read wholly into memory before JSON parsing (self-DoS; requires write access to the user's own APPDATA, i.e. same-user context). A crash mid-write leaves invalid JSON, which is safely handled (defaults). Hostile values are sanitized (probe §2.6), corrupt JSON falls back to defaults, a 5 MB file loads in 0.64 s.
- **Recommendation (non-blocking)**: reject files `> 256 KiB` using `metadata().len()` + `take(cap+1)`; write via temp file + rename; replace the `window_size` checks with `clamp_finite` on both components.
- **Verified**: `settings.rs:143-179` sanitize; end-to-end probes (hostile/corrupt/5 MB) exit 0 without panic.

### R-2 — Low — PNG, UI-screenshot, XRD CSV and settings writes are not atomic (CIF/XYZ/POSCAR/PDB are)
- **Evidence**: `software_render.rs:2021` (`File::create`), `app.rs:457` (`RgbaImage::save`), `analysis.rs:1084` (`File::create`), `settings.rs:138` (`fs::write`) vs. atomic `parsers.rs:3927-3957` (temp + rename; temp name `.name.tmp-<pid>-<counter>` is predictable and written with `fs::write`, not `create_new`, in the user-chosen output directory — low, same-user race).
- **Impact**: A crash/disk-full during export can leave a truncated PNG/CSV at the user-selected path; the previous content is lost once `File::create` truncates. User explicitly chose the path; no path escape. CIF/XYZ/POSCAR/PDB exports are already atomic. `Fsync` is not called anywhere; acceptable for desktop exports.
- **Recommendation (non-blocking)**: route `save_png`, `save_user_screenshot` and `export_xrd_csv` through the same temp+rename helper; optionally use `create_new` for the temp name. Leave settings as-is until R-1 is addressed (same helper).
- **Verified**: export-failure tests (`security_hardening.rs:898`) return `Err` on bad paths without panic; success paths produce valid files (PNG validated in §2.4).

### R-3 — Low — All heavy computation is single-threaded on the UI thread; no cancel/progress
- **Evidence**: no `thread::spawn`, `Mutex`, `Arc<Atomic…>` in production (grep); synchronous paths: `app.rs:934` (`build_scene`), `:1755` (`compute_powder_xrd`), `:1800` (`compute_rdf`), `:1814+` (`compute_saed`), `:1885` (`analyze_topology`), `main.rs:302/319` (loader). Budgets cap the work (IN-03 caps, scene budgets).
- **Impact**: multi-second "Not Responding" frames on large but valid inputs; measured worst case in this review: 100 k-atom, 68 Å structure → UI baseline 6.9 s, PXRD adds ≈ 5.2 s; 20 k atoms with XRD 4.1 s. No unbounded work and no crash; a crafted 64 MiB/2 M-token CIF is rejected in 0.35 s, 100 k atoms parse in 0.64 s.
- **Recommendation (non-blocking, post-1.0)**: move parse/scene/XRD/RDF/SAED/topology to `std::thread` jobs with an `AtomicBool` cancel token and progress state polled by the UI; the current code's owned-data design (structures are `Clone`, no shared mutable state) makes this a contained follow-up.

### R-4 — Low — PXRD work budget is checked at h-slice boundaries, allowing one-slice overshoot
- **Evidence**: `analysis.rs:814-821` (budget test at the start of each h slice: `(tested as u128).saturating_mul(scatterers) >= XRD_WORK_BUDGET`), `:907` (`tested += slice_tested` only after the slice). With a 68 Å cell the `h = 0` slice has up to 65 × 129 = 8,385 reflections; with the 100 k-atom cap that is ≈ 8.4 × 10⁸ scatterer evaluations before the next test fires (budget 1.2 × 10⁸).
- **Impact**: bounded CPU/UI stall; measured ≈ 5.2 s extra in the GUI probe (100 k atoms, 68 Å) before `truncated` is set. Not observable on ordinary structures (small cells have h/k/l ≤ 2–10 and far fewer atoms). No memory growth (`max_reflections` still bounds the reflection vector).
- **Recommendation (non-blocking)**: pre-compute the slice cost `((2*k_max+1)*(2*l_max+1) - skip) * scatterers` and stop/reduce before starting a slice that would exceed the remaining budget (or test the budget inside the k loop every N reflections).
- **Verified**: unit test `xrd_truncation_and_invalid_inputs_are_safe` (`analysis.rs:2834-2841`) asserts `truncated` with `max_reflections: 10`; the truncation flag propagates to the UI/CLI result.

### R-5 — Low — No panic hook or `catch_unwind` at frame/event boundaries; no app-level crash diagnostics
- **Evidence**: `grep 'catch_unwind|set_hook|panic::'` → only tests; `main.rs:42-52` just prints `error:` for returned errors. Release profile keeps `panic = "unwind"` (default) and enables `overflow-checks = true` (`Cargo.toml:20-27`), so an overlooked arithmetic overflow or slice panic is a hard panic rather than a wrap.
- **Impact**: If a latent panic exists on an untested path, the app exits with Rust's default panic message on stderr (or aborts inside a winit callback) with no `%APPDATA%` log and no graceful error state. This is a diagnostics/UX residual, not a memory-safety issue; the C++ deadlock-prone crash handler is gone. Static scan shows no production `unwrap`/`expect`/`panic`/`assert` outside the four defensive `Index` panics in `math.rs`; all UI indexing is `.get()`-based; 213 tests (including mutated/fuzzed parser inputs, empty/degenerate scenes, NaN structures) pass without panics.
- **Recommendation (non-blocking)**: install `std::panic::set_hook` at startup that appends a size-capped, path-free line to `%APPDATA%\crystal-for-mini\panic.log` (or stderr) and wrap `CrystalApp::update` in `catch_unwind` to convert a panic into an in-app error toast + reset.

### R-6 — Accepted residual — `eframe`/`glow`/`glutin` load `opengl32.dll`/`libEGL.dll` with the application directory in the search path
- **Evidence**: `cargo tree -p crystal-for-mini --target x86_64-pc-windows-msvc -e normal -i libloading` → `libloading v0.8.9 ← glutin v0.32.3 ← eframe`; `glutin_wgl_sys-0.6.1/src/lib.rs` declares `#[link(name = "opengl32")]` (static import); `glutin-0.32.3/src/lib_loading.rs:9,29` uses `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (application directory + user dirs + System32); `eframe-0.31.1/src/native/glow_integration.rs:955-959` selects WGL with `ApiPreference::FallbackEgl`; the release binary's strings contain `opengl32.dll` and `libEGL.dll`; `--smoke-test` confirms the GL path is used.
- **Impact**: As with any portable Windows app using WGL/EGL, a malicious `opengl32.dll`/`libEGL.dll` placed next to the EXE is loaded (the static `opengl32` import is resolved by the loader for every mode, including `--screenshot`). Requires the user to run the EXE from an attacker-writable directory. This is the same class as C++ DL-01 and cannot be eliminated from our safe-Rust code: `SetDefaultDllDirectories`/`LoadLibraryEx(LOAD_LIBRARY_SEARCH_SYSTEM32)` would require `unsafe`, which DESIGN.md forbids, and the GL backend is fixed by eframe.
- **Mitigation/acceptance**: ship as an installer under a non-user-writable directory (or document "do not run from Downloads"); keep our own code free of DLL loading (verified). If the lead is willing to relax the no-unsafe rule for a single FFI call, one `unsafe` call to `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` before `eframe::run_native` would close both the static and dynamic app-dir search (would need explicit design approval and a documented exception in `SECURITY_RUST_REVIEW`). The deterministic `--screenshot` path uses no GL context, but it does not avoid the loader import.

### R-7 — Accepted residual — `webbrowser` crate linked via `egui-winit` (process-launch capability in dependencies)
- **Evidence**: `cargo tree -i webbrowser` → `webbrowser v1.2.8 ← egui-winit v0.31.1 ← eframe v0.31.1`; the string `webbrowser` is present in the release binary; our source has **no** `open_url`/`OpenUrl`/`hyperlink`/`Link` call sites (grep → 0; only `visuals.hyperlink_color` in `theme.rs:172`). `egui-winit` calls `webbrowser::open` only when egui emits `OpenUrl`.
- **Impact**: Currently unreachable: no widget emits `OpenUrl`, so no shell/browser launch can be triggered from UI input. If a future change adds `ui.hyperlink(...)` or sends `ViewportCommand::OpenUrl`, this becomes a process-launch surface (the original PR-01 class).
- **Recommendation**: record a policy note: do not add hyperlink widgets/`OpenUrl`/`ViewportCommand::OpenUrl`; if ever needed, gate behind a confirmation and an allow-list. `arboard`/`clipboard-win` (clipboard) and `accesskit` (accessibility) are otherwise inert.

### R-8 — Info / accepted — Explicit-path side effects and fixed system-font reads
- `--screenshot <path>` (and `--smoke-test`) create missing parent directories (`main.rs:790-797`, `app.rs:451-456`, `software_render.rs:2014-2019`) and `--shot-ui`/`--smoke-test` delete a pre-existing file at that exact path before capture (`main.rs:432,460`). These are explicit user-specified CLI paths; no path is derived from file content. `--smoke-test` without `--screenshot` writes `smoke-ui.png` into the current directory (documented CLI behavior; if the CWD happens to be the install directory, the file lands there).
- `theme.rs:108-150` reads the first available font from fixed OS paths (`%WINDIR%\Fonts\msyh.ttc`, …) in full and lets `ttf-parser`/`ab_glyph` parse it. Paths are hard-coded (not environment-controlled) and the files are admin-protected; a malformed system font would be an OS-level issue. A full-font read (~20 MB) is bounded and happens once at startup.
- `settings.rs` uses `%APPDATA%`/`HOME`/`USERPROFILE` environment variables for the settings location (standard Windows behavior; a parent process can redirect them for its child, same-user scope).

### R-9 — Hardening recommendation (code-level, non-blocking)
Add `#![forbid(unsafe_code)]` at the top of `crates/crystal-core/src/lib.rs` and `crates/crystal-mini/src/main.rs`. This makes guarantee #1 compiler-enforced for future edits at zero runtime cost (the workspace currently has zero `unsafe`).

## 6. Dependency review

- **`crystal-core`**: no dependencies (`Cargo.toml` — "Intentionally empty").
- **`crystal-mini` direct dependencies** (`Cargo.toml`): `crystal-core`, `eframe 0.31.1` (default features: `glow`, `accesskit`, `default_fonts`, `wayland`, `x11`, `web_screen_reader`), `image 0.25.10` (`default-features = false`, `png` only), `rfd 0.15.4`, `serde 1` (derive), `serde_json 1`, `include_dir 0.7`.
- **Actual Windows build graph** (`cargo tree -p crystal-for-mini --target x86_64-pc-windows-msvc -e normal`): **127 unique crates** (including both workspace crates). `Cargo.lock` lists 419 packages because it includes other-target/optional dependencies (e.g. `wgpu`, `tokio`, `ashpd`, `zbus`, `objc2-*`, `wayland-*`, `jni`); **none of those are in the Windows normal graph**.
- **Absent from the Windows graph** (checked): `tokio`, `async-process`, `wgpu`, `ashpd`, `zbus`, `reqwest`, `hyper`, `ureq`, `native-tls`, `rustls`, `tempfile`, `memmap2`. No network or async-runtime surface is compiled in.
- **Present and relevant**: `glutin 0.32.3` + `glow 0.16.0` + `egui_glow 0.31.1` + `libloading 0.8.9` + `glutin_wgl_sys 0.6.1` (R-6); `arboard 3.7.0` + `clipboard-win 5.5.0` (clipboard, inert); `accesskit 0.17.1` (accessibility tree, inert); `webbrowser 1.2.8` (R-7); `rfd 0.15.4` + `windows-sys` (COM file dialogs); `ttf-parser`/`ab_glyph` via `epaint` (font parsing, R-8); `image` + `png` + `fdeflate`/`miniz_oxide`/`zlib-rs` (pure-Rust PNG); `serde`/`serde_json` (settings).
- **Build scripts**: none in the workspace; third-party build scripts come only from the registry cache (e.g. `glutin`, `windows-*` target crates, `libc`, `cc`, `gl_generator`, `khronos_api`); no network-fetched code and no project `tools/*.ps1` executed by Cargo.
- **Verdict**: dependency selection matches the "deliberate GUI/image/dialog/serialization crates" rule. Residual risk is the inherent native/FFI footprint of any GUI stack (R-6/R-7) plus the usual trust in crates.io packages; no crate audit of third-party code was performed beyond graph/feature inspection.

## 7. Test and probe evidence (detail)

- **Security hardening tests** (`crates/crystal-core/tests/security_hardening.rs`, 20 tests, 0.10 s): empty/whitespace inputs; pseudo-random text; mutated valid inputs; non-finite cell/coords/occupancy/Uiso/symops (CIF and other parsers); `max_sites` enforcement (site + expansion caps, `:606`); operation bomb with 3000 ops (`:689`); missing/binary/invalid paths (`:820-860`); 64 MiB + 1 byte reject via sparse file (`:865`); bad-path export errors (`:898`); content sniffing (`:942`); library-name hostile list of 20 names (`:981`); symmetry parser / element resolver / space-group lookups never panic (`:1130-1321`); empty/degenerate analysis; hostile analysis parameters (finite output); over-budget scene truncation (`:1864`); supercell clamp checks (`:1880`). Most run their target under `catch_unwind`.
- **Parser limit tests** in `parsers.rs` (`#[cfg(test)]`): symop bomb cap at `MAX_SYMOPS` (`:5448-5462`), metadata clamp on code-point boundaries (`:5491-5525`), token length/count caps (`:5533-5546`), loop-header/block caps (`:5551-5564`), one-fallback + no-sidecar loader (`:5573-5618`).
- **Mini tests**: settings sanitize/round-trip; export arg/size/stem parsing; embedded library 263 entries + `../Cargo.toml` rejected; software-render determinism/transparency/supersampling/oversize/roundtrip; viewport headless interaction + dangling-bond clipping; app geometry/topology demos (7/5 nets)/edit-undo/shortcut/analysis-demo tests (47 total).
- **Runtime probes** (§2.4–2.6) re-run on the rebuilt release binary: CLI contract, 8192² rejection, 9 adversarial files, 100 k-atom parse, GUI timing, smoke test, hostile/corrupt/5 MB settings.
- **Not performed** (scope limits): coverage-guided fuzzing (tests use deterministic pseudo-random/mutation corpora), third-party crate source audit, binary-level memory-safety analysis of dependencies, network monitoring (no network code exists), Windows installer ACL review.

## 8. Recommendations (non-blocking, in priority order)

1. **R-9**: add `#![forbid(unsafe_code)]` to both crate roots.
2. **R-4**: pre-check the PXRD per-slice cost against the remaining 120 M budget (removes the measured ≈ 5 s overshoot at 100 k atoms).
3. **R-1**: cap `settings.json` at 256 KiB on load; write settings via temp + rename; use `clamp_finite` for `window_size`.
4. **R-5**: install a `panic::set_hook` (stderr + size-capped `%APPDATA%` log) and wrap the frame update in `catch_unwind` to convert panics into an in-app error state.
5. **R-2**: route PNG/UI-screenshot/XRD-CSV writes through the existing temp+rename helper; optionally create the temp file with `create_new`.
6. **R-3** (post-1.0): move parse/scene/XRD/RDF/SAED/topology to worker threads with cancel + progress; the owned/clone data model already makes this safe.
7. **R-6**: release packaging should install under a non-user-writable directory and note "do not run from untrusted folders"; if the lead later permits a single reviewed `unsafe` FFI call, `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` at startup closes the app-dir DLL search for GL.
8. **R-7**: policy: no `OpenUrl`/hyperlink widgets unless process launch is explicitly desired.
9. Minor: `--smoke-test` default `smoke-ui.png` is CWD-relative; consider defaulting to `%TEMP%` or requiring `--screenshot` (documentation already names it).

## 9. Sign-off

- **Verdict**: **PASS** — `crystal for mini v1.0.0` implements the security contract from `docs/SECURITY_AUDIT.md` at the level required for release: memory-safety findings are structurally eliminated (safe Rust, zero `unsafe`), parser resource/DOS findings are bounded by enforced caps (verified by unit/integration tests and adversarial probes), path-handling findings are closed (embedded + validated library, no script engine, no sidecar auto-load, explicit export paths), and the remaining items are low-severity deviations or platform/dependency residuals that are documented here rather than hidden.
- **Blocking findings**: none.
- **High/Medium open findings**: none.
- **Residual items**: R-1…R-8 (all Low / Accepted residual / Info), recommendations in §8.
- **Independence**: the reviewer did not implement any of the reviewed modules; no production code was modified during this review. All verifications are reproducible from the commands in §2; probe files live under `%TEMP%\crystal-audit-*` and the test log at `target/audit-cargo-test.log`.
- **Final sign-off**: see §10 (Revision 2) and §11 (Revision 3 addendum, t18). Final verdict: **PASS**; remaining residuals at Revision 3 are R-3 (Low), R-6/R-7 (accepted) and R-10/R-8-rem (informational); R-2b was closed by t17 (§11.6).

---

## 10. Round 3 revision — post-optimization re-review (task t15)

| Field | Value |
| --- | --- |
| Revision | 2 (Round 3 hardening re-review) |
| Date | 2026-12-17 (09:17–09:40 local) |
| Depends on | t9, t10, t11, t12, t13, t14 (all reported complete) |
| Target | Working tree after t9–t14. Release binary `target/release/crystal-for-mini.exe`: **8,225,792 bytes**, mtime 2026-12-17 09:16:10, SHA-256 `DE71F22B19CE02782B40C32B8C8F6CD1BB24786BDF982F937922D055D581C015`; `cargo build --release` reports `Finished release profile in 0.23 s` (binary already up to date with sources) |
| Method | Re-read of every changed production file; static re-scan (unsafe/process/network/DLL/env/fs paths); `cargo test --workspace`; `cargo fmt --all -- --check`; runtime probes re-run on the final release binary (CLI contract, adversarial corpus, atomic-export failure cases, smoke/settings, PXRD timing) |
| **Final verdict** | **PASS** — 0 blocking / 0 High / 0 Medium open. R-1, R-4, R-5, R-9 **closed**; R-2 **closed** for PNG, UI screenshot, XRD CSV and settings (small remaining note for the parser temp writer = **R-2b**, Low); R-8 **closed** (minor explicit-path notes remain); **R-3** remains open (Low, single-threaded UI compute); R-6/R-7 accepted residuals unchanged; no new unsafe / network / process / script / path surface. |

### 10.1 Files changed since Revision 1 and what was re-reviewed

Changed-file scan (mtime after 2026-12-17 02:36:30): `crystal-core/src/{lib.rs, parsers.rs, analysis.rs}`, `crystal-mini/src/{viewport.rs, panels.rs, settings.rs, app.rs, main.rs, software_render.rs, export.rs}`, `tools/{bench_render.ps1, package.ps1}`, docs. `Cargo.toml`/`Cargo.lock` are **unchanged** (same 7 direct deps, same Windows graph). No `build.rs`.

| File (task) | Security-relevant change | Re-review result |
| --- | --- | --- |
| `crystal-core/src/lib.rs` (t13) | `#![forbid(unsafe_code)]` added at line 1 | R-9 closed for core |
| `crystal-core/src/parsers.rs` (t12) | Test-only unused constant removed, rustfmt. Limits unchanged: `MAX_TEXT_FILE_BYTES` 64 MiB (:32), `MAX_PARSE_SITES` 100 000 (:35), `MAX_CIF_TOKENS` 2 M (:41), `MAX_CIF_TOKEN_BYTES` 64 KiB (:43), `MAX_CIF_BLOCKS` 256 (:45), `MAX_CIF_LOOP_HEADERS` 256 (:47), `MAX_CIF_LOOP_VALUES` 1 M (:49), `MAX_SYMOPS` 2048 (:51), `MAX_NUMBER_TOKEN_BYTES` 512 (:53); loader still at most one fallback and no sidecar reads (:4047-4146); `write_text_file` (:3930-3957) and `read_text_file` (:3963-4009) unchanged | No functional change; parser hardening intact. Leftover temp-writer nit → **R-2b** |
| `crystal-core/src/analysis.rs` (t11) | PXRD per-slice cost pre-check before computing the slice (:863-897); `index_bound` non-finite/overflow-safe Miller bound (:785-799); `write_bytes_atomic` (:1289-1344) + `export_xrd_csv` (:1348-1354) now atomic; perf optimizations; new tests (:3238, :3299) | R-4 closed; XRD CSV part of R-2 closed; index handling safe (`NaN`→1, huge→64, no integer overflow) |
| `crystal-mini/src/main.rs` (t9, t13) | `#![forbid(unsafe_code)]` (:1); panic hook (:52-179, installed first in `main` :189); `--smoke-test` default `%TEMP%\crystal-for-mini-smoke.png` (:183-185, :648-671); no pre-delete of capture targets — before/after `FileStamp` (:578-640); CLI flags unchanged (:256-350) | R-5 closed; R-8 closed; CLI strictness unchanged |
| `crystal-mini/src/app.rs` (t9, t13) | Unsaved-changes guard (:326-383, :2526-2660, `close_guard_modal`); drag-and-drop handling (:2661-2716); panic containment `run_contained`/`handle_caught_panic` (:2942-3001) and `eframe::App::update` wrapper (:3019-3041); capture runs bypass guard and skip settings writes (:3052-3069, :3144-3171); `save_color_image` encodes in memory then atomic write (:504-529) | R-5 closed; guard/drop have no bypass or sidecar load (§10.3); screenshot part of R-2 closed |
| `crystal-mini/src/settings.rs` (t13) | `MAX_SETTINGS_BYTES` 256 KiB (:33); `load_from` metadata check + `take(cap+1)` + post-check + UTF-8 + serde + sanitize (:160-187); `window_size` via `clamp_finite` (:213-218, :249-255); `write_file_atomic` (:268-334) with `create_new` temp, write/flush/`sync_all`, rename, cleanup; `append_capped_line` (:336-380) | R-1 closed; settings part of R-2 closed; panic-log appender bounded |
| `crystal-mini/src/export.rs` (t14) | `write_bytes_atomic` (:71-137): `create_new` temp `.<name>.tmp-<pid>-<ns>-<counter>` (32 attempts, `OsString`-safe), write/flush/`sync_all`, rename, cleanup; 5 new tests (:331-530) | R-2 closed for PNG export; race tests (threads) pass |
| `crystal-mini/src/software_render.rs` (t10, t14) | Renderer optimizations; `save_png` validates size + 20 M pixel budget, renders, encodes PNG in memory, then `write_bytes_atomic` (:2393-2444); no new I/O | R-2 closed for PNG; budget/validation unchanged |
| `crystal-mini/src/viewport.rs` (t10) | Rendering optimizations only; no fs/env/unsafe/network/process constructs (re-scan) | No security change |
| `crystal-mini/src/panels.rs` (t9, t13) | Structure-panel 4-column cell grid, UI messaging; only `.join(...)` string joins; UI description strings (:3383-3384) | No security change |
| `tools/bench_render.ps1` (new, t10), `tools/package.ps1` | Dev/packaging scripts; `bench_render.ps1` only launches the built `target/release` EXE and writes under `target/bench-render`; not referenced by Cargo or the app | Not a product surface |

### 10.2 Residual closure verification

| Residual | Status | Verified evidence |
| --- | --- | --- |
| **R-1** settings cap / atomic / clamp | **Closed** | Cap: `settings.rs:31-33` (256 KiB), `:160-187` (metadata pre-check, `take(MAX+1)`, post-check, UTF-8, serde, sanitize). Clamp: `:213-218` (`window_size` NaN/±Inf → defaults 1440×900; huge → 7680/4320; ≤0 → 640/480; test `sanitize_window_size_is_finite_and_bounded` :434). Atomic save: `:268-334` (`create_new` temp, 16 attempts, write+flush+`sync_all`, rename, temp removed on failure). Tests `:532-624` (oversize reject, load/save round-trip, atomic overwrite, failure keeps target, capped log). Probe: 300 KB settings → defaults, exit 0, `SMOKE OK`; hostile and corrupt → `SMOKE OK`; capture run does not rewrite settings; no panic.log. |
| **R-2** atomic PNG / UI screenshot / XRD CSV / settings | **Closed** (4 targeted writers) | PNG `software_render.rs:2420-2443`; UI screenshot `app.rs:509-529` → `settings::write_file_atomic`; XRD CSV `analysis.rs:1296-1354`; settings `settings.rs:268-334`. Tests `export.rs:331-530` (create/overwrite/failure/races), `app.rs:4197` (`ui_screenshot_is_written_atomically`), `analysis.rs:3299` (`xrd_csv_export_is_atomic_and_cleans_up`), `settings.rs:584-623`. Probes: oversize failure on existing PNG → bytes unchanged, 0 temp leftovers; destination-is-directory → exit 1, directory intact, 0 temp leftovers; valid overwrite → valid PNG, 0 temp leftovers. |
| **R-4** PXRD slice budget pre-check | **Closed** | `analysis.rs:863-897`: `slice_positions` = exact grid points per h-slice (`l_max + k_max*l_span` for h=0, `k_span*l_span` otherwise) × scatterers compared with `XRD_WORK_BUDGET - spent` **before** the slice; on exceed `truncate = true` and the slice is skipped. Test `xrd_work_budget_is_prechecked_per_slice` (:3238). Probe on final binary, 100 k atoms in a 68 Å cell: `--shot-ui` baseline 3.93 / 3.98 s vs `--demo xrd` 4.05 / 4.16 s → **XRD delta +0.12–0.18 s** (Revision 1: +5.2 s). Over-budget case yields `truncated=true`, `reflections_tested=0`, empty peaks, finite profile (test). Normal structures keep computing (parity + `analysis_demos_compute_real_results` pass). |
| **R-5** panic hook + `catch_unwind` | **Closed** | Hook: `main.rs:169-179` calls the default hook (stderr report preserved) then appends one bounded line to `%APPDATA%\crystal-for-mini\panic.log`; formatting `:121-143` (payload ≤1200 chars, control chars → space, location ≤160, thread ≤48, final UTF-8-safe cut to 2048 B); `append_capped_line` keeps file ≤64 KiB; I/O errors ignored; no unwrap/expect/indexing in the hook path. Containment: `app.rs:2993-3001` `run_contained` = `catch_unwind(AssertUnwindSafe(...))`; `impl eframe::App::update` (:3019-3041) wraps the whole frame body, converts a panic to a recovery banner + rate-limited error toast (`handle_caught_panic` :2953-2980), keeps the window usable/closable, advances the capture state machine, and draws the banner outside the fallible body. Tests `main.rs:1029-1151` and `app.rs:4081-4193` (incl. a real `catch_unwind` frame test). Probe: no panic.log after normal CLI/smoke/settings runs. Notes → R-10. |
| **R-8** explicit-path side effects / smoke default | **Closed (main items)** | `--smoke-test` default → `%TEMP%\crystal-for-mini-smoke.png` (`app.rs:497-502`, `main.rs:648-671`, help text :408); probe: 0 new files in CWD, temp PNG written (4,038,561 B). Pre-existing targets no longer deleted up front: `FileStamp` before/after (`main.rs:578-640`); explicit `--smoke-test --screenshot` probe wrote the explicit target. `--screenshot` still creates missing parent directories for an explicit user path (`main.rs:980-987`) — by design, informational. System font paths unchanged (accepted, R-8-rem). |
| **R-9** `#![forbid(unsafe_code)]` | **Closed** | `crates/crystal-core/src/lib.rs:1` and `crates/crystal-mini/src/main.rs:1`; re-scan for `unsafe` in `crates/` finds 0 code occurrences (only one test comment `security_hardening.rs:1083` and two UI description strings `panels.rs:3383-3384`). |

### 10.3 New surfaces from Round 1–3: unsaved-changes guard and drag-and-drop (t9)

**Guard state machine** (`app.rs:326-383`, `:2526-2660`, modal `close_guard_modal`):
- Every document-replacing action enters through `request_document_action` (`:2541-2555`): window close (`handle_close_request` `:2560-2571`, intercepted with `ViewportCommand::CancelClose` in `update_inner` `:3056-3066`), Open dialog, library entry, topology demo and dropped file. Clean document or capture run → `execute_action`; dirty → guard modal with the `PendingAction`; while the guard is open further requests return `false` (no re-entrancy, no action replacement).
- **Save CIF…**: `resolve_guard(GuardDecision::Save, save_path)` (`:2591-2647`) writes to the native-dialog path via `export_structure_cif` → `save_structure_to_cif` → atomic `write_text_file`; the pending action runs **only** after a successful write; dialog cancel or write failure keeps the guard open with an error and leaves the document untouched. `Discard` runs the pending action; `Cancel` keeps the document; Esc/×/backdrop resolve to Cancel. Tests `dirty_guard_cancel_…` (:3699), `dirty_guard_discard_…` (:3736), `dirty_guard_save_writes_cif_then_continues` (:3792), `dirty_guard_save_cancel_or_failure_blocks_action` (:3844).
- **Capture runs** (`--smoke-test`/`--shot-ui`, `capture_run` :2530-2532) bypass the guard and skip settings writes (:3052-3069, :3165-3171); verified by `capture_runs_bypass_the_guard` (:4052) and the runtime probes (`SMOKE OK`).
- **Bypass check**: every call site that replaces the document either goes through `request_document_action`/`execute_action` (`:2574-2582`) or is a user-explicit path: `--scene` at startup (`load_initial` → `load_path`) and `pick_and_load_file` (native rfd dialog → `load_path`). No derived path, no sidecar read, no write to any path other than the dialog-chosen CIF. `load_path` (`:912-933`) calls `load_structure_file` with `ParseOptions::default()` (64 MiB cap, 100 k site cap, token/symop caps, one content-sniff fallback, **no implicit sidecars**). **No bypass found.**

**Drag-and-drop** (`app.rs:365-383`, `:2661-2716`; `ViewportBuilder::with_drag_and_drop(true)` in `main.rs`):
- Only `egui::DroppedFile::path` (a local path supplied by winit) is used. `first_regular_dropped_file` (`:369-383`) skips empty paths, non-local/web-only entries (no path), missing paths and non-regular files (folders) using `std::fs::metadata().is_file()`; only the **first regular file** is accepted, multiple files produce a toast naming the first; a second drop while the guard is open is rejected with a toast (`:2677-2688`). egui-provided `bytes` are never read.
- The accepted path becomes `PendingAction::LoadPath` → `execute_action` → `load_path` → validated `load_structure_file`. Tests `dropped_files_accept_only_the_first_regular_file` (:3884) cover folders/missing/web-only rejection, multiple drops, dirty-document guard deferral and cancel. **No validation bypass, no sidecar auto-load.**
- Topology demos still read only embedded assets (`app.rs:2073-2103`, `main.rs:699-710`); `read_net_edges` has no file I/O and is called only with `asset_text` results. Probe: halite + garbage sibling `.clnet` → halite loads, sidecar ignored.

### 10.4 Re-scan of the final tree

- `unsafe`: **0 code occurrences** in `crates/`; both crate roots `#![forbid(unsafe_code)]` (compiler-enforced since t13).
- Process / network / DLL: 0 in production code. `std::process::Command` appears only in `crates/crystal-mini/tests/cli.rs:24` (integration-test harness that runs the built binary; not linked into the product). No `std::net`, `LoadLibrary`/`libloading`/`dlopen`, `ShellExecute`, URL strings, `open_url`/`OpenUrl` or hyperlink widgets in `crystal-mini/src`. Transitive `webbrowser`/`libloading` remain the accepted dependency residuals (R-6/R-7, unchanged; dependency manifests untouched).
- Environment variables: only `settings.rs:115,119,124` (`APPDATA`/`HOME`/`USERPROFILE`).
- File I/O: all sites enumerated in §10.1. Every writer touched by t11/t13/t14 is atomic (`create_new` temp + flush + `sync_all` + rename + temp cleanup); `std::env::temp_dir` is used only for the documented `--smoke-test` default path and tests.
- CLI: flag set unchanged; no script/exec/browser option; `--script` and unknown options → exit 2 (probe).
- `tools/bench_render.ps1` is a developer benchmark helper (calls only the built release EXE, writes under `target/bench-render`); not invoked by Cargo, the app, or the packaging path.

### 10.5 Commands and probe results (final release binary)

| Check | Result |
| --- | --- |
| `cargo test --workspace` | exit 0 — core lib **93**; parity 9/8/4/4 (**1 ignored**)/16/5/9; `security_hardening` **20**; mini unit **79**; CLI integration **6**; doc 0 → **253 passed, 0 failed, 1 ignored** (log: `target/audit-r3-cargo-test.log`) |
| `cargo build --release` | exit 0 — `Finished release profile in 0.23 s` (up to date); binary 8,225,792 B, SHA-256 `DE71F22B…C015`, mtime 09:16:10 |
| `cargo fmt --all -- --check` | exit 0 |
| `--version` / `--help` / `--list-library` | `crystal for mini 1.0.0` exit 0 / exit 0 / `263 entries` exit 0 |
| `--bogus-flag` / `--script x.txt` | exit 2 each, `error: unknown option …` + usage hint |
| `--screenshot 800x600` | exit 0 in 0.11 s; valid PNG 800×600, 233,517 B (IHDR + signature checked) |
| `--screenshot --size 8192x8192` | exit 1, `error: screenshot failed: image size 8192x8192 at 1x supersampling exceeds the 20000000 output pixel budget`; **no file created** |
| `--screenshot --size 0x100` | exit 2, `invalid --size` |
| 65 MiB file (`--diagnose`) | exit 1 in 0.08 s, `error: cannot load huge.cif: the file exceeds the maximum supported size (64 MiB)` |
| symop bomb: 3000 distinct operations | exit 0 in 0.11 s, `Symmetry ops: 2048`, `Atoms: 399`, warning `the symmetry operation list exceeds the supported limit of 2048 operations; extra operations were ignored` |
| CIF token bomb: 6 MB / 3 M tokens | exit 1 in 0.33 s, `the CIF file contains no _atom_site loop with coordinates` |
| 64 KiB binary / NaN-Inf CIF | exit 1 in 0.08 s each, clean errors (no panic) |
| 5000-char title | exit 0, title clamped with `long text fields were truncated.` |
| halite + garbage sibling `.clnet` | exit 0, halite 8 atoms / 24 bonds, sidecar ignored |
| 20 k-atom / 100 k-atom 68 Å CIF (`--diagnose`) | exit 0 in 0.19 s / 0.63 s; 20,000 / 100,000 atoms |
| atomic PNG — failure on existing target (oversize) | exit 1; existing file bytes **unchanged**; 0 `*.tmp-*` leftovers |
| atomic PNG — destination is a directory | exit 1, `cannot replace isdir.png: … (os error 5)`; directory content intact; 0 temp leftovers |
| atomic PNG — valid overwrite | exit 0; file is a valid PNG (61,902 B); 0 temp leftovers |
| `--smoke-test` (default) with redirected `APPDATA` | exit 0 in 0.77 s, `SMOKE OK`; wrote `%TEMP%\crystal-for-mini-smoke.png` (4,038,561 B); **0 new files in CWD**; `APPDATA` untouched; no `panic.log` |
| `--smoke-test --screenshot explicit-smoke.png` | exit 0, `SMOKE OK`, explicit file written |
| settings: 300 KB / hostile / corrupt | `--smoke-test` exit 0 and `SMOKE OK` in each case; no panic; no `panic.log`; settings file not rewritten by the capture run |
| `--shot-ui --demo xrd` on 100 k atoms, 68 Å | baseline 3.93 / 3.98 s vs with demo 4.05 / 4.16 s → **XRD delta +0.12–0.18 s** (Revision 1 measured +5.2 s) |

These probes were run from a scratch directory (`%TEMP%\crystal-audit-r3-*`) using adversarial files from the Revision 1 corpus (`%TEMP%\crystal-audit-*`).

### 10.6 Final residual list (post-Round 3)

| Ref | Severity | Status | Summary / recommendation |
| --- | --- | --- | --- |
| **R-2b** | Low | **Closed by t17 (Revision 3 — see §11)** | CIF/XYZ/POSCAR/PDB writer `parsers.rs:3927-3957` at the time of Revision 2 wrote its temp with `std::fs::write` and a predictable name (not `create_new`, no `sync_all`). **t17** replaced it with `OpenOptions::create_new` + `write_all`/`flush`/`sync_all` + `rename`, 32 retries and temp cleanup (`parsers.rs:3930-4019`); tests `parser_writer_is_atomic_and_cleans_up` (`:5395`) and `parser_temp_path_names_are_unique_and_same_directory` (`:5534`) now cover it. See §11 for the closure evidence. |
| **R-3** | Low | **Open** | Production code still has no worker threads/cancel/progress: parse, scene build, PXRD/RDF/SAED and topology run on the UI thread (`app.rs` compute/rebuild calls; no `thread::spawn`). Budgets and the new PXRD pre-check bound the worst case; measured final-binary end-to-end for a 100 k-atom structure with UI capture: ≈ 4.1 s (Revision 1: 12.1 s with XRD demo). Remaining impact is a bounded multi-second freeze on large valid inputs. Post-1.0: move compute to `std::thread` jobs with `AtomicBool` cancel/progress. |
| **R-6** | Accepted residual | Unchanged | `eframe`/`glow`/`glutin` statically import `opengl32.dll` (`glutin_wgl_sys` `#[link(name = "opengl32")]`) and load EGL libs via `libloading` with `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (application directory included) — same app-dir DLL-planting class as C++ DL-01. No change in Round 3. Mitigation: installer to a non-user-writable directory; a single reviewed `unsafe` `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` would need explicit lead approval and a `forbid(unsafe_code)` exception (currently forbidden). |
| **R-7** | Accepted residual | Unchanged | `webbrowser v1.2.8` is linked transitively via `egui-winit`; zero call sites in our code (`open_url`/`OpenUrl`/hyperlink grep → 0). Policy: never add hyperlink widgets/`OpenUrl`. |
| **R-10** | Info / accepted | New note | Panic diagnostics: `panic.log` line includes the compile-time source location and up to 1200 chars of panic payload (local, user-scoped `%APPDATA%\crystal-for-mini`, line ≤2 KiB, file ≤64 KiB, control chars neutralised); `append_capped_line` opens the log with append+create rather than `create_new` (same-user directory). `catch_unwind` uses `AssertUnwindSafe`, so app state may be partially updated after a caught panic; the recovery banner, rate-limited toast and working close button handle it, and later panics are caught too. Accepted. |
| **R-8-rem** | Info | Remaining minor | `--screenshot <path>` creates missing parent directories for an explicit user path; fixed OS font paths (`%WINDIR%\Fonts\…`) are read in full at startup and parsed by `ttf-parser` (trusted admin-protected files). Accepted. |

**Closed since Revision 1** (status as of Revision 3): R-1, R-4, R-5, R-9, R-2 (PNG, UI screenshot, XRD CSV, settings), **R-2b (t17 — see §11)**, R-8 (smoke default path, no pre-delete). **Remaining at Revision 3**: R-3 (Low), R-6/R-7 (accepted), R-10/R-8-rem (informational).

### 10.7 Final sign-off

- **Final verdict: PASS** (post-Round 3). No blocking, High or Medium findings remain. Every Medium finding of the C++ audit (`docs/SECURITY_AUDIT.md`) stays mitigated or reduced to an accepted residual; the memory-safety, parser-limit, path-validation and sidecar guarantees from Revision 1 are intact on the final tree; the hardening added in t11–t14 closes R-1, R-4, R-5, R-9 and the targeted R-2 writers and was verified by code reading, unit/integration tests (253 passed, 1 ignored) and runtime probes on the release binary `DE71F22B…C015`. **Superseded in part by Revision 3 (§11, t18):** t17 closed R-2b; the final binary after t17 is SHA-256 `904C2641…5FAE54E3` (255 tests pass) and the remaining residuals are R-3 (Low), R-6/R-7 (accepted) and R-10/R-8-rem (informational).
- **New surfaces reviewed**: the t9 unsaved-changes guard and drag-and-drop route every document replacement through the validated loader (`load_structure_file`, 64 MiB / 100 k-site / token / symop limits, no sidecar reads); only the first dropped regular local file is accepted; the guard writes only to a native-dialog-chosen CIF via the atomic writer; capture runs bypass the guard and skip settings writes by design. No bypass, no sidecar auto-load, no new `unsafe`/network/process/script/path surface.
- **Independence**: no production code was edited in this re-review; only `docs/SECURITY_RUST_REVIEW.md` was updated. Probes ran from `%TEMP%\crystal-audit-r3-*`; test log at `target/audit-r3-cargo-test.log`.
- **Recommendations (optional, non-blocking)**: (1) R-2b — make the parser temp writer use `create_new` + `sync_all` (or reuse `export::write_bytes_atomic`); (2) R-3 — worker threads with cancel/progress post-1.0; (3) R-6 — ship via installer to a non-user-writable directory (or explicitly approve one `unsafe` FFI call, which would require relaxing `forbid(unsafe_code)`); (4) keep the no-hyperlink/`OpenUrl` policy (R-7).

---

## 11. Revision 3 — addendum: R-2b closed by t17 (task t18)

| Field | Value |
| --- | --- |
| Revision | 3 (addendum to Revision 2) |
| Date | 2026-12-17 (09:17–09:40 local window; addendum recorded after t17) |
| Scope | Record the t17 hardening of the shared parser writer, verify R-2b closure, re-scan the delta, rebuild/re-hash the final release binary, re-run key probes, and restate the final residual list |
| Code delta since Revision 2 | `crates/crystal-core/src/parsers.rs` (t17: `write_text_file` + tests; mtime 09:23:44) and the test-only `crates/crystal-core/tests/bench_kernel.rs` (ignored diagnostic benchmark; 2 ignored tests). `Cargo.toml`/`Cargo.lock`, both `Cargo.toml`s and all other production files are unchanged; no `build.rs`. `docs/OPTIMIZATION_ROUNDS.md` is documentation only. |
| Final binary | `target/release/crystal-for-mini.exe` — **8,227,840 bytes**, mtime 2026-12-17 09:25:55, **SHA-256 `904C2641B5F8947000FDFFE27767FDFE80E4E2A52C95B010B76F156A5FAE54E3`** (rebuilt with `cargo build --release` because the parser change altered the binary; hash re-checked after the probe run and unchanged) |
| **Final verdict** | **PASS (final, Revision 3)** — 0 blocking / 0 High / 0 Medium. **R-2b CLOSED.** Remaining: **R-3 (Low, open)**, **R-6/R-7 (accepted residuals)**, **R-8-rem/R-10 (informational)**. No new `unsafe` / network / process / DLL / script / path surface. |

### 11.1 What t17 changed (verified by reading the current file)

`crates/crystal-core/src/parsers.rs`:
- `PARSER_TEMP_COUNTER: AtomicUsize` (:3930-3932) and `PARSER_TEMP_ATTEMPTS: u32 = 32` (:3934-3935).
- `parser_temp_path_for(path, counter, nanos)` (:3937-3954): same-directory temp name `.<name>.tmp-<pid>-<ns>-<counter>`, built with `OsString` so non-UTF-8 destination names are preserved byte-for-byte; `parent` falls back to `.`; empty/missing file name falls back to `output`.
- `write_text_file(path, text)` (:3956-4019), now implementing the full atomic protocol:
  - empty path rejected (:3974-3976);
  - fresh temp reserved with `OpenOptions::new().write(true).create_new(true).open(&temp)` (:3986-3989) — `create_new` refuses to follow an existing file or symlink; collisions (`AlreadyExists`) advance the counter, up to 32 attempts (:3983-3998);
  - `write_all` → `flush` → `sync_all`, then handle closed (:4005-4009); on failure the temp is removed and `Err("could not write the file: …")` returned (:4010-4013);
  - `std::fs::rename(&temp, path)` (:4014); on failure the temp is removed and an error returned (:4015-4016);
  - no `unwrap`/`expect`/`panic` in the helper; missing parent directories are **not** created — a missing parent fails before anything is written (:3971-3972, contract preserved); on any failure a pre-existing destination is left exactly as it was.
- All four structure writers route through this helper: `save_structure_to_cif` (:4329 → :4506), `save_structure_to_xyz` (:4510 → :4569), `save_structure_to_poscar` (:4573 → :4686), `save_structure_to_pdb` (:4690 → :4761). `read_text_file` (:4025+) is unchanged (64 MiB cap, `take(cap+1)`).
- Imports added for the helper: `std::ffi::{OsStr, OsString}` (:28), `std::io::Write` (:29), `std::time::{SystemTime, UNIX_EPOCH}` (:32).

This is exactly the change requested by R-2b in §10.6: `create_new` temp, `sync_all`, unique unpredictable name (pid + nanoseconds + counter), no leftover temp files, target untouched on failure.

### 11.2 R-2b closure verification

| Check | Result |
| --- | --- |
| Code | `parsers.rs:3930-4019` as described in §11.1; four writers call it (`:4506,4569,4686,4761`). No other file-writing code in the parser module. |
| New test `parser_writer_is_atomic_and_cleans_up` (`parsers.rs:5395-5531`) | Passes. Covers: (1) first export creates the destination and leaves no temp file (`:5416-5421`); (2) overwrite replaces content atomically, reload yields the new title/space group/8 atoms (`:5423-5436`); (3) XYZ/POSCAR/PDB writers share the helper, create + overwrite + reload, no `.tmp-` leftovers (`:5438-5468`); (4) destination is a directory → `Err`, directory untouched, temp removed (`:5470-5481`); (5) missing parent → clean error before anything is written, no directory created (`:5483-5492`); (6) Windows read-only existing target → `Err` and the old bytes survive (`:5494-5520`); (7) final destination byte-identical after all failed attempts, no temp files anywhere (`:5522-5529`). |
| New test `parser_temp_path_names_are_unique_and_same_directory` (`parsers.rs:5534-5555`) | Passes. Unique names for different counters; temp lives in the destination's parent; name starts with `.report.cif.tmp-`, contains `-<pid>-`, ends `-42-1`; bare file name resolves to `.`. |
| Existing tests | `export_functions_fail_gracefully_on_bad_paths` (`tests/security_hardening.rs:898` — writing into a directory / missing parents / CSV failures) still passes; full workspace suite green (below). |
| Tests run | `parser_writer_is_atomic_and_cleans_up ... ok`, `parser_temp_path_names_are_unique_and_same_directory ... ok` (log `target/audit-r3-t18-cargo-test.log`). |
| Residual | None for R-2b. The temp writer now matches the other atomic writers (`export.rs`, `settings.rs`, `analysis.rs`); the only remaining difference is that `write_text_file` does not create missing parent directories (intentional previous contract, and the GUI save dialogs pick existing folders). |

### 11.3 Re-scan of the t17 delta

- `unsafe`: 0 code occurrences; both crate roots still `#![forbid(unsafe_code)]` (`crystal-core/src/lib.rs:1`, `crystal-mini/src/main.rs:1`); the new test file `tests/bench_kernel.rs` contains no `unsafe` (diagnostic benchmark only, `#[ignore]`d).
- Process / network / DLL / URL / hyperlink: 0 in production code (unchanged from §10.4). No new dependencies (`Cargo.toml`/`Cargo.lock` untouched), no `build.rs`.
- File I/O: the only new operations are `OpenOptions::create_new` temp creation, `write_all`/`flush`/`sync_all`, `rename` and `remove_file` on the temp file inside `parsers.rs:3973-4019`; destination paths remain explicit caller paths. No new path derivation, no environment-variable use, no sidecar reads.
- Parser hardening constants and the loader are unchanged (64 MiB cap, `MAX_PARSE_SITES` 100 000, CIF token/loop/block caps, `MAX_SYMOPS` 2048, one fallback, no implicit sidecars) — same values as §10.1.

### 11.4 Tests, build and final binary

| Check | Result |
| --- | --- |
| `cargo test --workspace` | exit 0 — **255 passed, 0 failed, 3 ignored**: core lib **95** (93 + the 2 new t17 tests); `bench_kernel` 0 passed / 2 ignored (diagnostic benchmark); parity_analysis 9; parity_chemistry 8; parity_kernel 4; parity_library 4 (+1 ignored); parity_parsers 16; parity_spacegroup 5; parity_topology_scene 9; `security_hardening` 20; crystal-mini unit **79**; CLI integration **6**; doc-tests 0. Log: `target/audit-r3-t18-cargo-test.log`. |
| `cargo build --release` | exit 0 (rebuilt because `parsers.rs` changed; ~2.8 s). Final binary: 8,227,840 bytes, mtime 2026-12-17 09:25:55, SHA-256 `904C2641B5F8947000FDFFE27767FDFE80E4E2A52C95B010B76F156A5FAE54E3`. |
| Hash stability | Re-computed after the probe run — identical (`904C2641…5FAE54E3`). |

### 11.5 Probes re-run on the rebuilt final binary

Run from a fresh scratch directory (`%TEMP%\crystal-audit-t18-*`), adversarial inputs from the existing corpus:

| Probe | Result |
| --- | --- |
| `--version` | `crystal for mini 1.0.0`, exit 0 |
| `--bogus-flag` | exit 2 |
| `--screenshot ok.png --size 800x600` | exit 0 in 0.09 s; PNG 800×600, **233,517 bytes** — byte-identical size to Revision 2 (deterministic output unaffected by the parser change) |
| `--screenshot big.png --size 8192x8192` | exit 1, clean pixel-budget error, **no file created** |
| 65 MiB sparse file (`--diagnose`) | exit 1 in 0.08 s, `the file exceeds the maximum supported size (64 MiB)` |
| symop bomb (3000 distinct operations) | exit 0 in 0.09 s, `Symmetry ops: 2048`, `Atoms: 399`, truncation warning |
| CIF token bomb (6 MB / 3 M tokens) | exit 1 in 0.32 s, clean parse error |
| halite + garbage sibling `.clnet` | exit 0, `Result: OK`, sidecar ignored |
| 100 k-atom / 68 Å CIF (`--diagnose`) | exit 0 in 0.65 s, `Result: OK` |
| `--smoke-test` with redirected `APPDATA` | exit 0, `SMOKE OK`; capture written to `%TEMP%\crystal-for-mini-smoke.png`; **0 new files in the CWD** |

Full CLI/atomic-export/settings probe results from §10.5 remain valid: the only production change is the parser writer, and the new unit tests cover its failure/success paths (the corpus probes exercise the same reader/loader/CLI code as before).

### 11.6 Final residual list (Revision 3)

| Ref | Severity | Status | Summary |
| --- | --- | --- | --- |
| **R-3** | Low | **Open** (only open Low item) | Heavy compute (parse, scene build, PXRD/RDF/SAED, topology) still runs single-threaded on the UI thread; no cancel/progress. Budgets and the PXRD per-slice pre-check bound the worst case (100 k-atom / 68 Å structure: ≈ 4.1 s end-to-end with UI capture; XRD delta ≈ 0.1–0.2 s). Impact is a bounded multi-second UI freeze on large valid inputs, not a crash/escape. Post-1.0: move to `std::thread` jobs with `AtomicBool` cancel/progress. |
| **R-6** | Accepted residual | Unchanged | `eframe`/`glow`/`glutin` statically import `opengl32.dll` (`glutin_wgl_sys` `#[link(name = "opengl32")]`) and load EGL libraries via `libloading` with `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (application directory included) — same app-dir DLL-planting class as C++ DL-01. No change in t17. Mitigation: ship via installer to a non-user-writable directory; a single `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` call would require `unsafe`, which is now forbidden at both crate roots and needs explicit lead approval to relax. |
| **R-7** | Accepted residual | Unchanged | `webbrowser v1.2.8` linked transitively via `egui-winit`; zero call sites in our code (`open_url`/`OpenUrl`/hyperlink grep → 0). Policy: never add hyperlink widgets/`OpenUrl`. |
| **R-10** | Info / accepted | Unchanged | Panic log line contains compile-time source location and ≤1200 chars of panic payload (user-scoped `%APPDATA%\crystal-for-mini\panic.log`, line ≤2 KiB, file ≤64 KiB, control chars neutralised, append-open in a same-user directory); `AssertUnwindSafe` containment may leave partially-updated app state after a caught panic, handled by the recovery banner, rate-limited toast and working close button. |
| **R-8-rem** | Info | Remaining minor | `--screenshot <path>` creates missing parent directories for an explicit user path; fixed OS font paths (`%WINDIR%\Fonts\…`) are read in full at startup and parsed by `ttf-parser` (trusted, admin-protected files). |

**Closed (cumulative)**: R-1, R-2 (PNG, UI screenshot, XRD CSV, settings), **R-2b (t17)**, R-4, R-5, R-8, R-9.

### 11.7 Final sign-off (Revision 3)

- **Final verdict: PASS (final, Revision 3).** Zero blocking, High or Medium findings. One Low item remains open (R-3, single-threaded UI compute, bounded); R-6/R-7 are accepted platform/dependency residuals; R-10 and R-8-rem are informational. R-2b is **closed** by t17, verified by code reading (`parsers.rs:3930-4019`), the two new unit tests (`:5395`, `:5534`), the full workspace suite (255 passed, 0 failed, 3 ignored) and probes on the rebuilt final binary (`904C2641…5FAE54E3`).
- **Scope**: only `docs/SECURITY_RUST_REVIEW.md` was edited in this addendum; no production code was changed. Probe files live under `%TEMP%\crystal-audit-t18-*`; test log at `target/audit-r3-t18-cargo-test.log`.
- **Recommendations (optional, non-blocking)**: R-3 worker threads with cancel/progress post-1.0; R-6 installer to a non-user-writable directory (or an explicitly approved `unsafe` `SetDefaultDllDirectories` exception); keep the no-hyperlink/`OpenUrl` policy (R-7). No further code changes are required for the v1.0.0 security sign-off.
