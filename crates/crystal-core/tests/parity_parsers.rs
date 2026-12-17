//! Port of the parser/writer tests from
//! `source/crystalpp-1.7.0/tests/core_tests.cpp`: structure loads, CIF feature
//! resolution, VESTA/POSCAR/PDB/XYZ readers, export round trips and the parser
//! parts of `TestReviewRegressions`.

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    expand_structure_symmetry, parse_poscar_text, parse_vesta_text, refresh_structure,
    resolve_element_token, save_structure_to_cif, save_structure_to_pdb, save_structure_to_poscar,
    save_structure_to_xyz, AtomSite, DVec3, ParseOptions, SourceFormat, Structure,
};

// ---------------------------------------------------------------- fixtures
const CUBIC_HEADER: &str = "data_test\n\
_cell_length_a 5.640(2)\n\
_cell_length_b 5.640(2)\n\
_cell_length_c 5.640(2)\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n";

const NACL_SITES: &str = "loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
_atom_site_occupancy\n\
Na1 Na 0 0 0 1\n\
Cl1 Cl 0.5 0 0 1\n";

fn cif(text: &str) -> Structure {
    parse_cif_ok(text, "CIF fixture")
}

// ---------------------------------------------------------------- baseline loads
#[test]
fn structure_loads_match_cpp_baseline() {
    // TestStructure: halite (Na4Cl4) atoms=8 bonds=24 sg=F m -3 m
    let halite = load_library("halite.cif");
    check_eq(halite.atoms.len(), 8, "halite atoms");
    check_eq(halite.bonds.len(), 24, "halite bonds");
    check_eq(halite.space_group_name, "F m -3 m".to_string(), "halite SG");
    check_eq(halite.space_group_number, 225, "halite SG number");
    check_eq(halite.format, SourceFormat::Cif, "halite format");
    check!(!halite.bonds.is_empty(), "halite bonds built");

    // TestStructure: quartz (Si3O6) atoms=9 bonds=12 sg=P 32 2 1
    let quartz = load_library("quartz.cif");
    check_eq(quartz.atoms.len(), 9, "quartz atoms");
    check_eq(quartz.bonds.len(), 12, "quartz bonds");
    check_eq(quartz.space_group_name, "P 32 2 1".to_string(), "quartz SG");
    check_eq(quartz.space_group_number, 154, "quartz SG number");

    // TestStructure: diamond (8 sites + IT 227) atoms=8 bonds=16 sg=F d -3 m
    let diamond = load_example("diamond.cif");
    check_eq!(diamond.sites.len(), 8, "diamond sites");
    check_eq!(diamond.atoms.len(), 8, "diamond atoms");
    check_eq!(diamond.bonds.len(), 16, "diamond bonds");
    check_eq!(
        diamond.space_group_name,
        "F d -3 m".to_string(),
        "diamond SG"
    );
    check_eq!(diamond.space_group_number, 227, "diamond SG number");

    // TestStructure: water xyz atoms=3 bonds=2 sg= (empty)
    let water = load_example("water.xyz");
    check_eq!(water.atoms.len(), 3, "water atoms");
    check_eq!(water.bonds.len(), 2, "water bonds");
    check_eq!(water.space_group_name, String::new(), "water SG is empty");
    check_eq!(water.format, SourceFormat::Xyz, "water format");
    check!(!water.periodic, "XYZ molecule is non-periodic");

    // Other shipped examples used by the app load cleanly with their format.
    let benzene = load_example("benzene.xyz");
    check_eq!(benzene.atoms.len(), 12, "benzene.xyz atoms");
    check_eq!(benzene.format, SourceFormat::Xyz, "benzene.xyz format");
    check!(!benzene.periodic, "benzene.xyz non-periodic");

    let benzene_pdb = load_example("benzene.pdb");
    check_eq!(benzene_pdb.atoms.len(), 12, "benzene.pdb atoms");
    check_eq!(benzene_pdb.format, SourceFormat::Pdb, "benzene.pdb format");
    check!(!benzene_pdb.periodic, "benzene.pdb non-periodic");

    let nacl_vesta = load_example("nacl.vesta");
    check_eq!(nacl_vesta.atoms.len(), 8, "nacl.vesta atoms");
    check_eq!(nacl_vesta.bonds.len(), 24, "nacl.vesta bonds");
    check_eq!(nacl_vesta.format, SourceFormat::Vesta, "nacl.vesta format");
    check_eq!(nacl_vesta.space_group_number, 225, "nacl.vesta SG number");
    check_eq!(
        nacl_vesta.space_group_name,
        "F m -3 m".to_string(),
        "nacl.vesta SG"
    );
    check!(nacl_vesta.periodic, "nacl.vesta periodic");

    // Example CIFs shipped for the topology demos.
    let topo_diamond = load_topology_example("diamond.cif");
    check_eq!(topo_diamond.atoms.len(), 8, "topology diamond atoms");
    let cg_n = load_topology_example("cg-N.cif");
    check_eq!(cg_n.atoms.len(), 8, "cg-N atoms");
    check_eq!(cg_n.space_group_number, 199, "cg-N SG number");
}

// ---------------------------------------------------------------- CIF features
#[test]
fn cif_space_group_from_hm_symbol_only() {
    let cif_text = format!("{CUBIC_HEADER}_symmetry_space_group_name_H-M 'F m -3 m'\n{NACL_SITES}");
    let s = cif(&cif_text);
    check_eq!(s.atoms.len(), 8, "Fm-3m symbol expansion");
    check_eq!(s.space_group_number, 225, "Fm-3m symbol maps to 225");
    check_eq!(
        s.symmetry_ops.len(),
        192,
        "Fm-3m symbol provides 192 operations"
    );
}

#[test]
fn cif_space_group_from_it_number_only() {
    let cif_text = format!("{CUBIC_HEADER}_symmetry_Int_Tables_number 225\n{NACL_SITES}");
    let s = cif(&cif_text);
    check_eq!(s.atoms.len(), 8, "Fm-3m IT-number expansion");
    check_eq!(s.space_group_number, 225, "Fm-3m IT number");
}

#[test]
fn cif_space_group_from_hall_symbol_only() {
    let cif_text = format!("{CUBIC_HEADER}_space_group_name_Hall '-F 4 2 3'\n{NACL_SITES}");
    let s = cif(&cif_text);
    check_eq!(s.atoms.len(), 8, "Fm-3m Hall expansion");
    check_eq!(s.space_group_number, 225, "Hall '-F 4 2 3' maps to 225");
}

#[test]
fn cif_rutile_number_only_expands_to_six_atoms() {
    // Rutile: P42/mnm with only the IT number, no symmetry loop.
    let rutile = "data_rutile\n\
_cell_length_a 4.5941\n\
_cell_length_b 4.5941\n\
_cell_length_c 2.9589\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
_space_group_IT_number 136\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
Ti1 Ti 0 0 0\n\
O1 O 0.3053(12) 0.3053(12) 0\n";
    let s = cif(rutile);
    check_eq!(s.atoms.len(), 6, "rutile expansion (6 atoms)");
    check_eq!(s.space_group_number, 136, "rutile SG number");
    check!(
        s.cell.a > 4.59 && s.cell.a < 4.60,
        &format!("uncertainty number in cell, got {}", s.cell.a)
    );
    // Bond inference happens in `load_structure_file` (as in the C++ loader); the
    // expanded Ti/O coordination is verified in the bonding chemistry suite.
}

#[test]
fn cif_diamond_origin_choice_detected_from_multiplicity() {
    let diamond = format!(
        "{CUBIC_HEADER}_symmetry_Int_Tables_number 227\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
C1 C 0 0 0\n"
    );
    let s = cif(&diamond);
    check_eq!(s.atoms.len(), 8, "Fd-3m origin choice 1 detected from 8a");
    check_eq!(s.space_group_number, 227, "diamond SG number");
}

#[test]
fn cif_diamond_origin_choice_two_explicit() {
    let diamond = format!(
        "{CUBIC_HEADER}_symmetry_space_group_name_H-M 'F d -3 m :2'\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
C1 C 0.125 0.125 0.125\n"
    );
    let s = cif(&diamond);
    check_eq!(s.atoms.len(), 8, "Fd-3m choice 2 explicit");
    check_eq!(s.space_group_number, 227, "diamond choice 2 SG number");
}

#[test]
fn cif_identity_only_symmetry_loop_does_not_suppress_space_group() {
    let cif_text = format!(
        "{CUBIC_HEADER}_symmetry_Int_Tables_number 225\n\
loop_\n\
_symmetry_equiv_pos_as_xyz\n\
'x,y,z'\n\
{NACL_SITES}"
    );
    let s = cif(&cif_text);
    check_eq!(
        s.atoms.len(),
        8,
        "identity-only operations replaced by database"
    );
    check_eq!(s.space_group_number, 225, "SG number kept");
}

#[test]
fn cif_unknown_symbol_stays_in_p1() {
    let cif_text = format!("{CUBIC_HEADER}_symmetry_space_group_name_H-M 'X y z'\n{NACL_SITES}");
    let s = cif(&cif_text);
    check_eq!(s.atoms.len(), 2, "unknown symbol keeps supplied sites");
    check_eq!(s.space_group_number, 0, "unknown symbol has no number");
}

#[test]
fn cif_multi_block_selection_prefers_block_with_cell_and_atoms() {
    let cif_text = "data_empty\n\
_cell_length_a 99\n\
data_full\n\
_cell_length_a 5.640\n\
_cell_length_b 5.640\n\
_cell_length_c 5.640\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
_symmetry_Int_Tables_number 225\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
Na1 Na 0 0 0\n\
Cl1 Cl 0.5 0 0\n";
    let s = cif(cif_text);
    check_eq!(s.atoms.len(), 8, "multi-block selection");
    check_eq!(s.block_name, "full".to_string(), "selected block name");
    check!(
        (s.cell.a - 5.640).abs() < 1e-9,
        &format!("selected block cell a={}", s.cell.a)
    );
}

// ---------------------------------------------------------------- review regressions: element tokens
#[test]
fn resolve_element_token_matches_cpp_review_regressions() {
    let cases: [(&str, i32, &str); 14] = [
        ("Carbon", 6, "C"),
        ("Iron", 26, "Fe"),
        ("Nitrogen", 7, "N"),
        ("Deuterium", 1, "H"),
        ("D1", 1, "H"),
        ("D", 1, "H"),
        ("T2", 1, "H"),
        ("Fe3+", 26, "Fe"),
        ("OW1", 8, "O"),
        ("Si", 14, "Si"),
        ("14", 14, "Si"),
        ("Dummy", 0, ""),
        ("UNK", 0, ""),
        ("Du", 0, ""),
    ];
    for (raw, expected_z, expected_symbol) in cases {
        let (z, symbol) = resolve_element_token(raw);
        check_eq(
            z,
            expected_z,
            &format!("ResolveElementToken({raw:?}) atomic number"),
        );
        check_eq(
            symbol,
            expected_symbol.to_string(),
            &format!("ResolveElementToken({raw:?}) symbol"),
        );
    }
    // Quoted CIF tokens and unknown markers.
    check_eq(resolve_element_token("'Cl'").0, 17, "quoted Cl");
    check_eq(resolve_element_token("?").0, 0, "? is unknown");
    check_eq(resolve_element_token(".").0, 0, ". is unknown");
    check_eq(resolve_element_token("").0, 0, "empty token is unknown");
    check_eq(resolve_element_token("X").0, 0, "X is unknown");
}

// ---------------------------------------------------------------- review regressions: VESTA
#[test]
fn vesta_uppercase_struc_line_and_title() {
    // Review regression 5: VESTA uppercase STRUC line and non-unimodular SYMOP rejection.
    let vesta = "#VESTA_FORMAT_VERSION 3.5.4\n\
TITLE\n\
DIAMOND CARBON\n\
CELLP\n\
3.567 3.567 3.567 90 90 90\n\
0 0 0 0 0 0\n\
STRUC\n\
C 0.0 0.0 0.0\n\
0 0 0 0 0 0 0\n";
    let vs = parse_vesta_text(vesta, &ParseOptions::default())
        .expect("VESTA uppercase TITLE and C 0 0 0 STRUC row");
    check_eq(vs.sites.len(), 1, "VESTA one site");
    check_eq(vs.sites[0].z, 6, "VESTA site is carbon");
    check!(vs.periodic, "VESTA structure periodic");
    check!(
        (vs.cell.a - 3.567).abs() < 1e-9,
        &format!("VESTA cell a={}", vs.cell.a)
    );
    check_eq(vs.title, "DIAMOND CARBON".to_string(), "VESTA title");
}

// ---------------------------------------------------------------- review regressions: non-periodic CIF round trip
#[test]
fn non_periodic_cif_export_roundtrip() {
    // Review regression 6: non-periodic CIF export/import without a fake periodic cell.
    let mut mol = Structure::default();
    mol.title = "water_molecule".to_string();
    mol.periodic = false;
    let o = AtomSite {
        label: "O1".to_string(),
        element: "O".to_string(),
        z: 8,
        cart: DVec3::new(0.0, 0.0, 0.0),
        has_cartesian: true,
        ..AtomSite::new()
    };
    let h1 = AtomSite {
        label: "H1".to_string(),
        element: "H".to_string(),
        z: 1,
        cart: DVec3::new(0.9572, 0.0, 0.0),
        has_cartesian: true,
        ..AtomSite::new()
    };
    let h2 = AtomSite {
        label: "H2".to_string(),
        element: "H".to_string(),
        z: 1,
        cart: DVec3::new(-0.24, 0.927, 0.0),
        has_cartesian: true,
        ..AtomSite::new()
    };
    mol.sites = vec![o, h1, h2];
    expand_structure_symmetry(&mut mol, 1e-3);
    refresh_structure(&mut mol);
    check_eq(
        mol.atoms.len(),
        3,
        "non-periodic molecule expanded to 3 atoms",
    );

    let temp = TempDir::new("nonperiodic");
    let path = temp.join("nonperiodic_roundtrip.cif");
    save_structure_to_cif(&mol, &path).expect("save non-periodic CIF");
    let loaded = load_path(&path);
    check!(
        !loaded.periodic,
        "reloaded non-periodic CIF stays non-periodic"
    );
    check!(
        !loaded.cell.valid,
        "reloaded non-periodic CIF has no valid cell"
    );
    check_eq!(loaded.atoms.len(), 3, "reloaded non-periodic CIF atoms");
    let mut loaded_z: Vec<i32> = loaded.atoms.iter().map(|atom| atom.z).collect();
    loaded_z.sort_unstable();
    check_eq(loaded_z, vec![1, 1, 8], "reloaded atoms keep H2O elements");
}

// ---------------------------------------------------------------- export round trip
#[test]
fn structure_export_roundtrip_matches_cpp_oracle() {
    let source = load_library("halite.cif");
    let temp = TempDir::new("roundtrip");
    let cif_path = temp.join("roundtrip.cif");
    let xyz_path = temp.join("roundtrip.xyz");
    save_structure_to_cif(&source, &cif_path).expect("save CIF");
    save_structure_to_xyz(&source, &xyz_path).expect("save XYZ");

    let cif_back = load_path(&cif_path);
    check_eq!(
        cif_back.atoms.len(),
        source.atoms.len(),
        "saved CIF atom count"
    );
    check_eq!(cif_back.space_group_number, 225, "saved CIF space group");
    check_eq!(
        cif_back.bonds.len(),
        24,
        "saved CIF bonds rebuilt on reload"
    );

    let xyz_back = load_path(&xyz_path);
    check_eq!(
        xyz_back.atoms.len(),
        source.atoms.len(),
        "saved XYZ atom count"
    );

    let cif_bytes = std::fs::metadata(&cif_path).expect("CIF metadata").len();
    check!(
        cif_bytes > 128,
        &format!("saved CIF has contents ({cif_bytes} bytes)")
    );
    let cif_text = read_text(&cif_path);
    check!(cif_text.contains("data_"), "saved CIF has a data block");
    check!(
        cif_text.contains("_cell_length_a"),
        "saved CIF keeps cell parameters"
    );
}

// ---------------------------------------------------------------- POSCAR / PDB
#[test]
fn poscar_pdb_roundtrip_matches_cpp_oracle() {
    // VASP POSCAR read, export and re-import.
    let poscar = load_example("si-diamond.vasp");
    check_eq!(poscar.format, SourceFormat::Poscar, "POSCAR format");
    check_eq!(poscar.atoms.len(), 8, "POSCAR 8 Si atoms");
    check_nearly(poscar.cell.a, 5.43095, 1e-4, "POSCAR cubic a=5.43095");
    check!(
        (poscar.cell.alpha - 90.0).abs() < 1e-6
            && (poscar.cell.beta - 90.0).abs() < 1e-6
            && (poscar.cell.gamma - 90.0).abs() < 1e-6,
        "POSCAR cubic angles"
    );

    let temp = TempDir::new("poscar");
    let tmp_poscar = temp.join("test.vasp");
    save_structure_to_poscar(&poscar, &tmp_poscar).expect("export POSCAR");
    let poscar2 = load_path(&tmp_poscar);
    check_eq!(poscar2.atoms.len(), 8, "POSCAR round-trip atom count");
    check_nearly(poscar2.cell.a, 5.43095, 1e-4, "POSCAR round-trip a");

    // VASP negative-volume scaling & Cartesian mode test.
    let cart_poscar = "NaCl Cartesian negative-volume test\n\
-179.406144\n\
 1.0 0.0 0.0\n\
 0.0 1.0 0.0\n\
 0.0 0.0 1.0\n\
Na Cl\n\
1 1\n\
Selective dynamics\n\
Cartesian\n\
0.0 0.0 0.0 T T T\n\
0.5 0.5 0.5 T T T\n";
    let cart_s = parse_poscar_text(cart_poscar, &ParseOptions::default())
        .expect("POSCAR negative-volume + Selective dynamics + Cartesian");
    check_eq!(cart_s.atoms.len(), 2, "negative-volume POSCAR atoms");
    check_nearly(
        cart_s.cell.volume,
        179.406144,
        1e-3,
        "POSCAR negative-volume cell volume",
    );

    // PDB molecule load & periodic PDB round trip.
    let pdb_mol = load_example("benzene.pdb");
    check_eq!(pdb_mol.format, SourceFormat::Pdb, "PDB format");
    check_eq!(pdb_mol.atoms.len(), 12, "PDB benzene has 12 atoms");
    check!(!pdb_mol.periodic, "PDB benzene non-periodic");

    let tmp_pdb = temp.join("test.pdb");
    save_structure_to_pdb(&poscar, &tmp_pdb).expect("export periodic PDB");
    let pdb_periodic = load_path(&tmp_pdb);
    check!(pdb_periodic.periodic, "re-imported PDB is periodic");
    check_eq!(pdb_periodic.atoms.len(), 8, "periodic PDB round-trip atoms");
    check_nearly(
        pdb_periodic.cell.a,
        5.431,
        1e-2,
        "periodic PDB round-trip a",
    );
}

// ---------------------------------------------------------------- XYZ round trip (molecule)
#[test]
fn xyz_molecule_export_roundtrip() {
    let water = load_example("water.xyz");
    let temp = TempDir::new("xyz");
    let path = temp.join("water_roundtrip.xyz");
    save_structure_to_xyz(&water, &path).expect("save XYZ molecule");
    let back = load_path(&path);
    check_eq!(back.atoms.len(), 3, "XYZ round-trip atom count");
    check!(!back.periodic, "XYZ round-trip remains non-periodic");
    let mut zs: Vec<i32> = back.atoms.iter().map(|atom| atom.z).collect();
    zs.sort_unstable();
    check_eq(zs, vec![1, 1, 8], "XYZ round-trip elements");
}
