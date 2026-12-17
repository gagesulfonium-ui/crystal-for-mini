//! Deterministic security-hardening tests for the safe Rust kernel.
//!
//! Contract (DESIGN.md): parsers treat every input as untrusted data, enforce
//! `ParseOptions.max_sites` (default cap 100k), reject non-finite values,
//! never panic on arbitrary text, and file loaders cap input size (64 MiB)
//! and handle invalid UTF-8 safely. Library file names are validated so a
//! hostile index row can never traverse outside the asset root.
//!
//! Every fuzz case uses a fixed SplitMix64 seed, so failures are exactly
//! reproducible from the printed seed and input.

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    analyze_polyhedra, analyze_site, analyze_topology, build_lattice_plane_mesh,
    build_periodic_bonds, build_scene, center_molecule_structure, compute_crystal_metrics,
    compute_dihedral_degrees, compute_powder_xrd, compute_rdf, compute_reciprocal_metrics,
    compute_saed_pattern, compute_site_multiplicities, export_xrd_csv, filter_library,
    interplanar_angle_degrees, interplanar_spacing, load_structure_file, make_supercell_structure,
    parse_cif_text, parse_library_index, parse_pdb_text, parse_poscar_text,
    parse_symmetry_operation, parse_vesta_text, parse_xyz_text, read_net_edges, read_text_file,
    resolve_element_token, safe_library_file_name, save_structure_to_cif, save_structure_to_pdb,
    save_structure_to_poscar, save_structure_to_xyz, space_group_number_from_symbol,
    space_group_setting_count, space_group_setting_from_hall, wrap_atoms_to_unit_cell,
    write_net_edges, Atom, BondingOptions, Cell, DVec3, IVec3, LatticePlaneSpec, ParseError,
    ParseOptions, RdfParams, SaedParams, SceneParams, Structure, Vec3, XrdParams,
};
use std::any::Any;
use std::panic::AssertUnwindSafe;

// ---------------------------------------------------------------- helpers
type ParserFn = fn(&str, &ParseOptions) -> Result<Structure, ParseError>;

fn parsers() -> Vec<(&'static str, ParserFn)> {
    vec![
        ("cif", parse_cif_text as ParserFn),
        ("xyz", parse_xyz_text as ParserFn),
        ("vesta", parse_vesta_text as ParserFn),
        ("poscar", parse_poscar_text as ParserFn),
        ("pdb", parse_pdb_text as ParserFn),
    ]
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

fn preview(text: &str) -> String {
    let mut out: String = text.chars().take(180).collect();
    if text.chars().count() > 180 {
        out.push_str("...");
    }
    format!("{out:?} ({} chars)", text.chars().count())
}

/// Runs a parser inside `catch_unwind`; panics with a reproducible description
/// on panic and checks structural invariants on success.
#[track_caller]
fn parse_checked(name: &str, parser: ParserFn, text: &str, opts: &ParseOptions, context: &str) {
    match std::panic::catch_unwind(AssertUnwindSafe(|| parser(text, opts))) {
        Err(payload) => panic!(
            "{name} parser panicked on {context}: {}; input={}",
            panic_message(payload.as_ref()),
            preview(text)
        ),
        Ok(Ok(structure)) => {
            assert_structure_invariants(
                &structure,
                &format!("{name} {context}"),
                opts.max_sites.max(1),
            );
        }
        Ok(Err(_)) => {}
    }
}

/// Runs `f` on a worker thread and fails if it does not finish in `seconds`.
/// A panic inside `f` is reported with the thread label.
fn within_timeout(label: &str, seconds: u64, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let handle = std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(f));
        let result = match outcome {
            Ok(()) => Ok(()),
            Err(payload) => Err(panic_message(payload.as_ref())),
        };
        let _ = tx.send(result);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(seconds)) {
        Ok(Ok(())) => {
            let _ = handle.join();
        }
        Ok(Err(message)) => {
            let _ = handle.join();
            panic!("{label}: {message}");
        }
        Err(_) => panic!("{label}: did not finish within {seconds}s (possible infinite loop)"),
    }
}

fn cif_header() -> &'static str {
    "data_test\n\
_cell_length_a 5.0\n\
_cell_length_b 5.0\n\
_cell_length_c 5.0\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n"
}

const CIF_ONE_NA: &str = "loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
Na1 Na 0 0 0\n";

fn cif_many_atoms(count: usize) -> String {
    let mut text = String::from(
        "data_many\n\
_cell_length_a 10\n\
_cell_length_b 10\n\
_cell_length_c 10\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n",
    );
    for index in 0..count {
        text.push_str(&format!(
            "Na{index} Na {:.5} {:.5} 0\n",
            index as f64 / (count as f64 + 1.0),
            (index % 7) as f64 / 8.0
        ));
    }
    text
}

// ---------------------------------------------------------------- blank inputs
#[test]
fn parsers_reject_empty_and_whitespace_inputs() {
    let opts = ParseOptions::default();
    for (name, parser) in parsers() {
        for text in ["", " ", "\n", "\t\r\n  \n"] {
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| parser(text, &opts)));
            check!(
                result.is_ok(),
                &format!("{name} parser panicked on blank input {text:?}")
            );
            match result {
                Ok(outcome) => {
                    check!(
                        outcome.is_err(),
                        &format!("{name} parser rejects blank input {text:?}")
                    );
                }
                Err(_) => unreachable!(),
            }
        }
        // Comment-only / garbage-only input must not panic (it may be rejected).
        parse_checked(
            name,
            parser,
            "# only a comment\n",
            &opts,
            "comment-only input",
        );
    }
}

// ---------------------------------------------------------------- deterministic fuzz: random text
#[test]
fn parsers_never_panic_on_pseudo_random_text() {
    let opts = ParseOptions::default();
    let mut accepted = 0usize;
    for seed in 1u64..=48 {
        let mut rng = Rng64::new(seed);
        let text = pseudo_random_text(&mut rng, 140);
        for (name, parser) in parsers() {
            let context = format!("deterministic fuzz seed {seed}");
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parser(&text, &opts)));
            match outcome {
                Err(payload) => panic!(
                    "{name} parser panicked on {context}: {}; input={}",
                    panic_message(payload.as_ref()),
                    preview(&text)
                ),
                Ok(Ok(structure)) => {
                    accepted += 1;
                    assert_structure_invariants(
                        &structure,
                        &format!("{name} {context}"),
                        opts.max_sites,
                    );
                }
                Ok(Err(_)) => {}
            }
        }
    }
    // Purely informative: random token soup should rarely be accepted, never crash.
    println!("fuzz: 48 seeds x 5 parsers, accepted structures={accepted}");
}

// ---------------------------------------------------------------- deterministic fuzz: mutated valid files
#[test]
fn parsers_never_panic_on_mutated_valid_inputs() {
    let opts = ParseOptions::default();
    let bases: Vec<(&str, String)> = vec![
        ("halite.cif", read_text(&library_dir().join("halite.cif"))),
        (
            "diamond.cif",
            read_text(&examples_dir().join("diamond.cif")),
        ),
        ("water.xyz", read_text(&examples_dir().join("water.xyz"))),
        (
            "si-diamond.vasp",
            read_text(&examples_dir().join("si-diamond.vasp")),
        ),
        (
            "benzene.pdb",
            read_text(&examples_dir().join("benzene.pdb")),
        ),
        ("nacl.vesta", read_text(&examples_dir().join("nacl.vesta"))),
        (
            "cg-N.cif",
            read_text(&examples_dir().join("topology").join("cg-N.cif")),
        ),
    ];
    let mut mutations = 0usize;
    for (base_name, base_text) in &bases {
        for seed in 1u64..=10 {
            let mut rng = Rng64::new(seed * 1000 + base_name.len() as u64);
            let rounds = 1 + rng.below(5);
            let mutated = mutate_text(&mut rng, base_text, rounds);
            mutations += 1;
            for (name, parser) in parsers() {
                let context = format!("mutation of {base_name} (seed {seed}, rounds {rounds})");
                let outcome =
                    std::panic::catch_unwind(AssertUnwindSafe(|| parser(&mutated, &opts)));
                match outcome {
                    Err(payload) => panic!(
                        "{name} parser panicked on {context}: {}; input={}",
                        panic_message(payload.as_ref()),
                        preview(&mutated)
                    ),
                    Ok(Ok(structure)) => {
                        assert_structure_invariants(
                            &structure,
                            &format!("{name} {context}"),
                            opts.max_sites,
                        );
                    }
                    Ok(Err(_)) => {}
                }
            }
        }
    }
    check!(mutations >= 60, "mutation fuzz executed enough cases");
}

// ---------------------------------------------------------------- non-finite / extreme numbers
#[test]
fn cif_nonfinite_cell_values_are_rejected_or_sanitized() {
    let opts = ParseOptions::default();
    for value in [
        "nan", "NaN", "inf", "-inf", "Infinity", "1e999", "-1e999", "1e308", "-1e308", "0", "-5",
        "1e-320",
    ] {
        let text = format!(
            "data_bad\n_cell_length_a {value}\n_cell_length_b 5\n_cell_length_c 5\n\
_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\n{CIF_ONE_NA}"
        );
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parse_cif_text(&text, &opts)));
        match outcome {
            Err(payload) => panic!(
                "CIF parser panicked on cell length {value:?}: {}",
                panic_message(payload.as_ref())
            ),
            Ok(Ok(structure)) => {
                assert_structure_invariants(
                    &structure,
                    &format!("CIF cell length {value:?}"),
                    opts.max_sites,
                );
            }
            Ok(Err(_)) => {}
        }
        // Angle columns too.
        let text = format!(
            "data_bad\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\n\
_cell_angle_alpha {value}\n_cell_angle_beta 90\n_cell_angle_gamma 90\n{CIF_ONE_NA}"
        );
        parse_checked(
            "cif",
            parse_cif_text,
            &text,
            &opts,
            &format!("cell alpha {value:?}"),
        );
    }
}

#[test]
fn cif_nonfinite_coordinates_occupancy_and_uiso_are_safe() {
    let opts = ParseOptions::default();
    let long_digits = "9".repeat(400);
    let values: Vec<&str> = vec![
        "nan",
        "NaN",
        "inf",
        "-inf",
        "Infinity",
        "1e999",
        "-1e999",
        "1e308",
        "-1e308",
        long_digits.as_str(),
    ];
    for value in &values {
        // Fractional coordinate column.
        let text = format!(
            "{}\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
Na1 Na {value} 0 0\n\
Cl1 Cl 0.5 0 0\n",
            cif_header()
        );
        parse_checked(
            "cif",
            parse_cif_text,
            &text,
            &opts,
            &format!("fract_x {value:?}"),
        );

        // Occupancy column.
        let text = format!(
            "{}\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
_atom_site_occupancy\n\
Na1 Na 0 0 0 {value}\n\
Cl1 Cl 0.5 0 0 1\n",
            cif_header()
        );
        parse_checked(
            "cif",
            parse_cif_text,
            &text,
            &opts,
            &format!("occupancy {value:?}"),
        );

        // Isotropic displacement column.
        let text = format!(
            "{}\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
_atom_site_U_iso_or_equiv\n\
Na1 Na 0 0 0 {value}\n",
            cif_header()
        );
        parse_checked(
            "cif",
            parse_cif_text,
            &text,
            &opts,
            &format!("u_iso {value:?}"),
        );

        // Cartesian coordinate columns.
        let text = format!(
            "{}\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_Cartn_x\n\
_atom_site_Cartn_y\n\
_atom_site_Cartn_z\n\
Na1 Na {value} 0 0\n",
            cif_header()
        );
        parse_checked(
            "cif",
            parse_cif_text,
            &text,
            &opts,
            &format!("Cartn_x {value:?}"),
        );
    }
}

#[test]
fn other_parsers_survive_nonfinite_inputs() {
    let opts = ParseOptions::default();

    // XYZ
    let xyz_bad = "3\nnonfinite\nNa nan 0.0 0.0\nCl inf 0.0 0.0\nO 0.0 1e999 0.0\n";
    parse_checked(
        "xyz",
        parse_xyz_text,
        xyz_bad,
        &opts,
        "non-finite coordinates",
    );
    let xyz_bad_count = "nan\nnonfinite\nNa 0 0 0\n";
    parse_checked(
        "xyz",
        parse_xyz_text,
        xyz_bad_count,
        &opts,
        "NaN atom count",
    );
    let xyz_negative_count = "-5\nnegative\nNa 0 0 0\n";
    parse_checked(
        "xyz",
        parse_xyz_text,
        xyz_negative_count,
        &opts,
        "negative atom count",
    );
    let xyz_huge_count = "999999999999\nhuge\nNa 0 0 0\n";
    parse_checked(
        "xyz",
        parse_xyz_text,
        xyz_huge_count,
        &opts,
        "huge atom count",
    );

    // POSCAR
    let poscar_nan_scale = "bad poscar\nnan\n1.0 0.0 0.0\n0.0 1.0 0.0\n0.0 0.0 1.0\nNa Cl\n1 1\nDirect\n0 0 0\n0.5 0.5 0.5\n";
    parse_checked(
        "poscar",
        parse_poscar_text,
        poscar_nan_scale,
        &opts,
        "NaN scale",
    );
    let poscar_nan_coords = "bad poscar\n1.0\n1.0 0.0 0.0\n0.0 1.0 0.0\n0.0 0.0 1.0\nNa Cl\n1 1\nDirect\nnan 0 0\n0.5 0.5 0.5\n";
    parse_checked(
        "poscar",
        parse_poscar_text,
        poscar_nan_coords,
        &opts,
        "NaN coordinates",
    );
    let poscar_inf_scale =
        "bad poscar\ninf\n1.0 0.0 0.0\n0.0 1.0 0.0\n0.0 0.0 1.0\nNa\n1\nDirect\n0 0 0\n";
    parse_checked(
        "poscar",
        parse_poscar_text,
        poscar_inf_scale,
        &opts,
        "infinite scale",
    );
    let poscar_negative_count =
        "bad poscar\n1.0\n1.0 0.0 0.0\n0.0 1.0 0.0\n0.0 0.0 1.0\nNa\n-4\nDirect\n0 0 0\n";
    parse_checked(
        "poscar",
        parse_poscar_text,
        poscar_negative_count,
        &opts,
        "negative species count",
    );
    let poscar_huge_count =
        "bad poscar\n1.0\n1.0 0.0 0.0\n0.0 1.0 0.0\n0.0 0.0 1.0\nNa\n100000\nDirect\n0 0 0\n";
    parse_checked(
        "poscar",
        parse_poscar_text,
        poscar_huge_count,
        &opts,
        "huge species count",
    );

    // PDB
    let pdb_bad = "HEADER    NONFINITE\n\
CRYST1    5.640    5.640    5.640  90.00  90.00  90.00 P 1           1\n\
ATOM      1  Na  NAX A   1        nan     0.000   0.000  1.00  0.00          Na\n\
ATOM      2  Cl  CLX A   1        inf     0.000   0.000  1.00  0.00          Cl\n\
END\n";
    parse_checked(
        "pdb",
        parse_pdb_text,
        pdb_bad,
        &opts,
        "non-finite PDB coordinates",
    );
    let pdb_huge_serial =
        "ATOM 99999999  Na  NAX A9999       0.000   0.000   0.000  1.00  0.00          Na\nEND\n";
    parse_checked(
        "pdb",
        parse_pdb_text,
        pdb_huge_serial,
        &opts,
        "huge PDB serial",
    );

    // VESTA
    let vesta_bad = "#VESTA_FORMAT_VERSION 3.5.4\nTITLE\nbad\nCELLP\nnan 5 5 90 90 90\n0 0 0 0 0 0\nSTRUC\nC 0.0 0.0 0.0\n0 0 0 0 0 0 0\n";
    parse_checked(
        "vesta",
        parse_vesta_text,
        vesta_bad,
        &opts,
        "non-finite VESTA cell",
    );
    let vesta_nan_coords = "#VESTA_FORMAT_VERSION 3.5.4\nTITLE\nbad\nCELLP\n5 5 5 90 90 90\n0 0 0 0 0 0\nSTRUC\nC nan inf -inf\n0 0 0 0 0 0 0\n";
    parse_checked(
        "vesta",
        parse_vesta_text,
        vesta_nan_coords,
        &opts,
        "non-finite VESTA coordinates",
    );
}

#[test]
fn cif_symmetry_operations_with_nonfinite_components_are_safe() {
    let opts = ParseOptions::default();
    let text = format!(
        "{}_symmetry_Int_Tables_number 225\n\
loop_\n\
_symmetry_equiv_pos_as_xyz\n\
'x,y,z'\n\
'nan,nan,nan'\n\
'inf,x,y'\n\
'1e999+x,y,z'\n\
'x, 1/0 + y, z'\n\
'x,y,z'\n\
{CIF_ONE_NA}",
        cif_header()
    );
    parse_checked(
        "cif",
        parse_cif_text,
        &text,
        &opts,
        "non-finite symmetry operations",
    );
    // Each line is also valid input for the standalone symmetry parser.
    for op in [
        "nan,nan,nan",
        "inf,x,y",
        "1e999+x,y,z",
        "x, 1/0 + y, z",
        "x,y,z",
    ] {
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parse_symmetry_operation(op)));
        match outcome {
            Err(payload) => panic!(
                "parse_symmetry_operation panicked on {op:?}: {}",
                panic_message(payload.as_ref())
            ),
            Ok(Ok(parsed)) => {
                check!(
                    parsed.t.iter().all(|value| value.is_finite()),
                    &format!(
                        "parsed symmetry op {op:?} has finite translation {:?}",
                        parsed.t
                    )
                );
                for row in &parsed.r {
                    for value in row {
                        check!(
                            value.abs() <= 8,
                            &format!("parsed symmetry op {op:?} has bounded rotation coefficient {value}")
                        );
                    }
                }
            }
            Ok(Err(_)) => {}
        }
    }
}

// ---------------------------------------------------------------- max_sites cap
#[test]
fn max_sites_is_enforced() {
    let defaults = ParseOptions::default();
    check_eq!(defaults.max_sites, 100_000, "default max_sites cap is 100k");

    // Site-list cap: 30 explicit sites with max_sites=5.
    let opts = ParseOptions {
        max_sites: 5,
        ..ParseOptions::default()
    };
    let text = cif_many_atoms(30);
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parse_cif_text(&text, &opts)));
    match outcome {
        Err(payload) => panic!(
            "CIF parser panicked on max_sites input: {}",
            panic_message(payload.as_ref())
        ),
        Ok(Ok(structure)) => {
            check!(
                structure.sites.len() <= 5,
                &format!("sites capped at max_sites=5, got {}", structure.sites.len())
            );
            check!(
                structure.atoms.len() <= 5,
                &format!("atoms capped at max_sites=5, got {}", structure.atoms.len())
            );
            check!(!structure.atoms.is_empty(), "cap keeps the leading sites");
            check!(
                structure.truncated,
                "truncated flag set when the site list is capped"
            );
            assert_structure_invariants(&structure, "max_sites=5", 5);
        }
        Ok(Err(error)) => panic!("expected C++-style truncation, parser rejected: {error}"),
    }

    // Symmetry-expansion cap: halite has 2 sites x 192 operations = 8 atoms, so
    // max_sites=5 must truncate the expanded atom list.
    let halite_text = read_text(&library_dir().join("halite.cif"));
    let opts = ParseOptions {
        max_sites: 5,
        ..ParseOptions::default()
    };
    let outcome =
        std::panic::catch_unwind(AssertUnwindSafe(|| parse_cif_text(&halite_text, &opts)));
    match outcome {
        Err(payload) => panic!(
            "CIF parser panicked on expansion cap: {}",
            panic_message(payload.as_ref())
        ),
        Ok(Ok(structure)) => {
            check!(
                structure.atoms.len() <= 5,
                &format!(
                    "expanded atoms capped at max_sites=5, got {}",
                    structure.atoms.len()
                )
            );
            check!(
                structure.truncated,
                "truncated flag set when expansion is capped"
            );
            assert_structure_invariants(&structure, "expansion cap", 5);
        }
        Ok(Err(error)) => {
            panic!("expected C++-style expansion truncation, parser rejected: {error}")
        }
    }

    // 30 atoms with default options parse in full and are not marked truncated.
    let full = parse_cif_text(&cif_many_atoms(30), &ParseOptions::default())
        .expect("30-atom CIF parses with default options");
    check_eq!(full.sites.len(), 30, "30 explicit sites kept");
    check_eq!(full.atoms.len(), 30, "30 atoms expanded");
    check!(!full.truncated, "30 atoms are below the 100k cap");

    // A 2000-row atom loop stays well below the default cap.
    let large = parse_cif_text(&cif_many_atoms(2000), &ParseOptions::default())
        .expect("2000-atom CIF parses with default options");
    check_eq!(large.atoms.len(), 2000, "2000 atoms expanded");
    check!(!large.truncated, "2000 atoms below the 100k cap");
}

#[test]
fn cif_operation_bomb_is_bounded() {
    // 3000 distinct non-identity operations for one site: without a cap this
    // would expand to 3000 atoms; max_sites=1000 must bound the result.
    let mut text = String::from(
        "data_ops\n\
_cell_length_a 5\n\
_cell_length_b 5\n\
_cell_length_c 5\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
loop_\n\
_symmetry_equiv_pos_as_xyz\n",
    );
    for index in 0..3000 {
        text.push_str(&format!("'x+{index}/3000,y,z'\n"));
    }
    text.push_str(
        "loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
Na1 Na 0.1 0.2 0.3\n",
    );
    let opts = ParseOptions {
        max_sites: 100,
        ..ParseOptions::default()
    };
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parse_cif_text(&text, &opts)));
    match outcome {
        Err(payload) => panic!(
            "CIF parser panicked on 3000-operation input: {}",
            panic_message(payload.as_ref())
        ),
        Ok(Ok(structure)) => {
            check!(
                structure.atoms.len() <= 100,
                &format!(
                    "operation bomb capped at max_sites, got {} atoms",
                    structure.atoms.len()
                )
            );
            check!(
                structure.symmetry_ops.len() <= 2048,
                &format!(
                    "explicit symmetry operations capped at 2048, got {}",
                    structure.symmetry_ops.len()
                )
            );
            check!(
                structure.truncated,
                "operation-bomb truncation is flagged (atoms={}, sites={}, ops={})",
                structure.atoms.len(),
                structure.sites.len(),
                structure.symmetry_ops.len()
            );
            assert_structure_invariants(&structure, "operation bomb", 100);
        }
        Ok(Err(_)) => {
            // Rejecting an implausible operation list outright is also safe.
        }
    }
}

// ---------------------------------------------------------------- file loader limits & paths
#[test]
fn file_loader_handles_missing_binary_and_invalid_paths_safely() {
    let temp = TempDir::new("loader");

    // Missing file.
    let missing = temp.join("does-not-exist.cif");
    check!(
        load_structure_file(&missing, &ParseOptions::default()).is_err(),
        "missing file rejected"
    );
    check!(
        read_text_file(&missing).is_err(),
        "read_text_file rejects missing file"
    );

    // Directory instead of a file.
    check!(
        load_structure_file(temp.path(), &ParseOptions::default()).is_err(),
        "directory path rejected by loader"
    );
    check!(
        read_text_file(temp.path()).is_err(),
        "read_text_file rejects a directory"
    );

    // Empty path.
    check!(
        load_structure_file(std::path::Path::new(""), &ParseOptions::default()).is_err(),
        "empty path rejected by loader"
    );
    check!(
        read_text_file(std::path::Path::new("")).is_err(),
        "read_text_file rejects empty path"
    );

    // A .cif file full of NUL bytes / binary garbage is rejected without panicking.
    let binary_path = temp.join("binary.cif");
    let mut bytes: Vec<u8> = Vec::new();
    for index in 0..4096u32 {
        bytes.push((index.wrapping_mul(37) & 0xFF) as u8);
    }
    bytes.extend_from_slice(b"\n\xFF\xFE\x00data_x\n_cell_length_a 5\n");
    std::fs::write(&binary_path, &bytes).expect("write binary file");
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        load_structure_file(&binary_path, &ParseOptions::default())
    }));
    match outcome {
        Err(payload) => panic!(
            "loader panicked on binary .cif: {}",
            panic_message(payload.as_ref())
        ),
        Ok(Ok(structure)) => assert_structure_invariants(
            &structure,
            "binary .cif",
            ParseOptions::default().max_sites,
        ),
        Ok(Err(_)) => {}
    }

    // Invalid UTF-8 with a valid-looking XYZ payload: the loader must not panic
    // and invalid output must still be a well-formed String.
    let invalid_utf8 = temp.join("invalid_utf8.xyz");
    let mut raw: Vec<u8> = vec![0xFF, 0xFE, 0x00, b'3', b'\n', 0x80, 0x81, b'\n'];
    raw.extend_from_slice(b"O 0 0 0\nH 0.7 0.6 0\nH -0.7 0.6 0\n");
    std::fs::write(&invalid_utf8, &raw).expect("write invalid UTF-8 file");
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let text_result = read_text_file(&invalid_utf8);
        let structure_result = load_structure_file(&invalid_utf8, &ParseOptions::default());
        (text_result, structure_result)
    }));
    match outcome {
        Err(payload) => panic!(
            "loader panicked on invalid UTF-8: {}",
            panic_message(payload.as_ref())
        ),
        Ok((text_result, structure_result)) => {
            if let Ok(text) = text_result {
                check!(
                    !text.is_empty(),
                    "invalid UTF-8 text is synthesized lossily, not empty"
                );
            }
            if let Ok(structure) = structure_result {
                assert_structure_invariants(&structure, "invalid UTF-8 XYZ", 100_000);
            }
        }
    }

    // UTF-8 BOM followed by a valid CIF loads like the plain file (C++ ReadTextFile
    // tolerates BOM).
    let halite_text = read_text(&library_dir().join("halite.cif"));
    let bom_path = temp.join("bom_halite.cif");
    std::fs::write(&bom_path, format!("\u{feff}{halite_text}")).expect("write BOM CIF");
    let bom_loaded = load_path(&bom_path);
    check_eq!(
        bom_loaded.atoms.len(),
        8,
        "BOM-prefixed CIF loads halite (8 atoms)"
    );

    // A valid asset reads back as text.
    let text = read_text_file(&library_dir().join("halite.cif")).expect("read halite.cif text");
    check!(
        text.contains("data_9003308"),
        "read_text_file returns the CIF text"
    );
}

#[test]
fn file_loader_rejects_oversized_input() {
    // DESIGN.md: file loaders cap input size at 64 MiB. Create a sparse file of
    // 64 MiB + 1 byte so the test is fast and does not allocate 64 MiB of RAM.
    let temp = TempDir::new("oversize");
    let oversize = temp.join("oversize.cif");
    let file = std::fs::File::create(&oversize).expect("create sparse oversize file");
    file.set_len(64 * 1024 * 1024 + 1)
        .expect("set sparse file length");
    drop(file);
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let text_result = read_text_file(&oversize);
        let structure_result = load_structure_file(&oversize, &ParseOptions::default());
        (text_result, structure_result)
    }));
    match outcome {
        Err(payload) => panic!(
            "loader panicked on 64 MiB + 1 byte file: {}",
            panic_message(payload.as_ref())
        ),
        Ok((text_result, structure_result)) => {
            check!(
                text_result.is_err(),
                "read_text_file rejects a file larger than 64 MiB"
            );
            check!(
                structure_result.is_err(),
                "load_structure_file rejects a file larger than 64 MiB"
            );
        }
    }
}

#[test]
fn export_functions_fail_gracefully_on_bad_paths() {
    let temp = TempDir::new("export-bad");
    let halite = load_library("halite.cif");
    let dir = temp.path();

    // Writing "into" a directory must fail with an error, not panic.
    check!(
        save_structure_to_cif(&halite, dir).is_err(),
        "save CIF into a directory returns Err"
    );
    check!(
        save_structure_to_xyz(&halite, dir).is_err(),
        "save XYZ into a directory returns Err"
    );
    check!(
        save_structure_to_poscar(&halite, dir).is_err(),
        "save POSCAR into a directory returns Err"
    );
    check!(
        save_structure_to_pdb(&halite, dir).is_err(),
        "save PDB into a directory returns Err"
    );

    // Nested missing parent directory must fail cleanly.
    let nested = temp.join("missing-parent").join("deeper").join("out.cif");
    check!(
        save_structure_to_cif(&halite, &nested).is_err(),
        "save CIF into a missing directory returns Err"
    );

    // XRD CSV to a directory / missing directory fails cleanly.
    let pattern = compute_powder_xrd(&halite, &XrdParams::default());
    check!(
        export_xrd_csv(&pattern, dir).is_err(),
        "XRD CSV export into a directory returns Err"
    );
    check!(
        export_xrd_csv(&pattern, &nested).is_err(),
        "XRD CSV export into a missing directory returns Err"
    );
}

// ---------------------------------------------------------------- content sniffing
#[test]
fn loader_content_sniffing_matches_cpp() {
    // C++ LoadStructureFile dispatches on the file extension, then falls back
    // to content sniffing for unknown extensions or mismatched content.
    let temp = TempDir::new("sniff");
    let halite_text = read_text(&library_dir().join("halite.cif"));
    let mystery = temp.join("mystery.dat");
    std::fs::write(&mystery, &halite_text).expect("write mystery.dat");
    match load_structure_file(&mystery, &ParseOptions::default()) {
        Ok(structure) => {
            check_eq!(
                structure.atoms.len(),
                8,
                "content-sniffed CIF (as .dat) has 8 atoms"
            );
            check_eq!(structure.bonds.len(), 24, "content-sniffed CIF bonds built");
        }
        Err(error) => panic!("loader failed to content-sniff a CIF stored as .dat: {error}"),
    }

    // A .cif name holding POSCAR content should still be sniffed as POSCAR or
    // rejected; it must never panic.
    let poscar_text = read_text(&examples_dir().join("si-diamond.vasp"));
    let mislabeled = temp.join("actually_poscar.cif");
    std::fs::write(&mislabeled, &poscar_text).expect("write mislabeled POSCAR");
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        load_structure_file(&mislabeled, &ParseOptions::default())
    }));
    match outcome {
        Err(payload) => panic!(
            "loader panicked on mislabeled content: {}",
            panic_message(payload.as_ref())
        ),
        Ok(Ok(structure)) => assert_structure_invariants(&structure, "mislabeled POSCAR", 100_000),
        Ok(Err(_)) => {}
    }
}

// ---------------------------------------------------------------- library name / index hardening
#[test]
fn library_file_names_and_index_rows_are_sanitized() {
    let hostile_names = [
        "",
        "   ",
        "../secret.cif",
        "..\\secret.cif",
        "sub/quartz.cif",
        "sub\\quartz.cif",
        "C:quartz.cif",
        "C:\\quartz.cif",
        "/etc/passwd.cif",
        "\\\\server\\share\\x.cif",
        "quartz.cif\0",
        "quartz.txt",
        "quartz.cif.exe",
        "..",
        ".",
        "a/../quartz.cif",
        "\u{0007}quartz.cif",
        "quartz.cif/../../x",
        "quartz.cif..cif",
        "..cif",
    ];
    for name in hostile_names {
        check!(
            safe_library_file_name(name).is_none(),
            &format!("safe_library_file_name rejects {name:?}")
        );
    }
    let long_name = format!("{}.cif", "a".repeat(500));
    check!(
        safe_library_file_name(&long_name).is_none(),
        "safe_library_file_name rejects over-long names"
    );
    // Whitespace padding around a safe basename may be trimmed and returned in
    // normalised form; whatever comes back must itself be a safe basename.
    for padded in [" quartz.cif ", "quartz.cif\n", "\tquartz.cif\r\n"] {
        if let Some(name) = safe_library_file_name(padded) {
            check_eq!(
                name,
                "quartz.cif".to_string(),
                "padded basename is normalised"
            );
        }
    }
    check_eq!(
        safe_library_file_name("quartz.cif"),
        Some("quartz.cif".to_string()),
        "safe_library_file_name accepts quartz.cif"
    );
    check_eq!(
        safe_library_file_name("cod-9003308.cif"),
        Some("cod-9003308.cif".to_string()),
        "safe_library_file_name accepts cod-9003308.cif"
    );

    // Hostile index rows: traversal, absolute paths, drive prefixes, wrong
    // extensions, NUL bytes, control characters, short rows and empty names are
    // all dropped; only the two legitimate rows survive.
    let hostile_index = "file\tzh\ten\tformula\tspace_group\tcod\n\
quartz.cif\t石英\tQuartz\tSiO₂\tP 32 2 1\t9013321\n\
../evil.cif\tx\tEvil\tX\tP 1\t1\n\
..\\evil.cif\tx\tEvil2\tX\tP 1\t2\n\
sub/quartz.cif\tx\tSub\tX\tP 1\t3\n\
C:quartz.cif\tx\tDrive\tX\tP 1\t4\n\
/abs/quartz.cif\tx\tAbs\tX\tP 1\t5\n\
quartz.cif.exe\tx\tExe\tX\tP 1\t6\n\
../../../../Windows/win.ini\tx\tWin\tX\tP 1\t7\n\
\u{0000}evil.cif\tx\tNul\tX\tP 1\t8\n\
evil.cif\t\t\t\t\t\n\
badrow\n\
line\twith\tonly\t4\tcols\n\
second.cif\t第二\tSecond\tFe2 O3\tP 1\t42\n";
    let entries = parse_library_index(hostile_index);
    check_eq(
        entries.len(),
        2,
        "hostile index rows dropped, legitimate rows kept",
    );
    let files: Vec<&str> = entries.iter().map(|entry| entry.file.as_str()).collect();
    check_eq(
        files,
        vec!["quartz.cif", "second.cif"],
        "only safe base names survive",
    );
    for entry in &entries {
        check_eq(
            safe_library_file_name(&entry.file),
            Some(entry.file.clone()),
            &format!("parsed index file {:?} is safe", entry.file),
        );
    }
    check_eq(
        entries[1].en.clone(),
        "Second".to_string(),
        "second row fields parsed",
    );
    check_eq(
        entries[1].cod.clone(),
        "42".to_string(),
        "second row COD parsed",
    );
    // filter_library on hostile entries never panics or matches an unsafe path.
    let filtered = filter_library(&entries, "../");
    check!(filtered.is_empty(), "traversal query matches nothing");

    // The real shipped index parses to 263 safe entries (checked in detail by
    // parity_library.rs); repeating the safety property here keeps the
    // hardening guarantee independent of the corpus test.
    let shipped = parse_library_index(&read_text(&library_dir().join("index.tsv")));
    check_eq!(shipped.len(), 263, "shipped index yields 263 safe entries");
    for entry in &shipped {
        check!(
            safe_library_file_name(&entry.file).is_some(),
            &format!("shipped index entry {:?} is a safe basename", entry.file)
        );
        check!(
            !entry.file.contains("..") && !entry.file.contains('/') && !entry.file.contains('\\'),
            &format!(
                "shipped index entry {:?} has no path components",
                entry.file
            )
        );
    }
}

// ---------------------------------------------------------------- symmetry / element token fuzz
#[test]
fn symmetry_operation_parser_never_panics() {
    let long_op = format!("{}x,y,z", " ".repeat(100_000));
    let hostile = [
        "",
        " ",
        "x,y,z",
        "x,y,z,",
        "x,y",
        "x",
        "NONSENSE",
        "nan,nan,nan",
        "inf,inf,inf",
        "1e999+x,y,z",
        "x+1/0,y,z",
        "2x,y,z",
        "x,y,z;",
        "((((x,y,z",
        "-x,-y,-z",
        long_op.as_str(),
    ];
    for text in hostile {
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| parse_symmetry_operation(text)));
        match outcome {
            Err(payload) => panic!(
                "parse_symmetry_operation panicked on {}: {}",
                preview(text),
                panic_message(payload.as_ref())
            ),
            Ok(Ok(op)) => {
                check!(
                    op.t.iter().all(|value| value.is_finite()),
                    &format!(
                        "parsed symmetry op {} has finite translation",
                        preview(text)
                    )
                );
                for row in &op.r {
                    for value in row {
                        check!(
                            value.abs() <= 8,
                            &format!(
                                "parsed symmetry op {} has bounded rotation coefficients",
                                preview(text)
                            )
                        );
                    }
                }
            }
            Ok(Err(_)) => {}
        }
    }
    for seed in 1u64..=64 {
        let mut rng = Rng64::new(seed);
        let text = pseudo_random_text(&mut rng, 24);
        let outcome =
            std::panic::catch_unwind(AssertUnwindSafe(|| parse_symmetry_operation(&text)));
        match outcome {
            Err(payload) => panic!(
                "parse_symmetry_operation panicked on fuzz seed {seed} ({}): {}",
                preview(&text),
                panic_message(payload.as_ref())
            ),
            Ok(Ok(op)) => {
                check!(
                    op.t.iter().all(|value| value.is_finite()),
                    &format!("fuzz seed {seed} produced finite translation")
                );
            }
            Ok(Err(_)) => {}
        }
    }
}

#[test]
fn element_token_resolver_never_panics() {
    let long_alpha = "A".repeat(100_000);
    let long_digits = "9".repeat(100_000);
    let hostile = [
        "",
        " ",
        "x",
        "Xx",
        "UNK",
        "Dummy",
        "D",
        "T",
        "D1",
        "T2",
        "Fe3+",
        "OW1",
        "Na+",
        "Cl-",
        "119",
        "0",
        "-1",
        "999999999999999999999999",
        "碳",
        "💎",
        long_alpha.as_str(),
        long_digits.as_str(),
    ];
    for raw in hostile {
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| resolve_element_token(raw)));
        let (z, symbol) = match outcome {
            Err(payload) => panic!(
                "resolve_element_token panicked on {}: {}",
                preview(raw),
                panic_message(payload.as_ref())
            ),
            Ok(result) => result,
        };
        check!(
            (0..=118).contains(&z),
            &format!(
                "resolve_element_token({}) returned out-of-range z={z}",
                preview(raw)
            )
        );
        if z == 0 {
            check!(
                symbol.is_empty(),
                &format!(
                    "unknown token {} yields an empty symbol, got {symbol:?}",
                    preview(raw)
                )
            );
        } else {
            let found = crystal_core::find_element_by_symbol(&symbol);
            check!(
                found.map(|info| info.z) == Some(z),
                &format!(
                    "resolve_element_token({}) symbol {symbol:?} does not match z={z}",
                    preview(raw)
                )
            );
        }
    }
    for seed in 1u64..=48 {
        let mut rng = Rng64::new(seed);
        let text = pseudo_random_text(&mut rng, 8);
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| resolve_element_token(&text)));
        match outcome {
            Err(payload) => panic!(
                "resolve_element_token panicked on fuzz seed {seed} ({}): {}",
                preview(&text),
                panic_message(payload.as_ref())
            ),
            Ok((z, symbol)) => {
                check!(
                    (0..=118).contains(&z),
                    &format!("fuzz seed {seed} returned out-of-range z={z}")
                );
                if z == 0 {
                    check!(
                        symbol.is_empty(),
                        &format!("fuzz seed {seed} unknown token has empty symbol")
                    );
                }
            }
        }
    }
}

#[test]
fn space_group_lookup_functions_never_panic() {
    let long_symbol = "F m -3 m ".repeat(10_000);
    for symbol in [
        "",
        " ",
        "not a group",
        "F m -3 m",
        "Fd-3m :2",
        "#227",
        "#999",
        "#-1",
        "P 1 21/c 1",
        "x".repeat(5000).as_str(),
        long_symbol.as_str(),
    ] {
        let outcome =
            std::panic::catch_unwind(AssertUnwindSafe(|| space_group_number_from_symbol(symbol)));
        let number = match outcome {
            Err(payload) => panic!(
                "space_group_number_from_symbol panicked on {}: {}",
                preview(symbol),
                panic_message(payload.as_ref())
            ),
            Ok(number) => number,
        };
        check!(
            (0..=230).contains(&number),
            &format!("symbol lookup returned out-of-range number {number}")
        );

        let outcome =
            std::panic::catch_unwind(AssertUnwindSafe(|| space_group_setting_from_hall(symbol)));
        let setting = match outcome {
            Err(payload) => panic!(
                "space_group_setting_from_hall panicked on {}: {}",
                preview(symbol),
                panic_message(payload.as_ref())
            ),
            Ok(setting) => setting,
        };
        check!(
            setting == -1 || (setting >= 0 && (setting as usize) < space_group_setting_count()),
            &format!("hall lookup returned invalid setting index {setting}")
        );
    }
    for seed in 1u64..=48 {
        let mut rng = Rng64::new(seed);
        let text = pseudo_random_text(&mut rng, 16);
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            (
                space_group_number_from_symbol(&text),
                space_group_setting_from_hall(&text),
            )
        }));
        match outcome {
            Err(payload) => panic!(
                "space group lookup panicked on fuzz seed {seed} ({}): {}",
                preview(&text),
                panic_message(payload.as_ref())
            ),
            Ok((number, setting)) => {
                check!(
                    (0..=230).contains(&number),
                    &format!("fuzz seed {seed} number {number} bounded")
                );
                check!(
                    setting == -1
                        || (setting >= 0 && (setting as usize) < space_group_setting_count()),
                    &format!("fuzz seed {seed} setting {setting} bounded")
                );
            }
        }
    }
}

// ---------------------------------------------------------------- analysis on degenerate structures
fn structure_with_nonfinite_atom() -> Structure {
    let mut cell = Cell::default();
    cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cell");
    let mut bad = Structure::default();
    bad.cell = cell;
    bad.periodic = true;
    bad.format = crystal_core::SourceFormat::Cif;
    bad.atoms = vec![
        Atom {
            frac: DVec3::new(f64::NAN, 0.0, 0.0),
            cart: DVec3::new(f64::NAN, 0.0, 0.0),
            z: 11,
            site: 0,
            sym_op: 0,
            occupancy: 1.0,
            generated: false,
        },
        Atom {
            frac: DVec3::new(0.5, 0.5, 0.5),
            cart: cell.to_cart(DVec3::new(0.5, 0.5, 0.5)),
            z: 17,
            site: 0,
            sym_op: 0,
            occupancy: 1.0,
            generated: false,
        },
    ];
    bad
}

#[test]
fn analysis_on_empty_and_degenerate_structures_does_not_panic() {
    let empty = Structure::default();
    let bad = structure_with_nonfinite_atom();

    // Empty structure through every analysis entry point.
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let xrd = compute_powder_xrd(&empty, &XrdParams::default());
        check!(
            xrd.profile.iter().all(|value| value.is_finite()),
            "empty-structure XRD profile is finite"
        );
        check!(xrd.peaks.is_empty(), "empty-structure XRD has no peaks");
        let rdf = compute_rdf(&empty, &RdfParams::default());
        check!(
            rdf.r.len() == rdf.g.len(),
            "empty-structure RDF arrays match"
        );
        let metrics = compute_crystal_metrics(&empty);
        check!(
            metrics.density_gcm3.is_finite(),
            "empty-structure density is finite"
        );
        let saed = compute_saed_pattern(&empty, &SaedParams::default());
        check!(saed.spots.len() <= 1, "empty-structure SAED has no spots");
        check!(analyze_polyhedra(&empty, &[]).is_empty(), "empty polyhedra");
        check!(
            analyze_polyhedra(&empty, &[11, 17]).is_empty(),
            "empty polyhedra for elements"
        );
        check!(
            compute_site_multiplicities(&empty).is_empty(),
            "empty multiplicities"
        );
        let supercell = make_supercell_structure(&empty, IVec3::new(2, 2, 2));
        check!(supercell.atoms.is_empty(), "empty supercell stays empty");
        let mut wrapped = empty.clone();
        wrap_atoms_to_unit_cell(&mut wrapped);
        let mut centered = empty.clone();
        center_molecule_structure(&mut centered);
        let (bonds, report) = build_periodic_bonds(&empty, &BondingOptions::default());
        check!(bonds.is_empty(), "empty structure has no bonds");
        check!(
            report.accepted == 0,
            "empty structure bonding report is zero"
        );
        let topo = analyze_topology(&empty, &[]);
        check_eq!(topo.full_nets, 0, "empty topology has no nets");
        let local = analyze_site(&topo, 0);
        check!(
            local.shells.iter().all(|&shell| shell == 0),
            "empty topology site has zero shells"
        );
        check_eq!(local.ring, 0, "empty topology site has no ring");
        let local_negative = analyze_site(&topo, -1);
        check!(
            local_negative.shells.iter().all(|&shell| shell == 0),
            "negative atom index returns zero shells"
        );
        let text = write_net_edges(&empty, &[]);
        check!(text.len() < 10_000_000, "write_net_edges output is bounded");
        let _ = read_net_edges("", &empty);
        let garbage = "CrystalLens-net 1\nsites 999\nedge 1 2 3 4 5\nedge -1 -2 999999999999 0 0\n";
        let parsed = read_net_edges(garbage, &empty);
        if let Ok(edges) = parsed {
            check!(
                edges.len() <= 8,
                "garbage clnet yields a bounded edge list, got {}",
                edges.len()
            );
        }
        match build_scene(&empty, &SceneParams::default()) {
            Ok(scene) => {
                check!(scene.atoms.is_empty(), "empty structure scene has no atoms");
                check!(scene.bonds.is_empty(), "empty structure scene has no bonds");
            }
            Err(_) => {}
        }
        let _ = build_lattice_plane_mesh(
            &Cell::default(),
            IVec3::new(1, 1, 1),
            &LatticePlaneSpec::default(),
        );
        let reciprocal = compute_reciprocal_metrics(&Cell::default());
        check!(
            !reciprocal.valid
                || (reciprocal.a_star.is_finite()
                    && reciprocal.b_star.is_finite()
                    && reciprocal.c_star.is_finite()
                    && reciprocal.volume_star.is_finite()),
            "reciprocal metrics for default cell are finite when valid"
        );
    }));
    check!(
        outcome.is_ok(),
        &format!(
            "empty-structure analysis panicked: {}",
            outcome
                .err()
                .map(|p| panic_message(p.as_ref()))
                .unwrap_or_default()
        )
    );

    // Structure containing a non-finite atom position.
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let xrd = compute_powder_xrd(&bad, &XrdParams::default());
        check!(
            xrd.peaks.len() <= 200_000,
            "non-finite XRD result is bounded"
        );
        let _ = compute_rdf(&bad, &RdfParams::default());
        let _ = compute_crystal_metrics(&bad);
        let _ = compute_saed_pattern(&bad, &SaedParams::default());
        let _ = analyze_polyhedra(&bad, &[11, 17]);
        let _ = compute_site_multiplicities(&bad);
        let (bonds, _) = build_periodic_bonds(&bad, &BondingOptions::default());
        let bad_bonds: Vec<&crystal_core::Bond> = bonds
            .iter()
            .filter(|bond| {
                !bond.length.is_finite() || bond.a >= bad.atoms.len() || bond.b >= bad.atoms.len()
            })
            .collect();
        check!(
            bad_bonds.is_empty(),
            "bonds built from non-finite atoms stay finite and in range: {:?}",
            bad_bonds
        );
        let _ = analyze_topology(&bad, &[]);
        let _ = make_supercell_structure(&bad, IVec3::new(2, 2, 2));
        let mut wrapped = bad.clone();
        wrap_atoms_to_unit_cell(&mut wrapped);
        let mut centered = bad.clone();
        center_molecule_structure(&mut centered);
        let _ = build_scene(&bad, &SceneParams::default());
    }));
    check!(
        outcome.is_ok(),
        &format!(
            "non-finite-atom analysis panicked: {}",
            outcome
                .err()
                .map(|p| panic_message(p.as_ref()))
                .unwrap_or_default()
        )
    );
}

#[test]
fn degenerate_cell_and_plane_inputs_are_safe() {
    let mut cubic = Cell::default();
    cubic
        .set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cubic");

    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // Zero and huge Miller indices.
        for (h, k, l) in [
            (0, 0, 0),
            (i32::MAX, 0, 0),
            (i32::MIN, i32::MIN, i32::MIN),
            (-1, 0, 0),
        ] {
            let d = interplanar_spacing(&cubic, h, k, l);
            check!(
                d.is_finite() || d.is_nan(),
                "interplanar spacing returns a value without panicking"
            );
            let angle = interplanar_angle_degrees(&cubic, h, k, l, 1, 1, 1);
            check!(
                angle.is_finite() || angle.is_nan(),
                "interplanar angle returns a value without panicking"
            );
            let spec = LatticePlaneSpec {
                h,
                k,
                l,
                ..LatticePlaneSpec::default()
            };
            let mesh = build_lattice_plane_mesh(&cubic, IVec3::new(2, 2, 2), &spec);
            if let Some(mesh) = mesh {
                check!(
                    mesh.polygon
                        .iter()
                        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()),
                    &format!("mesh for hkl=({h},{k},{l}) has finite polygon vertices")
                );
                check!(
                    mesh.normal.x.is_finite()
                        && mesh.normal.y.is_finite()
                        && mesh.normal.z.is_finite(),
                    &format!("mesh for hkl=({h},{k},{l}) has a finite normal")
                );
            }
        }

        // Non-finite offsets.
        for offset in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0e30, -1.0e30] {
            let spec = LatticePlaneSpec {
                h: 1,
                k: 1,
                l: 1,
                offset,
                ..LatticePlaneSpec::default()
            };
            if let Some(mesh) = build_lattice_plane_mesh(&cubic, IVec3::new(2, 2, 2), &spec) {
                check!(
                    mesh.polygon
                        .iter()
                        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()),
                    &format!("mesh with offset {offset} has finite polygon vertices")
                );
            }
        }

        // Invalid / degenerate cells.
        let invalid = Cell::default();
        for (h, k, l) in [(1, 0, 0), (0, 0, 0), (3, -2, 1)] {
            let d = interplanar_spacing(&invalid, h, k, l);
            let _ = d;
            let _ = interplanar_angle_degrees(&invalid, h, k, l, 1, 0, 0);
            let _ = build_lattice_plane_mesh(
                &invalid,
                IVec3::new(2, 2, 2),
                &LatticePlaneSpec::default(),
            );
        }
        let _ = compute_reciprocal_metrics(&invalid);

        // Dihedral angles with zero / collinear / non-finite points.
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let _ = compute_dihedral_degrees(zero, zero, zero, zero);
        let _ = compute_dihedral_degrees(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
        );
        let nan = Vec3::new(f32::NAN, 0.0, 0.0);
        let _ = compute_dihedral_degrees(
            nan,
            zero,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
        );
    }));
    check!(
        outcome.is_ok(),
        &format!(
            "degenerate cell/plane input panicked: {}",
            outcome
                .err()
                .map(|p| panic_message(p.as_ref()))
                .unwrap_or_default()
        )
    );
}

#[test]
fn hostile_analysis_parameters_terminate_with_finite_output() {
    let halite = load_library("halite.cif");

    // XRD parameter abuse: zero/negative/NaN wavelength, inverted or NaN range,
    // zero/negative profile step, zero FWHM, out-of-range eta, zero/huge caps.
    let cases: Vec<(&str, XrdParams)> = vec![
        (
            "wavelength zero",
            XrdParams {
                wavelength: 0.0,
                ..XrdParams::default()
            },
        ),
        (
            "wavelength negative",
            XrdParams {
                wavelength: -1.0,
                ..XrdParams::default()
            },
        ),
        (
            "wavelength NaN",
            XrdParams {
                wavelength: f64::NAN,
                ..XrdParams::default()
            },
        ),
        (
            "wavelength inf",
            XrdParams {
                wavelength: f64::INFINITY,
                ..XrdParams::default()
            },
        ),
        (
            "inverted range",
            XrdParams {
                two_theta_min: 90.0,
                two_theta_max: 5.0,
                ..XrdParams::default()
            },
        ),
        (
            "NaN range",
            XrdParams {
                two_theta_min: f64::NAN,
                two_theta_max: f64::NAN,
                ..XrdParams::default()
            },
        ),
        (
            "zero step",
            XrdParams {
                profile_step: 0.0,
                ..XrdParams::default()
            },
        ),
        (
            "negative step",
            XrdParams {
                profile_step: -0.1,
                ..XrdParams::default()
            },
        ),
        (
            "zero fwhm",
            XrdParams {
                fwhm: 0.0,
                ..XrdParams::default()
            },
        ),
        (
            "eta out of range",
            XrdParams {
                eta: 5.0,
                ..XrdParams::default()
            },
        ),
        (
            "max reflections zero",
            XrdParams {
                max_reflections: 0,
                ..XrdParams::default()
            },
        ),
        (
            "max reflections huge",
            XrdParams {
                max_reflections: usize::MAX,
                ..XrdParams::default()
            },
        ),
        (
            "tiny profile step",
            XrdParams {
                profile_step: 1e-5,
                ..XrdParams::default()
            },
        ),
    ];
    for (label, params) in cases {
        let structure = halite.clone();
        let label = label.to_string();
        within_timeout(&format!("XRD hostile params ({label})"), 20, move || {
            let pattern = compute_powder_xrd(&structure, &params);
            assert!(
                pattern.profile.len() <= 2_000_000,
                "profile length {} is unbounded",
                pattern.profile.len()
            );
            assert!(
                pattern.peaks.len() <= 500_000,
                "peak count {} is unbounded",
                pattern.peaks.len()
            );
            assert!(
                pattern.profile.iter().all(|value| value.is_finite()),
                "profile contains non-finite samples"
            );
            for peak in &pattern.peaks {
                assert!(peak.two_theta.is_finite(), "peak 2theta is non-finite");
                assert!(peak.d_spacing.is_finite(), "peak d-spacing is non-finite");
                assert!(peak.intensity.is_finite(), "peak intensity is non-finite");
            }
        });
    }

    // SAED with a zero zone axis, huge reciprocal radius, zero/negative intensity threshold.
    let saed_cases: Vec<(&str, SaedParams)> = vec![
        (
            "zero zone axis",
            SaedParams {
                zone_axis: IVec3::new(0, 0, 0),
                ..SaedParams::default()
            },
        ),
        (
            "huge max inverse d",
            SaedParams {
                max_inv_d: 1.0e9,
                ..SaedParams::default()
            },
        ),
        (
            "negative max inverse d",
            SaedParams {
                max_inv_d: -1.0,
                ..SaedParams::default()
            },
        ),
        (
            "NaN max inverse d",
            SaedParams {
                max_inv_d: f64::NAN,
                ..SaedParams::default()
            },
        ),
        (
            "negative max index",
            SaedParams {
                max_index: -8,
                ..SaedParams::default()
            },
        ),
        (
            "huge max index",
            SaedParams {
                max_index: 1_000_000,
                ..SaedParams::default()
            },
        ),
        (
            "zero threshold",
            SaedParams {
                min_relative_intensity: 0.0,
                ..SaedParams::default()
            },
        ),
    ];
    for (label, params) in saed_cases {
        let structure = halite.clone();
        let label = label.to_string();
        within_timeout(&format!("SAED hostile params ({label})"), 20, move || {
            let pattern = compute_saed_pattern(&structure, &params);
            assert!(
                pattern.spots.len() <= 500_000,
                "SAED spot count {} is unbounded",
                pattern.spots.len()
            );
            for spot in &pattern.spots {
                assert!(
                    spot.gx.is_finite() && spot.gy.is_finite(),
                    "SAED spot coordinates are non-finite"
                );
                assert!(
                    spot.d_spacing.is_finite(),
                    "SAED spot d-spacing is non-finite"
                );
                assert!(
                    spot.rel_intensity.is_finite(),
                    "SAED spot intensity is non-finite"
                );
            }
        });
    }

    // Scene supercell far beyond max_atoms must be rejected or bounded quickly.
    let structure = halite.clone();
    within_timeout("scene huge supercell", 20, move || {
        let params = SceneParams {
            supercell: IVec3::new(64, 64, 64),
            max_atoms: 5_000,
            include_boundary: true,
            build_polyhedra: true,
            ..SceneParams::default()
        };
        match build_scene(&structure, &params) {
            Ok(scene) => {
                assert!(
                    scene.atoms.len() <= 5_000,
                    "scene atoms {} exceed max_atoms",
                    scene.atoms.len()
                );
                assert!(
                    scene.stats.truncated,
                    "over-budget scene sets stats.truncated"
                );
            }
            Err(_) => {}
        }
    });

    // Hostile supercell repetition counts are clamped to a bounded structure.
    let structure = halite.clone();
    within_timeout("supercell clamp", 20, move || {
        for reps in [
            IVec3::new(i32::MAX, i32::MAX, i32::MAX),
            IVec3::new(1000, 1000, 1000),
            IVec3::new(0, 0, 0),
            IVec3::new(-5, 2, 3),
        ] {
            let supercell = make_supercell_structure(&structure, reps);
            assert!(
                supercell.atoms.len() <= 4096,
                "make_supercell_structure({reps:?}) produced {} atoms; expected clamp to 8x8x8",
                supercell.atoms.len()
            );
            for atom in &supercell.atoms {
                assert!(
                    atom.frac.x.is_finite() && atom.frac.y.is_finite() && atom.frac.z.is_finite(),
                    "supercell atom has non-finite fractional coordinates"
                );
                assert!(
                    atom.cart.x.is_finite() && atom.cart.y.is_finite() && atom.cart.z.is_finite(),
                    "supercell atom has non-finite Cartesian coordinates"
                );
            }
        }
    });

    // Polyhedra with nonsense centre lists stay bounded and do not panic.
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        for centers in [
            vec![999, -1, 0],
            vec![i32::MIN, i32::MAX],
            vec![],
            vec![11, 11, 11, 17],
        ] {
            let metrics = analyze_polyhedra(&halite, &centers);
            check!(
                metrics.len() <= halite.atoms.len(),
                &format!("polyhedra metrics for {centers:?} are bounded to atoms")
            );
        }
        let rdf = compute_rdf(
            &halite,
            &RdfParams {
                r_min: -10.0,
                r_max: -1.0,
                bins: 0,
                sigma: f64::NAN,
            },
        );
        check!(
            rdf.r.len() == rdf.g.len(),
            "degenerate RDF parameters keep arrays aligned"
        );
        for value in &rdf.g {
            check!(
                value.is_finite(),
                "degenerate RDF parameters keep g(r) finite"
            );
        }
        let _ = compute_rdf(
            &halite,
            &RdfParams {
                r_min: 0.5,
                r_max: 1.0e9,
                bins: 1_000_000,
                sigma: 0.0,
            },
        );
    }));
    check!(
        outcome.is_ok(),
        &format!(
            "polyhedra / RDF edge cases panicked: {}",
            outcome
                .err()
                .map(|p| panic_message(p.as_ref()))
                .unwrap_or_default()
        )
    );
}
