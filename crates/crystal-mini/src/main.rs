#![forbid(unsafe_code)]
//! **crystal for mini v1.0.0** — desktop entry point and command-line interface.
//!
//! Modes:
//!   * GUI (default): eframe/egui desktop application.
//!   * `--screenshot <png>`: deterministic CPU software render, then exit.
//!   * `--shot-ui` with `--screenshot`: best-effort window capture, falling
//!     back to the software renderer.
//!   * `--smoke-test`: open the real window, run a few frames, save a UI
//!     screenshot if possible, exit 0 and print `SMOKE OK`. Without an explicit
//!     `--screenshot` the UI capture is written to
//!     `%TEMP%\crystal-for-mini-smoke.png` (never the working directory).
//!   * `--list-library`, `--diagnose <file>`, `--version`, `--help`: text modes.
//!
//! No network access, no process launching, no scripting engine.
//!
//! Hardening (security review R-5 / R-9): the crate forbids `unsafe` code, a
//! panic hook records one bounded diagnostic line to
//! `%APPDATA%\crystal-for-mini\panic.log` (stderr still gets the default
//! report), and the frame body runs inside `catch_unwind` so a caught panic
//! becomes an in-app recovery banner instead of ending the session.

mod app;
mod camera;
mod export;
mod i18n;
mod library_ui;
mod panels;
mod settings;
mod software_render;
mod theme;
mod viewport;
mod widgets;

use app::{
    angle_degrees, background_from_index, distance_angstrom, style_from_settings,
    style_to_settings, CrystalApp, LaunchOptions, Tab,
};
use crystal_core::{
    build_scene, compute_crystal_metrics, density_g_cm3, element_symbol, expand_structure_symmetry,
    load_structure_file, parse_cif_text, rebuild_bond_table, refresh_structure, Bond,
    BondingOptions, ParseOptions, SceneModel, Structure,
};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

const VERSION_LINE: &str = "crystal for mini 1.0.0";
const WINDOW_TITLE: &str = "crystal for mini v1.0.0";

// ---------------------------------------------------------------- panic diagnostics (R-5)

/// File name of the app-level panic diagnostic log, kept beside the settings.
const PANIC_LOG_FILE_NAME: &str = "panic.log";

/// `%APPDATA%\crystal-for-mini\panic.log` (the same user-scoped directory as
/// the settings; `None` when no user directory is known).
fn panic_log_path() -> Option<PathBuf> {
    settings::settings_dir().map(|dir| dir.join(PANIC_LOG_FILE_NAME))
}

/// Seconds since the Unix epoch, or `0` when the clock is before the epoch.
fn unix_seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Renders panic payloads into text without panicking: `&str` and `String`
/// payloads are used directly, anything else becomes a fixed placeholder.
fn panic_payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// Replaces control characters with spaces and caps the result at `max_chars`
/// characters (an ellipsis marks a cut). Never panics, no byte indexing.
fn printable_capped(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for ch in text.chars() {
        if ch.is_control() {
            out.push(' ');
            continue;
        }
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
        count += 1;
    }
    out.trim().to_string()
}

/// Truncates `text` to at most `max_bytes` bytes on a UTF-8 character boundary.
fn cap_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_string()
}

/// Pure, testable formatter for one panic-log line: a single printable line
/// of at most [`settings::MAX_PANIC_LINE_BYTES`] bytes.
///
/// Source locations are compile-time file/line/column strings; the message is
/// clamped and control characters are neutralised so a panic payload can
/// never break the one-line-per-panic log format.
fn format_panic_log_line(
    payload: &str,
    location: Option<&str>,
    thread: Option<&str>,
    ts: u64,
) -> String {
    let payload = printable_capped(payload, 1200);
    let payload = if payload.is_empty() {
        "unknown panic".to_string()
    } else {
        payload
    };
    let location = location
        .map(|value| printable_capped(value, 160))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown location".to_string());
    let thread = thread
        .map(|value| printable_capped(value, 48))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unnamed".to_string());
    let line = format!("panic ts={ts} thread={thread} at {location}: {payload}");
    cap_utf8_bytes(&line, settings::MAX_PANIC_LINE_BYTES)
}

/// Builds the diagnostic line for a live panic, or `None` when it cannot be
/// formatted.
fn panic_log_line(info: &std::panic::PanicHookInfo<'_>, ts: u64) -> Option<String> {
    let payload = panic_payload_text(info.payload());
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()));
    let thread = std::thread::current().name().map(|name| name.to_string());
    Some(format_panic_log_line(
        &payload,
        location.as_deref(),
        thread.as_deref(),
        ts,
    ))
}

/// Installs the process-wide panic hook used by every mode.
///
/// The previously installed hook (Rust's default) still prints the full panic
/// report to stderr. In addition, one bounded diagnostic line is appended to
/// `%APPDATA%\crystal-for-mini\panic.log` (file capped at
/// [`settings::MAX_PANIC_LOG_BYTES`]); missing directories are created and all
/// I/O errors are ignored. The hook performs no `unwrap`, `expect`, indexing
/// or formatting that can panic.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        if let Some(line) = panic_log_line(info, unix_seconds_now()) {
            if let Some(path) = panic_log_path() {
                let _ = settings::append_capped_line(&path, &line, settings::MAX_PANIC_LOG_BYTES);
            }
        }
    }));
}

/// `--smoke-test` default UI-capture path when no `--screenshot` is given:
/// `%TEMP%\crystal-for-mini-smoke.png` (review R-8). Never CWD/install-dir.
fn default_smoke_path() -> PathBuf {
    app::default_smoke_path()
}

fn main() -> ExitCode {
    // Record crash diagnostics before anything else can fail.
    install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err}");
            eprintln!("Run `crystal-for-mini --help` for usage.");
            ExitCode::from(2)
        }
    }
}

#[derive(Default)]
struct Cli {
    launch: LaunchOptions,
    help: bool,
    version: bool,
    list_library: bool,
    diagnose: Option<PathBuf>,
}

fn next_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("option {flag} requires a value"))
}

fn parse_flag(text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        other => Err(format!("expected on|off, got '{other}'")),
    }
}

fn parse_supercell(text: &str) -> Result<[i32; 3], String> {
    let parts: Vec<&str> = text.split(['x', 'X', '*', ',']).collect();
    let mut out = [1i32; 3];
    match parts.len() {
        1 => {
            let n = parts[0]
                .trim()
                .parse::<i32>()
                .map_err(|_| format!("invalid supercell '{text}'"))?;
            out = [n, n, n];
        }
        3 => {
            for (i, part) in parts.iter().enumerate() {
                out[i] = part
                    .trim()
                    .parse::<i32>()
                    .map_err(|_| format!("invalid supercell '{text}'"))?;
            }
        }
        _ => {
            return Err(format!(
                "invalid supercell '{text}' (use NxNxN, e.g. 2x2x2)"
            ))
        }
    }
    for v in &mut out {
        *v = (*v).clamp(1, 8);
    }
    Ok(out)
}

fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--help" | "-h" | "/?" => cli.help = true,
            "--version" | "-V" => cli.version = true,
            "--list-library" => cli.list_library = true,
            "--diagnose" => {
                let value = next_value(args, &mut i, "--diagnose")?;
                cli.diagnose = Some(PathBuf::from(value));
            }
            "--scene" => {
                let value = next_value(args, &mut i, "--scene")?;
                cli.launch.scene = Some(PathBuf::from(value));
            }
            "--screenshot" => {
                let value = next_value(args, &mut i, "--screenshot")?;
                cli.launch.screenshot = Some(PathBuf::from(value));
            }
            "--size" => {
                let value = next_value(args, &mut i, "--size")?;
                let size = crate::export::parse_size_arg(&value)
                    .ok_or_else(|| format!("invalid --size '{value}' (use WxH, e.g. 1600x1000)"))?;
                let w = size[0].clamp(64, 8192);
                let h = size[1].clamp(64, 8192);
                cli.launch.size = Some([w, h]);
            }
            "--supercell" => {
                let value = next_value(args, &mut i, "--supercell")?;
                cli.launch.supercell = Some(parse_supercell(&value)?);
            }
            "--style" => {
                let value = next_value(args, &mut i, "--style")?;
                let style = crate::export::style_from_arg(&value)
                    .ok_or_else(|| format!("invalid --style '{value}' (use ball|fill|poly)"))?;
                cli.launch.style = Some(style_to_settings(style).to_string());
            }
            "--bg" => {
                let value = next_value(args, &mut i, "--bg")?;
                let index = value
                    .trim()
                    .parse::<u8>()
                    .map_err(|_| format!("invalid --bg '{value}' (use 0..4)"))?;
                if index > 4 {
                    return Err(format!("invalid --bg '{value}' (use 0..4)"));
                }
                cli.launch.background = Some(index);
            }
            "--boundary" => {
                let value = next_value(args, &mut i, "--boundary")?;
                cli.launch.boundary = Some(parse_flag(&value)?);
            }
            "--polyhedra" => {
                let value = next_value(args, &mut i, "--polyhedra")?;
                cli.launch.polyhedra = Some(parse_flag(&value)?);
            }
            "--transparent" => cli.launch.transparent = true,
            "--demo" => {
                let value = next_value(args, &mut i, "--demo")?;
                cli.launch.demo = Some(value);
            }
            "--lang" => {
                let value = next_value(args, &mut i, "--lang")?;
                let code = value.trim().to_ascii_lowercase();
                if code != "zh" && code != "en" {
                    return Err(format!("invalid --lang '{value}' (use zh|en)"));
                }
                cli.launch.lang = Some(code);
            }
            "--shot-ui" => cli.launch.shot_ui = true,
            "--smoke-test" => cli.launch.smoke = true,
            "--library" => cli.launch.open_library = true,
            "--tab" => {
                let value = next_value(args, &mut i, "--tab")?;
                let tab = Tab::from_arg(&value)
                    .ok_or_else(|| format!("unknown --tab '{value}' (structure|atoms|bonds|cell|polyhedra|analysis|render|performance|settings)"))?;
                cli.launch.tab = Some(tab);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option '{other}'"));
            }
            positional => {
                if cli.launch.scene.is_none() {
                    cli.launch.scene = Some(PathBuf::from(positional));
                } else {
                    return Err(format!("unexpected extra argument '{positional}'"));
                }
            }
        }
        i += 1;
    }
    Ok(cli)
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let cli = parse_args(&args)?;
    if cli.help {
        print_help();
        return Ok(ExitCode::SUCCESS);
    }
    if cli.version {
        println!("{VERSION_LINE}");
        return Ok(ExitCode::SUCCESS);
    }
    if cli.list_library {
        return Ok(list_library());
    }
    if let Some(path) = &cli.diagnose {
        return Ok(diagnose(path));
    }

    let launch = cli.launch;
    if launch.smoke {
        return Ok(run_smoke(launch));
    }
    if let Some(shot) = launch.screenshot.clone() {
        if launch.shot_ui {
            if let Some(code) = try_ui_screenshot(&launch) {
                return Ok(code);
            }
        }
        return Ok(software_screenshot(&launch, &shot));
    }
    run_gui(launch)
}

fn print_help() {
    println!(
        "{VERSION_LINE} — a secure, native Rust crystallography workstation

Usage: crystal-for-mini [options] [file.cif|file.xyz|file.vesta|file.vasp|file.pdb]

  --scene <file>            structure to open in the window / render (also accepted as a positional file)
  --screenshot <png>        render with the deterministic software renderer and exit
  --shot-ui                 with --screenshot: capture the real window UI (best effort), else fall back to the software renderer
  --size <WxH>              window / screenshot size (screenshot default 1600x1000, window default 1440x900)
  --supercell <NxNxN>       supercell to display (1-8 per axis, e.g. 2x2x2)
  --style ball|fill|poly    display style: ball-and-stick, space filling or polyhedra
  --bg <0..4>               background preset: 0 obsidian, 1 paper, 2 sapphire, 3 gallery, 4 parchment
  --boundary on|off         show atoms that own bonds crossing the cell
  --polyhedra on|off        build coordination polyhedra
  --transparent             transparent PNG background (software renderer)
  --tab <name>              initial panel: structure|atoms|bonds|cell|polyhedra|analysis|render|performance|settings
  --demo <name>             precompute a real analysis view for screenshots/QA: xrd|rdf|saed|topology|topology7|topology5|
                            measure|angle|lattice|polyhedra|coordination|cell|guard|dirty
  --lang zh|en              interface language for this run (default: persisted setting, 中文)
  --library                 open the crystal library at start
  --list-library            print the embedded crystal library index and exit
  --diagnose <file>         parse a structure file, print diagnostics and exit
  --smoke-test              open the real window, run a few frames, save a UI screenshot if possible, exit 0 and print SMOKE OK
                            (without --screenshot the capture is written to %TEMP%\\crystal-for-mini-smoke.png)
  --version                 print \"crystal for mini 1.0.0\"
  --help                    show this help

All data is local: the 263-entry crystal library and examples are embedded in the
binary; there is no network access, no process launching and no scripting engine.
"
    );
}

fn list_library() -> ExitCode {
    let entries = library_ui::library_entries();
    println!(
        "{VERSION_LINE} — crystal library ({} entries, embedded)",
        entries.len()
    );
    println!(
        "{:>4}  {:<28}  {:<34}  {:<24}  {:<16}  cod",
        "#", "file", "name (zh / en)", "formula", "space group"
    );
    for (i, e) in entries.iter().enumerate() {
        println!(
            "{:>4}  {:<28}  {:<34}  {:<24}  {:<16}  {}",
            i + 1,
            widgets::clamp_text(&e.file, 40),
            widgets::clamp_text(&format!("{} / {}", e.zh, e.en), 60),
            widgets::clamp_text(&e.formula, 30),
            widgets::clamp_text(&e.space_group, 24),
            if e.cod.is_empty() {
                "-"
            } else {
                e.cod.as_str()
            }
        );
    }
    println!("{} entries", entries.len());
    ExitCode::SUCCESS
}

fn load_cli_structure(path: Option<&Path>) -> Result<Structure, String> {
    let options = ParseOptions::default();
    let mut structure = if let Some(path) = path {
        load_structure_file(path, &options)
            .map_err(|e| format!("cannot load {}: {e}", path.display()))?
    } else {
        let text = library_ui::library_cif_text("halite.cif")
            .ok_or_else(|| "embedded asset library/halite.cif is missing".to_string())?;
        parse_cif_text(text, &options).map_err(|e| format!("embedded halite.cif: {e}"))?
    };
    if structure.atoms.is_empty() && !structure.sites.is_empty() {
        expand_structure_symmetry(&mut structure, 1e-3);
    }
    refresh_structure(&mut structure);
    Ok(structure)
}

fn diagnose(path: &Path) -> ExitCode {
    println!("{VERSION_LINE} — diagnose {}", path.display());
    let options = ParseOptions::default();
    let mut structure = match load_structure_file(path, &options) {
        Ok(structure) => structure,
        Err(err) => {
            eprintln!("error: cannot load {}: {err}", path.display());
            return ExitCode::from(1);
        }
    };
    if structure.atoms.is_empty() && !structure.sites.is_empty() {
        expand_structure_symmetry(&mut structure, 1e-3);
    }
    refresh_structure(&mut structure);
    let report = rebuild_bond_table(&mut structure, &BondingOptions::default());
    let metrics = compute_crystal_metrics(&structure);
    let cell = structure.cell;
    println!("Format: {}", structure.format.name());
    println!("Title: {}", widgets::clamp_text(&structure.title, 120));
    println!(
        "Space group: {} (#{})  mode: {}",
        widgets::clamp_text(&structure.space_group_name, 60),
        structure.space_group_number,
        if structure.symmetry_expanded {
            "symmetry-expanded"
        } else {
            "explicit atoms"
        }
    );
    println!(
        "Cell: a={:.4} b={:.4} c={:.4} Å  alpha={:.3} beta={:.3} gamma={:.3}°  valid={}",
        cell.a, cell.b, cell.c, cell.alpha, cell.beta, cell.gamma, cell.valid
    );
    println!("Volume: {:.4} Å³", cell.volume);
    println!("Density: {:.4} g/cm³", density_g_cm3(&structure));
    println!(
        "Crystal system: {} / {}",
        metrics.system_en, metrics.system_zh
    );
    println!(
        "Sites: {}  Atoms: {}  Symmetry ops: {}  periodic: {}",
        structure.sites.len(),
        structure.atoms.len(),
        structure.symmetry_ops.len(),
        structure.periodic
    );
    println!(
        "Bonds: {}  (candidates {}, accepted {}, rejected long {}, short {}, valence-capped {}, H-bonds {}, unbonded atoms {})  {:.2} ms",
        structure.bonds.len(),
        report.candidates,
        report.accepted,
        report.rejected_long,
        report.rejected_short,
        report.capped_by_valence,
        report.hydrogen_bonds,
        report.unbonded_atoms,
        report.elapsed_ms
    );
    let mut composition: Vec<String> = Vec::new();
    for z in &structure.element_order {
        if let Some(count) = structure.element_counts.get(z) {
            composition.push(format!("{} {}", element_symbol(*z), count));
        }
    }
    if !composition.is_empty() {
        println!("Elements: {}", composition.join(", "));
    }
    if structure.truncated {
        println!("Warning: atom expansion was truncated at the safety limit");
    }
    if !structure.warnings.trim().is_empty() {
        println!(
            "Warnings: {}",
            widgets::clamp_multiline(&structure.warnings, 4000)
        );
    }
    if !structure.note.trim().is_empty() {
        println!("Notes: {}", widgets::clamp_multiline(&structure.note, 4000));
    }
    println!("Result: OK");
    ExitCode::SUCCESS
}

fn run_gui_inner(launch: LaunchOptions) -> Result<(), String> {
    let window_size = if let Some(size) = launch.size {
        [size[0] as f32, size[1] as f32]
    } else {
        settings::Settings::load().window_size
    };
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(window_size)
            .with_min_inner_size([980.0, 640.0])
            .with_app_id("crystal-for-mini")
            // Drag & drop is an explicit user action; the app only consumes
            // the first dropped regular file (see app.rs handle_dropped_files).
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        WINDOW_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(CrystalApp::new(cc, launch)))),
    )
    .map(|_| ())
    .map_err(|err| format!("cannot start the desktop window: {err}"))
}

fn run_gui(launch: LaunchOptions) -> Result<ExitCode, String> {
    run_gui_inner(launch)?;
    Ok(ExitCode::SUCCESS)
}

/// Snapshot of an existing output file, taken before a windowed capture run.
///
/// The capture writes atomically (temp + rename), so a pre-existing file is
/// never deleted or truncated up front; comparing the snapshot before and
/// after the run tells us whether this run actually produced a new screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// True when `path` is a non-empty file that did not exist before the capture
/// run or changed (length or modification time) during it.
fn capture_produced_file(path: &Path, before: Option<FileStamp>) -> bool {
    let Some(after) = file_stamp(path) else {
        return false;
    };
    if after.len == 0 {
        return false;
    }
    match before {
        None => true,
        Some(old) => after.len != old.len || after.modified != old.modified,
    }
}

/// `--shot-ui --screenshot <png>`: try the real window first. Returns `None`
/// when the windowed capture was unavailable so the caller can fall back to
/// the deterministic software renderer.
fn try_ui_screenshot(launch: &LaunchOptions) -> Option<ExitCode> {
    let path = launch.screenshot.clone()?;
    // Do NOT delete a pre-existing file first: the capture writes atomically,
    // so the old content survives a failed capture. A before/after snapshot
    // decides whether this run produced a fresh screenshot.
    let before = file_stamp(&path);
    match run_gui_inner(launch.clone()) {
        Ok(()) => {
            if capture_produced_file(&path, before) {
                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                println!("UI screenshot: {} ({} bytes)", path.display(), bytes);
                Some(ExitCode::SUCCESS)
            } else {
                eprintln!("--shot-ui: the window closed without a screenshot; falling back to the software renderer");
                None
            }
        }
        Err(err) => {
            eprintln!("--shot-ui: {err}; falling back to the software renderer");
            None
        }
    }
}

/// `--smoke-test`: open the real window, run a few frames, save a UI
/// screenshot if possible, then exit 0 and print `SMOKE OK`.
///
/// Without an explicit `--screenshot` the capture goes to
/// `%TEMP%\crystal-for-mini-smoke.png` (review R-8), never to the working or
/// install directory.
fn run_smoke(launch: LaunchOptions) -> ExitCode {
    let path = launch.screenshot.clone().unwrap_or_else(default_smoke_path);
    let mut launch = launch;
    launch.screenshot = Some(path.clone());
    let before = file_stamp(&path);
    match run_gui_inner(launch) {
        Ok(()) => {
            if capture_produced_file(&path, before) {
                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                println!("UI screenshot: {} ({} bytes)", path.display(), bytes);
            } else {
                eprintln!(
                    "warning: the windowed UI screenshot could not be captured (see messages above)"
                );
            }
            println!("SMOKE OK");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("smoke test failed: {err}");
            ExitCode::from(1)
        }
    }
}

fn build_cli_scene(
    structure: &Structure,
    launch: &LaunchOptions,
    build_polyhedra: bool,
) -> Result<SceneModel, String> {
    let mut params = crystal_core::SceneParams::default();
    let sc = launch.supercell.unwrap_or([1, 1, 1]);
    params.supercell = crystal_core::IVec3::new(sc[0], sc[1], sc[2]);
    params.include_boundary = launch.boundary.unwrap_or(false);
    params.complete_cell = true;
    params.bonding = BondingOptions::default();
    params.build_polyhedra = build_polyhedra;
    params.compute_ambient_occlusion = true;
    build_scene(structure, &params)
}

/// Loads an embedded topology example (`7` = dia-c7-axial, `5` =
/// atc-dia-c5-centers) together with its `.clnet` net edges. Only embedded
/// assets are read; same-named files on disk are never touched.
fn load_embedded_topology(which: &str) -> Result<(Structure, Vec<Bond>), String> {
    let base = if which == "5" {
        "atc-dia-c5-centers"
    } else {
        "dia-c7-axial"
    };
    let options = ParseOptions::default();
    let cif = library_ui::asset_text(&format!("examples/topology/{base}.cif"))
        .ok_or_else(|| format!("embedded asset examples/topology/{base}.cif is missing"))?;
    let mut structure =
        parse_cif_text(cif, &options).map_err(|e| format!("embedded {base}.cif: {e}"))?;
    if structure.atoms.is_empty() && !structure.sites.is_empty() {
        expand_structure_symmetry(&mut structure, 1e-3);
    }
    refresh_structure(&mut structure);
    let clnet = library_ui::asset_text(&format!("examples/topology/{base}.clnet"))
        .ok_or_else(|| format!("embedded asset examples/topology/{base}.clnet is missing"))?;
    let edges = crystal_core::read_net_edges(clnet, &structure)
        .map_err(|e| format!("embedded {base}.clnet: {e}"))?;
    Ok((structure, edges))
}

fn is_topology_demo(key: &str) -> bool {
    matches!(
        key,
        "topology7" | "7" | "7fold" | "topology5" | "5" | "5fold"
    )
}

/// Fills `ViewOverlays` for the analysis demos that the deterministic software
/// renderer can draw (topology lines + shortest ring, measurements, lattice
/// plane). Analysis demos are purely UI-side; this mirrors that state for
/// canvas-only `--screenshot` runs.
fn apply_software_demo(
    structure: &Structure,
    demo: Option<&str>,
    supplied_edges: Option<&[Bond]>,
    launch: &LaunchOptions,
    overlays: &mut viewport::ViewOverlays,
) {
    let Some(key) = demo else {
        return;
    };
    let cell = structure.cell;
    match key {
        "topology" | "topology7" | "topology5" | "7" | "7fold" | "5" | "5fold" => {
            let edges: Vec<Bond> = match supplied_edges {
                Some(edges) => edges.to_vec(),
                None => structure.bonds.clone(),
            };
            let graph = crystal_core::analyze_topology(structure, &edges);
            let mut lines: Vec<([f32; 3], [f32; 3], [u8; 3])> = Vec::new();
            for edge in &edges {
                let (Some(a), Some(b)) = (structure.atoms.get(edge.a), structure.atoms.get(edge.b))
                else {
                    continue;
                };
                let pa = a.cart.as_f32().to_array();
                let pb = (b.cart
                    + cell.av * edge.shift.x as f64
                    + cell.bv * edge.shift.y as f64
                    + cell.cv * edge.shift.z as f64)
                    .as_f32()
                    .to_array();
                let net = graph.family.get(edge.a).copied().unwrap_or(0);
                let packed = crystal_core::net_color(net as i64);
                lines.push((
                    pa,
                    pb,
                    [
                        ((packed >> 16) & 0xFF) as u8,
                        ((packed >> 8) & 0xFF) as u8,
                        (packed & 0xFF) as u8,
                    ],
                ));
            }
            // Shortest ring around atom 0, same highlight colour as the UI.
            let local = crystal_core::analyze_site(&graph, 0);
            let ring = &local.ring_path;
            if ring.len() >= 2 {
                let pos = |v: &crystal_core::NetVertex| -> Option<[f32; 3]> {
                    let a = structure.atoms.get(usize::try_from(v.atom).ok()?)?;
                    let dx = v.cell[0] as f64;
                    let dy = v.cell[1] as f64;
                    let dz = v.cell[2] as f64;
                    Some(
                        (a.cart + cell.av * dx + cell.bv * dy + cell.cv * dz)
                            .as_f32()
                            .to_array(),
                    )
                };
                for i in 0..ring.len() {
                    let p0 = pos(&ring[i]);
                    let p1 = pos(&ring[(i + 1) % ring.len()]);
                    if let (Some(a), Some(b)) = (p0, p1) {
                        lines.push((a, b, [0xF4, 0xC2, 0x6B]));
                    }
                }
            }
            overlays.topology_lines = lines;
        }
        "measure" | "distance" | "angle" => {
            let want_angle = key == "angle";
            let atom_count = structure.atoms.len();
            let mut sites: Vec<usize> = Vec::new();
            if let Some(bond) = structure.bonds.first() {
                let (a, b) = (bond.a, bond.b);
                if a < atom_count && b < atom_count && a != b {
                    if want_angle {
                        let third = structure.bonds.iter().find_map(|other| {
                            if other.a == b && other.b != a && other.b < atom_count && other.b != b
                            {
                                Some(other.b)
                            } else if other.b == b
                                && other.a != a
                                && other.a < atom_count
                                && other.a != b
                            {
                                Some(other.a)
                            } else {
                                None
                            }
                        });
                        if let Some(c) = third {
                            sites = vec![a, b, c];
                        }
                    }
                    if sites.is_empty() {
                        sites = vec![a, b];
                    }
                }
            }
            if sites.is_empty() {
                sites = if want_angle && atom_count >= 3 {
                    vec![0, 1, 2]
                } else if atom_count >= 2 {
                    vec![0, 1]
                } else {
                    (0..atom_count).collect()
                };
            }
            let mut pts: Vec<[f32; 3]> = Vec::new();
            for site in &sites {
                if let Some(atom) = structure.atoms.get(*site) {
                    pts.push(atom.cart.as_f32().to_array());
                }
            }
            let mut labels: Vec<([f32; 3], String)> = Vec::new();
            for i in 0..pts.len().saturating_sub(1) {
                let d = distance_angstrom(pts[i], pts[i + 1]);
                let mid = [
                    (pts[i][0] + pts[i + 1][0]) * 0.5,
                    (pts[i][1] + pts[i + 1][1]) * 0.5,
                    (pts[i][2] + pts[i + 1][2]) * 0.5,
                ];
                labels.push((mid, format!("{d:.3} Å")));
            }
            if pts.len() == 3 {
                let angle = angle_degrees(pts[0], pts[1], pts[2]);
                labels.push((pts[1], format!("{angle:.1}°")));
            }
            overlays.measurement_points = pts;
            overlays.measurement_labels = labels;
            overlays.show_measurement_points = true;
        }
        "lattice" | "plane" => {
            if structure.cell.valid {
                let sc = launch.supercell.unwrap_or([1, 1, 1]);
                let spec = crystal_core::LatticePlaneSpec::default();
                overlays.lattice_plane = crystal_core::build_lattice_plane_mesh(
                    &structure.cell,
                    crystal_core::IVec3::new(sc[0], sc[1], sc[2]),
                    &spec,
                );
            }
        }
        _ => {}
    }
}

fn software_screenshot(launch: &LaunchOptions, path: &Path) -> ExitCode {
    let demo = launch
        .demo
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase());
    let demo_key = demo.as_deref().unwrap_or("");
    let mut supplied_edges: Option<Vec<Bond>> = None;
    let mut structure = if is_topology_demo(demo_key) {
        let which = if demo_key.contains('5') { "5" } else { "7" };
        match load_embedded_topology(which) {
            Ok((structure, edges)) => {
                supplied_edges = Some(edges);
                structure
            }
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(1);
            }
        }
    } else {
        match load_cli_structure(launch.scene.as_deref()) {
            Ok(structure) => structure,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(1);
            }
        }
    };
    let _ = rebuild_bond_table(&mut structure, &BondingOptions::default());

    let style = launch
        .style
        .as_deref()
        .map(style_from_settings)
        .unwrap_or(viewport::DisplayStyle::BallStick);
    let build_polyhedra = launch
        .polyhedra
        .unwrap_or(style == viewport::DisplayStyle::Polyhedra);
    let scene = match build_cli_scene(&structure, launch, build_polyhedra) {
        Ok(scene) => scene,
        Err(err) => {
            eprintln!("error: scene build failed: {err}");
            return ExitCode::from(1);
        }
    };

    let mut view = viewport::ViewState::default();
    view.style = style;
    view.background = background_from_index(launch.background.unwrap_or(0));
    view.transparent_background = launch.transparent;
    view.supersample = 1;
    view.show_polyhedra = build_polyhedra;
    view.show_bonds = true;
    view.show_cell = true;
    view.show_subcell = false;
    view.show_labels = false;
    view.show_legend = true;
    view.show_axes = true;
    view.gem_mode = false;
    view.show_ao = true;
    view.show_vignette = true;
    view.atom_scale = 0.32;
    view.bond_radius = 0.07;
    // Frame the whole cell: set the aspect first so the structure-aware fit
    // (atoms + display radii + cell wireframe corners) is exact for this image.
    let mut overlays = viewport::ViewOverlays::default();
    apply_software_demo(
        &structure,
        demo.as_deref(),
        supplied_edges.as_deref(),
        launch,
        &mut overlays,
    );
    let [w, h] = launch.size.unwrap_or([1600, 1000]);
    let size = [w.clamp(64, 8192), h.clamp(64, 8192)];
    view.camera.set_viewport(size[0] as f32, size[1] as f32);
    view.camera.reset();
    let has_overlays = !overlays.topology_lines.is_empty()
        || overlays.lattice_plane.is_some()
        || !overlays.measurement_points.is_empty();
    if has_overlays {
        // Include overlay geometry (topology nets, plane, measurement points)
        // in the framing so nothing is clipped.
        let mut points: Vec<[f32; 3]> = Vec::new();
        for atom in &scene.atoms {
            points.push(atom.pos.to_array());
        }
        if structure.cell.valid {
            for corner in structure.cell.corners() {
                points.push(corner.as_f32().to_array());
            }
        }
        for (a, b, _) in &overlays.topology_lines {
            points.push(*a);
            points.push(*b);
        }
        for point in &overlays.measurement_points {
            points.push(*point);
        }
        if let Some(mesh) = &overlays.lattice_plane {
            for v in &mesh.polygon {
                points.push(v.to_array());
            }
        }
        app::fit_view_to_points(&mut view, &points, 1.0);
    } else {
        view.fit_to_scene_and_structure(&scene, &structure);
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                eprintln!("error: cannot create {}: {err}", parent.display());
                return ExitCode::from(1);
            }
        }
    }
    match crate::export::export_png(path, &scene, &structure, &view, &overlays, size) {
        Ok(()) => {
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            println!(
                "Screenshot: {} ({}×{}, {} bytes, style={}, scene atoms={}, bonds={}, polyhedra={})",
                path.display(),
                size[0],
                size[1],
                bytes,
                style_to_settings(style),
                scene.stats.atoms,
                scene.stats.bonds,
                scene.stats.polyhedra
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: screenshot failed: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_DIR_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn test_dir(label: &str) -> PathBuf {
        let n = TEST_DIR_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "crystal-mini-main-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn panic_log_line_is_single_bounded_line() {
        let line = format_panic_log_line(
            "boom\nsecond line\twith control \u{0007}chars",
            Some("crates/crystal-mini/src/app.rs:12:3"),
            Some("main"),
            1_700_000_000,
        );
        assert!(
            line.starts_with(
                "panic ts=1700000000 thread=main at crates/crystal-mini/src/app.rs:12:3: "
            ),
            "{line}"
        );
        assert!(!line.contains('\n'), "single line: {line:?}");
        assert!(!line.contains('\t'), "control chars neutralised: {line:?}");
        assert!(
            !line.contains('\u{0007}'),
            "control chars neutralised: {line:?}"
        );
        assert!(line.len() <= settings::MAX_PANIC_LINE_BYTES);

        // An absurdly long multi-byte payload is truncated on a UTF-8 boundary.
        let long = format!("{}界{}", "a".repeat(5000), "b".repeat(5000));
        let line = format_panic_log_line(&long, None, None, 0);
        assert!(
            line.len() <= settings::MAX_PANIC_LINE_BYTES,
            "len={}",
            line.len()
        );
        assert!(line.is_char_boundary(line.len()));
        assert!(line.starts_with("panic ts=0 thread=unnamed at unknown location: "));
        assert!(!line.contains('\n'));

        // Empty payload / blank fields use safe placeholders.
        let line = format_panic_log_line("   ", None, Some("  "), 7);
        assert!(line.contains("unknown location"), "{line}");
        assert!(line.contains("unknown panic"), "{line}");
        assert!(line.contains("thread=unnamed"), "{line}");
    }

    #[test]
    fn panic_payload_text_handles_str_string_and_other() {
        let borrowed: &str = "static str payload";
        assert_eq!(panic_payload_text(&borrowed), "static str payload");
        let owned = String::from("owned string payload");
        assert_eq!(panic_payload_text(&owned), "owned string payload");
        let number: u32 = 7;
        assert_eq!(panic_payload_text(&number), "non-string panic payload");
    }

    #[test]
    fn panic_hook_info_formats_through_panic_log_line() {
        // Capture a real `PanicHookInfo` with a temporary hook and run it
        // through the production formatter. No file is written and the
        // previous hook is restored immediately.
        let previous = std::panic::take_hook();
        let captured: std::sync::Arc<std::sync::Mutex<Option<String>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = captured.clone();
        std::panic::set_hook(Box::new(move |info| {
            if let Ok(mut guard) = slot.lock() {
                *guard = panic_log_line(info, 123);
            }
        }));
        let result = std::panic::catch_unwind(|| panic!("hook format check: {}", 42));
        std::panic::set_hook(previous);
        assert!(result.is_err(), "the test panic must unwind");
        let line = captured
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .unwrap_or_default();
        assert!(line.starts_with("panic ts=123 thread="), "{line}");
        assert!(line.contains("hook format check: 42"), "{line}");
        assert!(
            line.contains("main.rs:"),
            "source location is included: {line}"
        );
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert!(line.len() <= settings::MAX_PANIC_LINE_BYTES);
    }

    #[test]
    fn panic_log_path_is_under_the_user_directory() {
        if let Some(path) = panic_log_path() {
            assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("panic.log"));
            assert!(
                path.ends_with("crystal-for-mini/panic.log")
                    || path.ends_with("crystal-for-mini\\panic.log")
            );
        }
    }

    #[test]
    fn panic_log_appender_keeps_the_file_bounded() {
        let dir = test_dir("panic-log");
        let log = dir.join("panic.log");
        settings::append_capped_line(
            &log,
            "panic ts=1 thread=main at a.rs:1:1: first",
            settings::MAX_PANIC_LOG_BYTES,
        )
        .expect("append first");
        settings::append_capped_line(
            &log,
            "panic ts=2 thread=main at b.rs:2:2: second",
            settings::MAX_PANIC_LOG_BYTES,
        )
        .expect("append second");
        let text = std::fs::read_to_string(&log).expect("read log");
        assert_eq!(text.lines().count(), 2, "both diagnostics kept: {text}");
        assert!(text.lines().next().unwrap_or("").starts_with("panic ts=1"));

        // Push far more than the cap: the file is replaced, never grows past it.
        for i in 0..2000 {
            let line = format!("panic ts={i} filler {}", "x".repeat(120));
            let _ = settings::append_capped_line(&log, &line, settings::MAX_PANIC_LOG_BYTES);
        }
        let len = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(u64::MAX);
        assert!(
            len <= settings::MAX_PANIC_LOG_BYTES,
            "panic log capped at {} bytes, got {len}",
            settings::MAX_PANIC_LOG_BYTES
        );
        assert!(len > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capture_snapshot_detects_new_and_changed_files() {
        let dir = test_dir("capture-snapshot");
        let shot = dir.join("shot.png");
        // Missing before and after: no capture.
        let before = file_stamp(&shot);
        assert!(before.is_none());
        assert!(!capture_produced_file(&shot, before));

        // Pre-existing file that the run did not touch: stale, not a success.
        std::fs::write(&shot, b"old").unwrap();
        let before = file_stamp(&shot);
        assert!(before.is_some());
        assert!(!capture_produced_file(&shot, before));

        // Pre-existing file rewritten by the capture (length changed): success.
        std::fs::write(&shot, b"old-and-new").unwrap();
        assert!(capture_produced_file(&shot, before));

        // Fresh file (no prior snapshot) is a success; an empty file is not.
        let fresh = dir.join("fresh.png");
        std::fs::write(&fresh, b"png").unwrap();
        assert!(capture_produced_file(&fresh, None));
        let empty = dir.join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        assert!(!capture_produced_file(&empty, None));
        assert!(!capture_produced_file(&dir.join("missing.png"), None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn smoke_default_path_is_in_the_temp_directory() {
        let path = default_smoke_path();
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("crystal-for-mini-smoke.png")
        );
        assert_eq!(
            path.parent().map(|p| p.to_path_buf()),
            Some(std::env::temp_dir())
        );
        assert!(!path.starts_with(std::env::current_dir().unwrap_or_default()));
    }
}
