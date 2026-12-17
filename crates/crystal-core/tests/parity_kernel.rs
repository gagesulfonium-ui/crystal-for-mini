//! Port of the `crystal++ 1.7.0` core tests: elements, text helpers and cell
//! geometry (`TestElements`, `TestText`, `TestCells` and the text/cell parts of
//! `TestReviewRegressions` in `source/crystalpp-1.7.0/tests/core_tests.cpp`).

#[macro_use]
mod common;

use common::*;
use crystal_core::{
    atomic_number_from_text, element_count, find_element_by_symbol, get_element, parse_int,
    parse_number_with_sigma, strip_cif_comment, Cell, DVec3,
};

// ---------------------------------------------------------------- elements
#[test]
fn elements_table_matches_cpp_oracle() {
    check_eq(element_count(), 118, "element count");
    check_eq(get_element(6).z, 6, "carbon lookup");
    check_eq(atomic_number_from_text("Si"), 14, "symbol lookup");
    check_eq(atomic_number_from_text("14"), 14, "number lookup");
    for z in 1..=118 {
        let element = get_element(z);
        assert_eq!(element.z, z, "element {z} has z {}", element.z);
    }
    // Out-of-range lookups return the unknown placeholder instead of panicking.
    check_eq(get_element(0).z, 0, "z=0 unknown");
    check_eq(get_element(119).z, 0, "z=119 unknown");
    check_eq(get_element(-3).z, 0, "negative z unknown");
    check_eq(
        find_element_by_symbol("Fe3+").map(|e| e.z),
        Some(26),
        "Fe3+ -> Fe",
    );
    check_eq(
        find_element_by_symbol("OW1").map(|e| e.z),
        Some(8),
        "OW1 -> O",
    );
    check_eq(
        find_element_by_symbol("Dummy").map(|e| e.z),
        None,
        "Dummy -> unknown",
    );
    check_eq(
        find_element_by_symbol("UNK").map(|e| e.z),
        None,
        "UNK -> unknown",
    );
    check_eq(
        find_element_by_symbol("Du").map(|e| e.z),
        None,
        "Du -> unknown",
    );
}

// ---------------------------------------------------------------- text
#[test]
fn text_helpers_match_cpp_oracle() {
    // TestText: ParseNumberWithSigma("1.234(5)") -> 1.234 +/- 0.0005.
    let (value, sigma) = parse_number_with_sigma("1.234(5)").expect("sigma parse");
    check_nearly(value, 1.234, 1e-12, "sigma value");
    let sigma = sigma.expect("sigma present for 1.234(5)");
    check_nearly(sigma, 0.0005, 1e-12, "sigma magnitude");

    // TestText: WideToUtf8("晶体 crystal++") round trip. Rust strings are UTF-8,
    // so assert the literal survives byte-for-byte through the text helpers.
    let wide = "晶体 crystal++";
    check_eq!(wide.chars().count(), 12, "utf8 code point count");
    check_eq!(wide.as_bytes().len(), 16, "utf8 byte length");
    check_eq(
        strip_cif_comment(wide),
        wide.to_string(),
        "utf8 preserved by comment stripper",
    );

    // Review regression 3: strict integer / number parsing.
    check_eq(parse_int("2/m"), None, "ParseInt rejects 2/m");
    check_eq(
        parse_int("12abc"),
        None,
        "ParseInt rejects trailing letters",
    );
    check_eq(
        parse_int("999999999999"),
        None,
        "ParseInt rejects 32-bit overflow",
    );
    check_eq(parse_int("-42"), Some(-42), "ParseInt accepts -42");
    check_eq(parse_int("+7"), Some(7), "ParseInt accepts +7");
    check_eq(parse_int("  42  "), Some(42), "ParseInt trims whitespace");
    check_eq(parse_int(""), None, "ParseInt rejects empty");
    check_eq(
        parse_int("2147483648"),
        None,
        "ParseInt rejects i32::MAX + 1",
    );

    check!(
        parse_number_with_sigma("1.234(5").is_none(),
        "unclosed sigma rejected"
    );
    let (dv, _) = parse_number_with_sigma("1.234(5)").expect("valid sigma accepted");
    check_nearly(dv, 1.234, 1e-9, "valid sigma value");
    check!(
        parse_number_with_sigma("nan").is_none(),
        "NaN literal rejected by strict number parser"
    );
    check!(
        parse_number_with_sigma("inf").is_none(),
        "inf literal rejected by strict number parser"
    );
    check!(
        parse_number_with_sigma("1e999").is_none(),
        "overflowing literal rejected by strict number parser"
    );

    // Review regression 3: CIF comments and primed atom labels.
    let stripped = strip_cif_comment("C1' 0.1 0.2 0.3 # trailing comment");
    check!(
        !stripped.contains('#'),
        "primed atom label C1' does not swallow CIF comment"
    );
    check!(stripped.contains("C1'"), "primed atom label C1' preserved");
    check_eq(
        strip_cif_comment("_cell_length_a 5.640(2)"),
        "_cell_length_a 5.640(2)".to_string(),
        "comment stripper leaves plain lines intact",
    );
}

// ---------------------------------------------------------------- cells
#[test]
fn cell_geometry_matches_cpp_oracle() {
    // TestCells: cubic cell volume and fractional/cartesian round trip.
    let mut cubic = Cell::default();
    cubic
        .set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cubic cell");
    check_nearly(cubic.volume, 125.0, 1e-6, "cubic volume");
    let frac = DVec3::new(0.23, 0.41, 0.67);
    let round_trip = cubic.to_frac(cubic.to_cart(frac));
    check_nearly(round_trip.x, frac.x, 1e-9, "cell round trip x");
    check_nearly(round_trip.y, frac.y, 1e-9, "cell round trip y");
    check_nearly(round_trip.z, frac.z, 1e-9, "cell round trip z");

    // TestCells: triclinic exact minimum image against a brute-force search.
    let mut triclinic = Cell::default();
    triclinic
        .set_from_parameters(6.2, 7.1, 8.3, 78.0, 84.0, 102.0)
        .expect("triclinic cell");
    let a = DVec3::new(0.1, 0.2, 0.3);
    let b = DVec3::new(0.8, 0.1, 0.6);
    let (delta, _shift) = triclinic.minimum_image(triclinic.to_cart(a), triclinic.to_cart(b));
    let mut best = 1.0e30_f64;
    for x in -2..=2 {
        for y in -2..=2 {
            for z in -2..=2 {
                let candidate = triclinic.to_cart(b) - triclinic.to_cart(a)
                    + triclinic.av * x as f64
                    + triclinic.bv * y as f64
                    + triclinic.cv * z as f64;
                best = best.min(candidate.length());
            }
        }
    }
    check_nearly(delta.length(), best, 1e-6, "triclinic minimum image");

    // Review regression 4: MinimumImage sign points from a to nearest image of b.
    let mut cell = Cell::default();
    cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("reg cubic");
    let (d, _) = cell.minimum_image(
        cell.to_cart(DVec3::new(0.1, 0.2, 0.3)),
        cell.to_cart(DVec3::new(0.9, 0.2, 0.3)),
    );
    check_nearly(d.x, -1.0, 1e-9, "MinimumImage sign x");
    check_nearly(d.y, 0.0, 1e-9, "MinimumImage sign y");
    check_nearly(d.z, 0.0, 1e-9, "MinimumImage sign z");

    // Review regression 4: WrapFractional stays in [0, 1).
    let (w, _) = cell.wrap_fractional(DVec3::new(1.0 - 1e-15, -1e-16, 0.5));
    check!(
        w.x >= 0.0 && w.x < 1.0,
        "WrapFractional stays in [0, 1) for x"
    );
    check!(
        w.y >= 0.0 && w.y < 1.0,
        "WrapFractional stays in [0, 1) for y"
    );
    check_nearly(w.z, 0.5, 1e-12, "WrapFractional keeps interior z");

    // WrapFractional reports the removed lattice shift.
    let (wrapped, shift) = cell.wrap_fractional(DVec3::new(-0.25, 2.25, 1.0));
    check_nearly(wrapped.x, 0.75, 1e-12, "wrap negative x");
    check_nearly(wrapped.y, 0.25, 1e-12, "wrap >1 y");
    check_nearly(wrapped.z, 0.0, 1e-12, "wrap 1.0 -> 0");
    check_eq(shift.x, -1, "wrap shift x");
    check_eq(shift.y, 2, "wrap shift y");
    check_eq(shift.z, 1, "wrap shift z");

    // Canonical bond ordering is symmetric: the same periodic edge never appears twice.
    let mut a_index = 3;
    let mut b_index = 1;
    let mut bond_shift = crystal_core::IVec3::new(0, 1, -2);
    crystal_core::canonical_bond_order(&mut a_index, &mut b_index, &mut bond_shift);
    check_eq((a_index, b_index), (1, 3), "canonical bond swaps endpoints");
    check_eq(
        bond_shift,
        crystal_core::IVec3::new(0, -1, 2),
        "canonical bond negates shift",
    );

    // Periodic distance matches direct geometry for an orthogonal cell.
    let distance = crystal_core::periodic_distance(
        &cell,
        DVec3::new(0.1, 0.2, 0.3),
        DVec3::new(0.9, 0.2, 0.3),
    );
    check_nearly(distance, 1.0, 1e-9, "periodic_distance minimum image");
}

#[test]
fn cell_validation_rejects_degenerate_inputs() {
    let mut cell = Cell::default();
    check!(
        cell.set_from_parameters(0.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .is_err(),
        "zero edge length rejected"
    );
    check!(
        cell.set_from_parameters(-5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .is_err(),
        "negative edge length rejected"
    );
    check!(
        cell.set_from_parameters(5.0, 5.0, 5.0, 0.0, 90.0, 90.0)
            .is_err(),
        "zero alpha rejected"
    );
    check!(
        cell.set_from_parameters(5.0, 5.0, 5.0, 180.0, 90.0, 90.0)
            .is_err(),
        "alpha=180 rejected"
    );
    check!(
        cell.set_from_parameters(f64::NAN, 5.0, 5.0, 90.0, 90.0, 90.0)
            .is_err(),
        "NaN edge rejected"
    );
    check!(
        cell.set_from_parameters(5.0, f64::INFINITY, 5.0, 90.0, 90.0, 90.0)
            .is_err(),
        "infinite edge rejected"
    );
    check!(
        cell.set_from_parameters(1.0e300, 1.0e300, 1.0e300, 90.0, 90.0, 90.0)
            .is_err(),
        "overflowing volume rejected"
    );
    check!(
        cell.set_from_parameters(5.0, 5.0, 5.0, 170.0, 170.0, 170.0)
            .is_err(),
        "impossible angle triple rejected (no real cell spans 170/170/170)"
    );
    check!(!cell.valid, "failed SetFromParameters leaves cell invalid");

    // A previously valid cell must not be corrupted by a failed update.
    cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
        .expect("cubic cell");
    // A nearly flat gamma is either rejected or produces a finite, positive
    // volume; either way the cell must stay usable.
    let _ = cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 179.999999);
    check!(
        cell.volume.is_finite() && cell.volume > 0.0 && cell.valid,
        "cell remains valid with a finite volume after a near-degenerate update"
    );
}
