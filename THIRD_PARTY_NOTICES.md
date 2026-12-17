# Third-party notices

**crystal for mini v1.0.0** is a Rust rewrite of the original `crystal++ 1.7.0`
project. The scientific reference data, crystal library and example structures
are carried over from the original distribution. The application itself uses
third-party Rust crates (see `Cargo.lock` and the list below), but it contains no
third-party native runtime libraries beyond the ordinary Windows system DLLs
loaded by the Rust standard library and the GUI stack.

## Original crystal++ data and concepts

Copyright (c) 2026 crystal++ authors — MIT License (see `LICENSE`).

## spglib

`crates/crystal-core/src/spacegroup_data.rs` is generated from the same compact
space-group table as the original project, which was derived from the spglib
symmetry database (spglib 2.8.0). The data describes the International Tables
for Crystallography general positions (530 Hall settings, 230 space groups).
spglib itself is not linked and is not required to build or run the application.

Copyright (c) 2024, Spglib team

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this
  list of conditions and the following disclaimer.
* Redistributions in binary form must reproduce the above copyright notice,
  this list of conditions and the following disclaimer in the documentation
  and/or other materials provided with the distribution.
* Neither the name of the organization nor the names of its contributors may
  be used to endorse or promote products derived from this software without
  specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Crystallography Open Database (COD)

The built-in crystal library under `crates/crystal-mini/assets/library/`
(263 structures listed in `index.tsv`, covering minerals, metals,
semiconductors, perovskites, superconductors, zeolites, MOFs and molecular
crystals) is curated from the Crystallography Open Database
(https://www.crystallography.net/cod/). All COD CIF entries are dedicated to the
public domain (CC0) by their contributors. The source distribution includes a SOURCES.md with links to COD and checksums for the shipped CIF files. Three entries omit local paths or correspondence details.

## International Tables for Crystallography (Cromer-Mann scattering factors)

`CrystalAnalysis.cpp` in the original project embeds the standard 9-parameter
Cromer-Mann neutral-atom X-ray form-factor approximation (International Tables
for Crystallography, Vol. C, Table 6.1.1.4; Waasmaier & Kirfel) for local powder
X-ray diffraction simulation. The Rust port carries the same coefficients.

## Rust crates

The full dependency graph and exact versions are pinned in `Cargo.lock`. Direct
dependencies of the delivered binary are:

| Crate | Purpose | License |
| --- | --- | --- |
| `eframe` / `egui` | native window, immediate-mode UI, OpenGL backend | MIT OR Apache-2.0 |
| `image` | PNG encoding for screenshots / exports | MIT OR Apache-2.0 |
| `rfd` | native open/save file dialogs | MIT |
| `serde`, `serde_json` | settings persistence | MIT OR Apache-2.0 |
| `include_dir` | compile-time embedding of library/examples | MIT |

Run `cargo tree --workspace` or inspect `Cargo.lock` for transitive dependencies.
The WebView-free, pure-Rust stack does not require a browser engine, a .NET
runtime, or a C++ redistributable.

## Crystal structure data

`examples/` contains small teaching and regression structures carried over from
the original distribution. Their provenance is documented in the original
repository and `assets/library/SOURCES.md`.
