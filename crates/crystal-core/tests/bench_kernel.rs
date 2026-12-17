//! Diagnostic kernel benchmark (ignored by default) — independent QA
//! reproduction of the PXRD/RDF timings reported for Optimization Round 2.
//!
//! Reproduce with:
//! `cargo test -p crystal-core --release --test bench_kernel -- --ignored --nocapture`
//!
//! It measures the current tree only (the owner's A/B baseline harness was
//! removed after measurement; before/after ratios live in
//! `docs/OPTIMIZATION_ROUNDS.md` §2.2 and the completion report). The parity
//! fingerprints (peak counts) are printed so a regression in results would be
//! visible next to the timings.

#[macro_use]
mod common;

use common::*;
use crystal_core::{compute_powder_xrd, compute_rdf, RdfParams, XrdParams};
use std::hint::black_box;
use std::time::Instant;

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) * 0.5
    }
}

#[test]
#[ignore = "diagnostic: kernel PXRD/RDF benchmark (run with --release --ignored --nocapture)"]
fn kernel_pxrd_rdf_benchmark() {
    // The same six structures as docs/OPTIMIZATION_ROUNDS.md §2.2.
    let cases = [
        "halite.cif",
        "quartz.cif",
        "corundum.cif",
        "zsm-5.cif",
        "mof-5.cif",
        "faujasite.cif",
    ];
    println!("kernel benchmark — PXRD (default CuKa params) + RDF (default params)");
    println!(
        "{:<16} {:>6} {:>14} {:>14} {:>10} {:>10}",
        "case", "atoms", "xrd_median_ms", "rdf_median_ms", "xrd_peaks", "rdf_bins"
    );
    let mut xrd_total = 0.0f64;
    let mut rdf_total = 0.0f64;
    for name in cases {
        let structure = load_library(name);
        let atoms = structure.atoms.len();
        // Warm-up (page-in, caches) — discarded.
        let xrd_warm = compute_powder_xrd(&structure, &XrdParams::default());
        let rdf_warm = compute_rdf(&structure, &RdfParams::default());
        let large = atoms > 300;
        let xrd_runs = if large { 5 } else { 9 };
        let rdf_runs = if large { 5 } else { 15 };

        let mut xrd_samples = Vec::with_capacity(xrd_runs);
        for _ in 0..xrd_runs {
            let start = Instant::now();
            let pattern = compute_powder_xrd(&structure, &XrdParams::default());
            xrd_samples.push(start.elapsed().as_secs_f64() * 1000.0);
            black_box(&pattern);
        }
        let mut rdf_samples = Vec::with_capacity(rdf_runs);
        for _ in 0..rdf_runs {
            let start = Instant::now();
            let rdf = compute_rdf(&structure, &RdfParams::default());
            rdf_samples.push(start.elapsed().as_secs_f64() * 1000.0);
            black_box(&rdf);
        }
        let xrd_ms = median_ms(xrd_samples);
        let rdf_ms = median_ms(rdf_samples);
        xrd_total += xrd_ms;
        rdf_total += rdf_ms;
        println!(
            "{:<16} {:>6} {:>14.3} {:>14.3} {:>10} {:>10}",
            name,
            atoms,
            xrd_ms,
            rdf_ms,
            xrd_warm.peaks.len(),
            rdf_warm.g.len()
        );
        // Sanity: the structure really produced a pattern / RDF.
        assert!(!xrd_warm.peaks.is_empty(), "{name}: XRD produced no peaks");
        assert!(!rdf_warm.g.is_empty(), "{name}: RDF produced no samples");
        assert_eq!(
            rdf_warm.r.len(),
            rdf_warm.g.len(),
            "{name}: RDF arrays aligned"
        );
    }
    println!("TOTAL xrd_median_ms={xrd_total:.2} rdf_median_ms={rdf_total:.2}");
    assert!(xrd_total > 0.0);
    assert!(rdf_total > 0.0);
}

#[test]
#[ignore = "diagnostic: PXRD work-budget probe on a synthetic 100k-atom cell (run with --release --ignored --nocapture)"]
fn kernel_pxrd_budget_probe() {
    // Reproduces the R-4 adversarial case: 100,000 oxygen atoms in a 68 Å cube
    // must return quickly with truncated=true and an empty, finite pattern.
    use crystal_core::{Atom, AtomSite, Cell, Structure};
    let mut cell = Cell::default();
    cell.set_from_parameters(68.0, 68.0, 68.0, 90.0, 90.0, 90.0)
        .expect("68 A cubic cell");
    let mut structure = Structure::default();
    structure.cell = cell;
    structure.periodic = true;
    structure.symmetry_expanded = true;
    // 100,000 sites on a 47x47x46-ish pseudo-random grid inside the cube.
    let mut site = AtomSite::new();
    site.label = "O1".to_string();
    site.element = "O".to_string();
    site.z = 8;
    structure.sites.push(site);
    structure.atoms.reserve(100_000);
    for index in 0..100_000usize {
        let fx = ((index * 37 + 11) % 997) as f64 / 997.0;
        let fy = ((index * 53 + 7) % 991) as f64 / 991.0;
        let fz = ((index * 71 + 3) % 983) as f64 / 983.0;
        let frac = crystal_core::DVec3::new(fx, fy, fz);
        structure.atoms.push(Atom {
            frac,
            cart: cell.to_cart(frac),
            z: 8,
            site: 0,
            sym_op: 0,
            occupancy: 1.0,
            generated: false,
        });
    }
    let start = Instant::now();
    let pattern = compute_powder_xrd(&structure, &XrdParams::default());
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "100k-atom PXRD budget probe: {elapsed_ms:.2} ms, truncated={}, reflections_tested={}, peaks={}, profile_len={}",
        pattern.truncated,
        pattern.reflections_tested,
        pattern.peaks.len(),
        pattern.profile.len()
    );
    assert!(
        elapsed_ms < 1000.0,
        "budget probe took {elapsed_ms:.1} ms (expected well under 1 s)"
    );
    assert!(
        pattern.truncated,
        "over-budget pattern must be flagged truncated"
    );
    assert!(
        pattern.profile.iter().all(|v| v.is_finite()),
        "profile must stay finite"
    );
}
