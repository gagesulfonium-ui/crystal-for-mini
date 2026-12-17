//! Port of `TestSpaceGroupDatabase` and the symmetry parts of
//! `TestReviewRegressions` from `source/crystalpp-1.7.0/tests/core_tests.cpp`.

#[macro_use]
mod common;

use common::*;
use crystal_core::spacegroup_data::OPERATION_COUNT;
use crystal_core::{
    builtin_space_group_operations, parse_symmetry_operation, space_group_number_from_symbol,
    space_group_operations_for_setting, space_group_setting_choice, space_group_setting_count,
    space_group_setting_from_hall, space_group_setting_it_number, space_group_settings_for_number,
    DVec3, SymOp,
};
use std::collections::BTreeSet;

type SymKey = [i32; 12];

/// Same 12-integer canonical key as the C++ `SymmetryKey`: 9 rotation entries
/// row-major followed by translations quantised to 1/24.
fn symmetry_key(op: &SymOp) -> SymKey {
    let mut key = [0i32; 12];
    let mut index = 0usize;
    for row in 0..3 {
        for column in 0..3 {
            key[index] = op.r[row][column];
            index += 1;
        }
    }
    for axis in 0..3 {
        let quarters = (op.t[axis] * 24.0).round() as i64;
        key[index] = quarters.rem_euclid(24) as i32;
        index += 1;
    }
    key
}

/// Key for a pure point (identity rotation + translation quantised to 1/24).
fn point_key(point: DVec3) -> SymKey {
    let mut key = [0i32; 12];
    key[0] = 1;
    key[4] = 1;
    key[8] = 1;
    for axis in 0..3 {
        let mut value = point[axis];
        value -= value.floor();
        let quarters = (value * 24.0).round() as i64;
        key[9 + axis] = quarters.rem_euclid(24) as i32;
    }
    key
}

/// Group product `a * b` with the translation folded into [0, 1), as in
/// `TestSpaceGroupDatabase`.
fn compose(a: &SymOp, b: &SymOp) -> SymOp {
    let mut r = [[0i32; 3]; 3];
    for row in 0..3 {
        for column in 0..3 {
            let mut value = 0i32;
            for k in 0..3 {
                value += a.r[row][k] * b.r[k][column];
            }
            r[row][column] = value;
        }
    }
    let mut t = [0.0f64; 3];
    for row in 0..3 {
        let mut translation = a.t[row];
        for k in 0..3 {
            translation += a.r[row][k] as f64 * b.t[k];
        }
        t[row] = translation - translation.floor();
    }
    SymOp {
        r,
        t,
        text: String::new(),
    }
}

#[test]
fn space_group_setting_database_matches_cpp_oracle() {
    // Decode every Hall setting and verify the basic group invariants.
    let setting_count = space_group_setting_count();
    check_eq(setting_count, 530, "530 Hall settings");
    let mut total_ops = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for setting in 0..setting_count {
        let ops = space_group_operations_for_setting(setting);
        let number = space_group_setting_it_number(setting);
        if ops.is_empty() {
            failures.push(format!("setting {setting}: no operations decoded"));
            continue;
        }
        if !(1..=230).contains(&number) {
            failures.push(format!("setting {setting}: invalid IT number {number}"));
        }
        let mut has_identity = false;
        for op in &ops {
            if op.is_identity() {
                has_identity = true;
            }
            for axis in 0..3 {
                if !(op.t[axis] >= -1e-9 && op.t[axis] <= 1.0 + 1e-9) {
                    failures.push(format!(
                        "setting {setting}: translation out of range {:?}",
                        op.t
                    ));
                    break;
                }
            }
        }
        if !has_identity {
            failures.push(format!("setting {setting}: no identity operation"));
        }
        total_ops += ops.len();
    }
    check!(
        failures.is_empty(),
        &format!(
            "{} setting invariant failure(s): {}",
            failures.len(),
            failures
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        )
    );
    check_eq(
        total_ops,
        OPERATION_COUNT,
        "decoded operation count equals table size",
    );
    check_eq(OPERATION_COUNT, 7388, "oracle operation table size");
}

#[test]
fn space_group_default_settings_are_closed_groups() {
    // Every space group has a default setting that forms a closed group and has
    // the expected general-position multiplicity.
    let generic = DVec3::new(0.137, 0.283, 0.419);
    let mut group_count = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for number in 1..=230 {
        let ops = builtin_space_group_operations(number);
        if ops.is_empty() {
            failures.push(format!("space group {number}: no default operations"));
            continue;
        }
        group_count += 1;
        let mut keys: BTreeSet<SymKey> = BTreeSet::new();
        for op in &ops {
            keys.insert(symmetry_key(op));
        }
        if keys.len() != ops.len() {
            failures.push(format!(
                "space group {number}: {} operations but only {} distinct",
                ops.len(),
                keys.len()
            ));
        }
        let mut orbit: BTreeSet<SymKey> = BTreeSet::new();
        for op in &ops {
            orbit.insert(point_key(op.apply(generic)));
        }
        if orbit.len() != ops.len() {
            failures.push(format!(
                "space group {number}: general-position multiplicity {} != {} operations",
                orbit.len(),
                ops.len()
            ));
        }
        let mut composed = 0usize;
        for a in &ops {
            for b in &ops {
                let product = compose(a, b);
                if !keys.contains(&symmetry_key(&product)) {
                    composed += 1;
                }
            }
        }
        if composed != 0 {
            failures.push(format!(
                "space group {number}: not closed ({composed} products outside the group)"
            ));
        }
    }
    check_eq(group_count, 230, "230 space groups with default operations");
    report_failures(&failures, "space group closure");
}

#[test]
fn space_group_symbol_and_hall_resolution_matches_cpp_oracle() {
    // Symbol and Hall resolution from TestSpaceGroupDatabase.
    let symbol_cases: [(&str, i32); 10] = [
        ("F m -3 m", 225),
        ("Fm-3m", 225),
        ("P 21/c", 14),
        ("P 1 21/c 1", 14),
        ("R -3 c", 167),
        ("P n m a", 62),
        ("I a -3 d", 230),
        ("#227", 227),
        ("Fd-3m :2", 227),
        ("not a group", 0),
    ];
    for (symbol, expected) in symbol_cases {
        check_eq(
            space_group_number_from_symbol(symbol),
            expected,
            &format!("symbol {symbol:?}"),
        );
    }

    let hall = space_group_setting_from_hall("-F 4 2 3");
    check!(hall >= 0, "Hall '-F 4 2 3' resolves");
    if hall >= 0 {
        check_eq(
            space_group_setting_it_number(hall as usize),
            225,
            "Hall '-F 4 2 3' -> IT 225",
        );
    }

    // Review regression 1: Hall symbols preserving ', ", * and case without
    // cross-IT collisions.
    let s162 = space_group_setting_from_hall("-P 3 2");
    let s164 = space_group_setting_from_hall(r#"-P 3 2""#);
    let s149 = space_group_setting_from_hall("P 3 2");
    let s150 = space_group_setting_from_hall(r#"P 3 2""#);
    let s166r = space_group_setting_from_hall("-P 3* 2");
    let s166h = space_group_setting_from_hall(r#"-R 3 2""#);
    check!(
        s162 >= 0 && space_group_setting_it_number(s162 as usize) == 162,
        "Hall -P 3 2 -> IT 162"
    );
    check!(
        s164 >= 0 && space_group_setting_it_number(s164 as usize) == 164,
        "Hall -P 3 2\" -> IT 164"
    );
    check!(
        s149 >= 0 && space_group_setting_it_number(s149 as usize) == 149,
        "Hall P 3 2 -> IT 149"
    );
    check!(
        s150 >= 0 && space_group_setting_it_number(s150 as usize) == 150,
        "Hall P 3 2\" -> IT 150"
    );
    check!(
        s166r >= 0 && space_group_setting_it_number(s166r as usize) == 166,
        "Hall -P 3* 2 -> IT 166 (:R)"
    );
    check!(
        s166h >= 0 && space_group_setting_it_number(s166h as usize) == 166 && s166h != s166r,
        "Hall -R 3 2\" -> IT 166 (:H), distinct from the rhombohedral setting"
    );
}

#[test]
fn diamond_origin_choice_heuristic_matches_cpp_oracle() {
    // Diamond origin-choice heuristic: (0,0,0) is 8a only in choice 1.
    let settings227 = space_group_settings_for_number(227);
    check_eq(settings227.len(), 2, "Fd-3m has two origin choices");
    let mut choice1: Option<usize> = None;
    let mut choice2: Option<usize> = None;
    for &setting in &settings227 {
        if space_group_setting_choice(setting) == "1" {
            choice1 = Some(setting);
        }
        if space_group_setting_choice(setting) == "2" {
            choice2 = Some(setting);
        }
    }
    let choice1 = choice1.expect("origin choice 1 setting present");
    let choice2 = choice2.expect("origin choice 2 setting present");
    let orbit_size = |setting: usize| -> usize {
        let mut unique: BTreeSet<SymKey> = BTreeSet::new();
        for op in space_group_operations_for_setting(setting) {
            unique.insert(point_key(op.apply(DVec3::ZERO)));
        }
        unique.len()
    };
    check_eq(orbit_size(choice1), 8, "diamond 8a in origin choice 1");
    check_eq(
        orbit_size(choice2),
        16,
        "origin 0 is general in origin choice 2",
    );
}

#[test]
fn symmetry_operation_parser_matches_cpp_semantics() {
    let identity = parse_symmetry_operation("x,y,z").expect("parse x,y,z");
    check!(identity.is_identity(), "x,y,z parses to the identity");

    let translated =
        parse_symmetry_operation("1/2+x,1/2+y,1/2+z").expect("parse 1/2+x,1/2+y,1/2+z");
    let p = translated.apply(DVec3::ZERO);
    check_nearly(p.x, 0.5, 1e-12, "translated operation x");
    check_nearly(p.y, 0.5, 1e-12, "translated operation y");
    check_nearly(p.z, 0.5, 1e-12, "translated operation z");
    check!(
        !translated.is_identity(),
        "1/2 translation is not the identity"
    );

    let inversion = parse_symmetry_operation("-x,-y,-z").expect("parse -x,-y,-z");
    check!(inversion.has_inversion(), "-x,-y,-z has inversion");
    let p = inversion.apply(DVec3::new(0.1, 0.2, 0.3));
    check_nearly(p.x, -0.1, 1e-12, "inversion x");
    check_nearly(p.y, -0.2, 1e-12, "inversion y");
    check_nearly(p.z, -0.3, 1e-12, "inversion z");

    // Mirrors the CIF loop style used by real files (spaces inside the string).
    let glide = parse_symmetry_operation("x, 1/2-y, z+1/2").expect("parse x, 1/2-y, z+1/2");
    let p = glide.apply(DVec3::new(0.25, 0.25, 0.25));
    check_nearly(p.x, 0.25, 1e-12, "glide operation x");
    check_nearly(p.y, 0.25, 1e-12, "glide operation y");
    check_nearly(p.z, 0.75, 1e-12, "glide operation z");

    // Malformed operations are rejected with an error, never accepted silently.
    for bad in [
        "",
        "   ",
        "x",
        "x,y",
        "x,y,z,",
        "nonsense",
        "2x,y,z",
        "x,y,z;",
        "(x,y,z",
        "-x,-y,-z)",
    ] {
        check!(
            parse_symmetry_operation(bad).is_err(),
            &format!("malformed symmetry operation {bad:?} rejected")
        );
    }
}
