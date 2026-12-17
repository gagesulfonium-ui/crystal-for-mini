//! QA integration tests for the `crystal-for-mini` command-line contract.
//!
//! These tests run the real binary (debug profile) in its headless text /
//! software-renderer modes: `--version`, `--help`, `--list-library`,
//! `--diagnose`, `--screenshot` and the argument-error paths. The windowed
//! `--smoke-test` path is exercised manually by `tools/verify_tests.ps1` and
//! the verification pass because it needs a real desktop session.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_crystal-for-mini");

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn library_cif(name: &str) -> PathBuf {
    manifest_dir().join("assets").join("library").join(name)
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .current_dir(manifest_dir())
        .output()
        .unwrap_or_else(|error| panic!("cannot run {BIN}: {error}"))
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Self-cleaning unique temporary directory (std-only).
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join("crystal-mini-cli-tests")
            .join(format!("{}-{}-{}", label, std::process::id(), unique));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Reads a PNG's IHDR width/height and validates the 8-byte signature.
fn png_dimensions(path: &Path) -> (u32, u32) {
    let bytes =
        std::fs::read(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    assert!(
        bytes.len() > 24,
        "{} is too small to be a PNG",
        path.display()
    );
    assert_eq!(
        &bytes[0..8],
        b"\x89PNG\r\n\x1a\n",
        "{} has a valid PNG signature",
        path.display()
    );
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width, height)
}

#[test]
fn version_and_help_contract() {
    let version = run(&["--version"]);
    assert!(
        version.status.success(),
        "--version exit status: {:?}",
        version.status
    );
    let text = stdout_of(&version);
    assert_eq!(text.trim(), "crystal for mini 1.0.0", "--version output");

    let help = run(&["--help"]);
    assert!(
        help.status.success(),
        "--help exit status: {:?}",
        help.status
    );
    let text = stdout_of(&help);
    for needle in [
        "crystal for mini 1.0.0",
        "Usage: crystal-for-mini",
        "--scene",
        "--screenshot",
        "--smoke-test",
        "--shot-ui",
        "--list-library",
        "--diagnose",
        "--supercell",
        "--style",
        "--tab",
        "--library",
        "--size",
        "--help",
        "--version",
    ] {
        assert!(
            text.contains(needle),
            "--help should mention {needle:?}:\n{text}"
        );
    }
    assert!(
        text.contains("no network access") && text.contains("no process launching"),
        "--help should state the offline/no-process policy"
    );
}

#[test]
fn list_library_reports_263_embedded_entries() {
    let output = run(&["--list-library"]);
    assert!(
        output.status.success(),
        "--list-library failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(
        text.contains("263 entries, embedded"),
        "header should advertise the embedded 263-entry library:\n{}",
        text.lines().take(2).collect::<Vec<_>>().join("\n")
    );
    assert!(
        text.contains("halite.cif"),
        "list should include halite.cif"
    );
    assert!(
        text.contains("quartz.cif"),
        "list should include quartz.cif"
    );
    assert!(text.contains("zsm-5.cif"), "list should include zsm-5.cif");
    assert!(
        text.contains("aspirin.cif"),
        "list should include aspirin.cif"
    );
    // The numbered rows (1..=263) must be present; the table has a header and a
    // trailing summary line, so count the numbered lines that carry a CIF name.
    let numbered = text
        .lines()
        .filter(|line| {
            line.contains(".cif")
                && line
                    .split_whitespace()
                    .next()
                    .map(|token| token.chars().all(|ch| ch.is_ascii_digit()))
                    .unwrap_or(false)
        })
        .count();
    assert_eq!(
        numbered, 263,
        "expected 263 numbered library rows, saw {numbered}"
    );
    assert!(
        text.trim_end().ends_with("263 entries"),
        "trailing summary line"
    );
}

#[test]
fn diagnose_reports_baseline_counts_and_errors() {
    // Halite (Na4Cl4): 8 atoms, 24 bonds, Fm-3m #225, cubic.
    let halite = library_cif("halite.cif");
    let output = run(&["--diagnose", &halite.to_string_lossy()]);
    assert!(
        output.status.success(),
        "diagnose halite failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    for needle in [
        "Format: CIF",
        "Space group: F m -3 m (#225)",
        "Sites: 2  Atoms: 8  Symmetry ops: 192  periodic: true",
        "Bonds: 24",
        "Crystal system: Cubic",
    ] {
        assert!(
            text.contains(needle),
            "halite diagnose should contain {needle:?}:\n{text}"
        );
    }
    assert!(
        text.contains("Density: 2.1635"),
        "halite density ~2.164:\n{text}"
    );

    // Quartz (Si3O6): 9 atoms, 12 bonds, P 32 2 1.
    let quartz = library_cif("quartz.cif");
    let output = run(&["--diagnose", &quartz.to_string_lossy()]);
    assert!(
        output.status.success(),
        "diagnose quartz failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(text.contains("Atoms: 9"), "quartz atoms:\n{text}");
    assert!(text.contains("Bonds: 12"), "quartz bonds:\n{text}");
    assert!(
        text.contains("Space group: P 32 2 1 (#154)"),
        "quartz SG:\n{text}"
    );

    // Spinel: 56 atoms (disorder consolidated), 128 bonds.
    let spinel = library_cif("spinel.cif");
    let output = run(&["--diagnose", &spinel.to_string_lossy()]);
    assert!(
        output.status.success(),
        "diagnose spinel failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(text.contains("Atoms: 56"), "spinel atoms:\n{text}");
    assert!(text.contains("Bonds: 128"), "spinel bonds:\n{text}");

    // Missing file: non-zero exit, error on stderr, no panic message.
    let missing = manifest_dir().join("assets").join("no-such-file.cif");
    let output = run(&["--diagnose", &missing.to_string_lossy()]);
    assert!(!output.status.success(), "missing file should fail");
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("cannot load"),
        "missing-file error should be readable:\n{stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "diagnose must not panic:\n{stderr}"
    );
}

#[test]
fn software_screenshot_is_valid_png_and_deterministic() {
    let temp = TempDir::new("shot");
    let halite = library_cif("halite.cif");
    let first = temp.file("halite-a.png");
    let second = temp.file("halite-b.png");
    let scene = halite.to_string_lossy().into_owned();

    for out in [&first, &second] {
        let output = run(&[
            "--scene",
            &scene,
            "--screenshot",
            &out.to_string_lossy(),
            "--size",
            "320x200",
        ]);
        assert!(
            output.status.success(),
            "screenshot failed: {}\n{}",
            stdout_of(&output),
            stderr_of(&output)
        );
        let text = stdout_of(&output);
        assert!(
            text.contains("Screenshot:"),
            "screenshot should report the output path:\n{text}"
        );
        assert!(
            text.contains("scene atoms=27, bonds=66"),
            "halite scene counts should match the complete-cell display:\n{text}"
        );
    }
    assert_eq!(png_dimensions(&first), (320, 200), "PNG IHDR dimensions");
    let bytes_a = std::fs::read(&first).expect("read first screenshot");
    let bytes_b = std::fs::read(&second).expect("read second screenshot");
    assert_eq!(
        bytes_a, bytes_b,
        "software renderer must be deterministic byte-for-byte"
    );
}

#[test]
fn cli_options_reach_the_scene_builder() {
    let temp = TempDir::new("options");
    let halite = library_cif("halite.cif");
    let spinel = library_cif("spinel.cif");

    // 2x2x2 supercell with boundary atoms: oracle scene atoms=160, bonds=240.
    let out = temp.file("super.png");
    let output = run(&[
        "--scene",
        &halite.to_string_lossy(),
        "--supercell",
        "2x2x2",
        "--boundary",
        "on",
        "--screenshot",
        &out.to_string_lossy(),
        "--size",
        "320x200",
    ]);
    assert!(
        output.status.success(),
        "2x2x2 screenshot failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(
        text.contains("scene atoms=160, bonds=240"),
        "2x2x2 boundary halite should match the C++ scene oracle:\n{text}"
    );
    assert!(out.is_file(), "supercell PNG written");

    // Spinel polyhedra style: 8 polyhedra (Mg-centred by default) and 128 bonds.
    let out = temp.file("spinel-poly.png");
    let output = run(&[
        "--scene",
        &spinel.to_string_lossy(),
        "--style",
        "poly",
        "--screenshot",
        &out.to_string_lossy(),
        "--size",
        "320x200",
    ]);
    assert!(
        output.status.success(),
        "spinel poly screenshot failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(
        text.contains("style=poly"),
        "style=poly should be echoed:\n{text}"
    );
    assert!(
        text.contains("polyhedra=8"),
        "spinel should build 8 Mg-centred polyhedra in the default scene:\n{text}"
    );
    assert!(out.is_file(), "polyhedra PNG written");

    // Topology 7-fold demo: 4 unit-cell atoms + 9 boundary/wrapped copies = 13.
    let out = temp.file("topology7.png");
    let output = run(&[
        "--demo",
        "topology7",
        "--screenshot",
        &out.to_string_lossy(),
        "--size",
        "320x200",
    ]);
    assert!(
        output.status.success(),
        "topology7 demo screenshot failed: {}",
        stderr_of(&output)
    );
    let text = stdout_of(&output);
    assert!(
        text.contains("scene atoms=13"),
        "topology7 demo should load the embedded dia-c7 structure:\n{text}"
    );
    assert!(out.is_file(), "topology7 PNG written");
}

#[test]
fn bad_arguments_fail_cleanly_without_writing_outputs() {
    let temp = TempDir::new("badargs");
    let halite = library_cif("halite.cif");

    // Unknown flag -> usage error (exit code 2), no panic.
    let output = run(&["--definitely-not-a-flag"]);
    assert_eq!(output.status.code(), Some(2), "unknown flag exit code");
    assert!(
        stderr_of(&output).contains("--help"),
        "unknown flag points at --help"
    );

    // Missing value for --screenshot -> usage error, no file created.
    let output = run(&["--scene", &halite.to_string_lossy(), "--screenshot"]);
    assert_eq!(output.status.code(), Some(2), "missing value exit code");

    // Invalid option values -> usage errors, no output written.
    for args in [
        vec!["--style", "weird", "--screenshot"],
        vec!["--size", "abc", "--screenshot"],
        vec!["--supercell", "2x3", "--screenshot"],
        vec!["--tab", "nonsense", "--screenshot"],
    ] {
        let never = temp.file("never.png");
        let mut full: Vec<String> = args.iter().map(|value| value.to_string()).collect();
        full.push(never.to_string_lossy().into_owned());
        let refs: Vec<&str> = full.iter().map(String::as_str).collect();
        let output = run(&refs);
        assert_eq!(
            output.status.code(),
            Some(2),
            "invalid arguments {args:?} should be a usage error; stderr={}",
            stderr_of(&output)
        );
        assert!(
            !never.exists(),
            "invalid arguments {args:?} must not write an output PNG"
        );
    }

    // Unreadable scene file -> runtime error (exit code 1), no output written.
    let never = temp.file("missing-scene.png");
    let missing = temp.file("no-such-input.cif");
    let output = run(&[
        "--scene",
        &missing.to_string_lossy(),
        "--screenshot",
        &never.to_string_lossy(),
    ]);
    assert_eq!(output.status.code(), Some(1), "missing scene exit code");
    assert!(
        stderr_of(&output).contains("cannot load"),
        "missing scene error text"
    );
    assert!(
        !never.exists(),
        "missing scene must not write an output PNG"
    );
}
