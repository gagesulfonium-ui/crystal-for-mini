//! Port of `TestTopology`, `TestScene` and the scene sections of
//! `TestV170Features` from `source/crystalpp-1.7.0/tests/core_tests.cpp`.

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    analyze_site, analyze_topology, build_scene, net_color, read_net_edges, write_net_edges, IVec3,
    SceneParams,
};
use std::collections::BTreeSet;

// ---------------------------------------------------------------- topology
#[test]
fn topology_diamond_matches_cpp_oracle() {
    let s = load_topology_example("diamond.cif");
    check_eq!(s.atoms.len(), 8, "diamond atoms");
    check_eq!(s.bonds.len(), 16, "diamond bonds");

    let topo = analyze_topology(&s, &s.bonds);
    check_eq!(topo.families.len(), 1, "diamond one family");
    check_eq!(topo.full_nets, 1, "diamond one 3D net");
    check_eq!(topo.neighbors[0].len(), 4, "diamond degree 4");

    let local = analyze_site(&topo, 0);
    check_eq!(local.ring, 6, "diamond six-membered ring");
    check!(
        local.shells.len() >= 3,
        &format!(
            "diamond coordination sequence has >=3 shells, got {:?}",
            local.shells
        )
    );
    if local.shells.len() >= 3 {
        check_eq!(local.shells[0], 4, "diamond first coordination shell");
        check_eq!(local.shells[1], 12, "diamond second coordination shell");
        check_eq!(local.shells[2], 24, "diamond third coordination shell");
    }

    // .clnet round trip.
    let text = write_net_edges(&s, &s.bonds);
    check!(!text.is_empty(), "WriteNetEdges produces a table");
    check!(
        text.contains("CrystalLens-net") || text.contains("edge "),
        "clnet text contains the net header/edges"
    );
    let edges = read_net_edges(&text, &s).expect("ReadNetEdges parses WriteNetEdges output");
    check_eq!(edges.len(), s.bonds.len(), "clnet round-trip edge count");
    let copy = analyze_topology(&s, &edges);
    check_eq!(copy.full_nets, topo.full_nets, "clnet round-trip net count");
}

#[test]
fn topology_cg_n_matches_cpp_oracle() {
    let s = load_topology_example("cg-N.cif");
    let topo = analyze_topology(&s, &s.bonds);
    check_eq!(topo.neighbors[0].len(), 3, "cg-N degree 3");
    let local = analyze_site(&topo, 0);
    check_eq!(local.ring, 10, "cg-N ten-membered ring");
    check_eq!(topo.full_nets, 1, "cg-N one net");
}

#[test]
fn topology_interpenetration_examples_match_cpp_oracle() {
    let load_table = |cif_name: &str, table_name: &str, expected_nets: i64, label: &str| {
        let s = load_topology_example(cif_name);
        check_eq!(
            s.atoms.len(),
            4,
            &format!("{label}: expected 4 carbon sites")
        );
        let table = read_text(&examples_dir().join("topology").join(table_name));
        let edges = read_net_edges(&table, &s)
            .unwrap_or_else(|error| panic!("{label}: cannot parse {table_name}: {error}"));
        let topo = analyze_topology(&s, &edges);
        check_eq!(
            topo.full_nets,
            expected_nets,
            &format!("{label}: full net count")
        );
        let local = analyze_site(&topo, 0);
        check_eq!(local.ring, 6, &format!("{label}: ring size"));
    };
    load_table(
        "dia-c7-axial.cif",
        "dia-c7-axial.clnet",
        7,
        "seven interpenetrating nets",
    );
    load_table(
        "atc-dia-c5-centers.cif",
        "atc-dia-c5-centers.clnet",
        5,
        "five interpenetrating nets",
    );
}

#[test]
fn topology_net_colours_match_cpp_oracle() {
    check!(
        net_color(0) != net_color(1),
        "net colour palette distinguishes ids"
    );
    check_eq(net_color(42), net_color(42), "net colour deterministic");
}

// ---------------------------------------------------------------- scene
#[test]
fn scene_halite_supercell_matches_cpp_baseline() {
    // TestScene: halite 2x2x2 with boundary atoms and polyhedra:
    // oracle prints "scene atoms=160 boundary=96 bonds=240 polyhedra=32".
    let halite = load_library("halite.cif");
    let params = SceneParams {
        supercell: IVec3::new(2, 2, 2),
        include_boundary: true,
        build_polyhedra: true,
        ..SceneParams::default()
    };
    let scene = match build_scene(&halite, &params) {
        Ok(scene) => scene,
        Err(error) => panic!("halite 2x2x2 scene failed to build: {error}"),
    };
    check!(
        scene.atoms.len() > halite.atoms.len() * 8 - 1,
        "scene atom count exceeds the plain 2x2x2 supercell"
    );
    check_eq!(scene.atoms.len(), 160, "scene atoms (oracle 160)");
    check_eq!(
        scene.stats.boundary_atoms,
        96,
        "scene boundary atoms (oracle 96)"
    );
    check_eq!(scene.bonds.len(), 240, "scene bonds (oracle 240)");
    check_eq!(scene.polyhedra.len(), 32, "scene polyhedra (oracle 32)");
    check!(scene.bounds.is_valid(), "scene bounds valid");
    check_eq!(
        scene.stats.atoms,
        scene.atoms.len(),
        "stats.atoms mirrors atoms"
    );
    check_eq!(
        scene.stats.bonds,
        scene.bonds.len(),
        "stats.bonds mirrors bonds"
    );
    check_eq!(
        scene.stats.polyhedra,
        scene.polyhedra.len(),
        "stats.polyhedra mirrors polyhedra"
    );
}

#[test]
fn scene_build_is_deterministic() {
    // Rust replacement for the C++ SIMD/parallel-vs-scalar equivalence checks:
    // the safe Rust kernel is deterministic, so repeated builds must be
    // bit-identical (same atoms, positions, bonds and polyhedra).
    let halite = load_library("halite.cif");
    let params = SceneParams {
        supercell: IVec3::new(2, 2, 2),
        include_boundary: true,
        build_polyhedra: true,
        ..SceneParams::default()
    };
    let first = build_scene(&halite, &params).expect("first scene build");
    let second = build_scene(&halite, &params).expect("second scene build");
    check_eq!(
        first.atoms.len(),
        second.atoms.len(),
        "deterministic atom count"
    );
    check_eq!(
        first.bonds.len(),
        second.bonds.len(),
        "deterministic bond count"
    );
    check_eq!(
        first.polyhedra.len(),
        second.polyhedra.len(),
        "deterministic polyhedron count"
    );
    check_eq!(
        first.stats.boundary_atoms,
        second.stats.boundary_atoms,
        "deterministic boundary atom count"
    );
    for (index, (a, b)) in first.atoms.iter().zip(second.atoms.iter()).enumerate() {
        check!(
            a.pos == b.pos
                && a.z == b.z
                && a.site == b.site
                && a.cell == b.cell
                && a.flags == b.flags,
            &format!("atom {index} differs between repeated builds")
        );
    }
    for (index, (a, b)) in first.bonds.iter().zip(second.bonds.iter()).enumerate() {
        check!(
            a.atom_a == b.atom_a
                && a.atom_b == b.atom_b
                && a.a == b.a
                && a.b == b.b
                && a.shift == b.shift,
            &format!("bond {index} differs between repeated builds")
        );
    }
    for (index, (a, b)) in first
        .polyhedra
        .iter()
        .zip(second.polyhedra.iter())
        .enumerate()
    {
        check!(
            a.center_atom == b.center_atom && a.ligand_atoms == b.ligand_atoms,
            &format!("polyhedron {index} differs between repeated builds")
        );
    }
}

#[test]
fn scene_halite_boundary_core_atoms_have_degree_six() {
    // v1.7.0 1a: boundary ON (1x1x1): every core Na/Cl atom must have exact
    // degree 6 in scene.bonds.
    let halite = load_library("halite.cif");
    let params = SceneParams {
        supercell: IVec3::new(1, 1, 1),
        include_boundary: true,
        build_polyhedra: false,
        ..SceneParams::default()
    };
    let scene = build_scene(&halite, &params).expect("halite boundary scene");
    let mut degree = vec![0i32; scene.atoms.len()];
    let mut out_of_range: Vec<String> = Vec::new();
    for bond in &scene.bonds {
        if bond.atom_a >= 0 && bond.atom_b >= 0 {
            let a = bond.atom_a as usize;
            let b = bond.atom_b as usize;
            if a < degree.len() && b < degree.len() {
                degree[a] += 1;
                degree[b] += 1;
            } else {
                out_of_range.push(format!("bond ({a}, {b}) outside {} atoms", degree.len()));
            }
        }
    }
    check!(
        out_of_range.is_empty(),
        &format!("scene bonds reference atoms out of range: {out_of_range:?}")
    );
    let mut bad: Vec<String> = Vec::new();
    for (index, _atom) in halite.atoms.iter().enumerate() {
        if degree.get(index).copied().unwrap_or(0) != 6 {
            bad.push(format!(
                "atom {index}: degree {} (expected 6)",
                degree.get(index).copied().unwrap_or(0)
            ));
        }
    }
    check!(
        bad.is_empty(),
        &format!("core Na/Cl atoms without full 6 boundary bonds: {bad:?}")
    );
}

#[test]
fn scene_halite_polyhedra_have_connected_vertices() {
    // v1.7.0 1b: complete shells ON (1x1x1, boundary OFF): every polyhedron
    // vertex must have a real displayed ligand atom and a connecting bond.
    let halite = load_library("halite.cif");
    let params = SceneParams {
        supercell: IVec3::new(1, 1, 1),
        include_boundary: false,
        complete_cell: true,
        build_polyhedra: true,
        polyhedron_complete_shells: true,
        polyhedron_center_zs: vec![11],
        ..SceneParams::default()
    };
    let scene = build_scene(&halite, &params).expect("halite polyhedra scene");
    check!(!scene.polyhedra.is_empty(), "halite polyhedra built");
    let bond_pairs = scene_bond_pairs(&scene.bonds);
    let mut problems: Vec<String> = Vec::new();
    for (index, poly) in scene.polyhedra.iter().enumerate() {
        if poly.ligand_atoms.len() != 6 {
            problems.push(format!(
                "polyhedron {index}: {} ligands (expected 6)",
                poly.ligand_atoms.len()
            ));
            continue;
        }
        for &ligand in &poly.ligand_atoms {
            if ligand < 0 {
                problems.push(format!(
                    "polyhedron {index}: missing displayed ligand ({ligand})"
                ));
                continue;
            }
            let key = (poly.center_atom.min(ligand), poly.center_atom.max(ligand));
            if !bond_pairs.contains(&key) {
                problems.push(format!(
                    "polyhedron {index}: no displayed bond between centre {} and ligand {ligand}",
                    poly.center_atom
                ));
            }
        }
    }
    check!(
        problems.is_empty(),
        &format!(
            "{} polyhedron connectivity problem(s): {}",
            problems.len(),
            problems
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        )
    );
    // Every polyhedron centre must be a sodium atom.
    check!(
        scene.polyhedra.iter().all(|poly| poly.center_z == 11),
        "all halite polyhedra are centred on Na"
    );
}

#[test]
fn scene_spinel_multi_element_polyhedra() {
    // v1.7.0 1c: spinel builds Mg (12) tetrahedral and Al (13) octahedral
    // polyhedra simultaneously.
    let spinel = load_library("spinel.cif");
    check_eq!(spinel.atoms.len(), 56, "spinel atoms before scene build");
    let params = SceneParams {
        supercell: IVec3::new(1, 1, 1),
        build_polyhedra: true,
        polyhedron_complete_shells: true,
        polyhedron_center_zs: vec![12, 13],
        ..SceneParams::default()
    };
    let scene = build_scene(&spinel, &params).expect("spinel multi-element polyhedra scene");
    let has_mg = scene.polyhedra.iter().any(|poly| poly.center_z == 12);
    let has_al = scene.polyhedra.iter().any(|poly| poly.center_z == 13);
    check!(has_mg, "spinel builds Mg-centred polyhedra");
    check!(has_al, "spinel builds Al-centred polyhedra");
    // The two centre elements must have their expected coordination.
    let mg_counts: BTreeSet<usize> = scene
        .polyhedra
        .iter()
        .filter(|poly| poly.center_z == 12)
        .map(|poly| poly.ligand_atoms.len())
        .collect();
    let al_counts: BTreeSet<usize> = scene
        .polyhedra
        .iter()
        .filter(|poly| poly.center_z == 13)
        .map(|poly| poly.ligand_atoms.len())
        .collect();
    check_eq!(
        mg_counts.into_iter().collect::<Vec<_>>(),
        vec![4],
        "spinel Mg polyhedra are tetrahedral (CN 4)"
    );
    check_eq!(
        al_counts.into_iter().collect::<Vec<_>>(),
        vec![6],
        "spinel Al polyhedra are octahedral (CN 6)"
    );
}
