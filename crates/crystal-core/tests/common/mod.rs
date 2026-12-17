//! Shared helpers for the `crystal-core` integration tests.
//!
//! QA-owned: these helpers only read the shipped assets under
//! `crates/crystal-mini/assets` and the oracle baseline under `docs/`.
//! Nothing here edits production code or the C++ reference tree.
#![allow(dead_code)]

/// Ergonomic alias for the `common::check` helper; used as
/// `check!(cond, "label")`, `check!(cond, &format!(...))` or
/// `check!(cond, "label {}", value)`.
#[allow(unused_macros)]
macro_rules! check {
    ($condition:expr, $label:expr $(,)?) => {
        check($condition, $label)
    };
    ($condition:expr, $($arg:tt)+) => {
        check($condition, &format!($($arg)+))
    };
}

/// Ergonomic alias for the `common::check_eq` helper.
#[allow(unused_macros)]
macro_rules! check_eq {
    ($actual:expr, $expected:expr, $label:expr $(,)?) => {
        check_eq($actual, $expected, $label)
    };
    ($actual:expr, $expected:expr, $($arg:tt)+) => {
        check_eq($actual, $expected, &format!($($arg)+))
    };
}

use crystal_core::{load_structure_file, parse_cif_text, Bond, ParseOptions, Structure};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// ------------------------------------------------------------------ paths
/// Workspace root, derived from this crate's manifest dir.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

/// `crates/crystal-mini/assets/library` — the 263-CIF built-in corpus.
pub fn library_dir() -> PathBuf {
    workspace_root()
        .join("crates")
        .join("crystal-mini")
        .join("assets")
        .join("library")
}

/// `crates/crystal-mini/assets/examples` — curated example structures.
pub fn examples_dir() -> PathBuf {
    workspace_root()
        .join("crates")
        .join("crystal-mini")
        .join("assets")
        .join("examples")
}

/// `docs/` — oracle baselines.
pub fn docs_dir() -> PathBuf {
    workspace_root().join("docs")
}

pub fn parse_options() -> ParseOptions {
    ParseOptions::default()
}

// ------------------------------------------------------------------ loading
pub fn load_path(path: &Path) -> Structure {
    match load_structure_file(path, &ParseOptions::default()) {
        Ok(structure) => structure,
        Err(error) => panic!("failed to load {}: {error}", path.display()),
    }
}

/// Loads a CIF from the built-in library directory (e.g. `"halite.cif"`).
pub fn load_library(name: &str) -> Structure {
    load_path(&library_dir().join(name))
}

/// Loads a file from the examples directory (e.g. `"water.xyz"`).
pub fn load_example(name: &str) -> Structure {
    load_path(&examples_dir().join(name))
}

/// Loads a file from `examples/topology`.
pub fn load_topology_example(name: &str) -> Structure {
    load_path(&examples_dir().join("topology").join(name))
}

pub fn read_text(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

pub fn parse_cif_ok(text: &str, label: &str) -> Structure {
    match parse_cif_text(text, &ParseOptions::default()) {
        Ok(structure) => structure,
        Err(error) => panic!("CIF fixture {label:?} failed to parse: {error}"),
    }
}

pub fn read_cif_ok(text: &str, label: &str) -> Structure {
    parse_cif_ok(text, label)
}

// ------------------------------------------------------------------ assertions
#[track_caller]
pub fn check(condition: bool, label: &str) {
    assert!(condition, "parity check failed: {label}");
}

#[track_caller]
pub fn check_nearly(actual: f64, expected: f64, tolerance: f64, label: &str) {
    let diff = (actual - expected).abs();
    assert!(
        diff <= tolerance,
        "parity check failed: {label}: actual={actual:.9}, expected={expected:.9}, \
         |diff|={diff:.3e} > tolerance={tolerance:.3e}"
    );
}

#[track_caller]
pub fn check_eq<T: PartialEq + std::fmt::Debug>(actual: T, expected: T, label: &str) {
    assert!(
        actual == expected,
        "parity check failed: {label}: actual={actual:?}, expected={expected:?}"
    );
}

// ------------------------------------------------------------------ structure helpers
/// Number of bonds incident to `atom` (the C++ `CoordinationOf` helper).
pub fn coordination_of(structure: &Structure, atom: usize) -> usize {
    structure
        .bonds
        .iter()
        .filter(|bond| bond.a == atom || bond.b == atom)
        .count()
}

/// Maximum coordination over every atom with atomic number `z`.
pub fn max_coordination_for_z(structure: &Structure, z: i32) -> usize {
    let mut best = 0usize;
    for (index, atom) in structure.atoms.iter().enumerate() {
        if atom.z == z {
            best = best.max(coordination_of(structure, index));
        }
    }
    best
}

/// True when at least one bond connects elements `z1` and `z2` (in either order).
pub fn has_bond_between_z(structure: &Structure, z1: i32, z2: i32) -> bool {
    structure.bonds.iter().any(|bond| {
        let za = structure.atoms.get(bond.a).map(|a| a.z).unwrap_or(0);
        let zb = structure.atoms.get(bond.b).map(|a| a.z).unwrap_or(0);
        (za == z1 && zb == z2) || (za == z2 && zb == z1)
    })
}

/// Counts bonds connecting elements `z1` and `z2` (in either order).
pub fn count_bonds_between_z(structure: &Structure, z1: i32, z2: i32) -> usize {
    structure
        .bonds
        .iter()
        .filter(|bond| {
            let za = structure.atoms.get(bond.a).map(|a| a.z).unwrap_or(0);
            let zb = structure.atoms.get(bond.b).map(|a| a.z).unwrap_or(0);
            (za == z1 && zb == z2) || (za == z2 && zb == z1)
        })
        .count()
}

/// Unordered pair set of scene atoms connected by `SceneBond`s.
pub fn scene_bond_pairs(bonds: &[crystal_core::SceneBond]) -> BTreeSet<(i32, i32)> {
    let mut pairs = BTreeSet::new();
    for bond in bonds {
        if bond.atom_a >= 0 && bond.atom_b >= 0 {
            let a = bond.atom_a.min(bond.atom_b);
            let b = bond.atom_a.max(bond.atom_b);
            pairs.insert((a, b));
        }
    }
    pairs
}

/// Safe structural invariants every successful parse must satisfy. Used by
/// the fuzz/hardening suite so a malformed input can never smuggle NaN
/// coordinates, out-of-range bond indices or unbounded growth into the UI.
#[track_caller]
pub fn assert_structure_invariants(structure: &Structure, context: &str, max_atoms: usize) {
    assert!(
        structure.sites.len() <= max_atoms,
        "{context}: site count {} exceeds cap {max_atoms}",
        structure.sites.len()
    );
    assert!(
        structure.atoms.len() <= max_atoms,
        "{context}: atom count {} exceeds cap {max_atoms}",
        structure.atoms.len()
    );
    for (index, site) in structure.sites.iter().enumerate() {
        assert!(
            (0..=118).contains(&site.z),
            "{context}: site {index} has invalid atomic number {}",
            site.z
        );
        assert!(
            site.occupancy.is_finite(),
            "{context}: site {index} has non-finite occupancy {}",
            site.occupancy
        );
        if structure.cell.valid {
            assert!(
                site.frac.x.is_finite() && site.frac.y.is_finite() && site.frac.z.is_finite(),
                "{context}: site {index} has non-finite fractional coordinates {:?}",
                site.frac
            );
        }
        if site.has_cartesian {
            assert!(
                site.cart.x.is_finite() && site.cart.y.is_finite() && site.cart.z.is_finite(),
                "{context}: site {index} has non-finite Cartesian coordinates {:?}",
                site.cart
            );
        }
    }
    if structure.cell.valid {
        let cell = &structure.cell;
        let finite = [
            cell.a,
            cell.b,
            cell.c,
            cell.alpha,
            cell.beta,
            cell.gamma,
            cell.volume,
        ]
        .iter()
        .all(|value| value.is_finite());
        assert!(
            finite,
            "{context}: valid cell carries non-finite parameters"
        );
        assert!(
            cell.a > 0.0 && cell.b > 0.0 && cell.c > 0.0 && cell.volume > 0.0,
            "{context}: valid cell has non-positive dimensions"
        );
        for (index, atom) in structure.atoms.iter().enumerate() {
            assert!(
                atom.frac.x.is_finite() && atom.frac.y.is_finite() && atom.frac.z.is_finite(),
                "{context}: atom {index} has non-finite fractional position {:?}",
                atom.frac
            );
            assert!(
                atom.cart.x.is_finite() && atom.cart.y.is_finite() && atom.cart.z.is_finite(),
                "{context}: atom {index} has non-finite Cartesian position {:?}",
                atom.cart
            );
        }
    } else {
        for (index, atom) in structure.atoms.iter().enumerate() {
            assert!(
                atom.frac.x.is_finite() && atom.frac.y.is_finite() && atom.frac.z.is_finite(),
                "{context}: atom {index} has non-finite fractional position {:?}",
                atom.frac
            );
            assert!(
                atom.cart.x.is_finite() && atom.cart.y.is_finite() && atom.cart.z.is_finite(),
                "{context}: atom {index} has non-finite Cartesian position {:?}",
                atom.cart
            );
        }
    }
    for (index, atom) in structure.atoms.iter().enumerate() {
        assert!(
            (0..=118).contains(&atom.z),
            "{context}: atom {index} has invalid atomic number {}",
            atom.z
        );
        assert!(
            atom.occupancy.is_finite(),
            "{context}: atom {index} has non-finite occupancy {}",
            atom.occupancy
        );
    }
    for (index, op) in structure.symmetry_ops.iter().enumerate() {
        assert!(
            op.t.iter().all(|value| value.is_finite()),
            "{context}: symmetry op {index} has non-finite translation {:?}",
            op.t
        );
    }
    for (index, bond) in structure.bonds.iter().enumerate() {
        assert!(
            bond.a < structure.atoms.len() && bond.b < structure.atoms.len(),
            "{context}: bond {index} references atom out of range ({}, {}) with {} atoms",
            bond.a,
            bond.b,
            structure.atoms.len()
        );
        assert!(
            bond.length.is_finite() && bond.length >= 0.0,
            "{context}: bond {index} has invalid length {}",
            bond.length
        );
    }
    for (z, count) in &structure.element_counts {
        assert!(
            (0..=118).contains(z),
            "{context}: element_counts has invalid atomic number {z}"
        );
        let _ = count;
    }
}

// ------------------------------------------------------------------ temp dir
/// Self-cleaning unique temporary directory (std-only; no dev-dependencies).
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join("crystal-for-mini-tests");
        let path = base.join(format!("{}-{}-{}", label, std::process::id(), unique));
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path)
            .unwrap_or_else(|error| panic!("cannot create temp dir {}: {error}", path.display()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// ------------------------------------------------------------------ deterministic PRNG
/// SplitMix64 — deterministic, dependency-free pseudo-random generator used by
/// the hardening tests. Every fuzz case is a pure function of its seed, so a
/// failure is exactly reproducible from the printed seed and input.
#[derive(Clone, Debug)]
pub struct Rng64 {
    state: u64,
}

impl Rng64 {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03,
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Uniform index in `[0, bound)`; returns 0 for a zero bound.
    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % bound as u64) as usize
        }
    }

    pub fn byte(&mut self) -> u8 {
        (self.next_u64() >> 56) as u8
    }
}

/// Small vocabulary that stresses CIF/VESTA/POSCAR/PDB/XYZ tokenization:
/// keywords, numbers with uncertainties, quotes, comments, loop headers,
/// non-finite spellings, unicode subscripts and control-adjacent characters.
const FUZZ_TOKENS: &[&str] = &[
    "data_",
    "loop_",
    "_atom_site_label",
    "_atom_site_type_symbol",
    "_atom_site_fract_x",
    "_atom_site_fract_y",
    "_atom_site_fract_z",
    "_atom_site_occupancy",
    "_cell_length_a",
    "_cell_length_b",
    "_cell_length_c",
    "_cell_angle_alpha",
    "_cell_angle_beta",
    "_cell_angle_gamma",
    "_symmetry_equiv_pos_as_xyz",
    "_symmetry_Int_Tables_number",
    "_space_group_name_H-M",
    "_space_group_name_Hall",
    "_symmetry_space_group_name_H-M",
    "_chemical_formula_sum",
    "x,y,z",
    "x,1/2+y,1/2+z",
    "-x,-y,-z",
    "1/2+x,1/2+y,1/2+z",
    "F m -3 m",
    "F d -3 m :2",
    "-F 4 2 3",
    "#227",
    "P 21/c",
    "Na",
    "Cl",
    "C",
    "O",
    "Si",
    "Fe3+",
    "OW1",
    "D",
    "0",
    "1",
    "2",
    "14",
    "225",
    "227",
    "0.5",
    "0.25",
    "1.234(5)",
    "-0.5",
    "nan",
    "NaN",
    "inf",
    "-inf",
    "1e999",
    "-1e999",
    "1e308",
    "1e-308",
    "999999999999999999999",
    "()",
    "(",
    ")",
    "'",
    "\"",
    ";",
    "#",
    "\n",
    "\r\n",
    "\t",
    " ",
    "  ",
    ",",
    ":",
    "\\",
    "/",
    "..",
    "%",
    "?",
    ".",
    "Å",
    "é",
    "中",
    "₄",
    "\u{feff}",
    "\u{0c}",
    "\u{0b}",
    "\u{1b}",
    "STRUC",
    "CELLP",
    "TITLE",
    "SYMOP",
    "GROUP",
    "VESTA_FORMAT_VERSION",
    "Direct",
    "Cartesian",
    "Selective dynamics",
    "ATOM",
    "HETATM",
    "CRYST1",
    "END",
    "HEADER",
    "TITLE",
    "MODEL",
];

/// Deterministic pseudo-random "CIF-ish" text built from the fuzz vocabulary.
pub fn pseudo_random_text(rng: &mut Rng64, max_tokens: usize) -> String {
    let token_count = rng.below(max_tokens + 1);
    let mut out = String::new();
    for _ in 0..token_count {
        if rng.below(3) != 0 {
            out.push_str(FUZZ_TOKENS[rng.below(FUZZ_TOKENS.len())]);
        } else {
            // Raw printable ASCII run.
            let len = rng.below(12);
            for _ in 0..len {
                out.push((0x20 + rng.below(95) as u8) as char);
            }
        }
        if rng.below(4) != 0 {
            out.push(if rng.below(5) == 0 { '\t' } else { ' ' });
        }
    }
    out
}

/// Deterministic mutations of a valid text file: truncations, deletions,
/// insertions of hostile tokens, duplications and quote/comment breakage.
pub fn mutate_text(rng: &mut Rng64, base: &str, rounds: usize) -> String {
    let mut chars: Vec<char> = base.chars().collect();
    for _ in 0..rounds {
        if chars.is_empty() {
            chars.extend("data_x\n".chars());
        }
        let len = chars.len();
        match rng.below(8) {
            0 => {
                // Truncate at a random character boundary.
                let cut = rng.below(len);
                chars.truncate(cut);
            }
            1 => {
                // Delete a random range.
                let start = rng.below(len);
                let count = rng.below(len - start + 1);
                chars.drain(start..start + count);
            }
            2 => {
                // Insert a hostile token at a random position.
                let at = rng.below(len + 1);
                let token = FUZZ_TOKENS[rng.below(FUZZ_TOKENS.len())];
                for (offset, ch) in token.chars().enumerate() {
                    chars.insert((at + offset).min(chars.len()), ch);
                }
            }
            3 => {
                // Duplicate a random slice.
                let start = rng.below(len);
                let count = rng.below((len - start).min(64) + 1);
                let copy: Vec<char> = chars[start..start + count].to_vec();
                let at = rng.below(chars.len() + 1);
                for (offset, ch) in copy.into_iter().enumerate() {
                    chars.insert((at + offset).min(chars.len()), ch);
                }
            }
            4 => {
                // Replace one character with a hostile byte-ish char.
                let at = rng.below(len);
                chars[at] = match rng.below(8) {
                    0 => '\0',
                    1 => '\u{1b}',
                    2 => '"',
                    3 => '\'',
                    4 => '#',
                    5 => ';',
                    6 => '\n',
                    _ => (0x20 + rng.below(95) as u8) as char,
                };
            }
            5 => {
                // Append a mutated number.
                let token = FUZZ_TOKENS[rng.below(FUZZ_TOKENS.len())];
                chars.extend(token.chars());
            }
            6 => {
                // Repeat the whole buffer a few times (growth without bound).
                let repeat = 1 + rng.below(3);
                let copy = chars.clone();
                for _ in 0..repeat {
                    chars.extend(copy.iter().copied());
                    if chars.len() > 200_000 {
                        break;
                    }
                }
            }
            _ => {
                // Flip case of ASCII letters / punch holes.
                let at = rng.below(len);
                chars[at] = chars[at].to_ascii_uppercase();
            }
        }
    }
    chars.into_iter().collect()
}

// ------------------------------------------------------------------ library oracle helpers
/// Sanitises a field the same way the C++ oracle does (`Esc`): tabs, newlines
/// and carriage returns become spaces.
pub fn escape_tsv_field(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch == '\t' || ch == '\n' || ch == '\r' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// Produces one row with exactly the columns of `docs/baseline-library.tsv`:
/// `file, atoms, sites, bonds, sg_number, sg_name, formula, cell_contents, a,
/// b, c, alpha, beta, gamma, volume, periodic, truncated`.
pub fn format_library_row(file: &str, structure: &Structure) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{}\t{}",
        escape_tsv_field(file),
        structure.atoms.len(),
        structure.sites.len(),
        structure.bonds.len(),
        structure.space_group_number,
        escape_tsv_field(&structure.space_group_name),
        escape_tsv_field(&structure.formula),
        escape_tsv_field(&structure.cell_contents),
        structure.cell.a,
        structure.cell.b,
        structure.cell.c,
        structure.cell.alpha,
        structure.cell.beta,
        structure.cell.gamma,
        structure.cell.volume,
        if structure.periodic { 1 } else { 0 },
        if structure.truncated { 1 } else { 0 },
    )
}

/// The expected column header of the library oracle TSV.
pub const LIBRARY_TSV_HEADER: &str = "file\tatoms\tsites\tbonds\tsg_number\tsg_name\tformula\tcell_contents\ta\tb\tc\talpha\tbeta\tgamma\tvolume\tperiodic\ttruncated";

/// Sorted list of `.cif` files in the built-in library directory.
pub fn library_cif_files() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(library_dir())
        .unwrap_or_else(|error| panic!("cannot list {}: {error}", library_dir().display()))
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_file())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext.eq_ignore_ascii_case("cif"))
                .unwrap_or(false)
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

/// Convenience wrapper for the C++ `Check`-style assertion output.
pub fn report_failures(failures: &[String], label: &str) {
    if !failures.is_empty() {
        let shown: Vec<&String> = failures.iter().take(40).collect();
        panic!(
            "{label}: {} failure(s):\n{}",
            failures.len(),
            shown
                .iter()
                .map(|line| line.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

/// Helper for tests that want to inspect a bond's endpoint elements.
pub fn bond_element_pair(structure: &Structure, bond: &Bond) -> (i32, i32) {
    let za = structure.atoms.get(bond.a).map(|atom| atom.z).unwrap_or(0);
    let zb = structure.atoms.get(bond.b).map(|atom| atom.z).unwrap_or(0);
    (za, zb)
}
