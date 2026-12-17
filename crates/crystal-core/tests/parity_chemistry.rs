//! Port of `TestBondingChemistry` and the manual-bond section of
//! `TestV170Features` from `source/crystalpp-1.7.0/tests/core_tests.cpp`.
//!
//! The expected coordination numbers are the exact values printed by the C++
//! oracle in `docs/baseline-cpp-tests.txt` (e.g. `anglesite Pb=12 S=4 PbS=0`),
//! not merely the looser sanity ranges used inside the C++ checks.

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    add_bonds_by_element_pair, add_manual_bond, parse_cif_text, rebuild_bond_table,
    remove_bonds_by_element_pair, remove_bonds_for_atom, remove_exact_bond, BondingOptions, IVec3,
    ParseOptions,
};

// ---------------------------------------------------------------- oxyanion salts
#[test]
fn anglesite_lead_sulfate_coordination() {
    let s = load_library("anglesite.cif");
    let pb_max = max_coordination_for_z(&s, 82) as i32;
    let s_max = max_coordination_for_z(&s, 16) as i32;
    let pb_s = count_bonds_between_z(&s, 82, 16) as i32;
    check_eq(pb_max, 12, "anglesite Pb coordination (oracle Pb=12)");
    check_eq(s_max, 4, "anglesite sulfate coordination (oracle S=4)");
    check_eq(pb_s, 0, "anglesite has no Pb-S bonds (oracle PbS=0)");
}

#[test]
fn rutile_titanium_oxygen_coordination() {
    let s = load_library("rutile.cif");
    let ti_max = max_coordination_for_z(&s, 22) as i32;
    let o_max = max_coordination_for_z(&s, 8) as i32;
    check_eq(ti_max, 6, "rutile Ti coordination (oracle Ti=6)");
    check_eq(o_max, 3, "rutile O coordination (oracle O=3)");
    check_eq!(s.bonds.len(), 12, "rutile bonds (oracle bonds=12)");
    check_eq(
        count_bonds_between_z(&s, 22, 22),
        0,
        "rutile has no Ti-Ti bonds",
    );
}

#[test]
fn corundum_aluminium_coordination() {
    let s = load_library("corundum.cif");
    let al_max = max_coordination_for_z(&s, 13) as i32;
    check_eq(al_max, 6, "corundum Al coordination (oracle Al=6)");
    check_eq!(s.bonds.len(), 72, "corundum bonds (oracle bonds=72)");
}

#[test]
fn barite_and_celestine_coordination() {
    let ba = load_library("barite.cif");
    let ba_max = max_coordination_for_z(&ba, 56) as i32;
    let ba_s_max = max_coordination_for_z(&ba, 16) as i32;
    check_eq(ba_max, 12, "barite Ba coordination (oracle Ba=12)");
    check_eq(ba_s_max, 4, "barite sulfate coordination (oracle S=4)");

    let sr = load_library("celestine.cif");
    let sr_max = max_coordination_for_z(&sr, 38) as i32;
    let sr_s_max = max_coordination_for_z(&sr, 16) as i32;
    check_eq(sr_max, 12, "celestine Sr coordination (oracle Sr=12)");
    check_eq(sr_s_max, 4, "celestine sulfate coordination (oracle S=4)");
}

// ---------------------------------------------------------------- disorder
#[test]
fn spinel_partial_disorder_consolidated() {
    let s = load_library("spinel.cif");
    check_eq!(
        s.atoms.len(),
        56,
        "spinel disorder consolidated (oracle atoms=56)"
    );
    check_eq!(s.bonds.len(), 128, "spinel bonds (oracle bonds=128)");
    let mg_max = max_coordination_for_z(&s, 12) as i32;
    let al_max = max_coordination_for_z(&s, 13) as i32;
    check_eq(mg_max, 4, "spinel Mg coordination (oracle Mg=4)");
    check_eq(al_max, 6, "spinel Al coordination (oracle Al=6)");
}

#[test]
fn synthetic_partial_occupancy_keeps_dominant_species() {
    // Synthetic partial-occupancy solid solution: dominant species survives.
    let cif_text = "data_disorder\n\
_cell_length_a 5\n\
_cell_length_b 5\n\
_cell_length_c 5\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_fract_x\n\
_atom_site_fract_y\n\
_atom_site_fract_z\n\
_atom_site_occupancy\n\
Mg1 Mg 0 0 0 0.68\n\
Al1 Al 0 0 0 0.32\n\
O1 O 0.5 0.5 0.5 1\n";
    let s = match parse_cif_text(cif_text, &ParseOptions::default()) {
        Ok(s) => s,
        Err(error) => panic!("partial occupancy consolidation fixture failed: {error}"),
    };
    check_eq!(s.atoms.len(), 2, "dominant disorder species kept");
    check!(
        !s.atoms.is_empty() && s.atoms[0].z == 12,
        "dominant species is Mg"
    );
    check!(
        s.atoms.iter().any(|atom| atom.z == 12),
        "Mg survives the partial-occupancy merge"
    );
    check!(
        s.atoms.iter().all(|atom| atom.z != 13),
        "minor Al species is consolidated away"
    );
}

#[test]
fn sodium_acetate_motif_oxyanion_rules() {
    // Organic oxyanion salt (sodium acetate motif): C-C covalent bond to the
    // carboxylate carbon must survive oxyanion cleanup while Na-C is rejected.
    let cif_text = "data_acetate\n\
_cell_length_a 12\n\
_cell_length_b 12\n\
_cell_length_c 12\n\
_cell_angle_alpha 90\n\
_cell_angle_beta 90\n\
_cell_angle_gamma 90\n\
loop_\n\
_atom_site_label\n\
_atom_site_type_symbol\n\
_atom_site_Cartn_x\n\
_atom_site_Cartn_y\n\
_atom_site_Cartn_z\n\
C1 C  3.48 5.00 5.00\n\
C2 C  5.00 5.00 5.00\n\
O1 O  5.62 6.09 5.00\n\
O2 O  5.62 3.91 5.00\n\
Na1 Na 7.55 5.00 5.00\n";
    let mut s = match parse_cif_text(cif_text, &ParseOptions::default()) {
        Ok(s) => s,
        Err(error) => panic!("sodium acetate motif fixture failed: {error}"),
    };
    rebuild_bond_table(&mut s, &BondingOptions::default());
    let has_cc = has_bond_between_z(&s, 6, 6);
    let has_na_c = has_bond_between_z(&s, 11, 6);
    let has_na_o = has_bond_between_z(&s, 11, 8);
    check!(has_cc, "carboxylate C-C covalent bond preserved");
    check!(has_na_o, "carboxylate Na-O ionic bond detected");
    check!(!has_na_c, "carboxylate Na-C non-bond dropped");
}

// ---------------------------------------------------------------- manual bond editing
#[test]
fn manual_bond_editing_matches_cpp_v170() {
    let mut s = load_library("halite.cif");
    let initial_bonds = s.bonds.len();
    check_eq!(initial_bonds, 24, "halite initial bond count");

    let removed_pair = remove_bonds_by_element_pair(&mut s, 11, 17);
    check_eq!(
        removed_pair,
        initial_bonds,
        "RemoveBondsByElementPair removes all Na-Cl bonds"
    );
    check!(s.bonds.is_empty(), "all Na-Cl bonds removed");

    let added_pair = add_bonds_by_element_pair(&mut s, 11, 17, 0.5, 3.0, 1);
    check_eq!(
        added_pair,
        initial_bonds,
        "AddBondsByElementPair restores exact count"
    );
    check_eq!(
        s.bonds.len(),
        initial_bonds,
        "bond table restored to 24 bonds"
    );

    check!(
        add_manual_bond(&mut s, 0, 1, IVec3::new(0, 0, 0), 2),
        "AddManualBond double bond accepted"
    );
    let found_double = s.bonds.iter().any(|bond| {
        bond.a == 0 && bond.b == 1 && bond.shift == IVec3::new(0, 0, 0) && bond.order == 2
    });
    check!(found_double, "manual double bond stored with order 2");
    let manual_flagged = s.bonds.iter().any(|bond| {
        bond.a == 0
            && bond.b == 1
            && (bond.flags & crystal_core::structure::bond_flags::MANUAL) != 0
    });
    check!(manual_flagged, "manual bond carries the MANUAL flag");

    check!(
        remove_exact_bond(&mut s, 0, 1, IVec3::new(0, 0, 0)),
        "RemoveExactBond removes manual bond"
    );
    check!(
        !s.bonds
            .iter()
            .any(|bond| bond.a == 0 && bond.b == 1 && bond.shift == IVec3::new(0, 0, 0)),
        "manual bond no longer present after RemoveExactBond"
    );

    let removed_atom = remove_bonds_for_atom(&mut s, 0);
    check!(removed_atom > 0, "RemoveBondsForAtom clears incident bonds");
    check!(
        s.bonds.iter().all(|bond| bond.a != 0 && bond.b != 0),
        "no bond remains incident to atom 0"
    );

    // AddManualBond rejects invalid indices and zero-shift self bonds.
    check!(
        !add_manual_bond(&mut s, 999, 0, IVec3::new(0, 0, 0), 1),
        "AddManualBond rejects out-of-range atom index"
    );
    check!(
        !add_manual_bond(&mut s, 0, 0, IVec3::new(0, 0, 0), 1),
        "AddManualBond rejects zero-shift self bond"
    );
}
