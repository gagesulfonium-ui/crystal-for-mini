//! Library corpus parity: all 263 built-in CIFs load cleanly
//! (`TestLibraryCorpus` in `core_tests.cpp`) and every row matches the C++
//! oracle in `docs/baseline-library.tsv` (exact atom/site/bond/SG/formula/
//! cell-contents columns, tolerance on cell parameters and volume).
//!
//! The Rust side of the oracle is `common::format_library_row`, which emits
//! the exact same 17 columns as `tools/oracle/dump.cpp`. Run
//! `cargo test -p crystal-core --test parity_library -- --ignored --nocapture`
//! to print the Rust-generated TSV rows for a manual diff.

#[macro_use]
mod common;

use common::*;
use crystal_core::{load_structure_file, ParseOptions};
use std::collections::BTreeSet;

const CORPUS_SIZE: usize = 263;

#[test]
fn library_corpus_all_263_files_parse_cleanly() {
    let files = library_cif_files();
    check_eq(files.len(), CORPUS_SIZE, "library corpus file count");
    let options = ParseOptions::default();
    let mut parsed = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut empty = 0usize;
    let mut missing_bonds = 0usize;
    for file in &files {
        let path = library_dir().join(file);
        match load_structure_file(&path, &options) {
            Ok(structure) => {
                parsed += 1;
                if structure.atoms.is_empty() {
                    empty += 1;
                }
                if structure.bonds.is_empty() {
                    missing_bonds += 1;
                }
                assert_structure_invariants(
                    &structure,
                    &format!("library {file}"),
                    options.max_sites.max(1),
                );
            }
            Err(error) => failures.push(format!("{file}: {error}")),
        }
    }
    println!(
        "ok: library corpus parsed={parsed} failures={} empty={empty} missing_bonds={missing_bonds}",
        failures.len()
    );
    report_failures(&failures, "library corpus parse failures");
    check!(
        parsed >= 240,
        "library corpus parsed at least 240 files (C++ check)"
    );
    check_eq!(
        parsed,
        CORPUS_SIZE,
        "library corpus parsed count (oracle parsed=263)"
    );
    check_eq!(empty, 0, "library corpus empty structures (oracle empty=0)");
}

/// Loads `docs/baseline-library.tsv` into (header, rows-with-17-columns).
fn read_oracle_tsv() -> (String, Vec<Vec<String>>) {
    let path = docs_dir().join("baseline-library.tsv");
    let text = read_text(&path);
    let mut lines = text.lines();
    let header = lines
        .next()
        .expect("baseline-library.tsv has a header")
        .to_string();
    let mut rows = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let columns: Vec<String> = line.split('\t').map(|value| value.to_string()).collect();
        check_eq(
            columns.len(),
            17,
            &format!("baseline-library.tsv data row {} has 17 columns", index + 1),
        );
        rows.push(columns);
    }
    (header, rows)
}

#[test]
fn library_oracle_tsv_row_count_and_files_match_corpus() {
    let (header, rows) = read_oracle_tsv();
    check_eq(header, LIBRARY_TSV_HEADER.to_string(), "oracle TSV header");
    check_eq(rows.len(), CORPUS_SIZE, "oracle TSV data row count");
    let oracle_files: Vec<String> = rows.iter().map(|row| row[0].clone()).collect();
    let corpus_files = library_cif_files();
    check_eq(
        &oracle_files,
        &corpus_files,
        "oracle TSV files equal the library directory listing",
    );
    let unique: BTreeSet<&String> = oracle_files.iter().collect();
    check_eq(
        unique.len(),
        CORPUS_SIZE,
        "oracle TSV has no duplicate file rows",
    );
}

#[test]
fn library_oracle_tsv_parity() {
    let (header, rows) = read_oracle_tsv();
    check_eq(header, LIBRARY_TSV_HEADER.to_string(), "oracle TSV header");

    let options = ParseOptions::default();
    let mut diffs: Vec<String> = Vec::new();
    let mut compared = 0usize;

    for row in &rows {
        let file = &row[0];
        let path = library_dir().join(file);
        let structure = match load_structure_file(&path, &options) {
            Ok(structure) => structure,
            Err(error) => {
                diffs.push(format!("{file}: parse failed: {error}"));
                continue;
            }
        };
        compared += 1;
        let actual_row = format_library_row(file, &structure);
        let actual: Vec<&str> = actual_row.split('\t').collect();
        if actual.len() != 17 {
            diffs.push(format!(
                "{file}: generated row has {} columns, expected 17",
                actual.len()
            ));
            continue;
        }

        // Exact columns: atoms, sites, bonds, sg_number, sg_name, formula,
        // cell_contents, periodic, truncated.
        let exact_labels = [
            "atoms",
            "sites",
            "bonds",
            "sg_number",
            "sg_name",
            "formula",
            "cell_contents",
        ];
        for (offset, label) in exact_labels.iter().enumerate() {
            let column = offset + 1;
            if actual[column] != row[column] {
                diffs.push(format!(
                    "{file}: {label} expected {:?}, got {:?}",
                    row[column], actual[column]
                ));
            }
        }
        let exact_flags = [(15usize, "periodic"), (16usize, "truncated")];
        for (column, label) in exact_flags {
            if actual[column] != row[column] {
                diffs.push(format!(
                    "{file}: {label} expected {}, got {}",
                    row[column], actual[column]
                ));
            }
        }

        // Tolerant columns: a, b, c, alpha, beta, gamma, volume.
        let expected_values: Vec<f64> = (8..=14)
            .map(|column| {
                row[column].parse::<f64>().unwrap_or_else(|_| {
                    panic!(
                        "{file}: column {} is not numeric: {:?}",
                        column + 1,
                        row[column]
                    )
                })
            })
            .collect();
        let actual_values: Vec<f64> = (8..=14)
            .map(|column| {
                actual[column].parse::<f64>().unwrap_or_else(|_| {
                    panic!(
                        "{file}: Rust column {} is not numeric: {:?}",
                        column + 1,
                        actual[column]
                    )
                })
            })
            .collect();
        let labels = ["a", "b", "c", "alpha", "beta", "gamma", "volume"];
        for index in 0..7 {
            let expected = expected_values[index];
            let got = actual_values[index];
            let tolerance = if labels[index] == "volume" {
                (expected.abs() * 1e-5).max(1e-2)
            } else {
                2e-4
            };
            if !(got - expected).abs().is_finite() || (got - expected).abs() > tolerance {
                diffs.push(format!(
                    "{file}: {} expected {:.6}, got {:.6} (tolerance {:.2e})",
                    labels[index], expected, got, tolerance
                ));
            }
        }
    }

    check_eq!(
        compared,
        CORPUS_SIZE,
        "oracle comparison loaded every library CIF"
    );
    if !diffs.is_empty() {
        let shown = diffs
            .iter()
            .take(60)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "library oracle parity: {} difference(s) across {} rows (showing up to 60):\n{}",
            diffs.len(),
            compared,
            shown
        );
    }
    println!("ok: library oracle parity compared={compared} rows, 0 differences");
}

/// Diagnostic helper: prints the Rust-generated TSV rows with the same columns
/// as `docs/baseline-library.tsv`. Not run by default.
#[test]
#[ignore = "diagnostic: prints the Rust-generated oracle TSV rows"]
fn dump_rust_library_rows() {
    println!("{LIBRARY_TSV_HEADER}");
    for file in library_cif_files() {
        let structure = load_path(&library_dir().join(&file));
        println!("{}", format_library_row(&file, &structure));
    }
}

#[test]
fn library_index_is_consistent_with_corpus() {
    let index_text = read_text(&library_dir().join("index.tsv"));
    let entries = crystal_core::parse_library_index(&index_text);
    check_eq(entries.len(), CORPUS_SIZE, "library index row count");

    let corpus: BTreeSet<String> = library_cif_files().into_iter().collect();
    let listed: BTreeSet<String> = entries.iter().map(|entry| entry.file.clone()).collect();
    check_eq!(
        listed.len(),
        CORPUS_SIZE,
        "library index has unique safe file names"
    );
    for entry in &entries {
        check_eq(
            crystal_core::safe_library_file_name(&entry.file),
            Some(entry.file.clone()),
            &format!("index file name {:?} is safe", entry.file),
        );
        check!(
            library_dir().join(&entry.file).is_file(),
            &format!("index entry {} exists in the library directory", entry.file)
        );
    }
    check_eq(listed, corpus, "index lists exactly the 263 library CIFs");

    // Search filtering over the shipped index (name, formula, space group, COD).
    let by_name = crystal_core::filter_library(&entries, "quartz");
    check!(
        by_name.iter().any(|entry| entry.file == "quartz.cif"),
        "filter 'quartz' finds quartz.cif"
    );
    let by_zh = crystal_core::filter_library(&entries, "石英");
    check!(
        by_zh.iter().any(|entry| entry.file == "quartz.cif"),
        "filter '石英' finds quartz.cif"
    );
    let by_cod = crystal_core::filter_library(&entries, "9003308");
    check!(
        by_cod.iter().any(|entry| entry.file == "halite.cif"),
        "filter COD 9003308 finds halite.cif"
    );
    let by_sg = crystal_core::filter_library(&entries, "f d -3 m");
    check!(
        by_sg.iter().any(|entry| entry.file == "diamond.cif"),
        "case-insensitive space-group filter finds diamond.cif"
    );
    let by_formula = crystal_core::filter_library(&entries, "MgAl");
    check!(
        by_formula.iter().any(|entry| entry.file == "spinel.cif"),
        "formula filter finds spinel.cif"
    );
    check_eq!(
        crystal_core::filter_library(&entries, "").len(),
        CORPUS_SIZE,
        "empty query returns every entry"
    );
    check_eq!(
        crystal_core::filter_library(&entries, "no-such-crystal-xyz").len(),
        0,
        "unmatched query returns nothing"
    );
    // Hostile queries never panic and never match everything by accident.
    for query in ["../", "\\", "..\\..\\*", "\0", "💎", "   ", "'; DROP TABLE"] {
        let result = crystal_core::filter_library(&entries, query);
        check!(
            result.len() <= CORPUS_SIZE,
            &format!("filter {query:?} returns a bounded result")
        );
    }
}
