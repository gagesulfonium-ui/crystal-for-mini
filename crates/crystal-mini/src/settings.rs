//! Persisted user settings and small file-safety helpers for **crystal for mini**.
//!
//! Settings live in `%APPDATA%\crystal-for-mini\settings.json` (with a POSIX
//! fallback under `$HOME/.config`). Loading and saving are strictly best-effort:
//! a missing, unreadable, oversized or corrupt file falls back to defaults and
//! never blocks the application.
//!
//! Hardening (security review R-1 / R-2):
//!   * `settings.json` is size-capped at [`MAX_SETTINGS_BYTES`] before it is
//!     read into memory (metadata check + bounded `take(cap + 1)` read).
//!   * Settings are written atomically: a fresh temp file in the same
//!     directory is written, flushed and `fsync`ed, then renamed over the
//!     target. A failure at any step leaves the previous file untouched and
//!     removes the temp file.
//!   * [`write_file_atomic`] is shared with the UI screenshot writer so PNG
//!     captures never truncate an existing target on failure.
//!   * [`append_capped_line`] is the bounded appender used for the panic log.
//!
//! No network access, no implicit file scanning; everything stays under the
//! user-scoped `%APPDATA%\crystal-for-mini` directory (or the caller's explicit
//! path for exports and tests).

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const SETTINGS_DIR_NAME: &str = "crystal-for-mini";
pub const SETTINGS_FILE_NAME: &str = "settings.json";

/// Largest `settings.json` that will be read. A bigger file is rejected before
/// any of its contents are allocated (self-DoS hardening, review R-1).
pub const MAX_SETTINGS_BYTES: u64 = 256 * 1024;

/// Largest `panic.log` the bounded appender will grow the file to.
pub const MAX_PANIC_LOG_BYTES: u64 = 64 * 1024;

/// Largest single diagnostic line accepted by the panic log.
pub const MAX_PANIC_LINE_BYTES: usize = 2048;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub tab: String,
    pub window_size: [f32; 2],

    pub style: String,
    pub background: u8,
    pub atom_scale: f32,
    pub bond_radius: f32,
    pub show_bonds: bool,
    pub show_cell: bool,
    pub show_subcell: bool,
    pub show_labels: bool,
    pub show_legend: bool,
    pub show_axes: bool,
    pub gem_mode: bool,
    pub show_ao: bool,
    pub show_vignette: bool,
    pub auto_rotate: bool,
    pub rotate_speed: f32,
    pub fov_deg: f32,
    pub orthographic: bool,
    pub show_polyhedra: bool,
    pub polyhedron_opacity: f32,
    pub show_polyhedron_edges: bool,

    pub bonding_tolerance: f32,
    pub include_hydrogen_bonds: bool,
    pub include_boundary: bool,
    pub complete_cell: bool,
    pub supercell: [i32; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "zh".to_string(),
            tab: "structure".to_string(),
            window_size: [1440.0, 900.0],
            style: "ball".to_string(),
            background: 0,
            atom_scale: 0.32,
            bond_radius: 0.07,
            show_bonds: true,
            show_cell: true,
            show_subcell: false,
            show_labels: false,
            show_legend: true,
            show_axes: true,
            gem_mode: false,
            show_ao: true,
            show_vignette: true,
            auto_rotate: false,
            rotate_speed: 18.0,
            fov_deg: 36.0,
            orthographic: false,
            show_polyhedra: false,
            polyhedron_opacity: 0.24,
            show_polyhedron_edges: true,
            bonding_tolerance: 1.18,
            include_hydrogen_bonds: false,
            include_boundary: false,
            complete_cell: true,
            supercell: [1, 1, 1],
        }
    }
}

/// `%APPDATA%\crystal-for-mini` on Windows, `$HOME/.config/crystal-for-mini`
/// elsewhere. Returns `None` when no user directory is known. This is the ONLY
/// directory the application writes implicit state to (settings, panic log).
pub fn settings_dir() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let mut p = PathBuf::from(appdata);
        p.push(SETTINGS_DIR_NAME);
        Some(p)
    } else if let Some(home) = std::env::var_os("HOME") {
        let mut p = PathBuf::from(home);
        p.push(".config");
        p.push(SETTINGS_DIR_NAME);
        Some(p)
    } else if let Some(profile) = std::env::var_os("USERPROFILE") {
        let mut p = PathBuf::from(profile);
        p.push(".config");
        p.push(SETTINGS_DIR_NAME);
        Some(p)
    } else {
        None
    }
}

impl Settings {
    /// `%APPDATA%\crystal-for-mini\settings.json` (see [`settings_dir`]).
    pub fn path() -> Option<PathBuf> {
        settings_dir().map(|dir| dir.join(SETTINGS_FILE_NAME))
    }

    /// Loads settings, returning defaults on any error (missing, unreadable,
    /// oversized or corrupt file).
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match Self::load_from(&path) {
            Ok(settings) => settings,
            Err(_) => Self::default(),
        }
    }

    /// Loads and sanitises settings from an explicit path.
    ///
    /// The file is size-capped at [`MAX_SETTINGS_BYTES`]: its metadata length
    /// is checked first, and the read itself is bounded to `cap + 1` bytes so
    /// a file that grows after the check (or a network/redirected path that
    /// reports a bogus length) still cannot make us allocate more than the
    /// cap. All failures are returned as a short, path-free reason and never
    /// panic.
    pub fn load_from(path: &Path) -> Result<Settings, String> {
        let meta =
            std::fs::metadata(path).map_err(|e| format!("cannot read settings metadata: {e}"))?;
        if !meta.is_file() {
            return Err("settings path is not a regular file".to_string());
        }
        if meta.len() > MAX_SETTINGS_BYTES {
            return Err(format!(
                "settings file is larger than the {MAX_SETTINGS_BYTES}-byte limit; using defaults"
            ));
        }
        let file = std::fs::File::open(path).map_err(|e| format!("cannot open settings: {e}"))?;
        let mut bytes = Vec::new();
        file.take(MAX_SETTINGS_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read settings: {e}"))?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(format!(
                "settings file grew beyond the {MAX_SETTINGS_BYTES}-byte limit; using defaults"
            ));
        }
        let text =
            String::from_utf8(bytes).map_err(|_| "settings file is not valid UTF-8".to_string())?;
        let mut settings: Settings =
            serde_json::from_str(&text).map_err(|e| format!("cannot parse settings: {e}"))?;
        settings.sanitize();
        Ok(settings)
    }

    /// Persists settings atomically under `%APPDATA%\crystal-for-mini`.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::path() else {
            return Err("no user settings directory is available".to_string());
        };
        self.save_to(&path)
    }

    /// Persists settings atomically to an explicit path (same-directory temp
    /// file + fsync + rename). On any failure the previous file is untouched.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut clean = self.clone();
        clean.sanitize();
        let json = serde_json::to_string_pretty(&clean)
            .map_err(|e| format!("cannot serialise settings: {e}"))?;
        write_file_atomic(path, json.as_bytes())
    }

    /// Clamps every value into a safe range so a hand-edited or corrupt file
    /// can never produce invalid state.
    pub fn sanitize(&mut self) {
        if self.lang != "en" && self.lang != "zh" {
            self.lang = "zh".to_string();
        }
        // `window_size`: non-finite (NaN/±Inf) or absurd values fall back /
        // clamp to sane bounds; negative and zero sizes are impossible.
        self.window_size = [
            clamp_finite(self.window_size[0], 640.0, 7680.0, 1440.0),
            clamp_finite(self.window_size[1], 480.0, 4320.0, 900.0),
        ];
        if self.style != "ball" && self.style != "fill" && self.style != "poly" {
            self.style = "ball".to_string();
        }
        self.background = self.background.min(4);
        self.atom_scale = clamp_finite(self.atom_scale, 0.10, 1.5, 0.32);
        self.bond_radius = clamp_finite(self.bond_radius, 0.01, 0.30, 0.07);
        self.rotate_speed = clamp_finite(self.rotate_speed, 0.0, 90.0, 18.0);
        self.fov_deg = clamp_finite(self.fov_deg, 20.0, 80.0, 36.0);
        self.polyhedron_opacity = clamp_finite(self.polyhedron_opacity, 0.05, 0.9, 0.24);
        self.bonding_tolerance = clamp_finite(self.bonding_tolerance, 0.8, 1.6, 1.18);
        for v in &mut self.supercell {
            *v = (*v).clamp(1, 4);
        }
        if !matches!(
            self.tab.as_str(),
            "structure"
                | "atoms"
                | "bonds"
                | "cell"
                | "polyhedra"
                | "analysis"
                | "render"
                | "performance"
                | "settings"
        ) {
            self.tab = "structure".to_string();
        }
    }
}

fn clamp_finite(value: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

// ---------------------------------------------------------------- file helpers

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` atomically.
///
/// A uniquely named temp file is created next to the target (`create_new` so
/// an existing file or symlink is never followed), written, flushed and
/// `fsync`ed, then renamed over the target in the same directory. On any
/// error the temp file is removed and the previous target content is left
/// untouched. Missing parent directories are created.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the output path is empty".to_string());
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "output".to_string());
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;

    // Reserve a fresh temp file. `create_new` refuses to follow a pre-existing
    // file or symlink at the temp name; collisions simply advance the counter.
    let mut created: Option<(PathBuf, std::fs::File)> = None;
    for _ in 0..16 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{file_name}.tmp-{}-{counter}", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => {
                created = Some((tmp, file));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "cannot create a temporary file in {}: {err}",
                    parent.display()
                ));
            }
        }
    }
    let Some((tmp, mut file)) = created else {
        return Err(format!(
            "cannot create a unique temporary file in {}",
            parent.display()
        ));
    };

    let write_result = (|| -> Result<(), String> {
        file.write_all(bytes)
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        file.flush()
            .map_err(|e| format!("cannot flush {}: {e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("cannot sync {}: {e}", tmp.display()))?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot replace {}: {err}", path.display()));
    }
    Ok(())
}

/// Appends one already-sanitised line to `path`, keeping the file bounded.
///
/// * the parent directory is created when missing;
/// * if appending would grow the file beyond `max_file_bytes`, the file is
///   replaced (atomically) by just this line, truncated to `max_file_bytes`
///   if the line itself is longer;
/// * all errors are returned for the caller to ignore; nothing here panics.
pub fn append_capped_line(path: &Path, line: &str, max_file_bytes: u64) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the log path is empty".to_string());
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let max_bytes = max_file_bytes.max(1) as usize;
    let mut text = line.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if text.len() > max_bytes {
        // Truncate on a UTF-8 boundary so the log stays valid text.
        let mut cut = max_bytes;
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    let existing_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if existing_len.saturating_add(text.len() as u64) > max_file_bytes.max(1) {
        // Log would exceed its cap: replace it with this single line atomically.
        return write_file_atomic(path, text.as_bytes());
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open log: {e}"))?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("cannot append to log: {e}"))?;
    let _ = file.flush();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static TEST_DIR_COUNTER: AtomicU32 = AtomicU32::new(0);

    /// Self-cleaning unique directory under the system temp dir.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "crystal-mini-settings-{label}-{}-{n}",
                std::process::id()
            ));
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

    #[test]
    fn sanitize_clamps_bad_values() {
        let mut s = Settings::default();
        s.atom_scale = f32::NAN;
        s.fov_deg = 500.0;
        s.supercell = [0, 99, -3];
        s.style = "hologram".into();
        s.lang = "xx".into();
        s.sanitize();
        assert_eq!(s.atom_scale, 0.32);
        assert_eq!(s.fov_deg, 80.0);
        assert_eq!(s.supercell, [1, 4, 1]);
        assert_eq!(s.style, "ball");
        assert_eq!(s.lang, "zh");
    }

    #[test]
    fn sanitize_window_size_is_finite_and_bounded() {
        // Non-finite components fall back to the default for that axis.
        let mut s = Settings::default();
        s.window_size = [f32::NAN, f32::INFINITY];
        s.sanitize();
        assert_eq!(s.window_size, [1440.0, 900.0]);

        s.window_size = [f32::NEG_INFINITY, f32::NAN];
        s.sanitize();
        assert_eq!(s.window_size, [1440.0, 900.0]);

        // Huge / negative / zero finite values are clamped into 640..=7680 × 480..=4320.
        s.window_size = [1.0e30, -500.0];
        s.sanitize();
        assert_eq!(s.window_size, [7680.0, 480.0]);
        assert!(s.window_size.iter().all(|v| v.is_finite()));

        s.window_size = [0.0, 1.0e30];
        s.sanitize();
        assert_eq!(s.window_size, [640.0, 4320.0]);
        assert!(s.window_size.iter().all(|v| v.is_finite()));

        // A normal size is kept as-is.
        s.window_size = [1280.0, 720.0];
        s.sanitize();
        assert_eq!(s.window_size, [1280.0, 720.0]);
    }

    #[test]
    fn json_round_trip() {
        let s = Settings::default();
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn load_from_handles_corrupt_and_hostile_json() {
        let dir = TempDir::new("load");
        // Missing file: clean error, and `load`-style fallback yields defaults.
        let missing = dir.file("missing.json");
        let err = Settings::load_from(&missing).expect_err("missing file must fail");
        assert!(!err.is_empty());
        assert_eq!(
            Settings::load_from(&missing).unwrap_or_default(),
            Settings::default()
        );

        // Corrupt JSON: clean error, defaults on fallback.
        let corrupt = dir.file("corrupt.json");
        std::fs::write(&corrupt, b"{ this is not json !!").unwrap();
        assert!(Settings::load_from(&corrupt).is_err());
        assert_eq!(
            Settings::load_from(&corrupt).unwrap_or_default(),
            Settings::default()
        );

        // Non-UTF-8 bytes: clean error.
        let binary = dir.file("binary.json");
        std::fs::write(&binary, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert!(Settings::load_from(&binary).is_err());

        // A directory instead of a file: clean error.
        assert!(Settings::load_from(&dir.path).is_err());

        // Hostile values are sanitised on load.
        let hostile = dir.file("hostile.json");
        std::fs::write(
            &hostile,
            br#"{"lang":"xx","tab":"nope","style":"hologram","window_size":[1e30,-5],"atom_scale":1e30,"fov_deg":-100,"supercell":[0,99,-3],"background":250,"bond_radius":1e30,"rotate_speed":1e30,"polyhedron_opacity":1e30,"bonding_tolerance":1e30}"#,
        )
        .unwrap();
        let loaded =
            Settings::load_from(&hostile).expect("hostile JSON still parses and sanitises");
        assert_eq!(loaded.lang, "zh");
        assert_eq!(loaded.tab, "structure");
        assert_eq!(loaded.style, "ball");
        assert_eq!(loaded.window_size, [7680.0, 480.0]);
        assert_eq!(loaded.atom_scale, 1.5);
        assert_eq!(loaded.fov_deg, 20.0);
        assert_eq!(loaded.supercell, [1, 4, 1]);
        assert_eq!(loaded.background, 4);
        assert_eq!(loaded.bond_radius, 0.30);
        assert_eq!(loaded.rotate_speed, 90.0);
        assert_eq!(loaded.polyhedron_opacity, 0.9);
        assert_eq!(loaded.bonding_tolerance, 1.6);

        // Partial JSON fills the missing fields with defaults.
        let partial = dir.file("partial.json");
        std::fs::write(&partial, br#"{"lang":"en","window_size":[1000,700]}"#).unwrap();
        let loaded = Settings::load_from(&partial).expect("partial JSON uses defaults");
        assert_eq!(loaded.lang, "en");
        assert_eq!(loaded.window_size, [1000.0, 700.0]);
        assert_eq!(loaded.atom_scale, Settings::default().atom_scale);
        assert_eq!(loaded.tab, "structure");
    }

    #[test]
    fn load_from_rejects_files_over_the_size_cap() {
        let dir = TempDir::new("cap");
        // Oversized file (cap + 1 bytes): rejected before reading/allocating.
        let big = dir.file("big.json");
        std::fs::write(&big, vec![b' '; MAX_SETTINGS_BYTES as usize + 1]).unwrap();
        let err = Settings::load_from(&big).expect_err("oversized settings must be rejected");
        assert!(err.contains("larger than"), "unexpected error: {err}");
        assert_eq!(
            Settings::load_from(&big).unwrap_or_default(),
            Settings::default()
        );

        // Exactly at the cap with valid JSON (padded with spaces): accepted.
        let mut padded = br#"{"lang":"en"}"#.to_vec();
        padded.resize(MAX_SETTINGS_BYTES as usize, b' ');
        let at_cap = dir.file("at-cap.json");
        std::fs::write(&at_cap, &padded).unwrap();
        let loaded = Settings::load_from(&at_cap).expect("file at the cap is accepted");
        assert_eq!(loaded.lang, "en");

        // A file filled with a huge JSON string over the cap never gets parsed.
        let huge = dir.file("huge.json");
        let mut text = String::from("{\"lang\":\"");
        text.push_str(&"a".repeat(MAX_SETTINGS_BYTES as usize));
        text.push_str("\"}");
        std::fs::write(&huge, text).unwrap();
        assert!(Settings::load_from(&huge).is_err());
    }

    #[test]
    fn save_to_and_load_from_round_trip() {
        let dir = TempDir::new("roundtrip");
        let target = dir.file("settings.json");
        let mut s = Settings::default();
        s.lang = "en".into();
        s.tab = "analysis".into();
        s.window_size = [1600.0, 1000.0];
        s.show_labels = true;
        s.supercell = [2, 1, 1];
        s.save_to(&target).expect("atomic save");
        let loaded = Settings::load_from(&target).expect("load back");
        assert_eq!(loaded, s);
        // Exactly one file remains in the directory (no temp leftovers).
        let names: Vec<String> = std::fs::read_dir(&dir.path)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["settings.json".to_string()]);
    }

    #[test]
    fn write_file_atomic_overwrites_and_leaves_no_temp_files() {
        let dir = TempDir::new("atomic");
        let target = dir.file("out.bin");
        write_file_atomic(&target, b"first version").expect("first write");
        assert_eq!(std::fs::read(&target).unwrap(), b"first version");
        write_file_atomic(&target, b"second").expect("overwrite");
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        let names: Vec<String> = std::fs::read_dir(&dir.path)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["out.bin".to_string()],
            "no temp files left behind"
        );

        // Missing parent directories are created.
        let nested = dir.path.join("a").join("b").join("c.bin");
        write_file_atomic(&nested, b"nested").expect("nested write");
        assert_eq!(std::fs::read(&nested).unwrap(), b"nested");
    }

    #[test]
    fn write_file_atomic_failure_keeps_existing_target() {
        let dir = TempDir::new("atomic-fail");
        // The parent of `bad` is a regular file, so no temp file can be created.
        let blocker = dir.file("blocker");
        std::fs::write(&blocker, b"keep me").unwrap();
        let bad = blocker.join("child.bin");
        let err = write_file_atomic(&bad, b"payload").expect_err("cannot write below a file");
        assert!(!err.is_empty());
        assert_eq!(std::fs::read(&blocker).unwrap(), b"keep me");
        assert!(!bad.exists());
        // Empty path is rejected without touching the file system.
        assert!(write_file_atomic(Path::new(""), b"x").is_err());
    }

    #[test]
    fn append_capped_line_appends_and_caps_the_log() {
        let dir = TempDir::new("log");
        let log = dir.file("panic.log");
        append_capped_line(&log, "line one", 4096).expect("append 1");
        append_capped_line(&log, "line two", 4096).expect("append 2");
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text, "line one\nline two\n");

        // A small cap replaces the file with the newest line only.
        append_capped_line(&log, "line three", 15).expect("append 3");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.len() <= 15, "log capped: {:?}", text);
        assert!(text.starts_with("line three"));

        // A single over-long line is truncated on a UTF-8 boundary.
        let long = format!("{}界", "x".repeat(100));
        append_capped_line(&log, &long, 16).expect("append long");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.len() <= 16);
        assert!(text.is_char_boundary(text.len()));

        // Missing parent directories are created; empty path is an error.
        let nested = dir.path.join("logs").join("nested.log");
        append_capped_line(&nested, "nested", 1024).expect("nested log");
        assert!(append_capped_line(Path::new(""), "x", 1024).is_err());
    }
}
