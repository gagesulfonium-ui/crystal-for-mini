# Security Audit — crystal++ 1.7.0 (original C++ implementation)

| Field | Value |
| --- | --- |
| Audit ID | SEC-AUDIT-CRYSTALPP-1.7.0 |
| Target | `source/crystalpp-1.7.0/` (crystal++ 1.7.0, Windows x64, MSVC 2022 / C++20) |
| Date | 2026-12-17 |
| Auditor | security-auditor (AgentTeams member, `crystal-mini-rewrite`) |
| Method | Static, read-only source review + pattern scans. No binary was executed, no network was used, and the C++ tree was not modified. |
| Scope | `src/**` (entry point, core parsers/symmetry/analysis/topology/bonding/scene, platform layer, OpenGL/UI layer), `CMakeLists.txt`, `resources/app.manifest`, `assets/shaders` as data. |
| Out of scope | `build/**` (generated binaries/objects), `library/**` + `examples/**` data provenance (263 CIFs / 263 index rows are treated as untrusted *content* at runtime), `tests/**`, `tools/**` build scripts (noted only), GPU vendor drivers, third-party OS codecs (GDI+/WIC/DbgHelp) internals. |
| Companion document | `docs/SECURITY_RUST_REVIEW.md` (written after the Rust implementation lands; verifies that the mitigations below are real). |
| Revision | 2 (2026-12-17): corrected the bundled CIF count (255 → 263 CIFs / 263 index rows); added *mitigation status* notes under FS-01 and PF-01 reflecting the Rust implementation already in progress. Severity ratings describe the C++ original and are unchanged. |

## 1. Executive summary

crystal++ 1.7.0 is a native Win32/OpenGL desktop program that consumes untrusted structural files (CIF, XYZ, VESTA, POSCAR, PDB) plus a private `.clnet` topology exchange format. The kernel is written in defensively-styled modern C++ (`std::vector`/`std::string`, `std::filesystem`, `std::atomic`, checked bounds in almost every inner loop, `std::isfinite` gates on parsed numbers, explicit caps on expanded atoms/bonds, limited recursion depth in the symmetry expression parser). **No directly exploitable memory-corruption primitive was found in the parsing kernel.** The real weaknesses are:

1. **Unbounded resource consumption in two parser subsystems** (CIF tokenization/loop storage and symmetry-operation de-duplication) that bypass or ignore the intended `maxSites` / 512 MB guards and can turn a malicious structure file into an out-of-memory abort or a UI hang.
2. **A cross-cutting memory-safety bug in the text renderer / UI wrapper**: the glyph atlas can reset (and clear the glyph map) while `UiRenderer::WrapText` still holds a pointer into it, producing a dangling-pointer read. The trigger — many distinct Unicode code points in file-derived metadata — is attacker-influenceable through a crafted structure file.
3. **Path handling without validation** in two places where names come from a file/script rather than a file dialog: the library index (`library/index.tsv`) and the `--script` automation output names. `std::filesystem::operator/` with an absolute or `..` component escapes the intended base directory.
4. **Bare-name DLL loading** (`LoadLibraryA("opengl32.dll")`) and a **non-async-signal-safe crash handler** (heap allocation + DbgHelp under a fatal exception filter) — classic hardening findings, neither directly reachable from file content.

Severity distribution (44 findings): **Critical 0 · High 0 · Medium 11 · Low 21 · Info 12**.
No `Critical`/`High` finding means: nothing in the C++ original is a clean, remotely-triggerable code-execution bug. The Medium findings are availability problems (DoS/resource exhaustion), two path-handling escapes, one memory-safety defect reachable through crafted file metadata, the auto-loaded sidecar, the bare-name DLL load, the unsafe crash handler, and one hardening gap (unbounded metadata rendering). All must be explicitly closed in the Rust rewrite; "safe Rust" removes the memory-corruption class but **not** the resource-exhaustion, path, sidecar and diagnostics classes.

### Severity definitions

| Severity | Meaning |
| --- | --- |
| Critical | Remotely reachable memory corruption with plausible control-flow hijack. |
| High | Reachable memory corruption with limited impact, arbitrary file write, privilege boundary crossing. |
| Medium | Reachable denial of service (crash/hang/OOM), path-directory escape, information disclosure, or a memory-safety defect whose reachability depends on rare state. |
| Low | Requires unusual local state/preconditions, defense-in-depth gap, or minor correctness with security relevance. |
| Info | Positive control, non-issue, or build/hardening observation. |

## 2. Threat model

- **Assets**: the user's machine (process integrity), local files readable/writable by the user, the integrity of crystallographic output (results shown/exported), availability of the desktop session (UI thread).
- **Attacker-controlled inputs**:
  - structure files opened by the user (download, e-mail attachment, shared folder) and files passed on the command line (`--scene`, `--screenshot`, positional file);
  - a `.clnet` file sitting next to an opened structure (loaded *automatically*, see PF-01);
  - the `library/index.tsv` and file names there (trusted install data normally, but the parser must not rely on that, see FS-01);
  - a QA automation script passed with `--script` (local tool, but arbitrary file names come from it, see FS-02);
  - metadata strings inside structure files (titles, labels, notes) that flow into the UI text stack (see UI-01, MS-01).
- **Trusted / out of scope**: the installed binaries and data next to them (an attacker who can write the install directory can replace `CrystalPP.exe`), GPU driver, OS DLLs, the local user's own choices in file dialogs.
- **Not a network application**: no sockets, no URLs, no update mechanism; confirmed by review (no `WinHTTP`, `WinINet`, `ws2_32`, `curl`, `http` references).

## 3. Findings summary

| ID | Severity | Category | Title | Key evidence |
| --- | --- | --- | --- | --- |
| MS-01 | Medium | Memory safety | Dangling `Glyph*` when the glyph atlas resets inside `WrapText` | `TextRenderer.cpp:162-169`, `UiRenderer.cpp:460-477` |
| MS-02 | Low | Memory safety | PNG encoder trusts caller buffer dimensions | `Png.cpp:82-96,101-124` |
| MS-03 | Low | Memory safety | Unaligned `int*` writes for CPUID brand string (UB) | `HardwareCaps.cpp:59-62` |
| MS-04 | Low | Memory safety | OpenGL entry table only validates 3 of ~80 pointers | `GL.cpp:178-179`, `Renderer.cpp:173-280` |
| MS-05 | Info | Memory safety | `SaveDebugAtlas` bounded, no callers | `TextRenderer.cpp:331-372` |
| IN-01 | Medium | Resource | CIF tokenizer/loop memory amplification; `sites.reserve(rows)` before `maxSites` check | `CifParser.cpp:166-170,202-337,696-697,994,999` |
| IN-02 | Medium | Resource | O(n²) symmetry-op de-duplication with no cap on op count | `CifParser.cpp:556-583,954-961,975-982`; `VestaParser.cpp:338-345` |
| IN-03 | Medium | Resource | PXRD work is O(reflections × atoms); 200k×400k upper bound | `CrystalAnalysis.cpp:264-270,294-319` |
| IN-04 | Low | Integer/CLI | Unvalidated `--frames`/`--capture-delay`; `--size` up to 16384² → 1 GiB vectors, uncaught `bad_alloc` | `main.cpp:143-148,241-243`; `App.cpp:87,101-103`; `RendererPasses.cpp:1010` |
| IN-05 | Low | Integer | `ParseIntToken` narrows `long`→`int` without range check | `VestaParser.cpp:120-130` |
| IN-06 | Low | Resource | PDB expansion ignores `maxSites` after symmetry (up to 400k atoms) | `PdbParser.cpp:264`; `Structure.cpp:29` |
| IN-07 | Low | Integer | `UpdateTopologyNetwork` reserve uses `int` product and unclamped automation supercell | `App.cpp:1329`; `AppAutomation.cpp:666-670` |
| IN-08 | Medium | Resource | 512 MB text cap + up to 6 full parser retries per file; whole-text copies per format | `ParsersCommon.cpp:451,456,469,591-601`; `XyzParser.cpp:71-92`; `VestaParser.cpp:76-97` |
| IN-09 | Low | Resource | CIF numeric token rebuilt into a second string (extra copy of huge token) | `Text.cpp:182-196` |
| PF-01 | Medium | Parsing | `.clnet` sidecar auto-loaded without consent; crafted table feeds 2M edges / ±10000 shifts to topology | `App.cpp:1243-1249`; `Topology.cpp:267-333` |
| PF-02 | Low | Parsing | Format fallback retries the same text up to 6 times (CPU) | `ParsersCommon.cpp:574-601` |
| PF-03 | Info | Parsing | Numeric non-finite gates, recursion depth guard, safe UTF-8/UTF-16, bounds-checked `.clnet` — positive controls | `Text.cpp:57-110,133-203`; `Symmetry.cpp:153,237-246`; `ParsersCommon.cpp:480-520`; `Topology.cpp:291-324` |
| FS-01 | Medium | Path | Library index file names used unsanitized: absolute/`..` entries escape the library directory | `AppLibrary.cpp:45-82,66-73` |
| FS-02 | Medium | Path | Automation script controls output/read paths; escapes `--script-out`; `savecif/savexyz/scene` arbitrary paths | `AppAutomation.cpp:560-566,661-687,864-868,974-978` |
| FS-03 | Low | Path/FS | Non-atomic truncating writes; no reparse-point/symlink policy; no temp+rename | `ParsersCommon.cpp:352-370`; `PoscarParser.cpp:422-438`; `PdbParser.cpp:321-337`; `CrystalAnalysis.cpp:490-523`; `App.cpp:1419-1425` |
| FS-04 | Low | Path/FS | Fixed-name logs/crash/bench/default output written beside the EXE; silently fail in Program Files; append to pre-existing path | `main.cpp:27-30`; `App.cpp:148,210,216,780`; `App.cpp:291-296` |
| FS-05 | Info | Path/FS | File dialogs constrain to filesystem + must-exist; no env/temp usage | `Win32.cpp:56-127` |
| FS-06 | Low | Path/FS | `ReadTextFileUtf8` has no size cap and no callers (latent trap) | `Win32.cpp:219-232` |
| DL-01 | Medium | DLL | `LoadLibraryA("opengl32.dll")` by bare name + static import — app-dir DLL hijack if the install dir is writable | `GL.cpp:19`; `CMakeLists.txt:74` |
| DL-02 | Info | DLL | `GetProcAddress(GetModuleHandleW(L"user32.dll"))` — already-loaded system module, safe pattern | `Window.cpp:74-77,103-105` |
| DL-03 | Low | Native | GDI+, WIC, DbgHelp, MSVC CRT, `shell32` COM dialogs widen the native attack surface (font/image/PDB parsing in-process) | `main.cpp:264-278`; `TextRenderer.cpp:113-153`; `Png.cpp:126-146`; `Win32.cpp:56-127` |
| DL-04 | Low | Build | Compile/link hardening gaps (`/W3`, no `/guard:cf`, no `/Qspectre`, `_CRT_SECURE_NO_WARNINGS`); build scripts run PowerShell with `-ExecutionPolicy Bypass` | `CMakeLists.txt:34,58,64-71,104` |
| PR-01 | Low | Process | `ShellExecuteW("open", libraryDir)` spawns the shell (violates the rewrite's "no process spawning" rule) | `AppPanels.cpp:2310` |
| PR-02 | Info | Process | No `CreateProcess`/`system`/`popen` at runtime | pattern scan: 0 hits |
| DG-01 | Medium | Diagnostics | Crash handler does heap allocation + DbgHelp under an unhandled-exception filter → deadlock/recurse/unreliable | `main.cpp:24-83,153` |
| DG-02 | Low | Diagnostics | Crash log leaks module offsets, symbol names and PDB source paths into a fixed append-only file next to the EXE | `main.cpp:27-30,41-79` |
| DG-03 | Info | Diagnostics | GL debug callback bounded (`_snprintf_s(..., _TRUNCATE)`) | `GL.cpp:57-67` |
| TH-01 | Info | Threading | Pool/pipeline synchronization reviewed — no data race found | `AsyncJobs.cpp:17-96,125-184,223-237` |
| TH-02 | Info | Threading | Scene builder worker writes are disjoint; immutable bucket reads; atomic cancel/progress | `SceneBuilder.cpp:159-229,581-600` |
| TH-03 | Info | Threading | PXRD workers own per-thread buckets, joined before merge | `CrystalAnalysis.cpp:354-384` |
| TH-04 | Low | Threading | Synchronous heavy work on the UI thread (`.clnet` parse, topology, XRD for large cells) with no cancel for XRD/topology | `App.cpp:1243-1281,1506-1518`; `CrystalAnalysis.cpp:342-352` |
| UI-01 | Medium | UI | File-derived metadata strings are measured/rasterized unbounded every frame (layout cost + atlas churn; feeds MS-01) | `AppChrome.cpp:1220-1273`; `UiRenderer.cpp:382-424,442-481`; `TextRenderer.cpp:194-279` |
| UI-02 | Low | UI | Non-BMP input broken: `WM_CHAR` gives UTF-16 units, `TextField` encodes each `wchar_t` as a scalar → `?` | `Window.cpp:364-368`; `UiKit.cpp:674-700`; `Text.cpp:585` |
| UI-03 | Low | UI | Clipboard copy size arithmetic unchecked; paste helper bounded and currently unused | `Win32.cpp:129-165` |
| UI-04 | Info | UI | `WndProc` user-data lifetime and `WM_DROPFILES` path handling are bounds-checked | `Window.cpp:272-282,445-461` |
| UI-05 | Info | UI | Atlas reset discards all glyph cells mid-frame; cached UVs in already-emitted vertices point at overwritten cells (cosmetic) | `TextRenderer.cpp:162-169` |
| IM-01 | Low | Image | PNG export: fixed-name write via WIC stream (truncates), 32-bit size caps, buffer contract unchecked (see MS-02) | `Png.cpp:56-79,101-148` |
| IM-02 | Low | Image | `--screenshot --shot-ui` allocates `W*H*4` up to 1 GiB before any failure check | `App.cpp:87`; `main.cpp:143-148` |
| IM-03 | Info | Image | UI-independent software PNG path does not exist in the original; deterministic export is a new Rust requirement | `RendererPasses.cpp:976-1026` |

---

## 4. Detailed findings

### 4.1 Memory safety

#### MS-01 — Medium — Dangling `Glyph*` when the glyph atlas resets inside `WrapText`

**Evidence.**
- `src/gfx/TextRenderer.cpp:155-175` — `AllocateCell` resets the atlas when it runs out of space: it clears `glyphs_` (line 165) and reallocates from `(0,0)`.
- `src/gfx/TextRenderer.cpp:287-298` — `GetGlyph` returns a raw `const Glyph*` into the `std::unordered_map` `glyphs_`.
- `src/gfx/UiRenderer.cpp:460-477` — `WrapText` caches `const Glyph* glyph = text_->GetGlyph(...)` (line 460), then, when a line break is needed, calls `text_->Measure(line, ...)` (line 473). `Measure` iterates `GetGlyph` for every character of `line`; any character whose glyph was dropped by an atlas reset is re-rasterized, which can reset the atlas again and clear the map, freeing the node that `glyph` points to. Line 477 then reads `glyph->advance` from freed memory (and line 462 already read it before the `Measure`, which is fine).

**Preconditions / attacker influence.** `AllocateCell` resets after the atlas (fixed capacity) fills with distinct glyph cells. A structure file can carry a title / chemical name / site label / note with tens of thousands of distinct Unicode code points (e.g. 3-byte UTF-8 each, 300 KB for 100k glyphs). `UiRenderer::TextRect` measures the **entire** string before applying ellipsis (`UiRenderer.cpp:387`), and `TextWrapped` / `WrapText` runs on panel text, so the glyph cache is filled from file metadata. The text renderer also calls `glyphs_.clear()` on every reset, so this is reachable without any unusual user action beyond opening a crafted file and having its metadata displayed in a wrapped/measured context. The UI is the only thread touching text state (see TH-01), so this is not a data race; it is a use-after-free read.

**Impact.** Read of freed heap node (garbage advance; in the worst case an access-violation crash, which on this program enters the crash handler of DG-01). No attacker-controlled write was identified, so this is not rated High; but it is genuine memory unsafety reachable from untrusted content, and the fix in Rust must not merely hide it.

**Rust mitigation (must be verified in SECURITY_RUST_REVIEW.md).**
- The rewrite has no GDI+ glyph atlas and no cached raw glyph pointers: UI text is laid out by `egui` (epaint) with its own texture atlas and `Galley` layout, where layout returns owned `Rect`/`Vec<Shape>` data and never exposes a pointer into a cache across mutation. `viewport-render` must not implement a custom glyph cache that hands out borrowed glyph descriptors while inserting.
- File-derived strings must be clamped **at parse time** (see UI-01) so an untrusted file cannot force millions of distinct glyphs into any layout pass.
- Test to add in QA: feed a CIF whose `_chemical_name_common` / `_pump` labels contain 100k distinct code points; assert parsing succeeds (or is clamped), the app renders and no panic/abort occurs, and the displayed metadata is truncated to the clamp.

#### MS-02 — Low — PNG encoder trusts caller buffer dimensions

**Evidence.** `src/platform/Png.cpp:82-97` (`WritePngToStream` reads `rgbaTopDown[i]` for `width*height*4` without a length), `Png.cpp:101-124` (`SavePng` reads rows from `rgbaBottomUp`), `Png.cpp:150-198` (`EncodePng`).
All current callers do pass matching buffers — `src/app/App.cpp:87-92`, `App.cpp:1648-1654` (`width_*height_*4`), `src/gfx/RendererPasses.cpp:1010-1023` (`pixelCount*4`) — so there is no live bug. The API is still an unchecked raw-pointer + signed-dimension contract (`int width/height`, `uint64_t` product cap `0x7FFFFFFF`).

**Rust mitigation.** `viewport-render`'s `save_png` / `render_rgba` return and consume `image::RgbaImage` (length is part of the value); dimensions come from `u32` and are checked against a hard pixel budget before allocation; use `image::codecs::png::PngEncoder` (pure Rust, no WIC). No raw pointers exist in the API. Review check: PNG export at 1×/2× with CLI `--size` extremes fails gracefully with an error, not a panic/OOM; `cargo test` covers zero/empty/odd dimensions.

#### MS-03 — Low — Unaligned `int*` writes for the CPUID brand string (UB)

**Evidence.** `src/core/HardwareCaps.cpp:59-62`: `char brand[49]` is filled by `__cpuid(reinterpret_cast<int*>(brand + 0/16/32), ...)`. `char` has alignment 1; converting `brand+0/16/32` to `int*` is only valid if the implementation's `__cpuid` intrinsic accepts unaligned storage; strictly the cast is undefined behaviour in C++ (x86 tolerates it, and the MSVC intrinsic happens to be safe in practice). Also `info.hasFma` is set from the FMA CPUID bit gated on OS YMM support — correct — and `_xgetbv` is only called after the `OSXSAVE`/`AVX` CPUID bits (line 40-44), which avoids the classic illegal-instruction crash.
**Impact.** Potential UB under sanitizers/other compilers; not attacker controlled.
**Rust mitigation.** The Rust core does not probe CPUID at all (portable scalar math; optional `std::is_x86_feature_detected!`/`std::arch` only if a later optimization round needs it, behind safe wrappers, never fed by input). No `unsafe` in the workspace per DESIGN.md.
**Verification.** Workspace grep for `unsafe`, `core::arch`, `std::arch`, `asm!` returns nothing (or only an approved, justified exception).

#### MS-04 — Low — OpenGL entry-point table only validates 3 of ~80 pointers

**Evidence.** `src/gfx/GL.cpp:178-179` requires only `GenBuffers`, `CreateProgram`, `GenVertexArrays`; the renderer and GL wrapper call many others unconditionally (e.g. `BufferStorage`, `MapBufferRange`, `FenceSync`, `ClientWaitSync`, `DrawArraysInstanced`, `TexStorage2D`, `BlitFramebuffer`, `DebugMessageCallback` — `src/gfx/GL.cpp:72-168`, `src/gfx/Renderer.cpp:160-280`). `LoadProc` (GL.cpp:17-28) silently stores null for anything the driver does not export (after filtering sentinel values 1/2/3/-1). On a driver that passes the 3-entry check but lacks a later entry, a null function pointer is called (`Renderer.cpp` calls e.g. `gl::api.FenceSync(...)` when timer queries are "supported" by the narrower check at GL.cpp:172-176). That is a crash, not an exploit; the trigger is a non-conforming driver rather than input.
**Rust mitigation.** The rewrite uses `eframe`/`egui` + `glow` through their safe abstractions and paints the 3D viewport on the CPU through `egui::Painter`; no hand-written GL dispatch table and no `unsafe` loader. `viewport-render` uses the `image` crate for offscreen output.
**Verification.** No `opengl32`, `wgl*`, `LoadLibrary*`, or raw fn-pointer tables in the workspace; only the dependency graph `eframe/egui/glow/image/rfd/serde/serde_json/include_dir`.

#### MS-05 — Info — `SaveDebugAtlas` is bounded and unreferenced

`src/gfx/TextRenderer.cpp:331-372` clamps to `kAtlasSize`, sizes the row buffer with an `int` which cannot overflow at atlas size, and writes a fixed 54-byte header. No caller exists in the tree. Not a finding; listed for completeness because it is the only manual file-format writer besides the PNG path.

### 4.2 Integer handling and resource exhaustion

#### IN-01 — Medium — CIF tokenizer/loop memory amplification; `reserve(rows)` runs before the `maxSites` cap

**Evidence.**
- `src/core/CifParser.cpp:166-170` — each `Token` owns a `std::string` (≈ 40+ bytes object plus its heap text: 1 char per token is still ≥ 32 bytes of allocator overhead per token).
- `CifParser.cpp:202-337,696-697` — `TokenizeCif` turns the whole document into `std::vector<Token>` before any limit is applied. A 512 MB file of single-character whitespace-separated tokens (the reader's `ReadTextFile` cap, `ParsersCommon.cpp:451`) produces hundreds of millions of tokens → tens of GB of allocations.
- `CifParser.cpp:704-811` — `blocks`, per-loop `headers` and `values` have no count caps; `loop.values` stores every value as an owned string.
- `CifParser.cpp:989-1004` — `const size_t rows = atomLoop->RowCount(); out.sites.reserve(rows);` (line 994) happens **before** the `options.maxSites` test inside the loop (line 999). `AtomSite` is ~190 bytes (two `DVec3``, five strings, flags), so a loop with headers=1 and, say, 60M value tokens makes `rows`=60M and reserves ~11 GB before the cap can reject the excess. The cap `out.sites.size() >= options.maxSites` is only checked per accepted site.

**Impact.** Opening a crafted `.cif` aborts the process (uncaught `bad_alloc` / Windows low-memory failure) before the intended "truncate to 100k sites" behavior. The 512 MB read cap does not bound the *amplification* factor (~2–20× depending on token length and per-token allocation overhead; worst case with short tokens and vector growth is far higher than 2×).
**Rust mitigation (explicit, not just "safe Rust").**
- `read_text_file` (crystal-core `parsers.rs`) must cap at **64 MiB** (DESIGN.md line 71-72), read with `File::metadata()` + `Read::take(cap+1)` so a growing/pipe file cannot exceed the cap, and never allocate from a `len()` taken from an untrusted file header.
- The CIF tokenizer must be streaming or explicitly bounded: cap total token count (e.g. `MAX_TOKENS = 4_000_000`), cap loop header count, cap `loop.values` (e.g. `MAX_LOOP_VALUES`), cap block count, and cap each token's length (e.g. 64 KiB; longer values are skipped/truncated with a warning). Reject or truncate the block with a structured `ParseError`/warning — never `reserve(untrusted_count)`.
- `ParseOptions.max_sites` (default 100_000, hard cap 100_000) must be enforced **before** growing `sites`/`atoms`: compute `rows.min(max_sites)` for reserves, and stop appending once reached (`truncated = true` + warning), matching C++ semantics.
- Symmetry-generated expansion must have a hard budget as well (C++ uses `kMaxExpandedAtoms = 400_000`, `Structure.cpp:29`; Rust must keep an equivalent constant and never allocate `sites*ops`).
- Review test: a CIF consisting of millions of 1-byte tokens must fail fast with a bounded-memory error (assert peak RSS or an allocation-counter/`Vec` length cap in a unit test); a CIF with 10M loop rows and `max_sites=100` must reserve only `min(rows, max_sites)` and return `truncated=true`.

#### IN-02 — Medium — O(n²) symmetry-operation de-duplication with no cap on the operation count

**Evidence.**
- `src/core/CifParser.cpp:556-583` (`ReadSymmetryFromLoop`): for each row, a linear scan over `out` with `SameOperation`; an inner loop column is then re-de-duplicated into `explicitOps` at `CifParser.cpp:949-964` (another O(n²)) and item-form ops at `975-982` (another O(n²)).
- `src/core/VestaParser.cpp:298-351`: every valid `SYMOP` row is linearly scanned against all previous operations at lines 338-345.
- `src/core/Symmetry.cpp:591-647`: a valid op only needs a unimodular integer rotation (entries |r|≤8) and a translation; `NormalizeTranslation` snaps near-rational values but keeps arbitrary doubles, so an attacker can emit millions of *distinct* valid operations (different translations) and defeat duplicate detection. There is no cap on the number of parsed symmetry operations anywhere.
- With e.g. 50k distinct ops, the de-dup alone is ~1.25 × 10⁹ `SameOperation` calls; 500k rows is ~10¹¹ → minutes-to-hours on the UI thread. The CIF reader also does this for **every** symmetry column in **every** loop of **every** block (`CifParser.cpp:949-964`), multiplying the cost.

**Impact.** Crafted `.cif`/`.vesta` → application hangs (unresponsive window) for an unbounded time on open. Same class as IN-01 but pure CPU, and it also blocks the message pump.
**Rust mitigation.**
- Hard cap on symmetry operations per structure (`MAX_SYMOPS`, e.g. 1024 — crystallographic groups never exceed 192 for the 230 space groups; allow a generous cap such as 2048 for unusual explicit lists, with a warning and truncation).
- Replace the O(n²) `SameOperation` scans with a hash set keyed on the rotation matrix + translation quantized to a fixed grid (e.g. multiply by 1e4, round, hash; verify candidates with the exact tolerance check) — O(n) expected. Ship a regression test with 2000 near-duplicate and distinct operations that completes in milliseconds.
- Parsing and analysis must run off the UI thread with a cancellation token; cancellation is checked between rows/blocks. (See TH-04.)

#### IN-03 — Medium — PXRD work is O(reflections × atoms), upper bound ~200k × 400k

**Evidence.** `src/core/CrystalAnalysis.cpp:181-384`. `hMax/kMax/lMax` are capped at 64 (lines 210-212), so the grid is at most ~2.1M reflections; `params.maxReflections` defaults to 200,000 (`CrystalAnalysis.h:44`) and only bounds **tested** reflections. For every accepted reflection the code loops over every species group and every atom (lines 294-319) calling `SimdAccumulatePhaseSum`. A 100k–400k-atom cell (allowed by the atom budgets) with a 200k-reflection grid does up to ~8 × 10¹⁰ phase evaluations, single-digit minutes to hours; the XRD call is synchronous on the UI thread (`App.cpp:1506-1511`) and has no cancel path. The parallel path only engages when the *grid estimate* is under `maxReflections` (lines 342, 267-270).
**Impact.** UI freeze / CPU burn triggered by "compute PXRD" on a large or crafted structure (e.g. a CIF with a 2 Å cell and many atoms placed within it; `maxReflections` doesn't prevent atom-count blow-up).
**Rust mitigation.** Introduce an explicit **work budget** (e.g. `reflections × atoms ≤ 40M`), count it before starting, and either reduce the reflection range (with a stated truncation flag) or return an error; run XRD in a worker thread with `AtomicBool` cancel and progress; keep the default `max_reflections` but enforce a *total* work cap, not just a tested count. Add a test that a 100k-atom cell returns quickly or explicitly reports truncation, without blocking the UI thread.

#### IN-04 — Low — CLI numeric validation and oversized allocations

**Evidence.** `src/main.cpp:241-243`: `--capture-delay` via `_wtof` (accepts junk → 0.0/NaN/inf; no error), `--frames` via `_wtoi` (negative/overflow → impl-defined). `App.cpp:132`: `frames = std::max(10, options.benchmarkFrames)` — `--frames 2000000000` runs two billion frames. `--size` is capped at 16384×16384 (`main.cpp:143-148`), but `App.cpp:87` then allocates `width*height*4` (≤ 1 GiB) for `--shot-ui`, and `RendererPasses.cpp:1010` allocates `pixelCount*4` (≤ 1 GiB) regardless of GPU capability; both `std::vector` allocations are uncaught → `std::bad_alloc`/abort (crash handler DG-01). `--capture-delay nan` makes the `timeSeconds_ >= due` comparison always false → window capture never fires and the app stays open (minor).
**Impact.** A local user or wrapper script passing hostile/buggy CLI arguments can hang or abort the process. CLI args are user-controlled, so Low.
**Rust mitigation.** Hand-write/`clap` the CLI parser with strict typed parsers: `--frames` clamped to a sane range (e.g. 10..=10000), `--capture-delay` finite and clamped, `--size` folded to a pixel budget (e.g. ≤ 16M pixels; reject > 8192 per side with a clear stderr error, exit non-zero). All image/benchmark buffers allocated with `try_reserve_exact` or checked against a budget and return an error rather than aborting. `--screenshot` must exit 0 only after a valid PNG is written.
**Verification.** CLI tests: `--size 16384x16384` should produce a clean error/short result, not a crash; `--frames -1`, `--frames 999999999999`, `--capture-delay nan` are rejected or clamped; `--screenshot` output decoded and re-validated.

#### IN-05 — Low — `VestaParser::ParseIntToken` narrows `long` to `int` without a range check

`src/core/VestaParser.cpp:120-130`: `strtol` saturates at `LONG_MAX/LONG_MIN`, then `static_cast<int>(v)` truncates (implementation-defined). Used for site indexes, `GROUP` numbers (range-checked afterwards at lines 447-448) and occupancy-independent indexes. No memory-safety consequence found (indexes are only used for labels); it can produce a misleading label or a weird space-group value, which is then range-filtered. `PoscarParser.cpp:42-49` does this correctly (`v < 0 || v > 1000000`).
**Rust mitigation.** `i64 -> i32` via `try_into()` or clamp; all parsed integers go through `str::parse::<i32>()`/`::<u32>()` in `parsers.rs`; out-of-range → parse warning/error.

#### IN-06 — Low — PDB symmetry expansion ignores `maxSites`

`src/core/PdbParser.cpp:243-266`: `rawAtoms` is capped at `options.maxSites` (lines 179-182) but after `ExpandStructureSymmetry` (line 264) there is no `atoms.size() > maxSites` truncation, unlike CIF (`CifParser.cpp:1256-1261`), VESTA (`VestaParser.cpp:521-526`) and XYZ (`XyzParser.cpp:304-309`). `ExpandStructureSymmetry` itself caps at 400,000 (`Structure.cpp:29`). For a PDB with ≤64 atoms and a high-symmetry space-group symbol (line 223), expansion can reach 400k atoms, 4× the documented default 100k, and then all downstream analysis/scene budgets apply to the larger number. Not unsafe, but the documented cap is not true.
**Rust mitigation.** One shared expansion routine with a single hard `MAX_ATOMS` budget (`min(max_sites, hard_cap)`) applied after expansion in every parser; `truncated` flag + warning. Test each of the five formats at the boundary.

#### IN-07 — Low — `UpdateTopologyNetwork` reserve: `int` product and unclamped automation supercell

`src/app/App.cpp:1329`: `segments.reserve(topology_->edges.size() * static_cast<size_t>(cellX * cellY * cellZ));` — `cellX*cellY*cellZ` is evaluated as signed `int` (overflow UB) before the cast; the result is then multiplied by the edge count in `size_t`. CLI (`main.cpp:198-203`) and the UI stepper (`AppPanels.cpp:803-805`) clamp each axis to 1..16, so the normal product is ≤ 4096. The automation command `supercell` (`AppAutomation.cpp:666-670`) has **no upper clamp** (`std::max(1, (int)step.x)`), so `supercell 1000000000 1 1` makes `cellX * cellY * cellZ` overflow, and, after a topology analysis with many edges, the reserve (and the inner triple loop) can allocate absurdly. The scene builder rejects the same supercell via `SceneParams::maxAtoms` (`SceneBuilder.cpp:488-502`), but the topology visualisation is computed outside that budget.
**Rust mitigation.** Supercell is a range-validated value type (`1..=8` per axis and `nx*ny*nz <= MAX_CELLS`, e.g. 4096) enforced at every entry point (CLI, UI, any scripting); use `checked_mul`/`u64` for all products before any reserve; topology overlay construction is budgeted separately or derives from the scene's cell stats.

#### IN-08 — Medium — 512 MB text cap plus up to six full parser retries and whole-text copies

**Evidence.** `src/core/ParsersCommon.cpp:433-545` accepts up to 512 MB (`kMaxTextFileBytes`, line 451), does an immediate `raw.resize(byteSize)` (line 456), then UTF-16 conversion allocates a second buffer (lines 487-518), then a line-ending normalization pass allocates a third (lines 528-543). `LoadStructureFile` (lines 549-644) then tries up to six formats in order (`order`, lines 574-601): `ParseCifText`, `ParseVestaText`, `ParsePoscarText`, `ParsePdbText`, `ParseXyzText` each split/scan the text again; XYZ (`XyzParser.cpp:71-92`) and VESTA (`VestaParser.cpp:76-97`) first copy the whole text into `vector<string> lines`. Peak residency for a 512 MB input can thus reach several GB and the CPU cost is a multiple of the file size × up to 6 formats; all of it runs synchronously inside `OpenStructure` on the UI thread (`App.cpp:852-861`).
**Impact.** A large crafted file (or simply a 400 MB text file that is not a structure) stalls or OOMs the UI. The C++ 512 MB cap is ~8× the Rust design's 64 MiB and is taken from `tellg`, so a file that grows between `tellg` and `read` is bounded (good), but the memory cost is paid up front.
**Rust mitigation.**
- `read_text_file`: hard **64 MiB** cap (DESIGN.md), read via `take(cap+1)`, fail with a clear `ParseError`; decode UTF-8 lossily (`String::from_utf8_lossy`) with BOM strip and CRLF normalization in a single pass; do not create multiple full copies.
- `load_structure_file`: sniff on at most a 64 KiB prefix and try at most the **chosen** parser plus one fallback (not all six); a format mismatch should not re-parse the full text repeatedly. If the extension is known, trust it; if the sniff is ambiguous, pick one fallback.
- Parsing runs on a worker (or at least with a per-file work budget) and reports `ParseError` to the UI; a 65 MB file must be rejected before allocation.
- Tests: 64 MiB + 1 byte rejected; 64 MiB of garbage fails fast with bounded memory; a file containing `data_` plus garbage parses/fails within a documented time.

#### IN-09 — Low — CIF numeric tokens are rebuilt into a second string

`src/core/Text.cpp:182-196`: `ParseNumberPrefix` collects all integer/frac digits into `digits`, then builds `literal` (`reserve(pos - start + 8)`), then `std::from_chars`. A single numeric token can be as long as the whole file (up to the read cap) and this duplicates it. Bounded by the input size, but it is an unnecessary 2× peak on a giant token and the `reserve` is `pos - start + 8` where `pos` can be far past the token when an exponent is followed by junk. Rust: parse slices directly, cap numeric-token length (e.g. 64 chars for real numbers; CIF numbers never need more), and reject early.

### 4.3 File parsing

#### PF-01 — Medium — `.clnet` sidecar auto-loaded without consent

**Evidence.** `src/app/App.cpp:1241-1255`: when the user clicks "Analyze periodic topology", the app derives `<structure>.clnet` from the currently opened path via `replace_extension`, opens it, and if readable uses `ReadNetEdges` instead of the inferred bonds — silently, with no consent prompt (the UI mentions it only in small print, `AppPanels.cpp:1293-1295`). `ReadNetEdges` (`src/core/Topology.cpp:267-333`) is bounds-checked (header check against atom count, site table must match element and fractional position within 1e-6, edge indices 1..count, shifts clamped to ±10000, duplicates/self-loops rejected, hard cap of 2,000,000 edges, and a 2M-entry hash set), and `AnalyzeTopology` validates edges again (`Topology.cpp:97-108`, throwing on bad endpoints) with an overflow guard on the HNF (`Topology.cpp:46-55`, `167-179`). So this is not a memory-safety bug. The concerns are: (a) content from the directory of an untrusted structure silently changes which network the user sees and exports (cross-file semantic tampering, the "sidecar" threat model); (b) the file is parsed and analyzed **synchronously on the UI thread** (`App.cpp:1243-1281`); 2M edges with large shifts drive `AnalyzeTopology`'s HNF and then `UpdateTopologyNetwork`'s `edges × supercell` loop (`App.cpp:1330-1362`), causing a long stall and large allocations (combined with IN-07); (c) `ReadNetEdges` computes `edge.length` with `structure.cell.ToCart` even if the structure is not periodic (its `toCart` is the identity in that case, so no crash — just meaningless numbers).
**Rust mitigation.** Do **not** auto-load sidecar files. Topology uses the in-memory bond table; if `.clnet` import is supported at all, it must be an explicit user action with a file dialog (a path the user chose), validated against the current structure, capped (e.g. ≤ 200k edges or ≤ 4× atom count), and analyzed off the UI thread with cancel. Export remains explicit. Tests: a `.clnet` placed next to a CIF is ignored by default (topology results match the bond table); explicit import of the bundled examples still yields 7 and 5 nets.

**Mitigation status (Rust, in progress — verify in `SECURITY_RUST_REVIEW.md`).** The captain has instructed `ui-shell` not to auto-load sidecar `.clnet` files; the review will confirm no code path derives a companion path from the opened structure's location (grep for `with_extension`/`set_extension("clnet")`/`replace_extension` in `crates/crystal-mini/src`), and that the 7-fold/5-fold demo examples still load from embedded assets and pass through the known edge tables explicitly.

#### PF-02 — Low — Format fallback re-parses the same text up to six times

`src/core/ParsersCommon.cpp:574-601`: `pushUnique` adds extension format, sniff format, then CIF, VESTA, POSCAR, PDB, XYZ (deduplicated). A file named `.cif` that fails as CIF is retried as VESTA, POSCAR, PDB, XYZ. Besides CPU (IN-08), this means a file with a misleading extension can be interpreted by a *different* format parser than the user expects (e.g. a "CIF" that is actually a POSCAR). Not a memory-security issue; a correctness/confusion issue that also makes fuzzing semantics surprising. Rust: extension-first with a single sniff fallback, and report the format actually used in the warnings/status line.

#### PF-03 — Info — Positive parsing controls (keep these properties in Rust)

- **Non-finite rejection**: every numeric reader gates on `std::isfinite` — CIF (`CifParser.cpp:105-147`), XYZ (`XyzParser.cpp:107-117`), VESTA (`VestaParser.cpp:108-118`), POSCAR (`PoscarParser.cpp:33-40`), PDB (`PdbParser.cpp:35-43`), cell setup (`Cell.cpp`). NaN/Inf coordinates cannot reach the geometry.
- **Recursion depth guard**: the symmetry-expression parser has `kMaxDepth = 64` with a `DepthGuard` (`Symmetry.cpp:153,237-246`), so `((((…x…))))` cannot overflow the stack; `ParseSymmetryOperation` checks unbounded parentheses, coefficient integrality/range, unimodularity (`Symmetry.cpp:605-643`).
- **Expression size**: `ReadSymmetryToken` joins at most 12 extra tokens per op (`CifParser.cpp:427`) and stops on control lines, so unterminated quotes cannot swallow the document indefinitely.
- **Text decoding**: strict UTF-8 decoder validates continuation/overlong/surrogate/range and consumes one byte per bad byte (`Text.cpp:57-110`); UTF-16 BOM conversion handles surrogate pairs and odd lengths safely (`ParsersCommon.cpp:482-520`); the Win32 boundary sanitizes with `Utf8ToWide` before `MultiByteToWideChar` (`Text.cpp:462-498`).
- **Structure expansion** has a hard `kMaxExpandedAtoms` cap and a typed spatial hash with wrapping (`Structure.cpp:29,64-133,182-301`); the fraction-grid index is bounded by `size = floor(1/tol) < 1e6` and `BucketOf` wraps every index.
- **Bond table** has `kMaxBonds = 2,000,000` and valence caps (`Bonding.cpp:41,530,829,1160,1183`).
- **`.clnet`** validation as summarised in PF-01.
Rust must keep each invariant and add tests for it (see §7).

### 4.4 File-system / path handling

#### FS-01 — Medium — Library index file names escape the library directory

**Evidence.** `src/app/AppLibrary.cpp:45-82`: `LoadLibraryIndex` reads `<exe>/library/index.tsv`, splits each line on tabs, takes `entry.file = Trim(parts[0])` and builds `entry.path = (libraryDirectory_ / Utf8ToWide(entry.file)).wstring();` (line 73). There is **no validation** of `entry.file`: `std::filesystem::path::operator/` replaces the base when the right operand is absolute (`C:\...`, or a rooted path), and `..\..\` segments are resolved by the OS when opening. Opening an entry calls `OpenStructure(path)` directly (lines 162-165, 209-212, 231-234), which reads up to 512 MB of any file the user can read and feeds it to five parsers. The library index comes from the install directory; an attacker who can modify it can likely replace the EXE too — so this is defense-in-depth, but the **Rust design explicitly requires `library` index parsing with safe file-name validation** (DESIGN.md line 68), because the library can be shipped, copied or extended by users and the parser should not trust it.
**Impact.** Arbitrary-file read (up to 512 MB) via UI click; unvalidated entry could also point at a UNC path (`\\server\share\...`), causing an outbound SMB request (information leak / NTLM relay precondition) when the user clicks the entry or loads the index. That network-out-of-bounds behaviour is worth closing even though the app is otherwise offline.
**Rust mitigation.** In `crystal-core/src/library.rs`: accept only a plain file name — no `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>`, `|`, no NUL/control characters, no leading/trailing dots/spaces, not `.`/`..`, not a Windows reserved device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`), length ≤ 255, must end in an allowed extension (`.cif`, `.xyz`, `.vesta`, `.vta`, `.vasp`, `.poscar`, `.contcar`, `.pdb`, `.ent`). Resolve embedded assets through `include_dir!` (compile-time embedded; no filesystem join at all for the 263 bundled entries). If a custom library directory is ever supported, canonicalize and require `starts_with(library_root)` after resolving. `library.rs` must have unit tests for `../`, `..\\`, absolute, UNC, device names, and mixed separators. The UI library list is built only from validated entries; invalid lines are skipped with a warning, not opened.

**Mitigation status (Rust, in progress — verify in `SECURITY_RUST_REVIEW.md`).** Verified in `crates/crystal-core/src/library.rs:33-64`: `safe_library_file_name` accepts only a plain `.cif` basename — length ≤ 160, no leading/trailing dot, no `/ \ : * ? " < > |` or NUL, no `..`, no control characters, `.cif` extension required, and Windows reserved device names rejected including `COM1..9`/`LPT1..9`; `parse_library_index` (`library.rs:67-98`) drops rows that fail validation and keeps a header skip. Unit tests `rejects_traversal_names` / `parses_rows_and_filters` (`library.rs:122-145`) cover `../secret.cif`, `a/b.cif`, `C:secret.cif`, `CON.cif`, `lpt1.cif`, `bad*name.cif`. Per the captain's implementation update, the 263 assets are embedded via `include_dir!` so the bundled library never touches a filesystem join; the review will confirm there is no remaining runtime `<dir>/<index name>` open and no custom library-directory feature that bypasses the validator.

#### FS-02 — Medium — Automation script controls arbitrary read/write paths

**Evidence.** `src/app/AppAutomation.cpp` (enabled by `--script <file>`): `Shot` builds `automationOutDir_ / Utf8ToWide(step.text)` (lines 560-562); `State`/`DumpUi` call `DumpAutomationState`/`DumpAutomationRects`, which write `automationOutDir_ / Utf8ToWide(name)` (lines 867, 977); `SaveCif/SaveXyz` call `SaveStructureForExport(..., Utf8ToWide(step.text), ...)` (lines 682-683); `Scene` calls `OpenStructure(Utf8ToWide(step.text))` (line 662). All names come verbatim from script text and are joined with `std::filesystem::path::operator/` — absolute script names replace `automationOutDir_`, and `..\` traverses out. `--script-out` itself is a CLI path (fine), but the script content is not constrained to it. `FinishAutomation` creates `automationOutDir_` (line 853).
**Impact.** A QA script from an untrusted source can: overwrite/append arbitrary files the user can write through PNG/JSON/CIF/XYZ writes (attacker-chosen content, though formats are constrained), read arbitrary files into the app (and via savecif/savexyz round-trip copy them to another location), and trigger topology sidecar loads. This is a test-harness feature, so reachability requires the user to pass `--script` with an untrusted script; rated Medium because it is a clear path-escape primitive in shipped code and the Rust rewrite defines a strict CLI contract.
**Rust mitigation.** The v1.0.0 Rust CLI has **no `--script` automation engine** (DESIGN.md CLI list: `--scene`, `--screenshot`, `--size`, `--shot-ui`, `--supercell`, `--style`, `--tab`, `--library`, `--smoke-test`, `--list-library`, `--diagnose`; `--smoke-test` is fixed-behaviour, no external script). All output paths are exactly the CLI/dialog path, never a joined untrusted relative name. `--screenshot`/`--diagnose` accept a path (explicit user intent) but must not write any *additional* files. If a scripted QA mode is ever reintroduced, every output name must be validated as a single plain file name (same validator as FS-01) and joined under the explicit output directory with a canonical `starts_with` check.

#### FS-03 — Low — Non-atomic, truncating writes; no reparse-point policy

**Evidence.** CIF/XYZ export (`ParsersCommon.cpp:352-370`), POSCAR (`PoscarParser.cpp:422-438`), PDB (`PdbParser.cpp:321-337`), XRD CSV (`CrystalAnalysis.cpp:490-523`), `.clnet` export (`App.cpp:1419-1425`), PNG via WIC `InitializeFromFilename(GENERIC_WRITE)` (`Png.cpp:139`). All truncate the target first and stream; a crash/disk-full mid-write leaves a corrupt/truncated file, and existing content is lost even if the export then fails. `std::filesystem::path`/`ofstream` follow symlinks/reparse points silently, so an exported file path that is a pre-existing symlink writes through it (the user picks the path in a dialog and Windows shows an overwrite prompt; the risk is low). WIC's `InitializeFromFilename` with `GENERIC_WRITE` creates/truncates; there is no `GENERIC_WRITE` share-mode conflict handling.
**Rust mitigation.** Write exports to a temp file in the same directory (`<name>.tmp-<random>` created with `create_new`), `flush` + `sync_all`, then `std::fs::rename` over the destination (atomic replace on the same volume); map errors to the status bar; for overwrite, rely on the save dialog's prompt (the user-chosen path is authoritative). Do not follow symlinks for *internal* writes (settings, logs); user-chosen export paths are the user's responsibility. Never write to a path derived from file content.

#### FS-04 — Low — Fixed-name artifacts beside the executable; fixed-name crash append

**Evidence.** `crystal++-crash.txt` appended beside the EXE (`main.cpp:27-30`); `crystal++-bench.txt` (`App.cpp:148`); `crystal++-log.txt` on shader init failure (`App.cpp:210,216`); default `crystal++-screenshot.png` (F12 path, `App.cpp:780`); default `qa/` output directory for `--script` (`App.cpp:291-296`). When installed under `C:\Program Files\...` these writes fail silently (no error shown for the bench/log/crash), and an attacker who can pre-create a symlink at `crystal++-crash.txt` in a user-writable install directory could redirect appends (low, same trust as install dir). No secret data is written, but source paths can be (DG-02).
**Rust mitigation.** Settings/logs belong in `%APPDATA%\crystal-for-mini\` (DESIGN.md item 9); create the directory with `create_dir_all` and fail gracefully (show a non-blocking note, never panic); write files with `create_new`-or-truncate known regular files under that directory; never write beside the EXE unless the user explicitly chose that path. Crash/panic information, if persisted at all, goes there with rotation/size cap.

#### FS-05 — Info — Dialogs constrain selection

`src/platform/Win32.cpp:56-127`: `IFileOpenDialog` uses `FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST` (save: `FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST`), `IFileSaveDialog`/folder picker properly co-initialized and released. No environment variables, `%TEMP%`, `GetTempPath`, or current-directory dependence were found in `src/` (pattern scan: zero hits). Good baseline; the Rust `rfd` dialogs should keep `must-exist` semantics for open and overwrite prompt for save.

#### FS-06 — Low — Unused unbounded `ReadTextFileUtf8` helper

`src/platform/Win32.cpp:219-232`: reads an entire file with `istreambuf_iterator` and no size cap (unlike `ParsersCommon::ReadTextFile`). Pattern scan found no callers (`ReadTextFileUtf8`/`WriteTextFileUtf8` appear only in `Win32.h/.cpp`), so it is latent dead code that invites misuse. Rust: one `read_text_file` with the 64 MiB cap; no second uncapped reader.

### 4.5 DLL loading and native dependencies

#### DL-01 — Medium — Bare-name `LoadLibraryA("opengl32.dll")` and static import

**Evidence.** `src/gfx/GL.cpp:19`: `if (!g_opengl32) g_opengl32 = LoadLibraryA("opengl32.dll");` — a bare file name, resolved with the standard search order (application directory, system32, …; with SafeDllSearchMode the application directory is searched before system directories). `CMakeLists.txt:74` also links `opengl32` into the import table, so the OS loader itself resolves `opengl32.dll` at process start using the same search order. `opengl32.dll` is **not** a KnownDLL, so a user who extracts the portable package into a writable directory (e.g. `Downloads`) and runs it can be hijacked by a planted `opengl32.dll` in that directory; the same applies to any other bare-name import in the dependency list that is not a KnownDLL (COMCTL32/DWMAPI/SHLWAPI/WINDOWSCODECS etc. are also loaded by name; several are not KnownDLLs). This is the classic "binary planting / DLL side-loading in a portable app" pattern.
**Impact.** Local code execution in the user's context if a malicious DLL is placed next to the EXE (requires the user to run the EXE from an attacker-influenced directory). Not file-content triggered.
**Rust mitigation.** The Rust rewrite has **no OpenGL loading and no dynamic DLL loading**: 3D is painted through `egui` (eframe's `glow` backend is linked normally through the crate and *does* load system GL via winit/glutin, which uses `LoadLibrary` on `opengl32.dll` too — see review note below), and the software PNG renderer is pure Rust. Verify in review that our own code has zero `LoadLibrary`/`libloading`/`dlopen` usage and that the dependency graph does not add a custom loader. Note for the review: `eframe`/`glow`/`glutin` will still call `LoadLibrary` for `opengl32.dll` internally; the mitigation there is `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` at startup (a one-line `unsafe` Windows call is **not** allowed by DESIGN.md) — therefore the residual risk is accepted and documented, and the release notes should advise installing outside untrusted/writable directories or using a system-wide install. The CLI `--screenshot` path (the only path the QA harness automates) must work without any GL context if at all possible; the deterministic software renderer is the primary export path.

#### DL-02 — Info — Optional OS APIs resolved from an already-loaded module

`src/platform/Window.cpp:74-77,103-105`: `GetProcAddress(GetModuleHandleW(L"user32.dll"), "GetDpiForSystem"/"GetDpiForWindow")` — `user32.dll` is a KnownDLL and already loaded; no search-path risk. Dynamic resolution is only for downlevel compatibility. Safe pattern (if these APIs are needed in Rust, `windows-sys` feature-gated calls avoid manual pointers).

#### DL-03 — Low — In-process system decoders widen the attack surface

The app runs GDI+ font rasterization (`TextRenderer.cpp:113-153`, `Gdiplus::Bitmap`/`Graphics`/`DrawString`), WIC PNG encoding (`Png.cpp:126-146`), DbgHelp symbol parsing (`main.cpp:42-80`), and MSVC's CRT/STL. All are OS components, but they are native parsers running in-process on attacker-influenced data (Unicode text, and in the crash case, PDBs). The Rust rewrite removes GDI+, WIC, DbgHelp and the C++ runtime from the trusted computing base for the core workflows: egui/epaint rasterizes text (fontdue/ab_glyph via epaint) and `image` encodes PNG in pure Rust. Keep `rfd` dialogs (COM) only for file selection.

#### DL-04 — Low — Build hardening and build-script notes (supply chain)

`CMakeLists.txt`: `/W3` (line 67), `/permissive-`, `/EHsc`, `/fp:precise`, no `/guard:cf` (Control Flow Guard), no `/Qspectre`, `_CRT_SECURE_NO_WARNINGS` (line 58), no `/analyze`; Win32 subsystem with no `SetDefaultDllDirectories`/`SetSearchPathMode` call found (`main.cpp:152-281`). Build-time `powershell -ExecutionPolicy Bypass` runs `tools/embed_shaders.ps1` (line 34) and `tools/package.ps1` (line 104). These are build-pipeline issues, not runtime vulnerabilities; the Rust rewrite uses `cargo build --release` with the workspace's 4–6 vendored crates and no build scripts of our own.
**Rust mitigation/verification.** `cargo tree`/`Cargo.lock` review: no network, process, or scripting crates; no `build.rs` added; `unsafe` count zero; release profile with `overflow-checks = true` for our crates if acceptable for performance (at least in `crystal-core`), `panic = "unwind"` (not abort) so the UI can contain panics at frame boundaries; `panic::set_hook` for diagnostics.

### 4.6 Process launching

#### PR-01 — Low — `ShellExecuteW("open", <library dir>)`

`src/app/AppPanels.cpp:2309-2311`: the Settings "Open library folder" button calls `ShellExecuteW(nullptr, L"open", libraryDirectory_.wstring().c_str(), nullptr, nullptr, SW_SHOWNORMAL)`, spawning Explorer/whatever is registered for directories. The target directory is fixed (`<exe>/library`), so no argument injection; but it is process spawning from the UI, contrary to the Rust design's explicit "never auto-launch browsers, shells, or other processes" (DESIGN.md line 150-151). No other process launch exists (pattern scan: no `CreateProcess*`, `system`, `_popen`/`popen`, `WinExec`).
**Rust mitigation.** Do not implement this button as a launch; show the library path with a "copy path" action (clipboard text only) or an in-app explanation that the library is embedded. The Rust CLI never opens a shell or browser.

#### PR-02 — Info — No runtime subprocess execution

Scan of `src/` for process APIs found only the `ShellExecuteW` above. Good property; preserve it in Rust and enforce it in review (zero `std::process::Command`, `winit`/`rfd` don't spawn processes).

### 4.7 Diagnostics and crash handler

#### DG-01 — Medium — Crash handler is not async-signal-safe and calls DbgHelp under a fatal exception filter

**Evidence.** `src/main.cpp:24-83`, installed with `SetUnhandledExceptionFilter(CrystalCrashHandler)` at `main.cpp:153`. Inside the handler:
- constructs `std::filesystem::path` and `std::ofstream` (heap allocation, file open) — lines 27-30;
- calls `GetModuleFileNameA` and `std::string` (lines 43-47);
- calls `SymSetOptions`, `SymInitialize`, `SymLoadModuleEx`, `SymFromAddr`, `SymGetLineFromAddr64`, `SymCleanup` (lines 42-80) — DbgHelp takes the loader lock and performs module/PDB I/O and allocations; calling it from an exception filter that may itself have faulted while holding the loader lock or the CRT heap lock can deadlock or double-fault;
- `CaptureStackBackTrace` is safe, but the per-frame `std::string`/stream formatting is not;
- any fault inside the handler re-enters the filter → recursion (the handler is not guarded by an `InterlockedExchange` "already running" flag).

The C++ handler therefore *frequently fails to produce a report precisely when it is needed* (crashes in the loader/heap) and can hang the process, leaving a zombie and a partial crash file. Trigger: any unhandled exception, e.g. the crashes reachable through IN-04/M S-04/IN-01.
**Rust mitigation.** Use `std::panic::set_hook` that formats the panic message/location/backtrace into a stack buffer (or a pre-opened `File` handle created at startup) and performs a single `write`/`flush`; install an app-level `catch_unwind` around the per-frame UI callback and event handlers (`eframe` app update) so a panic becomes an in-app error toast + reset rather than process abort; do not use DbgHelp or any OS "symbol" facility; if a Windows SEH-level filter is desired, keep it to `GetCurrentThreadId` + write of a fixed pre-formatted record — but the primary mechanism is the Rust panic hook. Document that a hard crash (access violation in a third-party crate/OS) may not leave a report; that is acceptable and honest.

#### DG-02 — Low — Crash log leaks symbol/source-path information into a fixed file

`main.cpp:27-30, 41-79`: the crash file is appended beside the EXE and contains module base, fault offsets, symbol names, and **PDB source file paths + line numbers** (`line.FileName`). On a release build with public/private PDBs beside the EXE this can disclose the build machine's source layout and user names; the file itself is user-local, so impact is privacy/hygiene rather than remote. Fixed file name + append mode (`std::ios::app`) is also a predictable target in a writable install directory (see FS-04).
**Rust mitigation.** Diagnostics are opt-in/verbose; write to `%APPDATA%\crystal-for-mini\logs\` with size cap and rotation; omit absolute source paths from any non-verbose diagnostic (include crate-relative file names only), and never include user file paths/content beyond the explicit `--diagnose` output the user requested.

#### DG-03 — Info — GL debug callback is bounded

`src/gfx/GL.cpp:57-67`: debug callback formats into `char out[2048]` with `_snprintf_s(..., _TRUNCATE)`. Safe. (No equivalent needed in Rust; the software renderer has no GL callback.)

### 4.8 Threading and concurrency

The original uses `std::thread` + a small task pool, atomics, and a pipeline object. I read the synchronization code end to end.

#### TH-01 — Info — Pool and scene pipeline are correctly synchronized

- `src/core/AsyncJobs.cpp:17-50`: `TaskPool::Start/Stop` hold `mutex_`; `Stop` swaps the thread vector out under the lock, sets `running_ = false`, clears queued jobs, then notifies/joins outside the lock. Workers (`71-96`) only read `running_`/`jobs_` under the lock; `active_`/`queued_` are atomics; `Submit` runs inline when not running (documented fallback).
- `ScenePipeline` (`125-184`): job ownership is `shared_ptr`; `current_` is replaced under `mutex_`; the previous job's atomic `cancelled` flag is set; the worker writes `result`/`error`/`elapsedMs` under `job->mutex` before `completed.store(true)`; `Take` uses `job->taken.exchange(true)` and reads `result` under the same mutex; `Ready/Failed/Error/ElapsedMs` follow the same discipline. `progress` fields are atomics. `WaitIdle` predicate uses atomics. No missing lock or lifetime hazard found.
- `ScenePipeline::Shutdown` (108-114) cancels, stops/joins the pool, and resets `current_`; `App::Shutdown` calls it before tearing down the renderer (`App.cpp:308-317`). Worker lambda captures only the `shared_ptr<Job>`, never `this`.

#### TH-02 — Info — Scene builder writes are disjoint; reads are immutable

`src/core/SceneBuilder.cpp:159-229`: AO baking threads partition the atom index range `[begin,end)` and each writes only `atoms[i].ao` for its own range; the bucket arrays (`bucketStart`, `bx/by/bz`, `cellOf`) are built before threads start and read-only afterwards. Progress/cancel are atomics. `581-600`: the atom-fill workers partition cells (`fillCellRange`) and write disjoint `out.atoms[index]` slices; `storeProgress` uses relaxed atomics (fine for progress reporting). Hostile supercell sizes are rejected with budget checks before any allocation (`488-502`). The `150-157` bucket build uses `while (tableSize < count*2) tableSize <<= 1` — for scene `count` ≤ 250k this is bounded; `hashCell` masks by `tableSize-1`.

#### TH-03 — Info — PXRD worker buckets are joined before use

`src/core/CrystalAnalysis.cpp:354-384`: each worker appends only to `buckets[w]`; `testedPerWorker[w]` is written once by its own thread and read after `join()`; `nextH` is atomic; `raw` is filled after all joins. `evalSlice` captures `raw`-independent per-worker vectors plus read-only params. No race.

#### TH-04 — Low — Long synchronous work on the UI thread

`App.cpp:852-861` (file load + bond build), `1243-1281` (`.clnet` parse + `AnalyzeTopology` + `UpdateTopologyNetwork`), `1506-1511` (PXRD), `1514-1517` (RDF), UI-thread calls into `CrystalAnalysis`/`Topology` are synchronous and block the Win32 message pump; only the **scene rebuild** is async (ScenePipeline). There is no cancel/progress for XRD/topology/RDF. Combined with IN-01/IN-02/IN-03/PF-01 this is the mechanism by which parser/resource issues manifest as "Not Responding".
**Rust mitigation.** Long computations (`parse`, `build_scene`, XRD, RDF, topology, SAED) run on worker threads via `std::thread` + `mpsc`/`Arc<Mutex<Option<Result>>>`, with an `Arc<AtomicBool>` cancel token checked inside the loops (e.g. every 1024 atoms/reflections/edges). The UI polls job state each frame (or uses `ctx.request_repaint`), never blocks on a join inside `update()`. No `unsafe`/global mutable state; results are moved back into the app as owned values.

### 4.9 UI, text and clipboard

#### UI-01 — Medium — File-derived metadata strings are measured unbounded every frame

**Evidence.** `TitleBar`/`HoverCard`/panels draw `structure_->title`, `formula`, `note`, `warnings`, site `label`s and `blockName` with `UiRenderer::TextRect/TextWrapped` (`AppChrome.cpp:1220-1273`, `AppPanels.cpp` title/summary rows, `AppLibrary.cpp:192-198`). `TextRect` first calls `Measure` on the **whole** string even when `ellipsis=true` (`UiRenderer.cpp:382-388`), and `Measure`/`WrapText` call `GetGlyph` per code point (`TextRenderer.cpp:300-319`, `UiRenderer.cpp:442-481`), which rasterizes a GDI+ bitmap per distinct code point (`TextRenderer.cpp:194-279`). Parser-side metadata limits are the only bound: `out.title` is `GetTextItem(...)` collapsed from a CIF value with no length limit (`CifParser.cpp:883-886`), `note`/`warnings` are built from parsed content, VESTA/XYZ/POSCAR titles are full comment lines (`XyzParser.cpp:211-212`, `PoscarParser.cpp:83,258`), PDB TITLE is 60 chars (bounded), CIF labels are `CollapseWhitespace` of a loop value (unbounded), and the CIF data-block name `block->name` is `token.text.substr(5)` (unbounded, becomes `out.blockName`/title fallback).
A 300 KB title of distinct Unicode code points forces ~100k GDI+ bitmap rasterizations on the first frame it is shown, fills and resets the glyph atlas repeatedly (feeding MS-01), and makes every frame's `Measure` O(length) → UI freeze + memory growth for the glyph map. Even a plain 50 MB title (one token, 64 MB text cap) makes the per-frame measure enormous.
**Impact.** Opening/selecting a crafted structure can freeze the UI thread, grow memory, and (via MS-01) hit the dangling-glyph read. It also means attacker-controlled strings are rendered by a native text stack wholesale.
**Rust mitigation.**
- Clamp **all** metadata at parse time to documented limits and mark truncation with a note: `title`/`formula` ≤ 200 chars, `block_name` ≤ 64, per-site `label` ≤ 64, `note`/`warnings` ≤ 2,000 chars total, each symmetry/space-group/Hall string ≤ 128. Truncate on a UTF-8 char boundary (never split a code point — Rust's `floor_char_boundary`-style logic; in no_std-free crate use `str::floor_char_boundary` (1.91+) or a manual loop).
- The UI additionally applies display-side clamping before **any** measure (e.g. measure only the first `N` chars when ellipsizing, never the whole string), and uses `egui`'s layout (which caches galleys by string hash) rather than re-measuring per frame.
- `--diagnose` and library entries share the same clamps.
- Tests: CIF/VESTA/XYZ/POSCAR/PDB with huge/multibyte/multi-distinct-codepoint titles, labels and notes; parse succeeds, all strings ≤ limits, no panic, UI frame renders in bounded time.

#### UI-02 — Low — Non-BMP characters cannot be entered in text fields

`WM_CHAR` (`Window.cpp:364-368`) delivers UTF-16 code units; `App::OnWindowChar` pushes each `wchar_t` (`App.cpp:717-719`); `Ui::TextField` (`UiKit.cpp:695-700`) treats each `wchar_t` as a Unicode scalar and calls `AppendUtf8(static_cast<char32_t>(ch))`, whose guard maps surrogates to `'?'` (`Text.cpp:585`). The automation layer sends astral code points as two surrogate `wchar_t`s (`AppAutomation.cpp:540-546`), which then also become two `'?'`. Impact: correctness only (search box cannot type emoji / CJK Extension B); low. The Rust CLI/GUI uses egui `TextEdit`, which handles full Unicode scalar input (IME included) natively. Test: type/paste a non-BMP character into the search field (egui `Event::Text`) and confirm it round-trips.

#### UI-03 — Low — Clipboard arithmetic

`Win32.cpp:129-147`: `bytes = (text.size()+1) * sizeof(wchar_t)` in `size_t` — overflow only for a ~2³¹-character string; sources are short UI strings (`StructureSummaryLine`, notes). `PasteTextFromClipboard` (`149-165`) uses `GlobalSize`/`wcsnlen` correctly and unlocks on all paths; it currently has no UI caller. Rust: clipboard handling via egui's built-in text fields; no custom `GlobalAlloc`; if copying a path/summary, `arboard`/egui handles it; no size arithmetic in our code.

#### UI-04 — Info — Window procedure and drag-drop are safe

`Window.cpp:272-282`: `GWLP_USERDATA` set on `WM_NCCREATE` from `lpCreateParams`, cleared in `~Window` before `DestroyWindow` (lines 120-126) — no dangling `this` on late messages. `WM_DROPFILES` (`445-462`) queries the count/length with `DragQueryFileW`, allocates `length+1`, checks `written`, resizes, `DragFinish`s — safe. `WM_CHAR`/mouse/wheel coordinates are cast to float; `WM_DPICHANGED` uses the suggested rect safely. Drag-drop files go through `OnWindowFilesDropped` → `OpenStructure` like any path. Rust (egui/winit): dropped files arrive as `egui::Event::DroppedFile`; open them through the same validated load path.

#### UI-05 — Info — Atlas reset invalidates UVs mid-frame (cosmetic)

When `AllocateCell` resets the atlas (`TextRenderer.cpp:162-169`), glyph cells already emitted into `vertices_` for the current frame keep UVs that now point at overwritten regions → garbled glyphs for that frame. Cosmetic; goes away with egui/its own atlas (egui handles atlas growth with incremental texture updates). Mentioned so the rewrite does not reintroduce a fixed-size atlas with mid-frame clearing.

### 4.10 Image export

#### IM-01 — Low — WIC PNG writer details

`src/platform/Png.cpp:56-79`: `totalBytes` computed in `uint64_t`, `> 0x7FFFFFFF` rejected, `stride` `UINT` (width×4, bounded by the check), `WritePixels(height, stride, totalBytes, ...)`. `SavePng` flips rows into a fresh BGRA vector, `InitializeFromFilename(GENERIC_WRITE)` (`139`) truncates the user-chosen path, then encodes. Errors are returned as strings and surfaced. Positive: the 32-bit WIC byte-count limit is enforced. Negative: contract unchecked (MS-02); no atomic replace (FS-03); `width/height` are signed `int` validated `> 0`.
**Rust mitigation.** `save_png` in `viewport-render`: build an `RgbaImage` from the renderer's framebuffer, validate `width*height` against a pixel budget (`checked_mul`), encode with `image::codecs::png::PngEncoder` into a temp file then rename; return `Result<(), String>`; deterministic output (no timestamps/metadata chunks); transparent background supported; 1×/2× supersampling. Tests decode the produced PNG and compare dimensions/alpha.

#### IM-02 — Low — Oversized screenshot allocations

`App.cpp:87` (`--shot-ui`), `RendererPasses.cpp:1010` (`CaptureHighResolution`), `App.cpp:1648` (`CaptureWindowFrame`): `std::vector<uint8_t> rgba(pixelCount * 4)` with up to 16384² pixels = 1 GiB, no `try`/budget, uncaught exception → abort. Also the GPU FBO creation for 16384² is likely to fail (handled for the `--shot-ui` path via `shotFbo.CreateSimple` returning false; the CPU vector allocation happens only after that check, but for `CreateSimple` success with a huge surface the vector is still 1 GiB). The 1×/2× UI export path uses viewport×scale (bounded by the window size).
**Rust mitigation.** Validate `--size` to a pixel budget (see IN-04); `render_rgba` allocates with `try_reserve_exact` / checks budget and returns `Err` rather than aborting; the UI export scale is clamped (1–3× with a max pixel count); CLI `--screenshot` must exit non-zero with a message on failure and zero only after a valid PNG.

#### IM-03 — Info — No deterministic software PNG path in the original

The original always renders through OpenGL (`CaptureHighResolution`), which makes output driver-dependent; the Rust design adds `software_render::render_rgba/save_png` specifically for deterministic export and for `--screenshot` without a GPU/window. This is a security-relevant improvement too: the trusted path for automated screenshots no longer requires an OpenGL context or WIC/GDI+. Implement it with pure-Rust `image` and checked dimensions; no unsafe; no file metadata.

---

## 5. Positive controls already present in the original (must be preserved)

| Control | Evidence |
| --- | --- |
| Finite-number gate on every parsed coordinate/cell/occupancy input | `CifParser.cpp:105-147`, `XyzParser.cpp:107-117`, `VestaParser.cpp:108-118`, `PoscarParser.cpp:33-40`, `PdbParser.cpp:35-43` |
| Bounded recursion in the symmetry expression parser (depth 64) | `Symmetry.cpp:153,237-246` |
| Hard caps: expanded atoms 400k, unit-cell bonds 2M, scene atoms 250k, `.clnet` edges 2M, PXRD grid ±64 | `Structure.cpp:29`, `Bonding.cpp:41`, `SceneBuilder.h:103`, `Topology.cpp:324`, `CrystalAnalysis.cpp:210-212` |
| `maxSites` enforcement in CIF/XYZ/VESTA/POSCAR/PDB raw reads (with IN-01/IN-06 gaps) | `CifParser.cpp:999`, `XyzParser.cpp:230`, `VestaParser.cpp:410`, `PoscarParser.cpp:301`, `PdbParser.cpp:179` |
| Checked `.clnet` validation (header, site match, index/shift ranges, duplicates, cap) | `Topology.cpp:267-333` |
| Integer-overflow-safe scene budget (`division`, not multiplication) | `SceneBuilder.cpp:488-502` |
| Latent-overflow guards in topology HNF and net count | `Topology.cpp:46-55,167-179` |
| Strict UTF-8 decode + lossy fallback, UTF-16 BOM conversion | `Text.cpp:57-110,462-520`, `ParsersCommon.cpp:482-520` |
| File read cap (512 MB in C++; 64 MiB required in Rust) and `tellg`-based bounded read | `ParsersCommon.cpp:448-474` |
| Bounded `snprintf` formatting everywhere (`sizeof(buffer)` at every call site) | pattern scan: all 30+ `snprintf` calls use `sizeof(buf)` |
| Dynamic dialog flags (`FOS_FORCEFILESYSTEM`, `FOS_FILEMUSTEXIST`, `FOS_OVERWRITEPROMPT`) | `Win32.cpp:64-65,89-90,115` |
| Manifest: `asInvoker`, PerMonitorV2 DPI, long-path aware, UTF-8 active code page | `resources/app.manifest:6-24` |
| `WndProc`/`WM_DROPFILES`/clipboard bounds checks | `Window.cpp:272-282,445-461`, `Win32.cpp:149-165` |
| Thread pools: mutex/atomic discipline; thread-per-phase joins; no detached threads | `AsyncJobs.cpp`, `SceneBuilder.cpp:159-229,581-600`, `CrystalAnalysis.cpp:354-384` |
| No network APIs, no runtime `CreateProcess`/`system`/`popen` | pattern scans (zero hits) |
| No `reinterpret_cast`/raw-buffer code in the crystallography kernel | scan: casts only at the Win32/GL/DbgHelp boundary |

## 6. What the Rust rewrite must guarantee (design-level contract)

These are extracted from the findings and from DESIGN.md; `docs/SECURITY_RUST_REVIEW.md` will verify each one against the landed code.

1. **No `unsafe`** anywhere in the workspace (including tests, binaries); no `libc`, `winapi` raw calls, `libloading`, `dlopen`, custom allocators, or inline asm. Confirm with grep + `cargo tree`.
2. **No network crates** (`reqwest`, `hyper`, `ureq`, `tokio` net, `TcpStream`, `UdpSocket`) and **no process spawning** (`std::process::Command`, `winit` no `exec`, `rfd` file dialogs only). The original's `ShellExecuteW` and `--script`/automation engine are not ported.
3. **All file reads bounded**: `read_text_file` ≤ 64 MiB via `take(cap+1)`, UTF-8 lossy decoding, single pass, no `read_to_end` without a cap, no `metadata().len()`-based allocation without a cap check. No second uncapped reader (FS-06).
4. **All parsers are total and bounded**: never panic on arbitrary bytes; enforce `ParseOptions.max_sites` (≤ 100k, hard cap) **before** growth (reserve `min(rows, max_sites)`); bound token count, token length, loop count/headers/values, blocks, symmetry ops (≤ 2048), and per-file work; O(n) de-dup via hashing; numeric parse rejects non-finite and oversized tokens; recursion in symmetry expressions depth-limited (≤ 64). Every `unwrap`/`expect`/indexing on untrusted data is absent or proven safe; return `Result<_, ParseError>` with line info.
5. **All metadata strings clamped** at parse time (title/formula/block/label/note/warnings) on UTF-8 boundaries (UI-01); the UI clamps display strings again before layout; no unbounded per-frame text measure.
6. **Library index validation** (`library.rs`): plain-file-name policy (no separators, drive letters, UNC, `..`, device names, control chars; allowed extensions; length limit); bundled library is `include_dir!`-embedded, no filesystem join for it; invalid entries skipped with a warning. (FS-01)
7. **No implicit sidecar loads**: `.clnet`/companion files are never read automatically from a structure's directory; if an explicit import exists it uses a user-chosen path, validates against the open structure, caps edges, and runs off-thread. (PF-01)
8. **Path policy for writes**: only explicit user paths (CLI arg / save dialog / `%APPDATA%\crystal-for-mini\settings.json`); exports write temp + rename with error reporting; settings/logs live under `%APPDATA%` and failures are non-fatal (no writes beside the EXE; no fixed-name files). (FS-02/03/04)
9. **Settings JSON**: parse `settings.json` defensively (serde with `#[serde(default)]`, unknown fields ignored, size cap e.g. 256 KiB, invalid/absent file → defaults + non-blocking note, never a panic; no path fields persisted). Write via temp + rename. (DESIGN item 9; FS-04)
10. **Work budgets and off-thread compute**: XRD/RDF/SAED/topology/scene parse run on worker threads with `AtomicBool` cancel and progress; XRD has a total `reflections × atoms` budget; supercell axes clamped 1..=8 and `nx*ny*nz ≤ 4096` at every entry (CLI/UI); all size products use `checked_mul`/`u64`. (IN-03, IN-07, TH-04)
11. **UI/panic containment**: no panics on empty scenes, zero atoms, degenerate cells, missing files, invalid settings; `catch_unwind` at event/frame boundaries converts a bug into an error state; `panic::set_hook` writes to `%APPDATA%` with no absolute source paths and size cap; no DbgHelp. (DG-01/02)
12. **Image export**: `image` crate PNG encoder; `RgbaImage`-typed APIs; pixel budget checked before allocation; deterministic (no timestamps/metadata); transparent background; 1×/2× export; CLI `--screenshot` exits 0 only after a valid PNG; `--size`/`--supercell`/`--frames`-like options strictly parsed. (MS-02, IN-04, IM-01/02)
13. **CLI strictness**: hand-rolled/clap parser with typed, range-checked values; unknown flags → error + usage + non-zero exit; `--version` prints `crystal for mini 1.0.0`; `--smoke-test` prints `SMOKE OK` and exits 0; no browser/shell launch; no writes except the explicit output path and the settings file.
14. **Dependencies**: only the deliberate crates `eframe`/`egui`/`glow` (GUI), `image` (PNG), `rfd` (file dialog), `serde`/`serde_json` (settings), `include_dir` (assets), plus their transitive graph from the offline cache. Review `Cargo.lock` for unexpected native/FFI/process/network crates; no `build.rs` in our crates. Note the residual `glow`→`opengl32.dll` load (DL-01) as a documented, accepted risk; the deterministic `--screenshot` path must not require GL.
15. **Test evidence** (QA corpus): adversarial CIF/XYZ/VESTA/POSCAR/PDB (millions of tokens, huge/multibyte metadata, O(n²) symop bomb, 10M-row loop, non-UTF-8, NUL bytes, NaN/Inf, 64 MiB+1, invalid cells), malicious `.clnet` (out-of-range indices, 2M+ edges, shifts >10000), malicious `index.tsv` (`../`, absolute, UNC, device names), oversized CLI values, empty/degenerate structures, invalid settings JSON. Every test must complete quickly with a returned error/truncation — no abort, no hang (use a test timeout).

## 7. Verification plan for `docs/SECURITY_RUST_REVIEW.md`

Once `core-parsers`, `core-analysis`, `viewport-render` and `ui-shell` report completion, the review will:

1. **Inventory**: `grep` the workspace for `unsafe`, `Command`, `std::net`, `TcpStream`, `LoadLibrary`, `dlopen`, `build.rs`, `panic!`/`unwrap`/`expect`/indexing on parsed data; `cargo tree` / `Cargo.lock` dependency review; `cargo metadata` for build scripts. Record every hit with disposition.
2. **Read the landed code** for `crates/crystal-core/src/{parsers,text,library,symmetry,scene,topology,analysis}.rs` and `crates/crystal-mini/src/{main,app,settings,export,software_render}.rs`, checking each item in §6 against the exact lines (file:line evidence in the review).
3. **Run the adversarial corpus** and the test suite (`cargo test --workspace`, release build), with per-test timeouts to prove no hangs; record commands and results.
4. **Run the CLI contract checks**: `--version`, `--help`, `--list-library`, `--diagnose <malicious.cif>`, `--screenshot out.png --size ...` (valid, oversized, invalid), `--scene <file>`, `--smoke-test`; verify exit codes, outputs, no extra files, no process spawned, no network (no sockets in dependency graph).
5. **Settings/export/PNG checks**: settings round-trip under `%APPDATA%`, corrupt/oversized JSON → defaults, read-only dir → graceful; export atomicity (simulate failure, old file intact); PNG decoded and checked; no temp files left behind; `--size` extremes return errors not crashes.
6. **Issue the verdict**: `pass` only if all §6 items are demonstrated; otherwise `needs_revision` with per-finding `file:line` + required fix. Residual risks (glow→opengl32 load, OS dialogs, egui font parsing) explicitly documented as accepted with rationale.

## 8. Residual risks accepted (or to be re-evaluated)

- **OS-level native code remains in the trusted base of the Rust app**: egui font rasterization (`ab_glyph`/`epaint`, pure Rust), `image` PNG codec (pure Rust), `rfd` COM file dialogs (OS), and `glow`/`glutin` loading `opengl32.dll` for the interactive window (OS-provided GL). The deterministic screenshot/export path avoids GL entirely. Vendor GL/OS dialog code is outside this project's control and is documented rather than mitigated.
- **Hard process crashes** (e.g. in a GPU driver or an OS component) cannot be converted into in-app errors; the Rust panic hook covers Rust panics only.
- **Local user's own files**: structure files chosen in a dialog are read as-is; a user who opens an untrusted file accepts the parser's bounded processing. Sidecars are no longer auto-loaded.
- **Time-of-check/time-of-use on user-selected export paths** (the file can be swapped between the dialog and the write) is inherent to Windows desktop workflows and accepted; internal writes (settings/app data) do not follow user-controlled paths.
- **`library/SOURCES.md` / CIF provenance** is content, not code; the parser treats every library file exactly like an untrusted upload (the 263 bundled files are exercised by parity tests).

## 9. File coverage record

| Area | Files read |
| --- | --- |
| Entry / CLI | `src/main.cpp` |
| Platform | `src/platform/Win32.cpp`, `Window.cpp`, `Png.cpp` |
| Core parsers | `src/core/ParsersCommon.cpp`, `CifParser.cpp`, `XyzParser.cpp`, `VestaParser.cpp`, `PoscarParser.cpp`, `PdbParser.cpp`, `Text.cpp`, `Symmetry.cpp` (parser + expression + database accessors), `Structure.cpp`, `Topology.cpp`, `Bonding.cpp` (caps/summary code), `SceneBuilder.cpp` (budget/threaded sections), `HardwareCaps.cpp`, `CrystalAnalysis.cpp` (XRD, CSV, threading, form factors), `AsyncJobs.cpp`, `Parsers.h`, `Structure.h`, `Topology.h`, `Cell.h`, `SceneBuilder.h`, `Bonding.h`, `CrystalAnalysis.h` |
| App/UI | `App.cpp` (run/screenshot/bench/init/open/topology/export/capture), `AppChrome.cpp` (status/hover/selection), `AppEdit.cpp` (edit/undo/bond edit), `AppLibrary.cpp`, `AppAutomation.cpp` (script parse, run, dumps), `AppPanels.cpp` (topology/examples/settings/ShellExecute), `UiKit.cpp` (TextField) — targeted reads of the security-relevant regions; `App.h`/`AppPanels.cpp` rendering code outside those regions reviewed only for string handling pattern |
| Graphics | `gfx/GL.cpp`, `gfx/TextRenderer.cpp`, `gfx/UiRenderer.cpp`, `gfx/Shader.cpp`, `gfx/Renderer.cpp` (CreateTargets/instance layout), `gfx/RendererPasses.cpp` (capture) |
| Build/config | `CMakeLists.txt`, `resources/app.manifest`, `assets/shaders/*` treated as data |

Pattern scans executed (all `src/`): raw memory/format functions; process/DLL/exception APIs; `strtod`/`strtol`/`sscanf`/`atoi`; file I/O (`ifstream/ofstream/fopen/filesystem`); `reinterpret_cast`/`std::thread`/`std::mutex`/`std::atomic`/OpenMP; network APIs; environment/temp APIs; `catch (...)`; integer narrowing (`static_cast<int>` on parsed values). Build outputs and binaries were not examined.
