//! Export helpers shared by the UI panels and the CLI.
//!
//! * PNG screenshots go through the deterministic software renderer
//!   ([`crate::software_render`]).
//! * [`write_bytes_atomic`] is the export-path writer (used by `save_png`):
//!   bytes are written to a uniquely named temp file in the destination
//!   directory (`create_new`), flushed and `fsync`ed, then renamed over the
//!   destination; any failure removes the temp file and leaves an existing
//!   destination untouched.
//! * Structure / XRD exports delegate to the safe writers in `crystal-core`.
//! * Small argument parsers keep `--size`, `--style` and default screenshot
//!   names consistent between the CLI and the export dialog.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crystal_core::analysis::{export_xrd_csv as core_export_xrd_csv, XrdPattern};
use crystal_core::parsers::{save_structure_to_cif, save_structure_to_xyz};
use crystal_core::scene::SceneModel;
use crystal_core::structure::Structure;

use crate::viewport::{DisplayStyle, ViewOverlays, ViewState};

pub use crate::software_render::save_png;

/// Monotonic per-process counter mixed into temp-file names so concurrent
/// exports (including threads) never pick the same temp name.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Maximum attempts to reserve a fresh temp file before giving up.
const TEMP_ATTEMPTS: u32 = 32;

/// Build the same-directory temp path for `path`: `.<name>.tmp-<pid>-<ns>-<counter>`.
///
/// The destination's parent directory is used so the final `rename` stays on
/// one volume (atomic on Windows and Unix). Non-UTF-8 destination names are
/// preserved byte-for-byte via `OsString`.
fn temp_path_for(path: &Path, counter: u64, nanos: u128) -> PathBuf {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let base = path
        .file_name()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| OsStr::new("output"));
    let mut name = OsString::from(".");
    name.push(base);
    name.push(format!(".tmp-{}-{}-{}", std::process::id(), nanos, counter));
    parent.join(&name)
}

/// Atomically write `bytes` to `path`.
///
/// 1. Missing parent directories are created.
/// 2. A fresh temp file is reserved in the destination directory with
///    `create_new(true)` and a unique name containing the process id, a
///    nanosecond timestamp and a monotonic counter. `create_new` never follows
///    an existing file or symlink at the temp name; a rare collision (or a
///    name guessed by a local attacker) simply advances the counter.
/// 3. The bytes are written, flushed and `sync_all`ed, the handle is closed,
///    and the temp file is renamed over `path` (atomic replace on one volume).
/// 4. On any error the temp file is removed and `path` is left exactly as it
///    was; an error string naming the destination is returned.
///
/// The helper never panics and never touches a path other than `path`, its
/// parent directory and the temp file next to it.
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the output path is empty".to_string());
    }
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&parent)
        .map_err(|e| format!("cannot create output directory {}: {e}", parent.display()))?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Reserve a fresh temp file. `create_new` refuses to follow a pre-existing
    // file or symlink at the temp name; collisions simply advance the counter.
    let mut created: Option<(PathBuf, std::fs::File)> = None;
    for _ in 0..TEMP_ATTEMPTS {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = temp_path_for(path, counter, nanos);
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
                    "cannot create a temporary file next to {}: {err}",
                    path.display()
                ));
            }
        }
    }
    let Some((tmp, mut file)) = created else {
        return Err(format!(
            "cannot reserve a unique temporary file next to {}",
            path.display()
        ));
    };

    let write_result = (|| -> Result<(), String> {
        file.write_all(bytes)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.flush()
            .map_err(|e| format!("cannot flush {}: {e}", path.display()))?;
        file.sync_all()
            .map_err(|e| format!("cannot sync {}: {e}", path.display()))?;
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

/// Render and save a PNG screenshot (alias of [`save_png`] for the UI/CLI).
pub fn export_png(
    path: &Path,
    scene: &SceneModel,
    structure: &Structure,
    view: &ViewState,
    overlays: &ViewOverlays,
    size: [u32; 2],
) -> Result<(), String> {
    save_png(path, scene, structure, view, overlays, size)
}

/// Write the structure as CIF (P1 after atom edits, handled by the kernel writer).
pub fn export_structure_cif(structure: &Structure, path: &Path) -> Result<(), String> {
    save_structure_to_cif(structure, path)
}

/// Write the structure as XYZ.
pub fn export_structure_xyz(structure: &Structure, path: &Path) -> Result<(), String> {
    save_structure_to_xyz(structure, path)
}

/// Write a computed PXRD pattern as CSV.
pub fn export_xrd_csv(pattern: &XrdPattern, path: &Path) -> Result<(), String> {
    core_export_xrd_csv(pattern, path)
}

/// Parse a `WIDTHxHEIGHT` size argument (accepts `x`, `X` or `*` separators).
/// Both dimensions are clamped to `16..=8192`; malformed input returns `None`.
pub fn parse_size_arg(text: &str) -> Option<[u32; 2]> {
    let t = text.trim().to_ascii_lowercase();
    let (w, h) = t.split_once('x').or_else(|| t.split_once('*'))?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    Some([w.clamp(16, 8192), h.clamp(16, 8192)])
}

/// Parse a `--style` argument: `ball`, `fill`, `poly` (plus long spellings).
pub fn style_from_arg(text: &str) -> Option<DisplayStyle> {
    match text.trim().to_ascii_lowercase().as_str() {
        "ball" | "ballstick" | "ball-stick" | "ball_and_stick" | "stick" => {
            Some(DisplayStyle::BallStick)
        }
        "fill" | "spacefill" | "space-filling" | "space_filling" | "spacefilling" => {
            Some(DisplayStyle::SpaceFilling)
        }
        "poly" | "polyhedra" | "polyhedron" | "polyhedral" => Some(DisplayStyle::Polyhedra),
        _ => None,
    }
}

/// Turn arbitrary text (a title or file stem) into a safe ASCII file stem.
pub fn safe_file_stem(text: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 60 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "structure".to_string()
    } else {
        out
    }
}

/// Suggested default PNG name for a structure (`<stem>.png`).
pub fn default_screenshot_name(structure: &Structure, prefix: &str) -> String {
    let base = if !structure.block_name.is_empty() {
        structure.block_name.as_str()
    } else if !structure.title.is_empty() {
        structure.title.as_str()
    } else {
        "structure"
    };
    let stem = safe_file_stem(base);
    if prefix.is_empty() {
        format!("{stem}.png")
    } else {
        format!("{prefix}-{stem}.png")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_argument_parsing() {
        assert_eq!(parse_size_arg("1600x1000"), Some([1600, 1000]));
        assert_eq!(parse_size_arg(" 800X600 "), Some([800, 600]));
        assert_eq!(parse_size_arg("640*480"), Some([640, 480]));
        assert_eq!(parse_size_arg("1x1"), Some([16, 16]));
        assert_eq!(parse_size_arg("99999x100"), Some([8192, 100]));
        assert_eq!(parse_size_arg("0x100"), None);
        assert_eq!(parse_size_arg("abc"), None);
        assert_eq!(parse_size_arg(""), None);
        assert_eq!(parse_size_arg("1600x"), None);
    }

    #[test]
    fn style_argument_parsing() {
        assert_eq!(style_from_arg("ball"), Some(DisplayStyle::BallStick));
        assert_eq!(style_from_arg("Fill"), Some(DisplayStyle::SpaceFilling));
        assert_eq!(
            style_from_arg("space-filling"),
            Some(DisplayStyle::SpaceFilling)
        );
        assert_eq!(style_from_arg("poly"), Some(DisplayStyle::Polyhedra));
        assert_eq!(style_from_arg("polyhedra"), Some(DisplayStyle::Polyhedra));
        assert_eq!(style_from_arg("unknown"), None);
    }

    #[test]
    fn safe_file_stems() {
        assert_eq!(safe_file_stem("NaCl (halite)"), "nacl-halite");
        assert_eq!(safe_file_stem("§§§"), "structure");
        assert_eq!(safe_file_stem(""), "structure");
        assert_eq!(safe_file_stem("../../etc/passwd"), "etc-passwd");
        assert!(safe_file_stem(&"a".repeat(200)).len() <= 60);
    }

    #[test]
    fn default_screenshot_names() {
        let mut s = Structure::default();
        s.block_name = "halite".to_string();
        assert_eq!(default_screenshot_name(&s, ""), "halite.png");
        assert_eq!(default_screenshot_name(&s, "shot"), "shot-halite.png");
        s.block_name.clear();
        s.title = "Quartz SiO2".to_string();
        assert_eq!(default_screenshot_name(&s, ""), "quartz-sio2.png");
        s.title.clear();
        assert_eq!(default_screenshot_name(&s, ""), "structure.png");
    }

    // ------------------------------------------------------------ atomic export

    fn test_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "crystal-mini-export-{}-{}-{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    /// Names of any leftover `*.tmp-*` files in `dir`.
    fn temp_entries(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| n.contains(".tmp-"))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn dir_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn atomic_write_creates_and_overwrites_files() {
        let dir = test_dir("overwrite");
        let target = dir.join("shot.png");
        assert!(!target.exists());

        write_bytes_atomic(&target, b"first payload").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"first payload");
        assert_eq!(dir_names(&dir), vec!["shot.png".to_string()]);

        // Overwrite with a payload of a different length.
        let second = vec![b'x'; 4096];
        write_bytes_atomic(&target, &second).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), second);

        // Empty payloads are valid too.
        write_bytes_atomic(&target, b"").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"");
        write_bytes_atomic(&target, b"final").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"final");

        assert!(
            temp_entries(&dir).is_empty(),
            "no temp files may remain: {:?}",
            temp_entries(&dir)
        );
        assert_eq!(dir_names(&dir), vec!["shot.png".to_string()]);

        // Missing parent directories are created.
        let nested = dir.join("a").join("b").join("deep.png");
        write_bytes_atomic(&nested, b"nested").unwrap();
        assert_eq!(std::fs::read(&nested).unwrap(), b"nested");
        assert!(temp_entries(&dir.join("a").join("b")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_failure_leaves_destination_untouched_and_cleans_temp() {
        // (a) The destination is an existing directory: the final rename fails,
        // the temp file is removed and the directory keeps its content.
        let dir = test_dir("fail-dir");
        let dest_dir = dir.join("target.png");
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::write(dest_dir.join("inside.txt"), b"keep").unwrap();
        let err =
            write_bytes_atomic(&dest_dir, b"payload").expect_err("directory destination fails");
        assert!(
            err.contains("target.png"),
            "error should name the destination: {err}"
        );
        assert!(dest_dir.is_dir());
        assert_eq!(std::fs::read(dest_dir.join("inside.txt")).unwrap(), b"keep");
        assert!(
            temp_entries(&dir).is_empty(),
            "temp leftovers after failed rename: {:?}",
            temp_entries(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);

        // (b) The parent path is an existing regular file: directory creation
        // fails before any temp file exists and the original file is intact.
        let dir = test_dir("fail-parent");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"original content").unwrap();
        let nested = blocker.join("child.png");
        let err = write_bytes_atomic(&nested, b"payload").expect_err("file parent must fail");
        assert!(
            err.contains("blocker"),
            "error should name the offending parent: {err}"
        );
        assert_eq!(std::fs::read(&blocker).unwrap(), b"original content");
        assert!(temp_entries(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);

        // (c) An empty output path is rejected without touching the filesystem.
        assert!(write_bytes_atomic(Path::new(""), b"x").is_err());
    }

    #[test]
    fn atomic_write_temp_names_do_not_collide() {
        let dir = test_dir("parallel");

        // Many sequential writes in one directory: unique names, no leftovers.
        for i in 0..32u32 {
            let target = dir.join(format!("seq-{i}.bin"));
            let payload = format!("sequential-{i}").into_bytes();
            write_bytes_atomic(&target, &payload).unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), payload);
        }
        assert!(
            temp_entries(&dir).is_empty(),
            "temp leftovers: {:?}",
            temp_entries(&dir)
        );

        // Concurrent writers in the same directory (distinct destinations) must
        // never share a temp name: every file must contain its own payload.
        let mut handles = Vec::new();
        for t in 0..8u32 {
            let dir = dir.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..8u32 {
                    let target = dir.join(format!("par-{t}-{i}.bin"));
                    let payload = vec![(t * 31 + i) as u8; 1024 + (i as usize) * 7];
                    write_bytes_atomic(&target, &payload).unwrap();
                    assert_eq!(std::fs::read(&target).unwrap(), payload);
                }
            }));
        }
        for h in handles {
            h.join().expect("writer thread must not panic");
        }
        for t in 0..8u32 {
            for i in 0..8u32 {
                let target = dir.join(format!("par-{t}-{i}.bin"));
                let expected = vec![(t * 31 + i) as u8; 1024 + (i as usize) * 7];
                assert_eq!(std::fs::read(&target).unwrap(), expected);
            }
        }
        assert!(
            temp_entries(&dir).is_empty(),
            "temp leftovers: {:?}",
            temp_entries(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_same_destination_races_leave_one_complete_payload() {
        let dir = test_dir("race");
        let target = dir.join("shared.bin");
        let mut handles = Vec::new();
        for t in 0..6u32 {
            let target = target.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..10u32 {
                    let payload = vec![(t * 17 + i) as u8; 2048];
                    // Replacing the same destination from several threads may
                    // legitimately lose a race with a clean error on some
                    // systems; a successful write always leaves a whole payload.
                    if write_bytes_atomic(&target, &payload).is_ok() {
                        if let Ok(got) = std::fs::read(&target) {
                            assert_eq!(got.len(), payload.len());
                        }
                    }
                }
            }));
        }
        for h in handles {
            h.join().expect("writer thread must not panic");
        }
        // After all writers finish the destination must hold one complete payload.
        let final_bytes = std::fs::read(&target).unwrap();
        assert_eq!(final_bytes.len(), 2048);
        assert!(
            temp_entries(&dir).is_empty(),
            "temp leftovers: {:?}",
            temp_entries(&dir)
        );
        assert_eq!(dir_names(&dir), vec!["shared.bin".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_png_uses_atomic_write_and_replaces_existing() {
        use image::GenericImageView;
        let dir = test_dir("savepng");
        let scene = SceneModel::default();
        let structure = Structure::default();
        let view = ViewState::default();
        let overlays = ViewOverlays::default();
        let target = dir.join("shot.png");

        save_png(&target, &scene, &structure, &view, &overlays, [64, 48]).unwrap();
        let first = std::fs::read(&target).unwrap();
        let img = image::load_from_memory_with_format(&first, image::ImageFormat::Png)
            .expect("first PNG decodes");
        assert_eq!(img.dimensions(), (64, 48));
        assert!(temp_entries(&dir).is_empty());

        // Overwrite atomically with a different size; the new file is complete.
        save_png(&target, &scene, &structure, &view, &overlays, [96, 40]).unwrap();
        let second = std::fs::read(&target).unwrap();
        let img = image::load_from_memory_with_format(&second, image::ImageFormat::Png)
            .expect("second PNG decodes");
        assert_eq!(img.dimensions(), (96, 40));
        assert_ne!(first, second);
        assert!(temp_entries(&dir).is_empty());

        // Destination is a directory: clean error naming the destination,
        // directory intact, no temp files left behind.
        let dir_dest = dir.join("as-dir.png");
        std::fs::create_dir_all(&dir_dest).unwrap();
        let err = save_png(&dir_dest, &scene, &structure, &view, &overlays, [32, 32])
            .expect_err("directory destination must fail");
        assert!(
            err.contains("as-dir.png"),
            "error should name the destination: {err}"
        );
        assert!(dir_dest.is_dir());
        assert!(temp_entries(&dir).is_empty());

        // A validation failure never touches the existing screenshot.
        assert!(save_png(&target, &scene, &structure, &view, &overlays, [0, 10]).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), second);
        assert!(temp_entries(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
