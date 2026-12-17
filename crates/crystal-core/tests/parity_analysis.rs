//! Port of `TestCrystalMakerCapabilities` (analysis sections) and
//! `TestV170Features` (analysis sections) from
//! `source/crystalpp-1.7.0/tests/core_tests.cpp`: PXRD, RDF, lattice planes,
//! crystal metrics, reciprocal lattice, SAED, polyhedral metrics, site
//! multiplicities and structure transformations.

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    analyze_polyhedra, build_lattice_plane_mesh, center_molecule_structure,
    compute_crystal_metrics, compute_dihedral_degrees, compute_powder_xrd, compute_rdf,
    compute_reciprocal_metrics, compute_saed_pattern, compute_site_multiplicities, export_xrd_csv,
    interplanar_angle_degrees, interplanar_spacing, make_supercell_structure,
    wrap_atoms_to_unit_cell, xrd_wavelength, Cell, IVec3, LatticePlaneSpec, RdfParams, SaedParams,
    Vec3, XrdParams, XrdRadiation,
};

// ---------------------------------------------------------------- PXRD
#[test]
fn xrd_halite_matches_cpp_oracle() {
    let halite = load_library("halite.cif");
    let xp = XrdParams {
        wavelength: xrd_wavelength(XrdRadiation::CuKa),
        ..XrdParams::default()
    };
    let pattern = compute_powder_xrd(&halite, &xp);
    check!(!pattern.peaks.is_empty(), "halite XRD has peaks");
    check!(!pattern.profile.is_empty(), "halite XRD has a profile");
    check!(
        pattern
            .peaks
            .windows(2)
            .all(|pair| pair[0].two_theta <= pair[1].two_theta),
        "halite XRD peaks are sorted by ascending 2theta"
    );

    // Strongest peak of NaCl is (200) around 2theta ~ 31.69 deg (d ~ 2.820 A).
    let strongest = pattern
        .peaks
        .iter()
        .max_by(|a, b| {
            a.intensity
                .partial_cmp(&b.intensity)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .expect("halite has peaks");
    check_nearly(
        strongest.two_theta,
        31.69,
        0.25,
        "NaCl strongest peak near 31.69 deg",
    );
    check_nearly(
        strongest.d_spacing,
        2.820,
        0.025,
        "NaCl strongest peak d-spacing near 2.820 A",
    );
    check_eq!(
        (strongest.h, strongest.k, strongest.l),
        (2, 0, 0),
        "NaCl strongest peak is (200)"
    );

    // (220) near 45.45 deg must be present and strong; (100) near 15.70 deg is
    // forbidden by the F-centering.
    let found_220 = pattern
        .peaks
        .iter()
        .any(|peak| (peak.two_theta - 45.45).abs() < 0.35 && peak.intensity > 35.0);
    let found_forbidden_100 = pattern
        .peaks
        .iter()
        .any(|peak| (peak.two_theta - 15.70).abs() < 0.5 && peak.intensity > 1.0);
    check!(found_220, "NaCl (220) reflection near 45.45 deg");
    check!(
        !found_forbidden_100,
        "NaCl F-centred (100) systematic absence"
    );

    // CSV export sanity check.
    let temp = TempDir::new("xrd");
    let csv_path = temp.join("xrd_test.csv");
    export_xrd_csv(&pattern, &csv_path).expect("export XRD CSV");
    let csv_bytes = std::fs::metadata(&csv_path)
        .expect("XRD csv metadata")
        .len();
    check!(
        csv_bytes > 500,
        &format!("XRD CSV file has data ({csv_bytes} bytes)")
    );
    let csv_text = read_text(&csv_path);
    check!(
        csv_text.lines().count() >= 2,
        "XRD CSV has a header plus at least one data row"
    );
    check!(
        csv_text.to_ascii_lowercase().contains("2theta"),
        "XRD CSV header names the 2theta column"
    );
}

#[test]
fn xrd_diamond_matches_cpp_oracle() {
    let diamond = load_library("diamond.cif");
    let xp = XrdParams {
        wavelength: xrd_wavelength(XrdRadiation::CuKa),
        ..XrdParams::default()
    };
    let pattern = compute_powder_xrd(&diamond, &xp);
    // Diamond (Fd-3m): (111) near 43.9 deg strong, (200) near 51.1 deg
    // forbidden by the d-glide.
    let found_111 = pattern
        .peaks
        .iter()
        .any(|peak| (peak.two_theta - 43.92).abs() < 0.4 && peak.intensity > 80.0);
    let found_200 = pattern
        .peaks
        .iter()
        .any(|peak| (peak.two_theta - 51.15).abs() < 0.5 && peak.intensity > 1.0);
    check!(found_111, "diamond (111) peak near 43.9 deg");
    check!(!found_200, "diamond (200) d-glide systematic absence");
}

// ---------------------------------------------------------------- RDF & metrics
#[test]
fn rdf_and_crystal_metrics_match_cpp_oracle() {
    let halite = load_library("halite.cif");
    let rdf = compute_rdf(&halite, &RdfParams::default());
    check!(!rdf.g.is_empty(), "halite RDF has g(r) samples");
    check_eq!(rdf.r.len(), rdf.g.len(), "RDF r and g lengths match");
    check_nearly(
        rdf.first_peak_r as f64,
        2.820,
        0.05,
        "halite RDF first shell ~ 2.82 A",
    );

    let metrics = compute_crystal_metrics(&halite);
    check_eq!(metrics.system_en, "Cubic", "halite crystal system is Cubic");
    check_nearly(
        metrics.density_gcm3,
        2.165,
        0.08,
        "halite density ~ 2.165 g/cm3",
    );
    check!(
        metrics.packing_fraction > 0.15 && metrics.packing_fraction < 0.95,
        &format!(
            "halite packing fraction valid, got {}",
            metrics.packing_fraction
        )
    );
    check!(
        metrics.void_fraction > 0.0 && metrics.void_fraction < 1.0,
        &format!("halite void fraction valid, got {}", metrics.void_fraction)
    );
}

// ---------------------------------------------------------------- lattice planes & dihedral
#[test]
fn lattice_planes_and_dihedral_angles_match_cpp_oracle() {
    let mut cell = Cell::default();
    cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cubic cell for planes");
    check_nearly(
        interplanar_spacing(&cell, 1, 0, 0),
        5.0,
        1e-6,
        "d(100) = 5.0",
    );
    check_nearly(
        interplanar_spacing(&cell, 1, 1, 0),
        5.0 / 2.0_f64.sqrt(),
        1e-6,
        "d(110) = 5/sqrt(2)",
    );
    check_nearly(
        interplanar_spacing(&cell, 1, 1, 1),
        5.0 / 3.0_f64.sqrt(),
        1e-6,
        "d(111) = 5/sqrt(3)",
    );
    check_nearly(
        interplanar_angle_degrees(&cell, 1, 0, 0, 1, 1, 1),
        54.73561,
        1e-3,
        "angle (100)-(111)",
    );

    let mut spec = LatticePlaneSpec::default();
    spec.h = 1;
    spec.k = 1;
    spec.l = 1;
    spec.offset = 1.5;
    let mesh = build_lattice_plane_mesh(&cell, IVec3::new(2, 2, 2), &spec)
        .expect("clip (111) to 2x2x2 supercell");
    check!(
        mesh.polygon.len() >= 3,
        &format!(
            "clipped plane polygon has >= 3 vertices, got {}",
            mesh.polygon.len()
        )
    );
    check_nearly(
        mesh.normal.length() as f64,
        1.0,
        1e-5,
        "clipped plane normal is unit length",
    );

    // IUPAC torsion / dihedral angles.
    let trans = compute_dihedral_degrees(
        Vec3::new(-1.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(2.0, -1.0, 0.0),
    );
    let cis = compute_dihedral_degrees(
        Vec3::new(-1.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(2.0, 1.0, 0.0),
    );
    let plus90 = compute_dihedral_degrees(
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
    );
    check_nearly(trans.abs() as f64, 180.0, 1e-3, "trans dihedral = 180 deg");
    check_nearly(cis as f64, 0.0, 1e-3, "cis dihedral = 0 deg");
    check_nearly(
        plus90.abs() as f64,
        90.0,
        1e-3,
        "orthogonal dihedral = 90 deg",
    );
}

// ---------------------------------------------------------------- reciprocal lattice
#[test]
fn reciprocal_metrics_match_cpp_v170() {
    let mut cubic = Cell::default();
    cubic
        .set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cubic cell");
    let recip = compute_reciprocal_metrics(&cubic);
    check!(recip.valid, "reciprocal metrics valid for cubic cell");
    check_nearly(recip.a_star, 0.2, 1e-6, "cubic a* = 1/a = 0.2");
    check_nearly(recip.b_star, 0.2, 1e-6, "cubic b* = 0.2");
    check_nearly(recip.c_star, 0.2, 1e-6, "cubic c* = 0.2");
    check_nearly(recip.alpha_star, 90.0, 1e-6, "cubic alpha* = 90");
    check_nearly(recip.beta_star, 90.0, 1e-6, "cubic beta* = 90");
    check_nearly(recip.gamma_star, 90.0, 1e-6, "cubic gamma* = 90");
    check_nearly(recip.volume_star, 1.0 / 125.0, 1e-6, "cubic V* = 1/125");
}

// ---------------------------------------------------------------- SAED
#[test]
fn saed_halite_matches_cpp_v170() {
    let halite = load_library("halite.cif");
    let params = SaedParams {
        zone_axis: IVec3::new(0, 0, 1),
        max_inv_d: 1.2,
        ..SaedParams::default()
    };
    let pattern = compute_saed_pattern(&halite, &params);
    check_eq!(
        pattern.zone_axis,
        IVec3::new(0, 0, 1),
        "SAED echoes the requested zone axis"
    );
    let has_spot = |h: i32, k: i32, l: i32| {
        pattern
            .spots
            .iter()
            .any(|spot| spot.h == h && spot.k == k && spot.l == l)
    };
    // SAED along [001] for FCC NaCl: (200) & (220) allowed; (100) & (110) forbidden.
    check!(has_spot(2, 0, 0), "SAED [001] NaCl (200) spot present");
    check!(has_spot(2, 2, 0), "SAED [001] NaCl (220) spot present");
    check!(
        !has_spot(1, 0, 0),
        "SAED [001] NaCl (100) systematically absent"
    );
    check!(
        !has_spot(1, 1, 0),
        "SAED [001] NaCl (110) systematically absent"
    );
    check!(
        pattern.spots.iter().any(|spot| spot.transmitted),
        "SAED pattern includes the transmitted beam"
    );
}

// ---------------------------------------------------------------- polyhedra
#[test]
fn polyhedra_metrics_match_cpp_v170() {
    let halite = load_library("halite.cif");
    let metrics = analyze_polyhedra(&halite, &[11]);
    check_eq!(metrics.len(), 1, "halite has 1 unique Na octahedron site");
    let pm = &metrics[0];
    let half_a = halite.cell.a * 0.5;
    let exact_volume = (4.0 / 3.0) * half_a * half_a * half_a;
    check_eq!(pm.coordination_number, 6, "halite Na CN=6");
    check_nearly(pm.econ, 6.0, 1e-3, "halite Na ECoN=6.0");
    check_nearly(pm.distortion_index, 0.0, 1e-4, "ideal NaCl octahedron D=0");
    check_nearly(
        pm.volume,
        exact_volume,
        1e-2,
        "ideal NaCl octahedron volume exact",
    );
    check_eq!(
        pm.shape_en,
        "Octahedral",
        "ideal NaCl classified Octahedral"
    );
    check_eq!(pm.center_z, 11, "polyhedron centre is Na");
    check_eq!(pm.multiplicity, 4, "Na site multiplicity 4");
}

// ---------------------------------------------------------------- Wyckoff / multiplicities
#[test]
fn wyckoff_site_multiplicities_match_cpp_v170() {
    let halite = load_library("halite.cif");
    let wyckoff = compute_site_multiplicities(&halite);
    check_eq!(wyckoff.len(), 2, "NaCl has two symmetry-unique sites");
    if wyckoff.len() == 2 {
        check_eq!(wyckoff[0].multiplicity, 4, "NaCl first site multiplicity 4");
        check_eq!(
            wyckoff[1].multiplicity,
            4,
            "NaCl second site multiplicity 4"
        );
        let mut zs: Vec<i32> = wyckoff.iter().map(|site| site.z).collect();
        zs.sort_unstable();
        check_eq(zs, vec![11, 17], "NaCl unique sites are Na and Cl");
    }
}

// ---------------------------------------------------------------- structure transforms
#[test]
fn supercell_wrap_and_center_transforms() {
    let halite = load_library("halite.cif");

    // MakeSupercellStructure 2x2x2 P1 -> 64 atoms, a' = 2*a.
    let p1 = make_supercell_structure(&halite, IVec3::new(2, 2, 2));
    check_eq!(p1.atoms.len(), 64, "MakeSupercellStructure 2x2x2 atoms");
    check_eq!(p1.space_group_number, 1, "MakeSupercellStructure is P1");
    check_eq!(
        p1.space_group_name,
        "P 1".to_string(),
        "MakeSupercellStructure SG name"
    );
    check_nearly(
        p1.cell.a,
        halite.cell.a * 2.0,
        1e-4,
        "MakeSupercellStructure a' = 2a",
    );
    check_nearly(
        p1.cell.b,
        halite.cell.b * 2.0,
        1e-4,
        "MakeSupercellStructure b' = 2b",
    );
    check_nearly(
        p1.cell.c,
        halite.cell.c * 2.0,
        1e-4,
        "MakeSupercellStructure c' = 2c",
    );
    check_eq!(
        p1.sites.len(),
        64,
        "MakeSupercellStructure materialized sites"
    );
    check!(p1.periodic, "MakeSupercellStructure is periodic");

    // A 1x1x1 request is a no-op returning the original structure.
    let same = make_supercell_structure(&halite, IVec3::new(1, 1, 1));
    check_eq!(
        same.atoms.len(),
        halite.atoms.len(),
        "1x1x1 supercell keeps atom count"
    );
    check_eq!(
        same.space_group_number,
        halite.space_group_number,
        "1x1x1 supercell keeps space group"
    );

    // WrapAtomsToUnitCell folds dirty fractional coordinates into [0, 1) and
    // refreshes Cartesian positions.
    let mut dirty = load_library("halite.cif");
    dirty.atoms[0].frac = crystal_core::DVec3::new(-0.25, 1.25, 2.0);
    dirty.atoms[0].cart = crystal_core::DVec3::new(999.0, -999.0, 999.0);
    wrap_atoms_to_unit_cell(&mut dirty);
    for (index, atom) in dirty.atoms.iter().enumerate() {
        check!(
            atom.frac.x >= 0.0
                && atom.frac.x < 1.0
                && atom.frac.y >= 0.0
                && atom.frac.y < 1.0
                && atom.frac.z >= 0.0
                && atom.frac.z < 1.0,
            &format!(
                "atom {index} fractional coordinates wrapped into [0,1): {:?}",
                atom.frac
            )
        );
        let expected_cart = dirty.cell.to_cart(atom.frac);
        check!(
            (atom.cart - expected_cart).length() < 1e-9,
            &format!("atom {index} Cartesian position refreshed after wrap")
        );
    }
    check_nearly(
        dirty.atoms[0].frac.x,
        0.75,
        1e-9,
        "wrapped x (-0.25 -> 0.75)",
    );
    check_nearly(
        dirty.atoms[0].frac.y,
        0.25,
        1e-9,
        "wrapped y (1.25 -> 0.25)",
    );
    check_nearly(dirty.atoms[0].frac.z, 0.0, 1e-9, "wrapped z (2.0 -> 0.0)");

    // CenterMoleculeStructure on a non-periodic molecule moves the centroid to the origin.
    let mut water = load_example("water.xyz");
    let centroid_before = mean_cart(&water);
    check!(
        centroid_before.length() > 1e-6,
        "water fixture is not already centred on the origin"
    );
    center_molecule_structure(&mut water);
    let centroid_after = mean_cart(&water);
    check!(
        centroid_after.length() < 1e-3,
        &format!("non-periodic molecule centroid at origin, got {centroid_after:?}")
    );

    // CenterMoleculeStructure on a periodic cell puts the wrapped fractional
    // centroid at (0.5, 0.5, 0.5).
    let mut periodic = load_library("halite.cif");
    center_molecule_structure(&mut periodic);
    let mut sum = crystal_core::DVec3::ZERO;
    for atom in &periodic.atoms {
        let (wrapped, _) = periodic.cell.wrap_fractional(atom.frac);
        sum += wrapped;
    }
    let mean = sum / periodic.atoms.len() as f64;
    check_nearly(mean.x, 0.5, 1e-3, "periodic centroid x at 0.5");
    check_nearly(mean.y, 0.5, 1e-3, "periodic centroid y at 0.5");
    check_nearly(mean.z, 0.5, 1e-3, "periodic centroid z at 0.5");
}

fn mean_cart(structure: &crystal_core::Structure) -> crystal_core::DVec3 {
    let mut sum = crystal_core::DVec3::ZERO;
    for atom in &structure.atoms {
        sum += atom.cart;
    }
    sum / structure.atoms.len().max(1) as f64
}
