//! Structure file readers and writers (implementation owner: core-parsers).
//!
//! Ported from `crystal++ 1.7.0`: `CifParser.cpp`, `XyzParser.cpp`,
//! `VestaParser.cpp`, `PoscarParser.cpp`, `PdbParser.cpp` and
//! `ParsersCommon.cpp`. Every reader is a pure function over in-memory text and
//! treats its input as untrusted data:
//!
//!   * parsers accept an in-memory `&str`,
//!   * loaders/savers take an explicit `&Path`,
//!   * all limits live in `ParseOptions` (site cap, expansion cap, file cap).

use crate::bonding::{rebuild_bond_table, BondingOptions};
use crate::cell::Cell;
use crate::elements::{atomic_number_from_text, find_element_by_symbol, get_element};
use crate::math::{DMat3, DVec3, DEG_TO_RAD, RAD_TO_DEG};
use crate::structure::{
    expand_structure_symmetry, refresh_structure, Atom, AtomSite, SourceFormat, Structure,
};
use crate::symmetry::{
    builtin_space_group_operations, parse_symmetry_operation, same_operation,
    space_group_default_setting, space_group_number_from_symbol,
    space_group_operations_for_setting, space_group_setting_choice, space_group_setting_from_hall,
    space_group_setting_hall, space_group_setting_it_number, space_group_setting_label,
    space_group_setting_short_name, space_group_settings_for_number, SymOp,
};
use crate::text::{parse_double, parse_int, parse_number_with_sigma, split_whitespace, trim};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Hard cap on the size of a structure file read from disk (64 MiB).
pub const MAX_TEXT_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Hard cap on the number of atom sites a parser will materialise, even when a
/// caller passes a larger `ParseOptions::max_sites`.
pub const MAX_PARSE_SITES: usize = 100_000;

// Resource-exhaustion budgets. Untrusted files may not amplify a small input
// into unbounded allocations or quadratic CPU work; every limit below turns
// excess input into a warning plus truncation instead of a hang.
/// Maximum number of CIF tokens materialised from one document.
const MAX_CIF_TOKENS: usize = 2_000_000;
/// Maximum length of one CIF token in bytes; longer values are truncated.
const MAX_CIF_TOKEN_BYTES: usize = 64 * 1024;
/// Maximum number of data blocks kept from one CIF document.
const MAX_CIF_BLOCKS: usize = 256;
/// Maximum number of headers in one CIF loop.
const MAX_CIF_LOOP_HEADERS: usize = 256;
/// Maximum number of values stored in one CIF loop.
const MAX_CIF_LOOP_VALUES: usize = 1_000_000;
/// Maximum number of explicit symmetry operations kept per structure.
pub const MAX_SYMOPS: usize = 2048;
/// Maximum CIF number token length (bytes) accepted before the numeric parsers.
const MAX_NUMBER_TOKEN_BYTES: usize = 512;
/// Largest |coordinate| (fractional or Cartesian, in Å) accepted from a file.
/// Anything beyond this is treated as unusable input instead of overflowing
/// downstream geometry (f32 casts, cell transforms).
const MAX_COORDINATE_MAGNITUDE: f64 = 1.0e6;
/// Largest |occupancy| / |U_iso| kept in a site so the f32 copy in `Atom`
/// always stays finite.
const MAX_SITE_FACTOR: f64 = 1.0e6;

/// Keeps a parsed occupancy finite and representable in both f64 and f32;
/// non-finite input falls back to full occupancy.
fn sanitize_occupancy(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(-MAX_SITE_FACTOR, MAX_SITE_FACTOR)
    } else {
        1.0
    }
}

/// True when a parsed coordinate is finite and within the supported range.
fn coordinate_in_range(value: f64) -> bool {
    value.is_finite() && value.abs() <= MAX_COORDINATE_MAGNITUDE
}

// File-derived metadata clamps (security audit UI-01): every string that can
// reach the UI text stack is bounded at parse time on UTF-8 code-point
// boundaries.
const TITLE_MAX_CHARS: usize = 200;
const FORMULA_MAX_CHARS: usize = 200;
const BLOCK_MAX_CHARS: usize = 64;
const LABEL_MAX_CHARS: usize = 64;
const GROUP_MAX_CHARS: usize = 128;
const NOTE_MAX_CHARS: usize = 2000;
const WARNINGS_MAX_CHARS: usize = 2000;

/// Truncates `text` to at most `max_chars` Unicode scalar values, marking the
/// cut with an ellipsis when it fits. Never splits a code point.
fn clamp_chars(text: &str, max_chars: usize) -> String {
    let mut out = text.to_string();
    clamp_string(&mut out, max_chars);
    out
}

/// In-place variant of [`clamp_chars`]; returns whether anything was cut.
fn clamp_string(text: &mut String, max_chars: usize) -> bool {
    if max_chars == 0 {
        return !text.is_empty() && {
            text.clear();
            true
        };
    }
    if text.char_indices().nth(max_chars).is_none() {
        return false;
    }
    let cut = text
        .char_indices()
        .nth(max_chars - 1)
        .map(|(index, _)| index)
        .unwrap_or(0);
    text.truncate(cut);
    text.push('\u{2026}');
    true
}

/// Applies the metadata clamps to every file-derived string of a structure and
/// records a note when something was cut.
fn clamp_structure_metadata(structure: &mut Structure, mut clamped_any: bool) {
    clamped_any |= clamp_string(&mut structure.title, TITLE_MAX_CHARS);
    clamped_any |= clamp_string(&mut structure.formula, FORMULA_MAX_CHARS);
    clamped_any |= clamp_string(&mut structure.block_name, BLOCK_MAX_CHARS);
    clamped_any |= clamp_string(&mut structure.space_group_name, GROUP_MAX_CHARS);
    clamped_any |= clamp_string(&mut structure.hall_name, GROUP_MAX_CHARS);
    let mut label_clamped = false;
    for site in &mut structure.sites {
        label_clamped |= clamp_string(&mut site.label, LABEL_MAX_CHARS);
    }
    clamped_any |= label_clamped;
    if clamped_any {
        add_note(&mut structure.note, "long text fields were truncated.");
    }
    clamp_string(&mut structure.note, NOTE_MAX_CHARS);
    clamp_string(&mut structure.warnings, WARNINGS_MAX_CHARS);
}

#[derive(Clone, Debug, Default)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
}

impl ParseError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: 0,
        }
    }

    pub fn at(message: impl Into<String>, line: usize) -> Self {
        Self {
            message: message.into(),
            line,
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{} (line {})", self.message, self.line)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl std::error::Error for ParseError {}

#[derive(Clone, Debug)]
pub struct ParseOptions {
    pub expand_symmetry: bool,
    pub merge_tolerance: f64,
    pub max_sites: usize,
    pub keep_hydrogen: bool,
    pub keep_disordered_copies: bool,
    pub merge_coincident_disorder: bool,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            expand_symmetry: true,
            merge_tolerance: 1e-3,
            max_sites: MAX_PARSE_SITES,
            keep_hydrogen: true,
            keep_disordered_copies: true,
            merge_coincident_disorder: true,
        }
    }
}

// =================================================================== text helpers

fn lower_ascii(text: &str) -> String {
    text.to_ascii_lowercase()
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_ascii_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
    }
    out
}

fn add_note(target: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !target.is_empty() {
        target.push(' ');
    }
    target.push_str(text);
}

fn add_warning(target: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !target.is_empty() {
        target.push_str("; ");
    }
    target.push_str(text);
}

fn format_fixed6(value: f64) -> String {
    let mut value = value;
    if !value.is_finite() {
        value = 0.0;
    }
    if value.abs() < 5e-7 {
        value = 0.0;
    }
    format!("{value:.6}")
}

// =================================================================== element tokens

/// Shared element token resolver used by the CIF, VESTA, XYZ, POSCAR and PDB
/// readers. Accepts atomic numbers ("26"), chemical symbols with charges/site
/// indices ("Fe3+", "Si1", "OW1", "HO1"), full English element names
/// ("Carbon"), and D/T labels. Returns `(z, symbol)`; `(0, "")` when unresolved.
pub fn resolve_element_token(raw: &str) -> (i32, String) {
    let mut s = trim(raw).to_string();
    if s.len() >= 2 {
        let bytes = s.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            s = trim(&s[1..s.len() - 1]).to_string();
        }
    }
    if s.is_empty() || s == "." || s == "?" {
        return (0, String::new());
    }
    if s.as_bytes()[0].is_ascii_digit() {
        let z = atomic_number_from_text(&s);
        if z > 0 {
            return (z, get_element(z).symbol.to_string());
        }
        return (0, String::new());
    }
    let bytes = s.as_bytes();
    let mut letters = 0usize;
    while letters < bytes.len() && bytes[letters].is_ascii_alphabetic() {
        letters += 1;
    }
    if letters == 0 {
        return (0, String::new());
    }
    let alpha_run = &s[..letters];
    let lower_run = lower_ascii(alpha_run);
    if lower_run == "x"
        || lower_run == "xx"
        || lower_run == "unk"
        || lower_run == "unknown"
        || lower_run == "dum"
        || lower_run == "dummy"
    {
        return (0, String::new());
    }
    if letters >= 3 {
        if lower_run == "deuterium" || lower_run == "tritium" {
            return (1, "H".to_string());
        }
        if let Some(named) = find_element_by_symbol(alpha_run) {
            if named.z > 0 {
                return (named.z, named.symbol.to_string());
            }
        }
    }
    let max_len = letters.min(2);
    for len in (1..=max_len).rev() {
        if let Some(info) = find_element_by_symbol(&s[..len]) {
            if info.z > 0 {
                return (info.z, info.symbol.to_string());
            }
        }
    }
    if letters == 1 {
        let first = bytes[0].to_ascii_uppercase();
        if first == b'D' || first == b'T' {
            return (1, "H".to_string());
        }
    }
    (0, String::new())
}

fn resolve_site_element(type_text: &str, label_text: &str) -> (i32, String) {
    let (z1, s1) = resolve_element_token(type_text);
    if z1 > 0 {
        return (z1, s1);
    }
    let (z2, s2) = resolve_element_token(label_text);
    if z2 > 0 {
        return (z2, s2);
    }
    (0, "X".to_string())
}

// =================================================================== strict numbers

fn parse_strict_double(token: &str) -> Option<f64> {
    let s = trim(token);
    if s.is_empty() {
        return None;
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

/// Lenient prefix parse matching `std::strtod` use in the PDB field reader:
/// consumes the longest valid numeric prefix and ignores trailing characters.
fn parse_leading_double(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut digits = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            end = j;
        }
    }
    text[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

// =================================================================== CIF

fn is_cif_missing(text: &str) -> bool {
    let t = trim(text);
    t.is_empty() || t == "." || t == "?"
}

/// Canonical lookup key: lower case, '.' and ':' folded to '_' so that
/// "_atom_site.U_iso_or_equiv" and "_space_group_name_H-M:alt" still match.
fn norm_key_fold(text: &str) -> String {
    lower_ascii(text)
        .chars()
        .map(|c| if c == '.' || c == ':' { '_' } else { c })
        .collect()
}

/// CIF numeric: plain, with a standard uncertainty ("1.234(5)"), a fraction
/// ("1/2") or a sign-less leading dot (".09050(2)"); "." and "?" are missing.
fn parse_cif_number(raw: &str) -> Option<f64> {
    // CIF numbers never need hundreds of characters; reject giant tokens early
    // instead of copying them (audit IN-09).
    if raw.len() > MAX_NUMBER_TOKEN_BYTES {
        return None;
    }
    let s = collapse_whitespace(raw);
    if s.is_empty() || s == "." || s == "?" {
        return None;
    }
    if let Some((value, _)) = parse_number_with_sigma(&s) {
        return if value.is_finite() { Some(value) } else { None };
    }
    if let Some(slash) = s.find('/') {
        let numerator = trim(&s[..slash]);
        let denominator = trim(&s[slash + 1..]);
        if !denominator.contains('/') {
            if let (Some((n, _)), Some((d, _))) = (
                parse_number_with_sigma(numerator),
                parse_number_with_sigma(denominator),
            ) {
                if d.abs() > 0.0 {
                    let value = n / d;
                    if value.is_finite() {
                        return Some(value);
                    }
                }
            }
        }
    }
    if let Some(open) = s.find('(') {
        if open > 1 {
            if let Some(rel_close) = s[open + 1..].find(')') {
                let close = open + 1 + rel_close;
                let stripped = format!("{}{}", &s[..open], &s[close + 1..]);
                if let Ok(v) = stripped.parse::<f64>() {
                    if v.is_finite() {
                        return Some(v);
                    }
                }
            }
        }
    }
    if let Some(v) = parse_double(&s) {
        return if v.is_finite() { Some(v) } else { None };
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

#[derive(Clone)]
struct Token {
    text: String,
    line: usize,
    quoted: bool,
}

fn is_space_char(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn is_control_word(lower: &str) -> bool {
    lower == "loop_"
        || lower == "stop_"
        || lower == "global_"
        || lower.starts_with("data_")
        || lower.starts_with("save_")
}

/// True when the line starting at `pos` begins a new CIF construct. Used to stop
/// an unterminated quoted value from swallowing the rest of the document.
fn line_starts_control(bytes: &[u8], pos: usize) -> bool {
    if pos >= bytes.len() {
        return true;
    }
    let c = bytes[pos];
    if c == b'_' || c == b';' || c == b'#' {
        return true;
    }
    let starts = |word: &[u8]| -> bool {
        if pos + word.len() > bytes.len() {
            return false;
        }
        for (k, &w) in word.iter().enumerate() {
            if bytes[pos + k].to_ascii_lowercase() != w {
                return false;
            }
        }
        true
    };
    starts(b"loop_")
        || starts(b"data_")
        || starts(b"save_")
        || starts(b"stop_")
        || starts(b"global_")
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Default)]
struct CifTokenStats {
    /// Token budget exhausted; the tail of the document was not tokenised.
    dropped_tokens: bool,
    /// At least one token exceeded `MAX_CIF_TOKEN_BYTES` and was cut.
    truncated_tokens: bool,
}

/// Decodes one token, capping its length so a single value cannot dominate
/// memory. The cut is moved back to a UTF-8 code-point boundary.
fn capped_token(bytes: &[u8], stats: &mut CifTokenStats) -> String {
    if bytes.len() <= MAX_CIF_TOKEN_BYTES {
        return lossy(bytes);
    }
    stats.truncated_tokens = true;
    let mut end = MAX_CIF_TOKEN_BYTES;
    while end > 0 && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    lossy(&bytes[..end])
}

/// Splits the whole document into CIF tokens. Never fails: malformed quoting or
/// an unterminated text field degrades to a best-effort token so that one bad
/// byte cannot hide an otherwise readable structure. Token count and token
/// length are bounded by `MAX_CIF_TOKENS` / `MAX_CIF_TOKEN_BYTES`.
fn tokenize_cif(text: &str) -> (Vec<Token>, CifTokenStats) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut tokens: Vec<Token> = Vec::new();
    let mut stats = CifTokenStats::default();
    let mut i = 0usize;
    if n >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF {
        i = 3;
    }
    let document_start = i;
    let mut line = 1usize;
    while i < n {
        if tokens.len() >= MAX_CIF_TOKENS {
            stats.dropped_tokens = true;
            break;
        }
        let c = bytes[i];
        if c == b'\r' || c == b'\n' {
            i += 1;
            if c == b'\r' && i < n && bytes[i] == b'\n' {
                i += 1;
            }
            line += 1;
            continue;
        }
        if c == b' ' || c == b'\t' || c == 0x0b || c == 0x0c {
            i += 1;
            continue;
        }
        if c == b'#' {
            while i < n && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        // Semicolon text field: the ';' must sit in column one.
        if c == b';' && (i == document_start || bytes[i - 1] == b'\n' || bytes[i - 1] == b'\r') {
            let start_line = line;
            i += 1;
            let mut field_start = i;
            if i < n && bytes[i] == b'\r' {
                i += 1;
            }
            if i < n && bytes[i] == b'\n' {
                i += 1;
                line += 1;
                field_start = i;
            }
            let mut field_end = n;
            let mut terminated = false;
            if field_start < n && bytes[field_start] == b';' {
                field_end = field_start;
                terminated = true;
            } else {
                let mut p = field_start;
                while p + 1 < n {
                    if bytes[p] == b'\n' && bytes[p + 1] == b';' {
                        field_end = p + 1;
                        terminated = true;
                        break;
                    }
                    p += 1;
                }
            }
            if field_end > n {
                field_end = n;
            }
            let mut p = field_start;
            while p < field_end {
                if bytes[p] == b'\n' {
                    line += 1;
                }
                p += 1;
            }
            let mut value = capped_token(&bytes[field_start.min(n)..field_end], &mut stats);
            while value.ends_with('\r') || value.ends_with('\n') {
                value.pop();
            }
            i = if terminated { field_end + 1 } else { n };
            while i < n && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            if i < n {
                let eol = bytes[i];
                i += 1;
                if eol == b'\r' && i < n && bytes[i] == b'\n' {
                    i += 1;
                }
                line += 1;
            }
            tokens.push(Token {
                text: value,
                line: start_line,
                quoted: true,
            });
            continue;
        }
        if c == b'\'' || c == b'"' {
            let quote = c;
            let start_line = line;
            i += 1;
            let start = i;
            let mut end = n;
            while i < n {
                let d = bytes[i];
                if d == quote {
                    // A quote glued to a letter is treated as an apostrophe
                    // ("O'Brien"); otherwise it closes the field.
                    let mut embedded = false;
                    if i + 1 < n {
                        let next = bytes[i + 1];
                        embedded = !is_space_char(next);
                    }
                    if !embedded {
                        end = i;
                        i += 1;
                        break;
                    }
                }
                if d == b'\n' || d == b'\r' {
                    let break_pos = i;
                    i += 1;
                    if d == b'\r' && i < n && bytes[i] == b'\n' {
                        i += 1;
                    }
                    line += 1;
                    // Quoted values may span lines, but a control line means
                    // the closing quote is simply missing.
                    if line_starts_control(bytes, i) {
                        end = break_pos;
                        break;
                    }
                    continue;
                }
                i += 1;
            }
            let end = end.min(n).max(start);
            tokens.push(Token {
                text: capped_token(&bytes[start..end], &mut stats),
                line: start_line,
                quoted: true,
            });
            continue;
        }
        let start_line = line;
        let start = i;
        while i < n {
            let d = bytes[i];
            if is_space_char(d) || d == b'#' {
                break;
            }
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        tokens.push(Token {
            text: capped_token(&bytes[start..i], &mut stats),
            line: start_line,
            quoted: false,
        });
    }
    (tokens, stats)
}

fn is_symmetry_operation_key(normalized_key: &str) -> bool {
    if normalized_key.contains("equiv_pos_as_xyz") {
        return true;
    }
    if normalized_key.contains("symop") && normalized_key.contains("xyz") {
        return true;
    }
    normalized_key.contains("operation_xyz")
}

fn is_symmetry_expression_char(c: char) -> bool {
    matches!(c, 'x' | 'X' | 'y' | 'Y' | 'z' | 'Z')
        || c.is_ascii_digit()
        || matches!(c, '+' | '-' | '*' | '/' | '.' | ',' | '(' | ')')
}

fn is_symmetry_expression_chars(text: &str) -> bool {
    text.chars().all(is_symmetry_expression_char)
}

fn looks_like_symmetry_expression(text: &str) -> bool {
    let mut commas = 0;
    let mut has_variable = false;
    for c in text.chars() {
        if c == ',' {
            commas += 1;
        } else if matches!(c, 'x' | 'X' | 'y' | 'Y' | 'z' | 'Z') {
            has_variable = true;
        } else if !is_symmetry_expression_char(c) {
            return false;
        }
    }
    commas >= 2 && has_variable
}

/// Symmetry operation codes such as "1_555" (operation 1 with lattice shift
/// 5,5,5) are sometimes written in front of the triplet.
fn is_symmetry_code_token(text: &str) -> bool {
    let mut digits = false;
    let mut underscore = false;
    for c in text.chars() {
        if c == '_' {
            if underscore {
                return false;
            }
            underscore = true;
            continue;
        }
        if !c.is_ascii_digit() {
            return false;
        }
        digits = true;
    }
    digits
}

fn symmetry_expression_complete(text: &str) -> bool {
    let mut commas = 0;
    let mut last_comma = None;
    for (k, c) in text.char_indices() {
        if c == ',' {
            commas += 1;
            last_comma = Some(k);
        }
    }
    let last_comma = match last_comma {
        Some(v) if commas == 2 => v,
        _ => return false,
    };
    if last_comma + 1 >= text.len() {
        return false;
    }
    if trim(&text[last_comma + 1..]).is_empty() {
        return false;
    }
    let back = text.as_bytes()[text.len() - 1];
    !matches!(back, b'+' | b'-' | b'*' | b'/' | b',')
}

/// Reads one symmetry triplet. Handles operations that are quoted, unquoted and
/// complete, split over several whitespace separated tokens on one line, or
/// preceded by a row index ("1 x,y,z" inside a single-column loop).
fn read_symmetry_token(tokens: &[Token], i: &mut usize) -> String {
    let start_text = tokens[*i].text.clone();
    let start_line = tokens[*i].line;
    let start_quoted = tokens[*i].quoted;
    if !start_quoted
        && is_symmetry_code_token(&start_text)
        && *i + 1 < tokens.len()
        && tokens[*i + 1].line == start_line
        && !tokens[*i + 1].quoted
        && looks_like_symmetry_expression(&tokens[*i + 1].text)
    {
        *i += 1;
        return read_symmetry_token(tokens, i);
    }
    let mut op = start_text;
    *i += 1;
    if start_quoted {
        return op;
    }
    let mut joined = 0;
    while !symmetry_expression_complete(&op)
        && joined < 12
        && *i < tokens.len()
        && tokens[*i].line == start_line
        && !tokens[*i].quoted
    {
        let part = &tokens[*i].text;
        if part.is_empty() || !is_symmetry_expression_chars(part) {
            break;
        }
        op.push_str(part);
        *i += 1;
        joined += 1;
    }
    op
}

#[derive(Clone)]
struct CifItem {
    value: String,
    line: usize,
}

#[derive(Clone, Default)]
struct CifLoop {
    headers: Vec<String>,
    values: Vec<String>,
    row_lines: Vec<usize>,
    line: usize,
}

impl CifLoop {
    fn row_count(&self) -> usize {
        if self.headers.is_empty() {
            return 0;
        }
        self.values.len() / self.headers.len()
    }

    fn get(&self, row: usize, column: usize) -> String {
        let index = row * self.headers.len() + column;
        self.values.get(index).cloned().unwrap_or_default()
    }
}

#[derive(Clone, Default)]
struct CifBlock {
    name: String,
    items: HashMap<String, CifItem>,
    loops: Vec<CifLoop>,
    symmetry_items: Vec<String>,
    symmetry_item_lines: Vec<usize>,
}

fn find_item<'a>(block: &'a CifBlock, keys: &[&str]) -> Option<&'a CifItem> {
    for key in keys {
        if let Some(item) = block.items.get(&norm_key_fold(key)) {
            return Some(item);
        }
    }
    None
}

fn get_number_item(block: &CifBlock, keys: &[&str]) -> Option<f64> {
    find_item(block, keys).and_then(|item| parse_cif_number(&item.value))
}

fn get_text_item(block: &CifBlock, keys: &[&str]) -> String {
    match find_item(block, keys) {
        Some(item) => {
            if is_cif_missing(&item.value) {
                String::new()
            } else {
                collapse_whitespace(&item.value)
            }
        }
        None => String::new(),
    }
}

fn has_any_item(block: &CifBlock, keys: &[&str]) -> bool {
    match find_item(block, keys) {
        Some(item) => !is_cif_missing(&item.value),
        None => false,
    }
}

fn find_column(loop_: &CifLoop, keys: &[&str]) -> Option<usize> {
    for key in keys {
        let wanted = norm_key_fold(key);
        for (c, header) in loop_.headers.iter().enumerate() {
            if norm_key_fold(header) == wanted {
                return Some(c);
            }
        }
    }
    None
}

fn find_atom_loop(block: &CifBlock) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut best_rows = 0usize;
    for (li, loop_) in block.loops.iter().enumerate() {
        if loop_.headers.is_empty() {
            continue;
        }
        let has_frac = find_column(loop_, &["_atom_site_fract_x"]).is_some()
            && find_column(loop_, &["_atom_site_fract_y"]).is_some()
            && find_column(loop_, &["_atom_site_fract_z"]).is_some();
        let has_cart = find_column(loop_, &["_atom_site_cartn_x"]).is_some()
            && find_column(loop_, &["_atom_site_cartn_y"]).is_some()
            && find_column(loop_, &["_atom_site_cartn_z"]).is_some();
        if !has_frac && !has_cart {
            continue;
        }
        let has_name = find_column(
            loop_,
            &[
                "_atom_site_label",
                "_atom_site_label_atom_id",
                "_atom_site_type_symbol",
                "_atom_site_id",
            ],
        )
        .is_some();
        if !has_name {
            continue;
        }
        let rows = loop_.row_count();
        if rows == 0 {
            continue;
        }
        if best.is_none() || rows > best_rows {
            best = Some(li);
            best_rows = rows;
        }
    }
    best
}

/// Some writers emit a single atom as plain items (_atom_site_fract_x ...).
/// Turn those into a one-row loop so the main reader needs no special case.
fn append_item_atom_loop(block: &mut CifBlock) {
    if find_atom_loop(block).is_some() {
        return;
    }
    const KEYS: [&str; 12] = [
        "_atom_site_label",
        "_atom_site_type_symbol",
        "_atom_site_fract_x",
        "_atom_site_fract_y",
        "_atom_site_fract_z",
        "_atom_site_cartn_x",
        "_atom_site_cartn_y",
        "_atom_site_cartn_z",
        "_atom_site_occupancy",
        "_atom_site_U_iso_or_equiv",
        "_atom_site_disorder_group",
        "_atom_site_disorder_assembly",
    ];
    let mut pseudo = CifLoop::default();
    for key in KEYS {
        if let Some(item) = block.items.get(&norm_key_fold(key)) {
            pseudo.headers.push(key.to_string());
            pseudo.values.push(item.value.clone());
            if pseudo.line == 0 || item.line < pseudo.line {
                pseudo.line = item.line;
            }
        }
    }
    if pseudo.headers.is_empty() {
        return;
    }
    pseudo.row_lines.push(pseudo.line);
    block.loops.push(pseudo);
}

/// Hash-based symmetry-operation set: O(1) expected duplicate detection keyed
/// on the rotation matrix plus a quantised translation, verified against the
/// exact tolerance in the neighbouring buckets. Capped at `MAX_SYMOPS`
/// operations so a file cannot make de-duplication or expansion quadratic
/// (security audit IN-02).
struct SymOpSet {
    ops: Vec<SymOp>,
    buckets: HashMap<([i32; 9], [i64; 3]), Vec<usize>>,
    truncated: bool,
}

const SYMOP_TRANSLATION_QUANT: i64 = 10_000;

fn symop_bucket(op: &SymOp) -> ([i32; 9], [i64; 3]) {
    let mut rotation = [0i32; 9];
    let mut index = 0usize;
    for row in 0..3 {
        for column in 0..3 {
            rotation[index] = op.r[row][column];
            index += 1;
        }
    }
    let mut shift = [0i64; 3];
    for axis in 0..3 {
        let mut v = op.t[axis];
        if !v.is_finite() {
            v = 0.0;
        }
        let scaled = ((v - v.floor()) * SYMOP_TRANSLATION_QUANT as f64).round();
        shift[axis] = if scaled.is_finite() {
            (scaled as i64).rem_euclid(SYMOP_TRANSLATION_QUANT)
        } else {
            0
        };
    }
    (rotation, shift)
}

impl SymOpSet {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            buckets: HashMap::new(),
            truncated: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Inserts `op` unless an equivalent operation (within 1e-4) is already
    /// present. Returns true when the operation was kept.
    fn insert(&mut self, op: SymOp) -> bool {
        let (rotation, shift) = symop_bucket(&op);
        for dz in -1..=1i64 {
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    let key = (
                        rotation,
                        [
                            (shift[0] + dx).rem_euclid(SYMOP_TRANSLATION_QUANT),
                            (shift[1] + dy).rem_euclid(SYMOP_TRANSLATION_QUANT),
                            (shift[2] + dz).rem_euclid(SYMOP_TRANSLATION_QUANT),
                        ],
                    );
                    if let Some(indices) = self.buckets.get(&key) {
                        for &index in indices {
                            if let Some(existing) = self.ops.get(index) {
                                if same_operation(existing, &op, 1e-4) {
                                    return false;
                                }
                            }
                        }
                    }
                }
            }
        }
        if self.ops.len() >= MAX_SYMOPS {
            self.truncated = true;
            return false;
        }
        let index = self.ops.len();
        self.ops.push(op);
        self.buckets
            .entry((rotation, shift))
            .or_default()
            .push(index);
        true
    }
}

fn read_symmetry_from_loop(
    loop_: &CifLoop,
    column: usize,
    set: &mut SymOpSet,
    warnings: &mut String,
) {
    let rows = loop_.row_count();
    let mut skipped = 0usize;
    for row in 0..rows {
        if set.truncated {
            break;
        }
        let text = trim(&loop_.get(row, column)).to_string();
        if is_cif_missing(&text) {
            continue;
        }
        let op = match parse_symmetry_operation(&text) {
            Ok(op) => op,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        set.insert(op);
    }
    if skipped > 0 {
        add_warning(
            warnings,
            &format!("{skipped} symmetry operation(s) could not be parsed"),
        );
    }
}

fn normalize_space_group_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\u{2212}' {
            out.push('-');
            continue;
        }
        if matches!(c, ' ' | '\t' | '\r' | '\n' | '_' | '"' | '\'' | '*') {
            continue;
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn space_group_token(symbol: &str) -> String {
    if let Some(colon) = symbol.rfind(':') {
        return normalize_space_group_text(&symbol[colon + 1..]);
    }
    if let Some(open) = symbol.rfind('(') {
        if let Some(rel_close) = symbol[open..].find(')') {
            return normalize_space_group_text(&symbol[open + 1..open + rel_close]);
        }
    }
    String::new()
}

fn orbit_multiplicity(ops: &[SymOp], frac: DVec3) -> i32 {
    let mut unique: HashSet<(i64, i64, i64)> = HashSet::new();
    for op in ops {
        let p = op.apply(frac);
        let mut key = [0i64; 3];
        for axis in 0..3 {
            let mut v = p[axis];
            if !v.is_finite() {
                v = 0.0;
            }
            let scaled = ((v - v.floor()) * 2000.0).round();
            let q = if scaled.is_finite() {
                (scaled as i64).rem_euclid(2000)
            } else {
                0
            };
            key[axis] = q;
        }
        unique.insert((key[0], key[1], key[2]));
        if unique.len() > 256 {
            break;
        }
    }
    unique.len() as i32
}

fn select_space_group_setting(
    it_number: i32,
    name: &str,
    hall: &str,
    sites: &[AtomSite],
    multiplicities: &[i32],
) -> i32 {
    if !(1..=230).contains(&it_number) {
        return -1;
    }
    if !hall.is_empty() {
        let hall_setting = space_group_setting_from_hall(hall);
        if hall_setting >= 0 && space_group_setting_it_number(hall_setting as usize) == it_number {
            return hall_setting;
        }
    }
    let mut candidates = space_group_settings_for_number(it_number);
    if candidates.is_empty() {
        return -1;
    }
    let token = space_group_token(name);
    if !token.is_empty() {
        let mut filtered: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&candidate| {
                normalize_space_group_text(&space_group_setting_choice(candidate)) == token
            })
            .collect();
        if filtered.is_empty() && (token == "h" || token == "r") {
            for &candidate in &candidates {
                let choice = normalize_space_group_text(&space_group_setting_choice(candidate));
                if (token == "h" && choice == "hexagonal")
                    || (token == "r" && choice == "rhombohedral")
                {
                    filtered.push(candidate);
                }
            }
        }
        if !filtered.is_empty() {
            candidates = filtered;
        }
    }
    if candidates.len() == 1 {
        return candidates[0] as i32;
    }
    let default_setting = space_group_default_setting(it_number);
    let mut best = candidates[0];
    let mut best_score: i64 = -1;
    let site_limit = sites.len().min(8);
    for &candidate in &candidates {
        let ops = space_group_operations_for_setting(candidate);
        if ops.is_empty() {
            continue;
        }
        let mut score: i64 = 0;
        for i in 0..site_limit {
            let multiplicity = orbit_multiplicity(&ops, sites[i].frac);
            if i < multiplicities.len() && multiplicities[i] > 0 {
                score += (multiplicity - multiplicities[i]).abs() as i64 * 1000;
            }
            score += multiplicity as i64;
        }
        if candidate as i32 == default_setting {
            score -= 1;
        }
        if best_score < 0 || score < best_score {
            best_score = score;
            best = candidate;
        }
    }
    best as i32
}

/// Builds the loop_ header for a written CIF atom table; kept close to the
/// writer so both stay in sync.
fn cif_export_columns(real_cell: bool) -> String {
    let mut text = String::new();
    text.push_str("loop_\n");
    text.push_str("_atom_site_label\n");
    text.push_str("_atom_site_type_symbol\n");
    if real_cell {
        text.push_str("_atom_site_fract_x\n");
        text.push_str("_atom_site_fract_y\n");
        text.push_str("_atom_site_fract_z\n");
    } else {
        text.push_str("_atom_site_Cartn_x\n");
        text.push_str("_atom_site_Cartn_y\n");
        text.push_str("_atom_site_Cartn_z\n");
    }
    text.push_str("_atom_site_occupancy\n");
    text.push_str("_atom_site_U_iso_or_equiv\n");
    text
}

pub fn parse_cif_text(text: &str, options: &ParseOptions) -> Result<Structure, ParseError> {
    let mut warnings = String::new();
    let mut metadata_clamped = false;
    let (tokens, token_stats) = tokenize_cif(text);
    if tokens.is_empty() {
        return Err(ParseError::new("the CIF file is empty"));
    }
    if token_stats.dropped_tokens {
        add_warning(
            &mut warnings,
            &format!("the CIF file contains too many tokens; only the first {MAX_CIF_TOKENS} tokens were read"),
        );
    }
    if token_stats.truncated_tokens {
        add_warning(
            &mut warnings,
            "some CIF values were truncated because they exceed the 64 KiB token limit",
        );
    }

    // -------------------------------------------------------------- blocks
    let mut blocks: Vec<CifBlock> = Vec::new();
    let mut current: Option<usize> = None;
    let mut in_save_frame = false;
    let mut i = 0usize;
    let mut malformed_loops = 0usize;
    let mut blocks_truncated = false;
    let mut oversized_loops = 0usize;
    let mut loop_value_overflow = 0usize;
    while i < tokens.len() {
        let token_text = tokens[i].text.clone();
        let token_line = tokens[i].line;
        let token_quoted = tokens[i].quoted;
        if !token_quoted {
            let lower = lower_ascii(&token_text);
            if lower.starts_with("data_") {
                if blocks.len() >= MAX_CIF_BLOCKS {
                    blocks_truncated = true;
                    break;
                }
                let mut block = CifBlock::default();
                block.name = token_text.get(5..).unwrap_or("").to_string();
                metadata_clamped |= clamp_string(&mut block.name, BLOCK_MAX_CHARS);
                blocks.push(block);
                current = Some(blocks.len() - 1);
                in_save_frame = false;
                i += 1;
                continue;
            }
            if lower.starts_with("save_") {
                in_save_frame = lower.len() > 5;
                i += 1;
                continue;
            }
            if lower == "stop_" || lower == "global_" {
                i += 1;
                continue;
            }
        }
        if in_save_frame {
            i += 1;
            continue;
        }
        if current.is_none() {
            let mut block = CifBlock::default();
            block.name = "CIF".to_string();
            blocks.push(block);
            current = Some(blocks.len() - 1);
        }
        let block_index = current.unwrap_or(0);
        if !token_quoted && lower_ascii(&token_text) == "loop_" {
            let mut loop_ = CifLoop::default();
            loop_.line = token_line;
            i += 1;
            let mut oversized_headers = false;
            while i < tokens.len()
                && !tokens[i].quoted
                && tokens[i].text.len() > 1
                && tokens[i].text.starts_with('_')
            {
                if loop_.headers.len() >= MAX_CIF_LOOP_HEADERS {
                    oversized_headers = true;
                    i += 1;
                    continue;
                }
                loop_.headers.push(tokens[i].text.clone());
                i += 1;
            }
            if loop_.headers.is_empty() {
                continue;
            }
            if oversized_headers {
                // Too many columns: drop the loop entirely and skip its values
                // without storing them.
                while i < tokens.len() {
                    let quoted = tokens[i].quoted;
                    if !quoted {
                        let value_lower = lower_ascii(&tokens[i].text);
                        if is_control_word(&value_lower) || tokens[i].text.starts_with('_') {
                            break;
                        }
                    }
                    i += 1;
                }
                oversized_loops += 1;
                continue;
            }
            let columns = loop_.headers.len();
            let symmetry_column: Vec<bool> = (0..columns)
                .map(|c| is_symmetry_operation_key(&norm_key_fold(&loop_.headers[c])))
                .collect();
            while i < tokens.len() {
                if loop_.values.len() >= MAX_CIF_LOOP_VALUES {
                    loop_value_overflow += 1;
                    // Skip the remaining values of this loop without storing them.
                    while i < tokens.len() {
                        let quoted = tokens[i].quoted;
                        if !quoted {
                            let value_lower = lower_ascii(&tokens[i].text);
                            if is_control_word(&value_lower) || tokens[i].text.starts_with('_') {
                                break;
                            }
                        }
                        i += 1;
                    }
                    break;
                }
                let quoted = tokens[i].quoted;
                if !quoted {
                    let value_lower = lower_ascii(&tokens[i].text);
                    if is_control_word(&value_lower) {
                        break;
                    }
                    if tokens[i].text.starts_with('_') {
                        break;
                    }
                }
                let column = loop_.values.len() % columns;
                if column == 0 {
                    loop_.row_lines.push(tokens[i].line);
                }
                if symmetry_column[column] && !quoted {
                    let value = read_symmetry_token(&tokens, &mut i);
                    loop_.values.push(value);
                } else {
                    loop_.values.push(tokens[i].text.clone());
                    i += 1;
                }
            }
            if !loop_.values.is_empty() && loop_.values.len() % columns != 0 {
                let keep = loop_.values.len() - loop_.values.len() % columns;
                loop_.values.truncate(keep);
                malformed_loops += 1;
            }
            blocks[block_index].loops.push(loop_);
            continue;
        }

        if !token_quoted && token_text.len() > 1 && token_text.starts_with('_') {
            let key = norm_key_fold(&token_text);
            i += 1;
            let mut value = String::new();
            let mut value_line = token_line;
            if i < tokens.len() {
                let next = &tokens[i];
                let mut control = false;
                if !next.quoted {
                    let next_lower = lower_ascii(&next.text);
                    control = is_control_word(&next_lower) || next.text.starts_with('_');
                }
                if !control {
                    value = next.text.clone();
                    value_line = next.line;
                    i += 1;
                }
            }
            let block = &mut blocks[block_index];
            if is_symmetry_operation_key(&key) {
                block.symmetry_items.push(value);
                block.symmetry_item_lines.push(value_line);
            } else if !block.items.contains_key(&key) {
                block.items.insert(
                    key,
                    CifItem {
                        value,
                        line: value_line,
                    },
                );
            }
            continue;
        }
        i += 1;
    }

    if malformed_loops > 0 {
        add_warning(
            &mut warnings,
            &format!("{malformed_loops} loop(s) had an incomplete final row"),
        );
    }
    if blocks_truncated {
        add_warning(
            &mut warnings,
            &format!("the CIF file contains more than {MAX_CIF_BLOCKS} data blocks; the remainder was ignored"),
        );
    }
    if oversized_loops > 0 {
        add_warning(
            &mut warnings,
            &format!("{oversized_loops} loop(s) with more than {MAX_CIF_LOOP_HEADERS} columns were ignored"),
        );
    }
    if loop_value_overflow > 0 {
        add_warning(
            &mut warnings,
            &format!("{loop_value_overflow} loop(s) exceeded the value limit of {MAX_CIF_LOOP_VALUES}; extra rows were ignored"),
        );
    }
    if blocks.is_empty() {
        return Err(ParseError::new("the CIF file contains no data block"));
    }
    for block in blocks.iter_mut() {
        append_item_atom_loop(block);
    }

    // -------------------------------------------------------------- best block
    let mut atom_block: Option<usize> = None;
    let mut atom_loop_index: Option<usize> = None;
    let mut blocks_with_atoms = 0usize;
    let mut best_score: i64 = -1;
    for (bi, candidate) in blocks.iter().enumerate() {
        let li = match find_atom_loop(candidate) {
            Some(li) => li,
            None => continue,
        };
        blocks_with_atoms += 1;
        let loop_ = &candidate.loops[li];
        let has_cell = get_number_item(candidate, &["_cell_length_a"]).map_or(false, |v| v > 0.0)
            && get_number_item(candidate, &["_cell_length_b"]).map_or(false, |v| v > 0.0)
            && get_number_item(candidate, &["_cell_length_c"]).map_or(false, |v| v > 0.0);
        let score = (if has_cell { 1_000_000i64 } else { 0 })
            + loop_.row_count().min(10_000) as i64 * 10
            + if candidate.items.is_empty() { 0 } else { 1 };
        if score > best_score {
            best_score = score;
            atom_block = Some(bi);
            atom_loop_index = Some(li);
        }
    }
    let (block_index, loop_index) = match (atom_block, atom_loop_index) {
        (Some(b), Some(l)) => (b, l),
        _ => {
            return Err(ParseError::new(
                "the CIF file contains no _atom_site loop with coordinates",
            ))
        }
    };
    let block = &blocks[block_index];
    let atom_loop = &block.loops[loop_index];

    let label_col = find_column(
        atom_loop,
        &[
            "_atom_site_label",
            "_atom_site_label_atom_id",
            "_atom_site_id",
        ],
    );
    let type_col = find_column(atom_loop, &["_atom_site_type_symbol"]);
    let fx_col = find_column(atom_loop, &["_atom_site_fract_x"]);
    let fy_col = find_column(atom_loop, &["_atom_site_fract_y"]);
    let fz_col = find_column(atom_loop, &["_atom_site_fract_z"]);
    let cx_col = find_column(atom_loop, &["_atom_site_cartn_x"]);
    let cy_col = find_column(atom_loop, &["_atom_site_cartn_y"]);
    let cz_col = find_column(atom_loop, &["_atom_site_cartn_z"]);
    let occ_col = find_column(atom_loop, &["_atom_site_occupancy"]);
    let uiso_col = find_column(atom_loop, &["_atom_site_u_iso_or_equiv"]);
    let biso_col = find_column(atom_loop, &["_atom_site_b_iso_or_equiv"]);
    let group_col = find_column(atom_loop, &["_atom_site_disorder_group"]);
    let assembly_col = find_column(atom_loop, &["_atom_site_disorder_assembly"]);
    let model_col = find_column(atom_loop, &["_atom_site_pdbx_pdb_model_num"]);
    let mult_col = find_column(atom_loop, &["_atom_site_symmetry_multiplicity"]);
    let use_frac = fx_col.is_some() && fy_col.is_some() && fz_col.is_some();
    let use_cart = cx_col.is_some() && cy_col.is_some() && cz_col.is_some();
    if !use_frac && !use_cart {
        return Err(ParseError::at(
            "the _atom_site loop has no complete fractional or Cartesian coordinate columns",
            atom_loop.line,
        ));
    }

    // -------------------------------------------------------------- header
    let mut out = Structure::default();
    out.format = SourceFormat::Cif;
    out.block_name = block.name.clone();
    if blocks_with_atoms > 1 {
        add_note(
            &mut out.note,
            &format!(
                "the file contains {} data blocks with atom sites; loaded \"{}\".",
                blocks_with_atoms, block.name
            ),
        );
    }
    out.title = get_text_item(
        block,
        &[
            "_chemical_name_common",
            "_chemical_name_mineral",
            "_chemical_name_systematic",
            "_publ_section_title",
            "_chemical_formula_sum",
        ],
    );
    if out.title.is_empty() {
        out.title = if block.name.is_empty() {
            "CIF structure".to_string()
        } else {
            block.name.clone()
        };
    }
    out.formula = get_text_item(
        block,
        &[
            "_chemical_formula_sum",
            "_chemical_formula_structural",
            "_chemical_formula_moiety",
        ],
    );
    out.hall_name = get_text_item(
        block,
        &["_symmetry_space_group_name_hall", "_space_group_name_hall"],
    );
    out.space_group_name = get_text_item(
        block,
        &[
            "_symmetry_space_group_name_h-m",
            "_space_group_name_h-m_alt",
            "_space_group_name_h-m",
            "_space_group_name_h-m_ref",
        ],
    );
    metadata_clamped |= clamp_string(&mut out.title, TITLE_MAX_CHARS);
    metadata_clamped |= clamp_string(&mut out.formula, FORMULA_MAX_CHARS);
    metadata_clamped |= clamp_string(&mut out.hall_name, GROUP_MAX_CHARS);
    metadata_clamped |= clamp_string(&mut out.space_group_name, GROUP_MAX_CHARS);

    let mut it_number = 0i32;
    if let Some(item) = find_item(
        block,
        &["_symmetry_int_tables_number", "_space_group_it_number"],
    ) {
        let value = collapse_whitespace(&item.value);
        let parsed = match parse_int(&value) {
            Some(v) => v,
            None => parse_cif_number(&value)
                .map(|v| v.round() as i32)
                .unwrap_or(0),
        };
        if (1..=230).contains(&parsed) {
            it_number = parsed;
        }
    }
    out.space_group_number = it_number;
    if out.space_group_name.is_empty() && it_number > 0 {
        out.space_group_name = format!("#{it_number}");
    }

    // -------------------------------------------------------------- unit cell
    let mut a = 0.0f64;
    let mut b = 0.0f64;
    let mut c = 0.0f64;
    let mut alpha = 90.0f64;
    let mut beta = 90.0f64;
    let mut gamma = 90.0f64;
    let has_a = get_number_item(block, &["_cell_length_a"]).map(|v| {
        a = v;
        true
    });
    let does_have_a = has_a.unwrap_or(false);
    let does_have_b = get_number_item(block, &["_cell_length_b"])
        .map(|v| {
            b = v;
            true
        })
        .unwrap_or(false);
    let does_have_c = get_number_item(block, &["_cell_length_c"])
        .map(|v| {
            c = v;
            true
        })
        .unwrap_or(false);
    if let Some(angle) = get_number_item(block, &["_cell_angle_alpha"]) {
        if angle > 0.0 && angle < 180.0 {
            alpha = angle;
        }
    }
    if let Some(angle) = get_number_item(block, &["_cell_angle_beta"]) {
        if angle > 0.0 && angle < 180.0 {
            beta = angle;
        }
    }
    if let Some(angle) = get_number_item(block, &["_cell_angle_gamma"]) {
        if angle > 0.0 && angle < 180.0 {
            gamma = angle;
        }
    }
    let any_cell_tag = has_any_item(block, &["_cell_length_a"])
        || has_any_item(block, &["_cell_length_b"])
        || has_any_item(block, &["_cell_length_c"])
        || has_any_item(block, &["_cell_angle_alpha"])
        || has_any_item(block, &["_cell_angle_beta"])
        || has_any_item(block, &["_cell_angle_gamma"]);

    let mut real_cell = false;
    let mut cell_ready = false;
    if does_have_a && does_have_b && does_have_c && a > 0.0 && b > 0.0 && c > 0.0 {
        match out.cell.set_from_parameters(a, b, c, alpha, beta, gamma) {
            Ok(()) => {
                real_cell = true;
                cell_ready = true;
            }
            Err(cell_error) => {
                add_warning(
                    &mut warnings,
                    &format!("invalid unit cell parameters ({cell_error})"),
                );
            }
        }
    }
    if !real_cell && any_cell_tag && !(does_have_a && does_have_b && does_have_c) {
        add_warning(&mut warnings, "the unit cell parameters are incomplete");
    }
    if !cell_ready && use_frac {
        // Fractional coordinates are meaningless without a lattice; use a 1 Å
        // reference box so the sites still land somewhere sensible on screen.
        out.cell.set_orthogonal(1.0, 1.0, 1.0);
        cell_ready = true;
        add_note(
            &mut out.note,
            "no complete unit cell was found; fractional coordinates are shown in a 1 Å box.",
        );
    }
    out.periodic = real_cell;

    // -------------------------------------------------------------- symmetry (explicit)
    let mut explicit_set = SymOpSet::new();
    for loop_ in &block.loops {
        for column_index in 0..loop_.headers.len() {
            if !is_symmetry_operation_key(&norm_key_fold(&loop_.headers[column_index])) {
                continue;
            }
            read_symmetry_from_loop(loop_, column_index, &mut explicit_set, &mut warnings);
        }
    }
    if explicit_set.is_empty() && !block.symmetry_items.is_empty() {
        let mut skipped = 0usize;
        for value in &block.symmetry_items {
            if is_cif_missing(value) {
                continue;
            }
            if explicit_set.truncated {
                break;
            }
            match parse_symmetry_operation(value) {
                Ok(op) => {
                    explicit_set.insert(op);
                }
                Err(_) => {
                    skipped += 1;
                }
            }
        }
        if skipped > 0 {
            add_warning(
                &mut warnings,
                &format!("{skipped} symmetry operation(s) could not be parsed"),
            );
        }
    }
    if explicit_set.truncated {
        out.truncated = true;
        add_warning(
            &mut warnings,
            &format!("the symmetry operation list exceeds the supported limit of {MAX_SYMOPS} operations; extra operations were ignored"),
        );
    }
    let explicit_ops = explicit_set.ops;

    // -------------------------------------------------------------- atoms
    let max_sites = options.max_sites.min(MAX_PARSE_SITES).min(usize::MAX);
    let rows = atom_loop.row_count();
    let mut model = String::new();
    if let Some(col) = model_col {
        model = trim(&atom_loop.get(0, col)).to_string();
    }
    let mut skipped_rows = false;
    let mut skipped_row_count = 0usize;
    out.sites.reserve(rows.min(max_sites));
    let mut site_multiplicities: Vec<i32> = Vec::new();
    site_multiplicities.reserve(rows.min(max_sites));

    for row in 0..rows {
        if out.sites.len() >= max_sites {
            out.truncated = true;
            add_warning(
                &mut warnings,
                &format!("the atom count exceeds the configured limit of {max_sites}"),
            );
            break;
        }
        if let Some(col) = model_col {
            if !model.is_empty() {
                let row_model = trim(&atom_loop.get(row, col)).to_string();
                if !row_model.is_empty() && row_model != model {
                    continue;
                }
            }
        }
        let mut site = AtomSite::new();
        if let Some(col) = label_col {
            site.label = collapse_whitespace(&atom_loop.get(row, col));
        }
        let type_text = match type_col {
            Some(col) => collapse_whitespace(&atom_loop.get(row, col)),
            None => String::new(),
        };
        let (z, symbol) = resolve_site_element(&type_text, &site.label);
        site.z = z;
        site.element = symbol;
        if site.label.is_empty() || site.label == "." || site.label == "?" {
            site.label = format!("{}{}", site.element, row + 1);
        }
        metadata_clamped |= clamp_string(&mut site.label, LABEL_MAX_CHARS);

        let mut have_coordinates = false;
        if use_frac {
            if let (Some(fx), Some(fy), Some(fz)) = (fx_col, fy_col, fz_col) {
                if let (Some(x), Some(y), Some(zv)) = (
                    parse_cif_number(&atom_loop.get(row, fx)),
                    parse_cif_number(&atom_loop.get(row, fy)),
                    parse_cif_number(&atom_loop.get(row, fz)),
                ) {
                    if !(coordinate_in_range(x)
                        && coordinate_in_range(y)
                        && coordinate_in_range(zv))
                    {
                        skipped_row_count += 1;
                        skipped_rows = true;
                        continue;
                    }
                    let frac = DVec3::new(x, y, zv);
                    site.frac = frac;
                    site.cart = if cell_ready {
                        out.cell.to_cart(frac)
                    } else {
                        frac
                    };
                    have_coordinates = true;
                }
            }
        }
        if !have_coordinates && use_cart {
            if let (Some(cx), Some(cy), Some(cz)) = (cx_col, cy_col, cz_col) {
                if let (Some(x), Some(y), Some(zv)) = (
                    parse_cif_number(&atom_loop.get(row, cx)),
                    parse_cif_number(&atom_loop.get(row, cy)),
                    parse_cif_number(&atom_loop.get(row, cz)),
                ) {
                    if !(coordinate_in_range(x)
                        && coordinate_in_range(y)
                        && coordinate_in_range(zv))
                    {
                        skipped_row_count += 1;
                        skipped_rows = true;
                        continue;
                    }
                    let cart = DVec3::new(x, y, zv);
                    site.cart = cart;
                    site.has_cartesian = true;
                    if real_cell {
                        site.frac = out.cell.to_frac(cart);
                    }
                    have_coordinates = true;
                }
            }
        }
        if !have_coordinates {
            skipped_row_count += 1;
            skipped_rows = true;
            continue;
        }
        if let Some(col) = occ_col {
            if let Some(occupancy) = parse_cif_number(&atom_loop.get(row, col)) {
                site.occupancy = sanitize_occupancy(occupancy);
            }
        }
        if let Some(col) = uiso_col {
            if let Some(uiso) = parse_cif_number(&atom_loop.get(row, col)) {
                site.uiso = uiso.clamp(-MAX_SITE_FACTOR, MAX_SITE_FACTOR);
                site.has_uiso = true;
            }
        } else if let Some(col) = biso_col {
            if let Some(biso) = parse_cif_number(&atom_loop.get(row, col)) {
                let uiso = biso / (8.0 * std::f64::consts::PI * std::f64::consts::PI);
                site.uiso = if uiso.is_finite() {
                    uiso.clamp(-MAX_SITE_FACTOR, MAX_SITE_FACTOR)
                } else {
                    0.0
                };
                site.has_uiso = true;
            }
        }
        if let Some(col) = group_col {
            let g = trim(&atom_loop.get(row, col)).to_string();
            if !is_cif_missing(&g) && g != "0" {
                site.disorder_group = g;
            }
        }
        if let Some(col) = assembly_col {
            let assembly = trim(&atom_loop.get(row, col)).to_string();
            if !is_cif_missing(&assembly) {
                site.disorder_assembly = assembly;
            }
        }
        if !options.keep_hydrogen && site.z == 1 {
            continue;
        }
        if let Some(col) = mult_col {
            let text_value = trim(&atom_loop.get(row, col)).to_string();
            site_multiplicities.push(parse_int(&text_value).unwrap_or(0));
        } else {
            site_multiplicities.push(0);
        }
        out.sites.push(site);
    }

    if skipped_rows {
        add_warning(
            &mut warnings,
            &format!("{skipped_row_count} atom site(s) were skipped because they have no usable coordinates"),
        );
    }
    if out.sites.is_empty() {
        return Err(ParseError::at(
            "the CIF atom table contains no usable atom site",
            atom_loop.line,
        ));
    }

    // Same-position partial occupancies (solid solutions such as spinel's
    // Mg/Al disorder) are consolidated to the dominant species.
    if options.merge_coincident_disorder && (use_frac || real_cell) {
        let mut positions: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
        for (index, site) in out.sites.iter().enumerate() {
            if !site.disorder_group.is_empty() {
                continue;
            }
            let f = site.frac;
            let mut key = [0i64; 3];
            for axis in 0..3 {
                let mut v = f[axis];
                if !v.is_finite() {
                    v = 0.0;
                }
                let scaled = ((v - v.floor()) * 2000.0).round();
                key[axis] = if scaled.is_finite() {
                    (scaled as i64).rem_euclid(2000)
                } else {
                    0
                };
            }
            positions
                .entry((key[0], key[1], key[2]))
                .or_default()
                .push(index);
        }
        let mut removed = vec![false; out.sites.len()];
        let mut merged = 0usize;
        for indices in positions.values() {
            if indices.len() < 2 {
                continue;
            }
            let partial = indices
                .iter()
                .any(|&index| out.sites[index].occupancy < 0.995);
            if !partial {
                continue;
            }
            let mut best = indices[0];
            for &index in indices {
                if out.sites[index].occupancy > out.sites[best].occupancy {
                    best = index;
                }
            }
            for &index in indices {
                if index != best && !removed[index] {
                    removed[index] = true;
                    merged += 1;
                }
            }
        }
        if merged > 0 {
            let mut kept: Vec<AtomSite> = Vec::with_capacity(out.sites.len() - merged);
            let mut kept_mult: Vec<i32> = Vec::with_capacity(site_multiplicities.len());
            for (index, site) in out.sites.iter().enumerate() {
                if !removed[index] {
                    kept.push(site.clone());
                    if index < site_multiplicities.len() {
                        kept_mult.push(site_multiplicities[index]);
                    }
                }
            }
            out.sites = kept;
            site_multiplicities = kept_mult;
            add_note(
                &mut out.note,
                &format!(
                    "coincident partial-occupancy sites were merged ({merged} alternative site(s) hidden; dominant species shown)."
                ),
            );
        }
    }
    // Optional disorder collapse: keep only the dominant group of each assembly.
    if !options.keep_disordered_copies {
        let mut totals: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
        for site in &out.sites {
            if site.disorder_group.is_empty() {
                continue;
            }
            let assembly = site.disorder_assembly.clone();
            *totals
                .entry(assembly)
                .or_default()
                .entry(site.disorder_group.clone())
                .or_insert(0.0) += site.occupancy;
        }
        if !totals.is_empty() {
            let mut best: BTreeMap<String, String> = BTreeMap::new();
            for (assembly, groups) in &totals {
                let mut best_group = String::new();
                let mut best_total = -1.0f64;
                for (group, &total) in groups {
                    if total > best_total {
                        best_total = total;
                        best_group = group.clone();
                    }
                }
                best.insert(assembly.clone(), best_group);
            }
            let total_sites = out.sites.len();
            let mut kept: Vec<AtomSite> = Vec::with_capacity(out.sites.len());
            let mut kept_mult: Vec<i32> = Vec::with_capacity(site_multiplicities.len());
            for (index, site) in out.sites.iter().enumerate() {
                let keep = if site.disorder_group.is_empty() {
                    true
                } else {
                    let assembly = site.disorder_assembly.clone();
                    best.get(&assembly)
                        .map_or(false, |group| *group == site.disorder_group)
                };
                if keep {
                    kept.push(site.clone());
                    if index < site_multiplicities.len() {
                        kept_mult.push(site_multiplicities[index]);
                    }
                }
            }
            if kept.len() != total_sites {
                add_note(
                    &mut out.note,
                    &format!(
                        "alternative disorder positions were removed ({} site(s)).",
                        total_sites - kept.len()
                    ),
                );
                out.sites = kept;
                site_multiplicities = kept_mult;
            }
        }
    }

    // -------------------------------------------------------------- symmetry (resolved)
    // Explicit operations always win. Otherwise resolve the space-group symbol or
    // number through the full setting database, choosing the setting that best
    // matches the supplied sites/multiplicities.
    let mut effective_number = it_number;
    if effective_number == 0 && !out.space_group_name.is_empty() {
        effective_number = space_group_number_from_symbol(&out.space_group_name);
    }
    if effective_number == 0 && !out.hall_name.is_empty() {
        let hall_setting = space_group_setting_from_hall(&out.hall_name);
        if hall_setting >= 0 {
            effective_number = space_group_setting_it_number(hall_setting as usize);
        }
    }
    if effective_number > 0 {
        out.space_group_number = effective_number;
    }
    let mut ops = explicit_ops;
    let identity_only = ops.len() == 1 && ops[0].is_identity();
    if (ops.is_empty() || (identity_only && effective_number > 1)) && effective_number > 0 {
        let setting = select_space_group_setting(
            effective_number,
            &out.space_group_name,
            &out.hall_name,
            &out.sites,
            &site_multiplicities,
        );
        let generated = if setting >= 0 {
            space_group_operations_for_setting(setting as usize)
        } else {
            builtin_space_group_operations(effective_number)
        };
        if !generated.is_empty() {
            if identity_only && generated.len() > 1 {
                add_warning(
                    &mut warnings,
                    "the CIF lists only the identity operation; symmetry generated from the space group",
                );
            }
            if setting >= 0 {
                add_note(
                    &mut out.note,
                    &format!(
                        "symmetry generated for {}",
                        space_group_setting_label(setting as usize)
                    ),
                );
                if out.space_group_name.is_empty() {
                    out.space_group_name = space_group_setting_short_name(setting as usize);
                }
            }
            ops = generated;
        }
    } else if ops.is_empty() && effective_number == 0 && real_cell {
        add_note(
            &mut out.note,
            "the CIF file lists no symmetry operations; using supplied sites.",
        );
    }
    out.symmetry_ops = ops;
    out.symmetry_op_count = out.symmetry_ops.len();

    // -------------------------------------------------------------- expansion
    let op_count = out.symmetry_ops.len().max(1);
    let too_large = out.sites.len() > (4usize * 1000 * 1000) / op_count;
    if options.expand_symmetry && !too_large && (cell_ready || out.symmetry_ops.len() > 1) {
        expand_structure_symmetry(&mut out, options.merge_tolerance);
    } else {
        if options.expand_symmetry && too_large {
            add_note(
                &mut out.note,
                "symmetry expansion was skipped because the structure is too large.",
            );
        }
        out.atoms.clear();
        out.atoms.reserve(out.sites.len().min(max_sites));
        for (k, site) in out.sites.iter().enumerate() {
            if !(site.occupancy > 0.0) {
                continue;
            }
            out.atoms.push(Atom {
                frac: site.frac,
                cart: if cell_ready {
                    out.cell.to_cart(site.frac)
                } else {
                    site.cart
                },
                z: site.z,
                site: k,
                sym_op: 0,
                occupancy: site.occupancy as f32,
                generated: false,
            });
        }
        out.symmetry_expanded = false;
    }
    if options.expand_symmetry && out.atoms.len() > max_sites {
        out.atoms.truncate(max_sites);
        out.truncated = true;
        add_warning(
            &mut warnings,
            &format!("the expanded structure was truncated to {max_sites} atoms"),
        );
    }
    if !real_cell {
        add_note(
            &mut out.note,
            "the structure is displayed without a periodic cell.",
        );
    }
    out.warnings = warnings;
    clamp_structure_metadata(&mut out, metadata_clamped);
    Ok(out)
}

// =================================================================== XYZ

/// Borrows the lines of `text` without copying them (audit IN-08). A UTF-8 BOM
/// is skipped, a trailing `\r` is removed from each line, and a final newline
/// does not produce an extra empty line.
fn split_lines(text: &str) -> Vec<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines: Vec<&str> = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let end = match text[pos..].find('\n') {
            Some(rel) => pos + rel,
            None => bytes.len(),
        };
        let mut line = &text[pos..end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        lines.push(line);
        pos = end + 1;
    }
    lines
}

fn is_blank(line: &str) -> bool {
    line.chars().all(|c| c.is_ascii_whitespace())
}

fn strip_hash_comment(line: &str) -> String {
    match line.find('#') {
        Some(hash) => line[..hash].to_string(),
        None => line.to_string(),
    }
}

/// The comment line doubles as the title and as the extended-XYZ metadata
/// carrier; the metadata part is cut away from the title shown in the UI.
fn extended_xyz_title(comment: &str) -> String {
    let title = trim(comment);
    let lower = lower_ascii(title);
    let mut cut: Option<usize> = None;
    for key in ["lattice=", "properties=", "pbc=", "origin="] {
        if let Some(at) = lower.find(key) {
            if cut.map_or(true, |c| at < c) {
                cut = Some(at);
            }
        }
    }
    match cut {
        Some(at) => trim(&title[..at]).to_string(),
        None => title.to_string(),
    }
}

/// Reads Lattice="..." from an extended-XYZ comment line. Requires exactly nine
/// numbers; anything else means the comment is not trustworthy.
fn parse_lattice_comment(comment: &str, cell: &mut Cell) -> bool {
    let lower = lower_ascii(comment);
    let at = match lower.find("lattice") {
        Some(v) => v,
        None => return false,
    };
    if at + 7 > lower.len() {
        return false;
    }
    let equals = match lower[at + 7..].find('=') {
        Some(rel) => at + 7 + rel,
        None => return false,
    };
    let bytes = comment.as_bytes();
    let mut p = equals + 1;
    let mut quote = 0u8;
    while p < bytes.len() && (bytes[p] == b' ' || bytes[p] == b'\t') {
        p += 1;
    }
    if p < bytes.len() && (bytes[p] == b'"' || bytes[p] == b'\'') {
        quote = bytes[p];
        p += 1;
    }
    let mut values = [0.0f64; 9];
    let mut count = 0usize;
    while p < bytes.len() && count < 9 {
        if quote != 0 && bytes[p] == quote {
            break;
        }
        while p < bytes.len() && (bytes[p] == b' ' || bytes[p] == b'\t' || bytes[p] == b',') {
            p += 1;
        }
        if p >= bytes.len() {
            break;
        }
        if quote != 0 && bytes[p] == quote {
            break;
        }
        let start = p;
        while p < bytes.len()
            && bytes[p] != b' '
            && bytes[p] != b'\t'
            && bytes[p] != b','
            && (quote == 0 || bytes[p] != quote)
        {
            p += 1;
        }
        let token = &comment[start..p];
        match parse_strict_double(token) {
            Some(value) => {
                values[count] = value;
                count += 1;
            }
            None => break,
        }
    }
    if count != 9 {
        return false;
    }
    let av = DVec3::new(values[0], values[1], values[2]);
    let bv = DVec3::new(values[3], values[4], values[5]);
    let cv = DVec3::new(values[6], values[7], values[8]);
    cell.set_from_vectors(av, bv, cv).is_ok()
}

/// Parses an integer prefix (strtol-style, trailing words tolerated).
fn parse_leading_int(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    let start = i;
    let mut value: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if i == start {
        return None;
    }
    Some(if negative { -value } else { value })
}

pub fn parse_xyz_text(text: &str, options: &ParseOptions) -> Result<Structure, ParseError> {
    let mut warnings = String::new();
    let mut metadata_clamped = false;
    let lines = split_lines(text);
    let max_sites = options.max_sites.min(MAX_PARSE_SITES);

    let mut cursor = 0usize;
    while cursor < lines.len() && is_blank(&lines[cursor]) {
        cursor += 1;
    }
    if cursor >= lines.len() {
        return Err(ParseError::new("the XYZ file is empty"));
    }

    let count_line = trim(&strip_hash_comment(&lines[cursor])).to_string();
    let declared_count: i64 = match parse_leading_int(&count_line) {
        Some(value) if value >= 0 && value <= 10_000_000 => value,
        _ => {
            return Err(ParseError::at(
                "the first XYZ line must be the number of atoms",
                cursor + 1,
            ))
        }
    };
    cursor += 1;

    let mut comment = String::new();
    if cursor < lines.len() {
        // Comment metadata lives at the start of the line; cap what is copied
        // so a multi-megabyte comment line cannot dominate memory.
        comment = clamp_chars(trim(lines[cursor]), 4096);
        cursor += 1;
    }

    let mut out = Structure::default();
    out.format = SourceFormat::Xyz;
    out.title = if comment.is_empty() {
        "XYZ molecule".to_string()
    } else {
        collapse_whitespace(&extended_xyz_title(&comment))
    };
    if out.title.is_empty() {
        out.title = "XYZ molecule".to_string();
    }
    metadata_clamped |= clamp_string(&mut out.title, TITLE_MAX_CHARS);

    let mut lattice = Cell::default();
    let have_lattice = parse_lattice_comment(&comment, &mut lattice);
    if have_lattice {
        out.cell = lattice;
        out.periodic = true;
    } else if lower_ascii(&comment).contains("lattice") {
        add_note(
            &mut out.note,
            "the Lattice= comment field was ignored because it does not contain nine numbers.",
        );
    }

    let remaining_lines = lines.len().saturating_sub(cursor);
    let reserve_count = (declared_count.max(0) as usize)
        .min(max_sites)
        .min(remaining_lines);
    out.sites.reserve(reserve_count);
    let mut parsed: i64 = 0;
    let mut skipped_hydrogen = 0usize;
    while cursor < lines.len() && parsed < declared_count {
        if out.sites.len() >= max_sites {
            out.truncated = true;
            add_warning(
                &mut warnings,
                &format!("the atom count exceeds the configured limit of {max_sites}"),
            );
            break;
        }
        let line = strip_hash_comment(&lines[cursor]);
        if is_blank(&line) {
            cursor += 1;
            continue;
        }
        let tokens = split_whitespace(&line);
        if tokens.len() < 4 {
            return Err(ParseError::at(
                "an XYZ atom line needs an element symbol and three coordinates",
                cursor + 1,
            ));
        }
        let (x, y, zc) = match (
            parse_strict_double(&tokens[1]),
            parse_strict_double(&tokens[2]),
            parse_strict_double(&tokens[3]),
        ) {
            (Some(x), Some(y), Some(z))
                if coordinate_in_range(x) && coordinate_in_range(y) && coordinate_in_range(z) =>
            {
                (x, y, z)
            }
            _ => {
                return Err(ParseError::at(
                    "an XYZ coordinate is not a valid number",
                    cursor + 1,
                ))
            }
        };
        cursor += 1;
        let mut site = AtomSite::new();
        site.label = tokens[0].clone();
        metadata_clamped |= clamp_string(&mut site.label, LABEL_MAX_CHARS);
        let (z, symbol) = resolve_element_token(&tokens[0]);
        site.z = z;
        site.element = symbol;
        if site.z <= 0 {
            site.element = "X".to_string();
            site.z = 0;
        }
        site.cart = DVec3::new(x, y, zc);
        site.has_cartesian = true;
        if out.periodic {
            site.frac = out.cell.to_frac(site.cart);
        }
        parsed += 1;
        if !options.keep_hydrogen && site.z == 1 {
            skipped_hydrogen += 1;
            continue;
        }
        out.sites.push(site);
    }

    if skipped_hydrogen > 0 {
        add_note(
            &mut out.note,
            &format!("{skipped_hydrogen} hydrogen atom(s) were hidden."),
        );
    }
    if !out.truncated && parsed < declared_count {
        return Err(ParseError::at(
            format!("the XYZ file ends after {parsed} of {declared_count} declared atoms"),
            cursor + 1,
        ));
    }
    if out.sites.is_empty() {
        let mut err = ParseError::new("the XYZ file contains no readable atoms");
        if parsed == 0 {
            err.line = cursor + 1;
        }
        return Err(err);
    }
    out.symmetry_op_count = 0;
    if options.expand_symmetry && out.periodic {
        expand_structure_symmetry(&mut out, options.merge_tolerance);
    } else {
        out.atoms.clear();
        out.atoms.reserve(out.sites.len().min(max_sites));
        for (k, site) in out.sites.iter().enumerate() {
            out.atoms.push(Atom {
                frac: site.frac,
                cart: site.cart,
                z: site.z,
                site: k,
                sym_op: 0,
                occupancy: site.occupancy as f32,
                generated: false,
            });
        }
        out.symmetry_expanded = false;
    }
    if options.expand_symmetry && out.atoms.len() > max_sites {
        out.atoms.truncate(max_sites);
        out.truncated = true;
        add_warning(
            &mut warnings,
            &format!("the structure was truncated to {max_sites} atoms"),
        );
    }
    out.warnings = warnings;
    clamp_structure_metadata(&mut out, metadata_clamped);
    Ok(out)
}

// =================================================================== VESTA

/// Comma decimal separators appear in files produced from locales using ','.
fn normalize_decimal_comma(token: &str) -> String {
    let s = token.to_string();
    if let Some(comma) = s.find(',') {
        if !s.contains('.') && !s[comma + 1..].contains(',') {
            let mut bytes = s.into_bytes();
            bytes[comma] = b'.';
            return String::from_utf8(bytes).unwrap_or_default();
        }
    }
    s
}

fn parse_vesta_number(token: &str) -> Option<f64> {
    let s = normalize_decimal_comma(trim(token));
    if s.is_empty() {
        return None;
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn parse_vesta_int(token: &str) -> Option<i32> {
    let s = trim(token);
    if s.is_empty() {
        return None;
    }
    // Range-checked narrowing (audit IN-05): out-of-range values are rejected
    // instead of silently wrapping to a different index.
    match s.parse::<i64>() {
        Ok(v) if (i32::MIN as i64..=i32::MAX as i64).contains(&v) => Some(v as i32),
        _ => None,
    }
}

/// A section header is a single all-uppercase identifier token (CELLP, STRUC, ...).
fn looks_like_section(line: &str) -> bool {
    let trimmed = trim(line);
    if trimmed.len() < 2 {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if !bytes[0].is_ascii_uppercase() {
        return false;
    }
    bytes
        .iter()
        .all(|&c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

fn all_zero_numbers(tokens: &[String]) -> bool {
    if tokens.len() < 6 {
        return false;
    }
    for token in tokens {
        match parse_vesta_number(token) {
            Some(v) if v.abs() <= 1e-12 => {}
            _ => return false,
        }
    }
    true
}

/// Formats a rotation/translation pair as an extended Hermann-Mauguin triplet.
fn format_symmetry_text(r: &[[i32; 3]; 3], t: &[f64; 3]) -> String {
    let fraction_text = |value: f64| -> String {
        let mut value = value;
        value -= value.floor();
        if value < 1e-9 || value > 1.0 - 1e-9 {
            return String::new();
        }
        for denominator in 2..=24i32 {
            let scaled = value * denominator as f64;
            let rounded = scaled.round();
            if (scaled - rounded).abs() < 1e-6 && rounded >= 1.0 {
                return format!("{}/{}", rounded as i32, denominator);
            }
        }
        format!("{value:.6}")
    };
    let mut out = String::new();
    for row in 0..3 {
        if row > 0 {
            out.push(',');
        }
        let mut wrote_term = false;
        for column in 0..3 {
            let coefficient = r[row][column];
            if coefficient == 0 {
                continue;
            }
            if !wrote_term {
                if coefficient < 0 {
                    out.push('-');
                }
            } else {
                out.push(if coefficient < 0 { '-' } else { '+' });
            }
            let magnitude = coefficient.abs();
            if magnitude != 1 {
                out.push_str(&magnitude.to_string());
            }
            out.push(['x', 'y', 'z'][column]);
            wrote_term = true;
        }
        let fraction = fraction_text(t[row]);
        if !fraction.is_empty() {
            if wrote_term {
                out.push('+');
            }
            out.push_str(&fraction);
        } else if !wrote_term {
            out.push('0');
        }
    }
    out
}

pub fn parse_vesta_text(text: &str, options: &ParseOptions) -> Result<Structure, ParseError> {
    let mut warnings = String::new();
    let mut metadata_clamped = false;
    let lines = split_lines(text);
    if lines.is_empty() {
        return Err(ParseError::new("the VESTA file is empty"));
    }
    let max_sites = options.max_sites.min(MAX_PARSE_SITES);

    let mut out = Structure::default();
    out.format = SourceFormat::Vesta;

    let mut a = 0.0f64;
    let mut b = 0.0f64;
    let mut c = 0.0f64;
    let mut alpha = 90.0f64;
    let mut beta = 90.0f64;
    let mut gamma = 90.0f64;
    let mut have_cell = false;
    let mut crystal_count = 0usize;
    let mut group_line = String::new();
    let mut space_group_number = 0i32;
    let mut space_group_name = String::new();
    let mut have_symop = false;
    let mut skipped_ops = 0usize;
    let mut symop_set = SymOpSet::new();

    let mut i = 0usize;
    while i < lines.len() {
        let line = trim(lines[i]);
        if line.is_empty() {
            i += 1;
            continue;
        }
        let lower = lower_ascii(line);
        if lower.starts_with("#vesta_format_version") || lower.starts_with("vesta_format_version") {
            i += 1;
            continue;
        }
        if line == "CRYSTAL" {
            crystal_count += 1;
            i += 1;
            // Only the first crystal is loaded; later blocks are ignored once a
            // cell and atoms were collected.
            if crystal_count > 1 && (have_cell || !out.sites.is_empty()) {
                break;
            }
            continue;
        }
        if line == "TITLE" {
            let mut j = i + 1;
            while j < lines.len() {
                let candidate = trim(&lines[j]).to_string();
                if candidate.is_empty() {
                    j += 1;
                    continue;
                }
                if looks_like_section(&candidate) {
                    break;
                }
                out.title = collapse_whitespace(&candidate);
                metadata_clamped |= clamp_string(&mut out.title, TITLE_MAX_CHARS);
                i = j;
                break;
            }
            i += 1;
            continue;
        }
        if line == "CELLP" {
            // Six numbers may be split over one or two lines; the following
            // line holds the standard-uncertainty matrix and is ignored.
            let mut values = [0.0f64; 6];
            let mut found = 0usize;
            let mut j = i + 1;
            while j < lines.len() && found < 6 {
                let candidate = trim(&lines[j]).to_string();
                if candidate.is_empty() {
                    j += 1;
                    continue;
                }
                if looks_like_section(&candidate) {
                    break;
                }
                let tokens = split_whitespace(&candidate);
                for token in &tokens {
                    if let Some(v) = parse_vesta_number(token) {
                        if found < 6 {
                            values[found] = v;
                            found += 1;
                        }
                    }
                }
                i = j;
                j += 1;
            }
            if found == 6 {
                a = values[0];
                b = values[1];
                c = values[2];
                alpha = values[3];
                beta = values[4];
                gamma = values[5];
                have_cell = true;
            }
            i += 1;
            continue;
        }
        if line == "GROUP" {
            let mut j = i + 1;
            while j < lines.len() {
                let candidate = trim(&lines[j]).to_string();
                if candidate.is_empty() {
                    j += 1;
                    continue;
                }
                if looks_like_section(&candidate) {
                    break;
                }
                group_line = candidate;
                i = j;
                break;
            }
            i += 1;
            continue;
        }
        if line == "SYMOP" {
            let mut j = i + 1;
            while j < lines.len() {
                let candidate = trim(&lines[j]).to_string();
                if candidate.is_empty() {
                    j += 1;
                    continue;
                }
                if looks_like_section(&candidate) {
                    break;
                }
                let tokens = split_whitespace(&candidate);
                if tokens.len() < 12 {
                    break; // malformed row ends the section
                }
                let mut values = [0.0f64; 12];
                let mut ok = true;
                for (k, token) in tokens.iter().take(12).enumerate() {
                    match parse_vesta_number(token) {
                        Some(v) => values[k] = v,
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    break;
                }
                let mut op = SymOp::default();
                op.t[0] = values[0];
                op.t[1] = values[1];
                op.t[2] = values[2];
                let mut valid_matrix = true;
                for row in 0..3 {
                    for column in 0..3 {
                        let v = values[3 + row * 3 + column];
                        let rounded = v.round();
                        if !v.is_finite() || (v - rounded).abs() > 1e-3 || rounded.abs() > 4.0 {
                            valid_matrix = false;
                        }
                        op.r[row][column] = rounded as i32;
                    }
                }
                let det = op.r[0][0] * (op.r[1][1] * op.r[2][2] - op.r[1][2] * op.r[2][1])
                    - op.r[0][1] * (op.r[1][0] * op.r[2][2] - op.r[1][2] * op.r[2][0])
                    + op.r[0][2] * (op.r[1][0] * op.r[2][1] - op.r[1][1] * op.r[2][0]);
                i = j;
                j += 1;
                let translation_ok = (0..3).all(|axis| coordinate_in_range(op.t[axis]));
                if !valid_matrix || !translation_ok || (det != 1 && det != -1) {
                    skipped_ops += 1;
                    continue;
                }
                if symop_set.truncated {
                    continue;
                }
                op.text = format_symmetry_text(&op.r, &op.t);
                if symop_set.insert(op) {
                    have_symop = true;
                }
            }
            i += 1;
            continue;
        }
        if line == "STRUC" {
            let mut j = i + 1;
            while j < lines.len() {
                let candidate = trim(&lines[j]).to_string();
                if candidate.is_empty() {
                    j += 1;
                    continue;
                }
                if looks_like_section(&candidate) {
                    break;
                }
                let tokens = split_whitespace(&candidate);
                if all_zero_numbers(&tokens) {
                    break; // "0 0 0 0 0 0 0" terminator
                }
                if tokens.len() < 4 {
                    j += 1;
                    continue; // displacement-parameter line
                }
                let mut added = false;
                if tokens.len() >= 7 {
                    // Standard layout: <index> <symbol> <label> <occupancy> <x> <y> <z> ...
                    if let (Some(index), Some(occupancy), Some(x), Some(y), Some(z)) = (
                        parse_vesta_int(&tokens[0]),
                        parse_vesta_number(&tokens[3]),
                        parse_vesta_number(&tokens[4]).filter(|v| coordinate_in_range(*v)),
                        parse_vesta_number(&tokens[5]).filter(|v| coordinate_in_range(*v)),
                        parse_vesta_number(&tokens[6]).filter(|v| coordinate_in_range(*v)),
                    ) {
                        let alpha_first = tokens[1]
                            .as_bytes()
                            .first()
                            .map_or(false, |b| b.is_ascii_alphabetic());
                        if !tokens[1].is_empty() && alpha_first {
                            metadata_clamped |= add_vesta_site(
                                &mut out,
                                &tokens[1],
                                &tokens[2],
                                occupancy,
                                DVec3::new(x, y, z),
                                index,
                            );
                            added = true;
                        }
                    }
                }
                if !added {
                    // Tolerated variant: <label> <x> <y> <z> [<occupancy>].
                    let alpha_first = tokens[0]
                        .as_bytes()
                        .first()
                        .map_or(false, |b| b.is_ascii_alphabetic());
                    if let (Some(x), Some(y), Some(z)) = (
                        parse_vesta_number(&tokens[1]).filter(|v| coordinate_in_range(*v)),
                        parse_vesta_number(&tokens[2]).filter(|v| coordinate_in_range(*v)),
                        parse_vesta_number(&tokens[3]).filter(|v| coordinate_in_range(*v)),
                    ) {
                        if !tokens[0].is_empty() && alpha_first {
                            let mut occupancy = 1.0;
                            if tokens.len() >= 5 {
                                if let Some(v) = parse_vesta_number(&tokens[4]) {
                                    occupancy = v;
                                }
                            }
                            metadata_clamped |= add_vesta_site(
                                &mut out,
                                &tokens[0],
                                &tokens[0],
                                occupancy,
                                DVec3::new(x, y, z),
                                0,
                            );
                            added = true;
                        }
                    }
                }
                if !added {
                    j += 1;
                    continue;
                }
                i = j;
                j += 1;
                if out.sites.len() >= max_sites {
                    out.truncated = true;
                    add_warning(
                        &mut warnings,
                        &format!("the atom count exceeds the configured limit of {max_sites}"),
                    );
                    break;
                }
            }
            i += 1;
            continue;
        }
        i += 1;
    }

    if !have_cell {
        return Err(ParseError::new(
            "the VESTA file contains no CELLP unit cell",
        ));
    }
    if let Err(cell_error) = out.cell.set_from_parameters(a, b, c, alpha, beta, gamma) {
        return Err(ParseError::new(format!(
            "invalid VESTA unit cell parameters: {cell_error}"
        )));
    }
    out.periodic = true;

    if out.sites.is_empty() {
        return Err(ParseError::new("the VESTA file contains no STRUC atoms"));
    }
    for k in 0..out.sites.len() {
        out.sites[k].cart = out.cell.to_cart(out.sites[k].frac);
    }

    // GROUP: "<IT number> <setting> <Hermann-Mauguin symbol>"
    if !group_line.is_empty() {
        let tokens = split_whitespace(&group_line);
        if !tokens.is_empty() {
            let number = parse_vesta_int(&tokens[0]).unwrap_or(0);
            if (1..=230).contains(&number) {
                space_group_number = number;
                space_group_name = tokens[2..].join(" ");
                if space_group_name.is_empty() {
                    space_group_name = format!("#{number}");
                }
            } else {
                space_group_name = collapse_whitespace(&group_line);
            }
        }
    }
    out.space_group_number = space_group_number;
    metadata_clamped |= clamp_string(&mut space_group_name, GROUP_MAX_CHARS);
    out.space_group_name = space_group_name;
    let symops_truncated = symop_set.truncated;
    out.symmetry_ops = symop_set.ops;
    if symops_truncated {
        out.truncated = true;
        add_warning(
            &mut warnings,
            &format!("the symmetry operation list exceeds the supported limit of {MAX_SYMOPS} operations; extra operations were ignored"),
        );
    }

    // Without SYMOP rows, fall back to the built-in generator when the GROUP
    // number is one it knows; otherwise the asymmetric unit is shown as written.
    if !have_symop {
        if space_group_number > 0 {
            out.symmetry_ops = builtin_space_group_operations(space_group_number);
        }
        if out.symmetry_ops.is_empty() {
            add_note(
                &mut out.note,
                "symmetry operations missing; using supplied sites (no SYMOP section).",
            );
        }
    }
    if skipped_ops > 0 {
        add_warning(
            &mut warnings,
            &format!("{skipped_ops} degenerate SYMOP row(s) were ignored"),
        );
    }
    out.symmetry_op_count = out.symmetry_ops.len();
    if out.title.is_empty() {
        out.title = "VESTA structure".to_string();
    }

    // -------------------------------------------------------------- expansion
    let op_count = out.symmetry_ops.len().max(1);
    let too_large = out.sites.len() > (4usize * 1000 * 1000) / op_count;
    if !options.keep_hydrogen {
        let before = out.sites.len();
        let kept: Vec<AtomSite> = out
            .sites
            .iter()
            .filter(|site| site.z != 1)
            .cloned()
            .collect();
        if kept.len() != before {
            add_note(
                &mut out.note,
                &format!("{} hydrogen atom(s) were hidden.", before - kept.len()),
            );
            out.sites = kept;
        }
    }
    if out.sites.is_empty() {
        return Err(ParseError::new(
            "the VESTA file contains no atoms after filtering",
        ));
    }
    if options.expand_symmetry && !too_large {
        expand_structure_symmetry(&mut out, options.merge_tolerance);
    } else {
        if options.expand_symmetry && too_large {
            add_note(
                &mut out.note,
                "symmetry expansion was skipped because the structure is too large.",
            );
        }
        // Without expansion copy the sites, recomputing Cartesian positions
        // from the fractional coordinates and the (now valid) cell.
        out.atoms.clear();
        out.atoms.reserve(out.sites.len().min(max_sites));
        for (k, site) in out.sites.iter().enumerate() {
            out.atoms.push(Atom {
                frac: site.frac,
                cart: out.cell.to_cart(site.frac),
                z: site.z,
                site: k,
                sym_op: 0,
                occupancy: site.occupancy as f32,
                generated: false,
            });
        }
        out.symmetry_expanded = false;
    }
    if options.expand_symmetry && out.atoms.len() > max_sites {
        out.atoms.truncate(max_sites);
        out.truncated = true;
        add_warning(
            &mut warnings,
            &format!("the expanded structure was truncated to {max_sites} atoms"),
        );
    }
    out.warnings = warnings;
    clamp_structure_metadata(&mut out, metadata_clamped);
    Ok(out)
}

/// Adds one VESTA STRUC site; returns whether its label had to be clamped.
fn add_vesta_site(
    out: &mut Structure,
    symbol_text: &str,
    label_text: &str,
    occupancy: f64,
    frac: DVec3,
    index: i32,
) -> bool {
    let mut site = AtomSite::new();
    site.label = label_text.to_string();
    let (z, symbol) = resolve_element_token(symbol_text);
    site.z = z;
    site.element = symbol;
    if site.z <= 0 {
        let (z2, symbol2) = resolve_element_token(label_text);
        site.z = z2;
        site.element = symbol2;
    }
    if site.z <= 0 {
        site.element = "X".to_string();
        site.z = 0;
    }
    if site.label.is_empty() || site.label == "." || site.label == "?" {
        let idx = if index > 0 {
            index
        } else {
            out.sites.len() as i32 + 1
        };
        site.label = format!("{}{}", site.element, idx);
    }
    let label_clamped = clamp_string(&mut site.label, LABEL_MAX_CHARS);
    site.occupancy = if occupancy > 0.0 {
        sanitize_occupancy(occupancy)
    } else {
        1.0
    };
    site.frac = frac;
    out.sites.push(site);
    label_clamped
}

// =================================================================== POSCAR

fn poscar_float(value: f64) -> String {
    let mut v = value;
    if !v.is_finite() || v.abs() < 1e-12 {
        v = 0.0;
    }
    format!("{v:16.10}")
}

fn parse_positive_int(token: &str) -> Option<i32> {
    if token.is_empty() {
        return None;
    }
    match token.parse::<i64>() {
        Ok(v) if (0..=1_000_000).contains(&v) => Some(v as i32),
        _ => None,
    }
}

pub fn parse_poscar_text(text: &str, options: &ParseOptions) -> Result<Structure, ParseError> {
    let mut out = Structure::default();
    let mut metadata_clamped = false;
    let lines = split_lines(text);
    if lines.len() < 8 {
        return Err(ParseError::new("POSCAR has fewer than 8 lines"));
    }

    // Line 0: comment / title. VASP 4 element names live at the start of this
    // line; cap the copied comment so a giant first line cannot dominate memory.
    let mut comment = trim(lines[0]).to_string();
    metadata_clamped |= clamp_string(&mut comment, 4096);

    // Line 1: universal scaling factor (positive linear scale or negative total volume).
    let scale_factor = {
        let toks = split_whitespace(&lines[1]);
        let value = if toks.len() == 1 {
            parse_strict_double(&toks[0])
        } else {
            None
        };
        match value {
            Some(v) if v.abs() >= 1e-12 => v,
            _ => {
                return Err(ParseError::at(
                    "POSCAR line 2 must be a single non-zero scaling factor",
                    2,
                ))
            }
        }
    };

    // Lines 2..4: three 3D lattice vectors.
    let mut raw_vec = [DVec3::ZERO; 3];
    for row in 0..3 {
        let toks = split_whitespace(&lines[2 + row]);
        let parsed = if toks.len() >= 3 {
            match (
                parse_strict_double(&toks[0]),
                parse_strict_double(&toks[1]),
                parse_strict_double(&toks[2]),
            ) {
                (Some(x), Some(y), Some(z)) => Some(DVec3::new(x, y, z)),
                _ => None,
            }
        } else {
            None
        };
        match parsed {
            Some(v) => raw_vec[row] = v,
            None => {
                return Err(ParseError::at(
                    "POSCAR lattice vector row is invalid",
                    3 + row,
                ))
            }
        }
    }

    let raw_det = raw_vec[0].dot(raw_vec[1].cross(raw_vec[2]));
    if !raw_det.is_finite() || raw_det.abs() < 1e-10 {
        return Err(ParseError::at("POSCAR lattice vectors are degenerate", 5));
    }
    let linear_scale = if scale_factor < 0.0 {
        ((-scale_factor) / raw_det.abs()).cbrt()
    } else {
        scale_factor
    };
    let a_vec = raw_vec[0] * linear_scale;
    let b_vec = raw_vec[1] * linear_scale;
    let c_vec = raw_vec[2] * linear_scale;

    let a_len = a_vec.length();
    let b_len = b_vec.length();
    let c_len = c_vec.length();
    if !(a_len > 1e-6) || !(b_len > 1e-6) || !(c_len > 1e-6) {
        return Err(ParseError::at("POSCAR lattice lengths must be positive", 5));
    }
    let clamp1 = |v: f64| v.clamp(-1.0, 1.0);
    let alpha = (clamp1(b_vec.dot(c_vec) / (b_len * c_len)).acos() * RAD_TO_DEG) as f64;
    let beta = (clamp1(a_vec.dot(c_vec) / (a_len * c_len)).acos() * RAD_TO_DEG) as f64;
    let gamma = (clamp1(a_vec.dot(b_vec) / (a_len * b_len)).acos() * RAD_TO_DEG) as f64;

    let raw_to_cart = DMat3::from_columns(a_vec, b_vec, c_vec);
    let raw_to_frac = match raw_to_cart.inverse() {
        Some(inv) => inv,
        None => {
            return Err(ParseError::at("POSCAR lattice matrix is singular", 5));
        }
    };

    // Line 5: either VASP 5 element symbols or VASP 4 integer counts.
    let mut line_idx = 5usize;
    let mut species_tokens: Vec<String> = Vec::new();
    let mut counts: Vec<i32> = Vec::new();
    {
        let toks = split_whitespace(&lines[line_idx]);
        if toks.is_empty() {
            return Err(ParseError::at("POSCAR species/counts line is empty", 6));
        }
        let all_ints = toks.iter().all(|t| parse_positive_int(t).is_some());
        if all_ints {
            // VASP 4: counts on line 6, try reading element symbols from comment line.
            for t in &toks {
                counts.push(parse_positive_int(t).unwrap_or(0));
            }
            for ct in split_whitespace(&comment) {
                let (z, sym) = resolve_element_token(&ct);
                if z > 0 {
                    species_tokens.push(sym);
                }
            }
            line_idx += 1;
        } else {
            // VASP 5: element names on line 6, counts on line 7.
            species_tokens = toks;
            line_idx += 1;
            if line_idx >= lines.len() {
                return Err(ParseError::at(
                    "POSCAR is missing atom counts line",
                    line_idx + 1,
                ));
            }
            let count_toks = split_whitespace(&lines[line_idx]);
            if count_toks.len() != species_tokens.len() {
                return Err(ParseError::at(
                    "POSCAR atom count list does not match species list",
                    line_idx + 1,
                ));
            }
            for t in &count_toks {
                match parse_positive_int(t) {
                    Some(c) => counts.push(c),
                    None => {
                        return Err(ParseError::at(
                            "POSCAR atom count is not a valid integer",
                            line_idx + 1,
                        ))
                    }
                }
            }
            line_idx += 1;
        }
    }

    let mut total_atoms = 0usize;
    for &c in &counts {
        total_atoms += c.max(0) as usize;
    }
    if total_atoms == 0 {
        return Err(ParseError::at("POSCAR contains zero atoms", line_idx));
    }

    // Optional "Selective dynamics" line.
    if line_idx >= lines.len() {
        return Err(ParseError::new("POSCAR ended before coordinate mode line"));
    }
    {
        let mode = trim(&lines[line_idx]);
        if !mode.is_empty() && (mode.starts_with('S') || mode.starts_with('s')) {
            line_idx += 1;
            if line_idx >= lines.len() {
                return Err(ParseError::new("POSCAR ended after Selective dynamics"));
            }
        }
    }

    // Coordinate mode: Direct or Cartesian.
    let is_direct;
    {
        let mode = trim(&lines[line_idx]).to_string();
        if mode.is_empty() {
            return Err(ParseError::at(
                "POSCAR coordinate mode line is empty",
                line_idx + 1,
            ));
        }
        let ch = mode.as_bytes()[0].to_ascii_lowercase();
        if ch == b'd' {
            is_direct = true;
        } else if ch == b'c' || ch == b'k' {
            is_direct = false;
        } else {
            return Err(ParseError::at(
                "POSCAR expected 'Direct' or 'Cartesian' coordinate mode",
                line_idx + 1,
            ));
        }
        line_idx += 1;
    }

    if let Err(cell_err) = out
        .cell
        .set_from_parameters(a_len, b_len, c_len, alpha, beta, gamma)
    {
        return Err(ParseError::new(if cell_err.is_empty() {
            "invalid POSCAR unit cell".to_string()
        } else {
            cell_err
        }));
    }

    out.format = SourceFormat::Poscar;
    out.title = if comment.is_empty() {
        "POSCAR".to_string()
    } else {
        comment.clone()
    };
    metadata_clamped |= clamp_string(&mut out.title, TITLE_MAX_CHARS);
    out.periodic = true;
    out.space_group_name = "P 1".to_string();
    out.space_group_number = 1;
    out.symmetry_ops = vec![SymOp::identity()];

    // Resolve species atomic numbers.
    let mut species_z = vec![6i32; counts.len()];
    let mut species_sym: Vec<String> = vec!["C".to_string(); counts.len()];
    for s in 0..counts.len() {
        if let Some(token) = species_tokens.get(s) {
            let (z, sym) = resolve_element_token(token);
            if z > 0 {
                species_z[s] = z;
                species_sym[s] = sym;
                continue;
            }
        }
        species_z[s] = 14; // fallback Si if VASP 4 omitted element names
        species_sym[s] = "Si".to_string();
    }

    let max_sites = options.max_sites.min(MAX_PARSE_SITES);
    out.sites.reserve(total_atoms.min(max_sites));
    for s in 0..counts.len() {
        let count = counts[s];
        for idx in 0..count {
            if line_idx >= lines.len() {
                return Err(ParseError::at(
                    "POSCAR ended before all atom coordinates were read",
                    line_idx + 1,
                ));
            }
            let toks = split_whitespace(&lines[line_idx]);
            let parsed = if toks.len() >= 3 {
                match (
                    parse_strict_double(&toks[0]),
                    parse_strict_double(&toks[1]),
                    parse_strict_double(&toks[2]),
                ) {
                    (Some(x), Some(y), Some(z))
                        if coordinate_in_range(x)
                            && coordinate_in_range(y)
                            && coordinate_in_range(z) =>
                    {
                        Some((x, y, z))
                    }
                    _ => None,
                }
            } else {
                None
            };
            let (x, y, zc) = match parsed {
                Some(v) => v,
                None => {
                    return Err(ParseError::at(
                        "POSCAR atom coordinate line is invalid",
                        line_idx + 1,
                    ))
                }
            };
            line_idx += 1;
            if !options.keep_hydrogen && species_z[s] == 1 {
                continue;
            }
            if out.sites.len() >= max_sites {
                out.truncated = true;
                break;
            }
            let mut frac = DVec3::new(x, y, zc);
            if !is_direct {
                // VASP Cartesian coordinates are scaled by linearScale.
                let raw_cart = DVec3::new(x * linear_scale, y * linear_scale, zc * linear_scale);
                frac = raw_to_frac * raw_cart;
            }
            let mut site = AtomSite::new();
            site.label = format!("{}{}", species_sym[s], idx + 1);
            site.element = species_sym[s].clone();
            site.z = species_z[s];
            site.frac = frac;
            site.cart = out.cell.to_cart(frac);
            site.occupancy = 1.0;
            site.has_cartesian = true;
            out.sites.push(site);
        }
        if out.truncated {
            break;
        }
    }

    if out.sites.is_empty() {
        return Err(ParseError::new("POSCAR produced no valid atom sites"));
    }

    expand_structure_symmetry(&mut out, options.merge_tolerance);
    if out.atoms.len() > max_sites {
        out.atoms.truncate(max_sites);
        out.truncated = true;
        add_warning(
            &mut out.warnings,
            &format!("the expanded structure was truncated to {max_sites} atoms"),
        );
    }
    refresh_structure(&mut out);
    if out.atoms.is_empty() {
        return Err(ParseError::new("POSCAR produced no display atoms"));
    }
    clamp_structure_metadata(&mut out, metadata_clamped);
    Ok(out)
}

// =================================================================== PDB

fn slice_bytes<'a>(bytes: &'a [u8], start0: usize, len: usize) -> &'a [u8] {
    if start0 >= bytes.len() {
        return &[];
    }
    let end = start0.saturating_add(len).min(bytes.len());
    &bytes[start0..end]
}

fn parse_field_double(bytes: &[u8]) -> Option<f64> {
    let text = lossy(bytes);
    let s = trim(&text);
    if s.is_empty() {
        return None;
    }
    parse_leading_double(s)
}

fn resolve_pdb_element(elem_col: &[u8], atom_name_col: &[u8]) -> (i32, String) {
    // Columns 77-78 are the authoritative PDB element symbol when present.
    let e_trim = trim(&lossy(elem_col)).to_string();
    if !e_trim.is_empty() {
        let (z, sym) = resolve_element_token(&e_trim);
        if z > 0 {
            return (z, sym);
        }
    }
    // Fall back to columns 13-16 (atom name): right-justified 2-char element in cols 13-14.
    let raw = lossy(atom_name_col);
    let rb = raw.as_bytes();
    if rb.len() >= 2 && rb[0].is_ascii_alphabetic() && rb[1].is_ascii_alphabetic() {
        // Common protein/organic atom names starting with C/N/O/S/H followed by a
        // branch letter (CA, CB, CG, CD, OE1, NE2) are not two-letter elements.
        let c0 = rb[0].to_ascii_uppercase();
        let c1 = rb[1].to_ascii_uppercase();
        let excluded = (c0 == b'C' && matches!(c1, b'A' | b'B' | b'D' | b'E' | b'G' | b'H' | b'Z'))
            || (c0 == b'N' && matches!(c1, b'D' | b'E' | b'H' | b'Z'))
            || (c0 == b'O' && matches!(c1, b'D' | b'E' | b'G' | b'H' | b'X' | b'W'))
            || (c0 == b'H' && c1.is_ascii_alphabetic());
        if !excluded {
            let (z2, sym2) = resolve_element_token(&raw[..2]);
            if z2 > 0 {
                return (z2, sym2);
            }
        }
    }
    // Skip leading digits (e.g. "1HG2") and resolve first alphabetic token.
    let trimmed = trim(&raw).to_string();
    let tb = trimmed.as_bytes();
    let mut i = 0usize;
    while i < tb.len() && tb[i].is_ascii_digit() {
        i += 1;
    }
    if i < tb.len() {
        let first = tb[i].to_ascii_uppercase();
        if matches!(first, b'H' | b'C' | b'N' | b'O' | b'P' | b'S') {
            let one = (first as char).to_string();
            let (z1, sym1) = resolve_element_token(&one);
            if z1 > 0 {
                return (z1, sym1);
            }
        }
        let (z, sym) = resolve_element_token(&trimmed[i..]);
        if z > 0 {
            return (z, sym);
        }
    }
    (0, String::new())
}

struct RawPdbAtom {
    label: String,
    symbol: String,
    z: i32,
    cart: DVec3,
    occ: f64,
    uiso: f64,
    has_uiso: bool,
}

pub fn parse_pdb_text(text: &str, options: &ParseOptions) -> Result<Structure, ParseError> {
    let mut out = Structure::default();
    let max_sites = options.max_sites.min(MAX_PARSE_SITES);

    let mut has_cryst1 = false;
    let mut ca = 1.0f64;
    let mut cb = 1.0f64;
    let mut cc = 1.0f64;
    let mut calpha = 90.0f64;
    let mut cbeta = 90.0f64;
    let mut cgamma = 90.0f64;
    let mut sg_name = String::new();
    let mut title = String::new();
    let mut raw_atoms: Vec<RawPdbAtom> = Vec::new();

    let mut pos = 0usize;
    let mut line_no = 0usize;
    let bytes = text.as_bytes();
    while pos < bytes.len() {
        let end = match text[pos..].find('\n') {
            Some(rel) => pos + rel,
            None => bytes.len(),
        };
        let mut line = &text[pos..end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        let line_bytes = line.as_bytes();
        pos = end + 1;
        line_no += 1;

        if line_bytes.len() < 4 {
            continue;
        }
        let rec = slice_bytes(line_bytes, 0, 6);
        if rec == b"ENDMDL" && !raw_atoms.is_empty() {
            // Only load the first NMR/trajectory model so ensembles don't stack.
            break;
        }
        if rec == b"TITLE " || rec == b"HEADER" {
            let piece = trim(&lossy(slice_bytes(line_bytes, 10, 60))).to_string();
            if !piece.is_empty() && title.is_empty() {
                title = piece;
            }
        } else if rec == b"CRYST1" {
            let parsed = match (
                parse_field_double(slice_bytes(line_bytes, 6, 9)),
                parse_field_double(slice_bytes(line_bytes, 15, 9)),
                parse_field_double(slice_bytes(line_bytes, 24, 9)),
                parse_field_double(slice_bytes(line_bytes, 33, 7)),
                parse_field_double(slice_bytes(line_bytes, 40, 7)),
                parse_field_double(slice_bytes(line_bytes, 47, 7)),
            ) {
                (Some(a), Some(b), Some(c), Some(al), Some(be), Some(ga)) => {
                    Some((a, b, c, al, be, ga))
                }
                _ => None,
            };
            if let Some((a, b, c, al, be, ga)) = parsed {
                // Ignore the PDB dummy unit cell 1x1x1 90/90/90 used for NMR/molecules.
                if a > 1.05 || b > 1.05 || c > 1.05 {
                    has_cryst1 = true;
                    ca = a;
                    cb = b;
                    cc = c;
                    calpha = al;
                    cbeta = be;
                    cgamma = ga;
                    sg_name = trim(&lossy(slice_bytes(line_bytes, 55, 11))).to_string();
                }
            }
        } else if rec == b"ATOM  " || rec == b"HETATM" {
            if line_bytes.len() < 54 {
                continue;
            }
            let alt_loc = if line_bytes.len() > 16 {
                line_bytes[16]
            } else {
                b' '
            };
            if !options.keep_disordered_copies
                && alt_loc != b' '
                && alt_loc != b'A'
                && alt_loc != b'1'
            {
                continue;
            }
            let (x, y, zc) = match (
                parse_field_double(slice_bytes(line_bytes, 30, 8)),
                parse_field_double(slice_bytes(line_bytes, 38, 8)),
                parse_field_double(slice_bytes(line_bytes, 46, 8)),
            ) {
                (Some(x), Some(y), Some(z))
                    if coordinate_in_range(x)
                        && coordinate_in_range(y)
                        && coordinate_in_range(z) =>
                {
                    (x, y, z)
                }
                _ => continue,
            };
            let (z, sym) = resolve_pdb_element(
                slice_bytes(line_bytes, 76, 2),
                slice_bytes(line_bytes, 12, 4),
            );
            if z <= 0 {
                continue;
            }
            if !options.keep_hydrogen && z == 1 {
                continue;
            }
            let mut occ = 1.0f64;
            if line_bytes.len() >= 60 {
                if let Some(o) = parse_field_double(slice_bytes(line_bytes, 54, 6)) {
                    if o > 0.0 {
                        occ = sanitize_occupancy(o);
                    }
                }
            }
            let mut b_factor = 0.0f64;
            let mut has_b = false;
            if line_bytes.len() >= 66 {
                if let Some(b) = parse_field_double(slice_bytes(line_bytes, 60, 6)) {
                    if b > 0.0 {
                        b_factor = b;
                        has_b = true;
                    }
                }
            }
            let mut label = trim(&lossy(slice_bytes(line_bytes, 12, 4))).to_string();
            if label.is_empty() {
                label = format!("{}{}", sym, raw_atoms.len() + 1);
            }
            let ra = RawPdbAtom {
                label,
                symbol: sym,
                z,
                cart: DVec3::new(x, y, zc),
                occ,
                uiso: if has_b {
                    (b_factor / (8.0 * std::f64::consts::PI * std::f64::consts::PI))
                        .clamp(-MAX_SITE_FACTOR, MAX_SITE_FACTOR)
                } else {
                    0.0
                },
                has_uiso: has_b,
            };
            raw_atoms.push(ra);
            if raw_atoms.len() >= max_sites {
                out.truncated = true;
                break;
            }
        }
    }

    if raw_atoms.is_empty() {
        return Err(ParseError::at(
            "PDB file contains no ATOM or HETATM records",
            line_no,
        ));
    }

    out.format = SourceFormat::Pdb;
    out.title = if title.is_empty() {
        "PDB structure".to_string()
    } else {
        title
    };

    let mut periodic = false;
    let mut pdb_to_frac = DMat3::identity();
    if has_cryst1
        && out
            .cell
            .set_from_parameters(ca, cb, cc, calpha, cbeta, cgamma)
            .is_ok()
    {
        // PDB orthogonal frame: a along +X, b in XY plane, c completing the frame.
        let cos_a = (calpha * DEG_TO_RAD).cos();
        let cos_b = (cbeta * DEG_TO_RAD).cos();
        let cos_g = (cgamma * DEG_TO_RAD).cos();
        let sin_g = (cgamma * DEG_TO_RAD).sin().max(1e-9);
        let pa = DVec3::new(ca, 0.0, 0.0);
        let pb = DVec3::new(cb * cos_g, cb * sin_g, 0.0);
        let pcx = cc * cos_b;
        let pcy = cc * (cos_a - cos_b * cos_g) / sin_g;
        let pcz = (cc * cc - pcx * pcx - pcy * pcy).max(0.0).sqrt();
        let pc = DVec3::new(pcx, pcy, pcz);
        let pdb_to_cart = DMat3::from_columns(pa, pb, pc);
        if let Some(inv) = pdb_to_cart.inverse() {
            pdb_to_frac = inv;
            periodic = true;
        }
    }

    out.periodic = periodic;
    if periodic {
        out.space_group_name = if sg_name.is_empty() {
            "P 1".to_string()
        } else {
            sg_name.clone()
        };
        // PDB files typically contain the full biological unit or explicit P1
        // coordinates; keep P1 expansion unless a small asymmetric unit is given.
        out.space_group_number = 1;
        out.symmetry_ops = vec![SymOp::identity()];
        if !sg_name.is_empty() && sg_name != "P 1" && sg_name != "P1" && raw_atoms.len() <= 64 {
            let number = space_group_number_from_symbol(&sg_name);
            let setting = if number > 0 {
                space_group_default_setting(number)
            } else {
                -1
            };
            if setting >= 0 {
                out.space_group_number = number;
                let short_name = space_group_setting_short_name(setting as usize);
                out.space_group_name = if short_name.is_empty() {
                    sg_name.clone()
                } else {
                    short_name
                };
                out.hall_name = space_group_setting_hall(setting as usize);
                if options.expand_symmetry {
                    out.symmetry_ops = space_group_operations_for_setting(setting as usize);
                }
            }
        }
    } else {
        out.cell = Cell::default();
    }

    out.sites.reserve(raw_atoms.len());
    for ra in &raw_atoms {
        let mut site = AtomSite::new();
        site.label = ra.label.clone();
        site.element = ra.symbol.clone();
        site.z = ra.z;
        site.occupancy = ra.occ;
        site.uiso = ra.uiso;
        site.has_uiso = ra.has_uiso;
        if periodic {
            site.frac = pdb_to_frac * ra.cart;
            site.cart = out.cell.to_cart(site.frac);
            site.has_cartesian = true;
        } else {
            site.cart = ra.cart;
            site.frac = ra.cart;
            site.has_cartesian = true;
        }
        out.sites.push(site);
    }

    expand_structure_symmetry(&mut out, options.merge_tolerance);
    if out.atoms.len() > max_sites {
        out.atoms.truncate(max_sites);
        out.truncated = true;
        add_warning(
            &mut out.warnings,
            &format!("the expanded structure was truncated to {max_sites} atoms"),
        );
    }
    refresh_structure(&mut out);
    if out.atoms.is_empty() {
        return Err(ParseError::new("PDB produced no display atoms"));
    }
    clamp_structure_metadata(&mut out, false);
    Ok(out)
}

// =================================================================== dispatch / load

fn format_from_path(file_name_lower: &str, extension_lower: &str) -> SourceFormat {
    if extension_lower == ".cif" {
        return SourceFormat::Cif;
    }
    if extension_lower == ".xyz" {
        return SourceFormat::Xyz;
    }
    if extension_lower == ".vesta" || extension_lower == ".vta" {
        return SourceFormat::Vesta;
    }
    if extension_lower == ".vasp" || extension_lower == ".poscar" || extension_lower == ".contcar" {
        return SourceFormat::Poscar;
    }
    if extension_lower == ".pdb" || extension_lower == ".ent" {
        return SourceFormat::Pdb;
    }
    if file_name_lower == "poscar"
        || file_name_lower == "contcar"
        || file_name_lower.starts_with("poscar")
        || file_name_lower.starts_with("contcar")
    {
        return SourceFormat::Poscar;
    }
    SourceFormat::Unknown
}

fn line_equals(text: &[u8], begin: usize, end: usize, wanted: &[u8]) -> bool {
    let mut b = begin.min(text.len());
    let mut e = end.min(text.len());
    while b < e && is_space_char(text[b]) {
        b += 1;
    }
    while e > b && is_space_char(text[e - 1]) {
        e -= 1;
    }
    if e - b != wanted.len() {
        return false;
    }
    for (k, &w) in wanted.iter().enumerate() {
        if text[b + k].to_ascii_lowercase() != w {
            return false;
        }
    }
    true
}

fn sniff_format(text: &str) -> SourceFormat {
    let bytes = text.as_bytes();
    let limit = bytes.len().min(65536);
    let sample: Vec<u8> = bytes[..limit]
        .iter()
        .map(|b| b.to_ascii_lowercase())
        .collect();
    let contains = |needle: &[u8]| -> bool { sample.windows(needle.len()).any(|w| w == needle) };

    // VESTA: "#VESTA_FORMAT_VERSION ..." or a CELLP section header.
    if contains(b"vesta_format") {
        return SourceFormat::Vesta;
    }
    {
        let mut begin = 0usize;
        while begin < sample.len() {
            let end = match sample[begin..].iter().position(|&b| b == b'\n') {
                Some(rel) => begin + rel,
                None => sample.len(),
            };
            if line_equals(&sample, begin, end, b"cellp") {
                return SourceFormat::Vesta;
            }
            begin = end + 1;
        }
    }

    // XYZ: the first non-blank line is a bare atom count.
    {
        let mut begin = 0usize;
        while begin < sample.len() && sample[begin].is_ascii_whitespace() {
            begin += 1;
        }
        let mut end = begin;
        while end < sample.len() && sample[end].is_ascii_digit() {
            end += 1;
        }
        if end > begin {
            let mut tail = end;
            while tail < sample.len() && sample[tail] != b'\n' {
                tail += 1;
            }
            let mut only_space = true;
            for &b in &sample[end..tail] {
                if !b.is_ascii_whitespace() {
                    only_space = false;
                    break;
                }
            }
            if only_space {
                return SourceFormat::Xyz;
            }
        }
    }

    if contains(b"data_")
        || contains(b"_cell_length")
        || contains(b"_atom_site")
        || contains(b"_symmetry_equiv")
        || contains(b"_space_group")
        || contains(b"_chemical_formula")
        || contains(b"loop_")
    {
        return SourceFormat::Cif;
    }

    // PDB: ATOM/HETATM/CRYST1 record headers at line start.
    {
        let mut begin = 0usize;
        while begin < sample.len() {
            let end = match sample[begin..].iter().position(|&b| b == b'\n') {
                Some(rel) => begin + rel,
                None => sample.len(),
            };
            let line = &sample[begin..end];
            if line.starts_with(b"atom  ")
                || line.starts_with(b"hetatm")
                || line.starts_with(b"cryst1")
            {
                return SourceFormat::Pdb;
            }
            begin = end + 1;
        }
    }

    // POSCAR / CONTCAR: line 7 or 8 is Direct / Cartesian / Selective dynamics.
    {
        let mut begin = 0usize;
        let mut line_num = 0usize;
        while begin < sample.len() && line_num < 10 {
            let end = match sample[begin..].iter().position(|&b| b == b'\n') {
                Some(rel) => begin + rel,
                None => sample.len(),
            };
            if (6..=8).contains(&line_num)
                && (line_equals(&sample, begin, end, b"direct")
                    || line_equals(&sample, begin, end, b"cartesian")
                    || line_equals(&sample, begin, end, b"selective dynamics"))
            {
                return SourceFormat::Poscar;
            }
            begin = end + 1;
            line_num += 1;
        }
    }
    SourceFormat::Unknown
}

fn format_label(format: SourceFormat) -> &'static str {
    match format {
        SourceFormat::Cif => "CIF",
        SourceFormat::Xyz => "XYZ",
        SourceFormat::Vesta => "VESTA",
        SourceFormat::Poscar => "POSCAR",
        SourceFormat::Pdb => "PDB",
        SourceFormat::Unknown => "structure",
    }
}

fn parse_with_format(
    format: SourceFormat,
    text: &str,
    options: &ParseOptions,
) -> Result<Structure, ParseError> {
    match format {
        SourceFormat::Cif => parse_cif_text(text, options),
        SourceFormat::Xyz => parse_xyz_text(text, options),
        SourceFormat::Vesta => parse_vesta_text(text, options),
        SourceFormat::Poscar => parse_poscar_text(text, options),
        SourceFormat::Pdb => parse_pdb_text(text, options),
        SourceFormat::Unknown => Err(ParseError::new("unsupported structure format")),
    }
}

/// Monotonic per-process counter mixed into temp-file names so concurrent
/// parser exports never pick the same temp name.
static PARSER_TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Maximum attempts to reserve a fresh temp file before giving up.
const PARSER_TEMP_ATTEMPTS: u32 = 32;

/// Builds the same-directory temp path `.<name>.tmp-<pid>-<ns>-<counter>` for
/// `path`. The destination's parent directory is used so the final `rename`
/// stays on one volume (atomic on Windows and Unix); non-UTF-8 destination
/// names are preserved byte-for-byte via `OsString`.
fn parser_temp_path_for(path: &Path, counter: usize, nanos: u128) -> PathBuf {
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
    parent.join(name)
}

/// Writes `text` to `path` atomically (security audit FS-03, security review
/// R-2b):
///
/// 1. A fresh temp file next to the destination is reserved with
///    `OpenOptions::create_new(true)` and a unique name containing the process
///    id, a nanosecond timestamp and a monotonic counter. `create_new` never
///    follows an existing file or symlink at the temp name; a collision (or a
///    name guessed by a local attacker) simply advances the counter.
/// 2. The bytes are written, flushed and `sync_all`ed, then the handle is
///    closed.
/// 3. The temp file is renamed over the destination (atomic replace on one
///    volume).
/// 4. On any error the temp file is removed and a pre-existing destination is
///    left exactly as it was.
///
/// Missing parent directories are not created; a missing parent fails before
/// anything is written, matching the previous writer contract.
fn write_text_file(path: &Path, text: &str) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let mut created: Option<(PathBuf, std::fs::File)> = None;
    for _ in 0..PARSER_TEMP_ATTEMPTS {
        let counter = PARSER_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = parser_temp_path_for(path, counter, nanos);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => {
                created = Some((temp, file));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("could not write the file: {err}")),
        }
    }
    let Some((temp, mut file)) = created else {
        return Err(
            "could not write the file: could not reserve a unique temporary file".to_string(),
        );
    };

    let write_result = file
        .write_all(text.as_bytes())
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("could not write the file: {err}"));
    }
    if let Err(err) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("could not write the file: {err}"));
    }
    Ok(())
}

// =================================================================== public API

/// Reads a text file as UTF-8 (BOM tolerated, UTF-16 re-encoded, line endings
/// normalized to `\n`) and enforces the 64 MiB file-size cap.
pub fn read_text_file(path: &Path) -> Result<String, String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "could not open the file".to_string())?;
    if let Ok(meta) = file.metadata() {
        if meta.len() > MAX_TEXT_FILE_BYTES {
            return Err("the file exceeds the maximum supported size (64 MiB)".to_string());
        }
    }
    use std::io::Read;
    let mut raw: Vec<u8> = Vec::new();
    (&mut file)
        .take(MAX_TEXT_FILE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "the file could not be read completely".to_string())?;
    if raw.len() as u64 > MAX_TEXT_FILE_BYTES {
        return Err("the file exceeds the maximum supported size (64 MiB)".to_string());
    }

    // UTF-16 with a byte order mark: re-encode as UTF-8.
    let decoded: String = if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        decode_utf16(&raw[2..], true)
    } else if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        decode_utf16(&raw[2..], false)
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };

    let trimmed = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    if !trimmed.contains('\r') {
        return Ok(trimmed.to_string());
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let mut out = String::new();
    let units = bytes.len() / 2;
    let mut pending_high: Option<u32> = None;
    for k in 0..units {
        // `bytes` starts after the two-byte byte-order mark.
        let lo = bytes[k * 2 + if little_endian { 0 } else { 1 }] as u32;
        let hi = bytes[k * 2 + if little_endian { 1 } else { 0 }] as u32;
        let unit = (hi << 8) | lo;
        if unit == 0 {
            continue;
        }
        if let Some(high) = pending_high.take() {
            if (0xDC00..=0xDFFF).contains(&unit) {
                let cp = 0x10000 + ((high - 0xD800) << 10) + (unit - 0xDC00);
                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                continue;
            }
            out.push('\u{fffd}');
        }
        if (0xD800..=0xDBFF).contains(&unit) {
            pending_high = Some(unit);
            continue;
        }
        if (0xDC00..=0xDFFF).contains(&unit) {
            out.push('\u{fffd}');
            continue;
        }
        out.push(char::from_u32(unit).unwrap_or('\u{fffd}'));
    }
    if pending_high.is_some() {
        out.push('\u{fffd}');
    }
    out
}

pub fn load_structure_file(path: &Path, options: &ParseOptions) -> Result<Structure, ParseError> {
    let text = read_text_file(path).map_err(|e| {
        ParseError::new(if e.is_empty() {
            "could not read the file".to_string()
        } else {
            e
        })
    })?;
    if text.is_empty() {
        return Err(ParseError::new("the file is empty"));
    }

    let file_name_lower = path
        .file_name()
        .map(|n| lower_ascii(&n.to_string_lossy()))
        .unwrap_or_default();
    let extension_lower = path
        .extension()
        .map(|e| format!(".{}", lower_ascii(&e.to_string_lossy())))
        .unwrap_or_default();

    // Format selection (security audit IN-08 / PF-02): a known extension is
    // trusted first; otherwise the 64 KiB content sniff picks the parser. At
    // most one fallback parse is attempted (the sniffed format when it differs
    // from the primary), never a full retry through every reader.
    let extension_format = format_from_path(&file_name_lower, &extension_lower);
    let sniffed_format = sniff_format(&text);
    let primary = if extension_format != SourceFormat::Unknown {
        extension_format
    } else if sniffed_format != SourceFormat::Unknown {
        sniffed_format
    } else {
        SourceFormat::Cif
    };
    let fallback = if sniffed_format != SourceFormat::Unknown && sniffed_format != primary {
        Some(sniffed_format)
    } else {
        None
    };

    let mut parsed: Option<Structure> = None;
    let mut matched_format = SourceFormat::Unknown;
    let mut first_error: Option<ParseError> = None;
    for format in std::iter::once(primary).chain(fallback) {
        match parse_with_format(format, &text, options) {
            Ok(mut candidate) => {
                if candidate.format == SourceFormat::Unknown {
                    candidate.format = format;
                }
                parsed = Some(candidate);
                matched_format = format;
                break;
            }
            Err(attempt_error) => {
                if first_error.as_ref().map_or(true, |e| e.message.is_empty()) {
                    first_error = Some(attempt_error);
                }
            }
        }
    }
    let mut out = match parsed {
        Some(structure) => structure,
        None => {
            let mut err = first_error.unwrap_or_default();
            if err.message.is_empty() {
                err.message = "the file is not a recognised structure file".to_string();
            }
            return Err(err);
        }
    };
    if out.format == SourceFormat::Unknown {
        out.format = matched_format;
    }
    out.source_path = clamp_chars(&path.to_string_lossy(), 512);
    if out.title.is_empty() {
        out.title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format_label(out.format).to_string());
    }
    add_note(
        &mut out.note,
        &format!("loaded as {}.", format_label(out.format)),
    );

    // Parser-level bond table build, matching the C++ loader (no sidecar files
    // such as .clnet are ever loaded implicitly here).
    let report = rebuild_bond_table(&mut out, &BondingOptions::default());
    let _ = report;
    refresh_structure(&mut out);
    if out.truncated {
        add_warning(
            &mut out.warnings,
            "the structure was truncated while loading",
        );
    }
    clamp_structure_metadata(&mut out, false);
    Ok(out)
}

// =================================================================== writers

fn sanitize_cif_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'n');
    }
    out
}

/// Quotes a CIF text value with whichever quote character does not occur inside.
fn quote_cif_text(text: &str) -> String {
    let value = collapse_whitespace(text);
    if value.is_empty() {
        return "''".to_string();
    }
    let has_single = value.contains('\'');
    let has_double = value.contains('"');
    if !has_single {
        return format!("'{value}'");
    }
    if !has_double {
        return format!("\"{value}\"");
    }
    let cleaned: String = value
        .chars()
        .map(|c| if c == '\'' || c == '"' { ' ' } else { c })
        .collect();
    format!("'{cleaned}'")
}

fn sanitize_label(text: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '(' | ')') {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    while out.starts_with('_') {
        out.remove(0);
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        out = fallback.to_string();
    }
    if out.is_empty() || out.starts_with('_') {
        out = format!("X{out}");
    }
    out
}

fn sanitize_element_symbol(text: &str, z: i32) -> String {
    if (1..=118).contains(&z) {
        return get_element(z).symbol.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            out.push(c);
        }
        if out.len() == 2 {
            break;
        }
    }
    if out.is_empty() {
        out = "X".to_string();
    }
    let mut chars = out.chars();
    let first = chars.next().unwrap_or('X').to_ascii_uppercase();
    let rest: String = chars.as_str().to_ascii_lowercase();
    format!("{first}{rest}")
}

fn is_transportable_symmetry_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut commas = 0usize;
    for c in text.chars() {
        if c == ',' {
            commas += 1;
            continue;
        }
        if matches!(c, 'x' | 'X' | 'y' | 'Y' | 'z' | 'Z') {
            continue;
        }
        if c.is_ascii_digit() {
            continue;
        }
        if matches!(c, '+' | '-' | '/' | '.' | ' ') {
            continue;
        }
        return false;
    }
    commas == 2
}

fn symmetry_text_for_export(op: &SymOp) -> String {
    if is_transportable_symmetry_text(&op.text) {
        return collapse_whitespace(&op.text);
    }
    format_symmetry_text(&op.r, &op.t)
}

/// Writes the asymmetric unit plus symmetry operations as a CIF data block.
pub fn save_structure_to_cif(structure: &Structure, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    let has_sites = !structure.sites.is_empty();
    let has_atoms = !structure.atoms.is_empty();
    if !has_sites && !has_atoms {
        return Err("the structure contains no atoms".to_string());
    }

    let real_cell = structure.cell.valid;
    let mut text = String::new();
    let mut name = sanitize_cif_name(&structure.block_name);
    if name.is_empty() {
        name = sanitize_cif_name(&structure.title);
    }
    if name.is_empty() {
        name = "crystal_mini".to_string();
    }
    text.push_str(&format!("data_{name}\n"));
    text.push_str("# written by crystal for mini 1.0.0\n");
    text.push_str(&format!(
        "_chemical_name_common {}\n",
        quote_cif_text(if structure.title.is_empty() {
            "crystal for mini structure"
        } else {
            &structure.title
        })
    ));
    let mut formula = structure.formula.clone();
    if formula.is_empty() {
        formula = structure.cell_contents.clone();
    }
    if !formula.is_empty() {
        text.push_str(&format!(
            "_chemical_formula_sum {}\n",
            quote_cif_text(&formula)
        ));
    }
    if real_cell {
        if has_sites {
            if !structure.space_group_name.is_empty() {
                text.push_str(&format!(
                    "_symmetry_space_group_name_H-M {}\n",
                    quote_cif_text(&structure.space_group_name)
                ));
            }
            if structure.space_group_number > 0 {
                text.push_str(&format!(
                    "_symmetry_Int_Tables_number {}\n",
                    structure.space_group_number
                ));
            }
            if !structure.hall_name.is_empty() {
                text.push_str(&format!(
                    "_symmetry_space_group_name_Hall {}\n",
                    quote_cif_text(&structure.hall_name)
                ));
            }
        } else {
            text.push_str("_symmetry_space_group_name_H-M 'P 1'\n");
            text.push_str("_symmetry_Int_Tables_number 1\n");
        }
        text.push_str(&format!(
            "_cell_length_a {}\n",
            format_fixed6(structure.cell.a)
        ));
        text.push_str(&format!(
            "_cell_length_b {}\n",
            format_fixed6(structure.cell.b)
        ));
        text.push_str(&format!(
            "_cell_length_c {}\n",
            format_fixed6(structure.cell.c)
        ));
        text.push_str(&format!(
            "_cell_angle_alpha {}\n",
            format_fixed6(structure.cell.alpha)
        ));
        text.push_str(&format!(
            "_cell_angle_beta {}\n",
            format_fixed6(structure.cell.beta)
        ));
        text.push_str(&format!(
            "_cell_angle_gamma {}\n",
            format_fixed6(structure.cell.gamma)
        ));
        text.push_str(&format!(
            "_cell_volume {}\n",
            format_fixed6(if structure.cell.volume > 0.0 {
                structure.cell.volume
            } else {
                1.0
            })
        ));

        // Symmetry operations: the asymmetric unit is only meaningful together
        // with them, so identity is written when the structure carries none.
        let mut operations: Vec<String> = Vec::new();
        if has_sites {
            for op in &structure.symmetry_ops {
                let op_text = symmetry_text_for_export(op);
                if !op_text.is_empty() {
                    operations.push(op_text);
                }
            }
        }
        if operations.is_empty() {
            operations.push("x,y,z".to_string());
        }
        text.push_str("loop_\n_symmetry_equiv_pos_as_xyz\n");
        for op in &operations {
            text.push_str(&quote_cif_text(op));
            text.push('\n');
        }
    }

    text.push_str(&cif_export_columns(real_cell));

    let mut used_labels: HashSet<String> = HashSet::new();
    let mut unique_label = |label: &str, fallback: &str| -> String {
        let base = sanitize_label(label, fallback);
        let mut candidate = base.clone();
        let mut suffix = 2usize;
        while !used_labels.insert(candidate.clone()) {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    };

    if has_sites {
        for (index0, site) in structure.sites.iter().enumerate() {
            let index = index0 + 1;
            let symbol = sanitize_element_symbol(&site.element, site.z);
            let frac = if real_cell {
                site.frac
            } else if site.has_cartesian {
                site.cart
            } else {
                site.frac
            };
            let label = unique_label(&site.label, &format!("{symbol}{index}"));
            text.push_str(&format!(
                "{} {} {} {} {} {} {}\n",
                label,
                symbol,
                format_fixed6(frac.x),
                format_fixed6(frac.y),
                format_fixed6(frac.z),
                format_fixed6(site.occupancy),
                format_fixed6(if site.has_uiso { site.uiso } else { 0.0 })
            ));
        }
    } else {
        for (index0, atom) in structure.atoms.iter().enumerate() {
            let index = index0 + 1;
            let symbol = sanitize_element_symbol("", atom.z);
            let mut frac = atom.frac;
            if real_cell && frac.length_sq() < 1e-18 && atom.cart.length_sq() > 1e-18 {
                frac = structure.cell.to_frac(atom.cart);
            } else if !real_cell {
                frac = atom.cart;
            }
            let label = unique_label(&format!("{symbol}{index}"), &symbol);
            text.push_str(&format!(
                "{} {} {} {} {} {} {}\n",
                label,
                symbol,
                format_fixed6(frac.x),
                format_fixed6(frac.y),
                format_fixed6(frac.z),
                format_fixed6(atom.occupancy as f64),
                format_fixed6(0.0)
            ));
        }
    }
    write_text_file(path, &text)
}

/// Writes every atom of the expanded cell in Cartesian coordinates.
pub fn save_structure_to_xyz(structure: &Structure, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    let use_atoms = !structure.atoms.is_empty();
    let count = if use_atoms {
        structure.atoms.len()
    } else {
        structure.sites.len()
    };
    if count == 0 {
        return Err("the structure contains no atoms".to_string());
    }

    let mut text = String::new();
    text.push_str(&format!("{count}\n"));
    let title = if structure.title.is_empty() {
        "crystal for mini structure".to_string()
    } else {
        collapse_whitespace(&structure.title)
    };
    text.push_str(&title);
    text.push('\n');

    if use_atoms {
        for atom in &structure.atoms {
            let symbol = sanitize_element_symbol("", atom.z);
            let mut cart = atom.cart;
            if cart.length_sq() < 1e-18 && atom.frac.length_sq() > 1e-18 {
                cart = if structure.cell.valid {
                    structure.cell.to_cart(atom.frac)
                } else {
                    atom.frac
                };
            }
            text.push_str(&format!(
                "{} {} {} {}\n",
                symbol,
                format_fixed6(cart.x),
                format_fixed6(cart.y),
                format_fixed6(cart.z)
            ));
        }
    } else {
        for site in &structure.sites {
            let symbol = sanitize_element_symbol(&site.element, site.z);
            let mut cart = site.cart;
            if cart.length_sq() < 1e-18 && structure.cell.valid && site.frac.length_sq() > 1e-18 {
                cart = structure.cell.to_cart(site.frac);
            }
            text.push_str(&format!(
                "{} {} {} {}\n",
                symbol,
                format_fixed6(cart.x),
                format_fixed6(cart.y),
                format_fixed6(cart.z)
            ));
        }
    }
    write_text_file(path, &text)
}

/// Writes a VASP 5 POSCAR in the standard right-handed Cartesian frame.
pub fn save_structure_to_poscar(structure: &Structure, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    if structure.atoms.is_empty() {
        return Err("the structure contains no atoms".to_string());
    }
    let mut cell = structure.cell;
    if !cell.valid {
        let box_size = (structure.bound_radius * 2.5).max(10.0);
        cell.set_orthogonal(box_size, box_size, box_size);
    }

    // Export in standard right-handed VASP Cartesian frame:
    // a along +X, b in XY plane, c completing right-handed frame with +Z.
    let ca = (cell.alpha * DEG_TO_RAD).cos();
    let cb = (cell.beta * DEG_TO_RAD).cos();
    let cg = (cell.gamma * DEG_TO_RAD).cos();
    let sg = (cell.gamma * DEG_TO_RAD).sin().max(1e-9);
    let va = DVec3::new(cell.a, 0.0, 0.0);
    let vb = DVec3::new(cell.b * cg, cell.b * sg, 0.0);
    let cx = cell.c * cb;
    let cy = cell.c * (ca - cb * cg) / sg;
    let cz = (cell.c * cell.c - cx * cx - cy * cy).max(0.0).sqrt();
    let vc = DVec3::new(cx, cy, cz);

    // Group atoms by element in appearance order.
    let mut species_order: Vec<i32> = Vec::new();
    for &z in &structure.element_order {
        if z > 0 {
            species_order.push(z);
        }
    }
    if species_order.is_empty() {
        for atom in &structure.atoms {
            if atom.z > 0 && !species_order.contains(&atom.z) {
                species_order.push(atom.z);
            }
        }
    }

    let mut symbols: Vec<String> = Vec::new();
    let mut grouped_fracs: Vec<Vec<DVec3>> = Vec::new();
    for &z in &species_order {
        let mut fracs: Vec<DVec3> = Vec::new();
        for atom in &structure.atoms {
            if atom.z != z {
                continue;
            }
            let mut f = if structure.cell.valid {
                atom.frac
            } else {
                cell.to_frac(atom.cart + cell.center())
            };
            f.x -= f.x.floor();
            f.y -= f.y.floor();
            f.z -= f.z.floor();
            fracs.push(f);
        }
        if !fracs.is_empty() {
            symbols.push(get_element(z).symbol.to_string());
            grouped_fracs.push(fracs);
        }
    }
    if symbols.is_empty() {
        return Err("no valid elements to export".to_string());
    }

    let mut text = String::new();
    text.push_str(if structure.title.is_empty() {
        "crystal for mini POSCAR"
    } else {
        &structure.title
    });
    text.push('\n');
    text.push_str("   1.0000000000\n");
    text.push_str(&format!(
        "{}{}{}\n",
        poscar_float(va.x),
        poscar_float(va.y),
        poscar_float(va.z)
    ));
    text.push_str(&format!(
        "{}{}{}\n",
        poscar_float(vb.x),
        poscar_float(vb.y),
        poscar_float(vb.z)
    ));
    text.push_str(&format!(
        "{}{}{}\n",
        poscar_float(vc.x),
        poscar_float(vc.y),
        poscar_float(vc.z)
    ));
    for symbol in &symbols {
        text.push_str("  ");
        text.push_str(symbol);
    }
    text.push('\n');
    for group in &grouped_fracs {
        text.push_str(&format!("  {}", group.len()));
    }
    text.push_str("\nDirect\n");
    for group in &grouped_fracs {
        for f in group {
            text.push_str(&format!(
                "{}{}{}\n",
                poscar_float(f.x),
                poscar_float(f.y),
                poscar_float(f.z)
            ));
        }
    }
    write_text_file(path, &text)
}

/// Writes the expanded cell as PDB HETATM records (CRYST1 for periodic cells).
pub fn save_structure_to_pdb(structure: &Structure, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("the file path is empty".to_string());
    }
    if structure.atoms.is_empty() {
        return Err("the structure contains no atoms".to_string());
    }

    let mut text = String::new();
    text.push_str(&format!(
        "TITLE     {}\n",
        if structure.title.is_empty() {
            "crystal for mini structure"
        } else {
            &structure.title
        }
    ));

    let periodic = structure.cell.valid && structure.periodic;
    let mut pdb_to_cart = DMat3::identity();
    if periodic {
        let c = &structure.cell;
        let sg_full = if structure.space_group_name.is_empty() {
            "P 1".to_string()
        } else {
            structure.space_group_name.clone()
        };
        let sg: String = sg_full.chars().take(11).collect();
        text.push_str(&format!(
            "CRYST1{:9.3}{:9.3}{:9.3}{:7.2}{:7.2}{:7.2} {:<11}{:4}\n",
            c.a, c.b, c.c, c.alpha, c.beta, c.gamma, sg, 1
        ));
        let cos_a = (c.alpha * DEG_TO_RAD).cos();
        let cos_b = (c.beta * DEG_TO_RAD).cos();
        let cos_g = (c.gamma * DEG_TO_RAD).cos();
        let sin_g = (c.gamma * DEG_TO_RAD).sin().max(1e-9);
        let pa = DVec3::new(c.a, 0.0, 0.0);
        let pb = DVec3::new(c.b * cos_g, c.b * sin_g, 0.0);
        let pcx = c.c * cos_b;
        let pcy = c.c * (cos_a - cos_b * cos_g) / sin_g;
        let pcz = (c.c * c.c - pcx * pcx - pcy * pcy).max(0.0).sqrt();
        pdb_to_cart = DMat3::from_columns(pa, pb, DVec3::new(pcx, pcy, pcz));
    }

    let mut serial = 1i32;
    for atom in &structure.atoms {
        let sym = get_element(atom.z).symbol;
        let pos = if periodic {
            pdb_to_cart * atom.frac
        } else {
            atom.cart
        };
        let name = if sym.len() == 1 {
            format!(" {sym}")
        } else {
            sym.to_string()
        };
        text.push_str(&format!(
            "HETATM{:5} {:<4} CRY A   1    {:8.3}{:8.3}{:8.3}{:6.2}{:6.2}          {:>2}  \n",
            serial % 100000,
            name,
            pos.x,
            pos.y,
            pos.z,
            atom.occupancy as f64,
            0.0,
            sym
        ));
        serial += 1;
    }
    text.push_str("END\n");
    write_text_file(path, &text)
}

// =================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(extension: &str) -> std::path::PathBuf {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "crystal_core_parser_test_{}_{}.{}",
            std::process::id(),
            n,
            extension
        ))
    }

    const HALITE_SITES: &str = r#"loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
_atom_site_occupancy
Na1 Na 0 0 0 1
Cl1 Cl 0.5 0 0 1
"#;

    const HALITE_HEADER: &str = r#"data_test
_cell_length_a 5.640(2)
_cell_length_b 5.640(2)
_cell_length_c 5.640(2)
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
"#;

    #[test]
    fn resolves_element_tokens_like_the_reference() {
        let cases: &[(&str, i32, &str)] = &[
            ("Carbon", 6, "C"),
            ("Iron", 26, "Fe"),
            ("Nitrogen", 7, "N"),
            ("Deuterium", 1, "H"),
            ("Tritium", 1, "H"),
            ("D", 1, "H"),
            ("T", 1, "H"),
            ("D1", 1, "H"),
            ("T2", 1, "H"),
            ("Fe3+", 26, "Fe"),
            ("Si1", 14, "Si"),
            ("OW1", 8, "O"),
            // Two-letter symbols win over one-letter mining, so "HO1" resolves
            // to holmium exactly like the C++ reference resolver.
            ("HO1", 67, "Ho"),
            ("26", 26, "Fe"),
            ("1", 1, "H"),
            ("'O'", 8, "O"),
            ("O2-", 8, "O"),
            ("Cl", 17, "Cl"),
            ("CA", 20, "Ca"),
        ];
        for &(raw, z, sym) in cases {
            let (rz, rs) = resolve_element_token(raw);
            assert_eq!((rz, rs.as_str()), (z, sym), "token {raw}");
        }
        for raw in [
            "Dummy", "UNK", "unknown", "X", "XX", ".", "?", "", "0", "119", "zzz", "q",
        ] {
            let (z, sym) = resolve_element_token(raw);
            assert_eq!(z, 0, "token {raw} should be unresolved");
            assert!(sym.is_empty() || sym == "X");
        }
    }

    #[test]
    fn cif_expands_space_group_from_symbol_number_and_hall() {
        let symbol_cif =
            format!("{HALITE_HEADER}_symmetry_space_group_name_H-M 'F m -3 m'\n{HALITE_SITES}");
        let mut s = parse_cif_text(&symbol_cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.space_group_number, 225);
        assert_eq!(s.symmetry_ops.len(), 192);
        assert_eq!(s.space_group_name, "F m -3 m");
        // cell_contents is computed by refresh_structure (the loader does this).
        refresh_structure(&mut s);
        assert_eq!(s.cell_contents, "Na₄Cl₄");

        let number_cif = format!("{HALITE_HEADER}_symmetry_Int_Tables_number 225\n{HALITE_SITES}");
        let s = parse_cif_text(&number_cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.space_group_number, 225);
        assert_eq!(s.space_group_name, "#225");

        let hall_cif = format!("{HALITE_HEADER}_space_group_name_Hall '-F 4 2 3'\n{HALITE_SITES}");
        let s = parse_cif_text(&hall_cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.space_group_number, 225);
    }

    #[test]
    fn cif_rutile_diamond_and_origin_choices() {
        let rutile = r#"data_rutile
_cell_length_a 4.5941
_cell_length_b 4.5941
_cell_length_c 2.9589
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_space_group_IT_number 136
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Ti1 Ti 0 0 0
O1 O 0.3053(12) 0.3053(12) 0
"#;
        let s = parse_cif_text(rutile, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 6);
        assert!(s.cell.a > 4.59 && s.cell.a < 4.60);

        let diamond_number = format!(
            "{HALITE_HEADER}_symmetry_Int_Tables_number 227\nloop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 C 0 0 0\n"
        );
        let s = parse_cif_text(&diamond_number, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8, "origin choice 1 detected from 8a");

        let diamond_choice2 = format!(
            "{HALITE_HEADER}_symmetry_space_group_name_H-M 'F d -3 m :2'\nloop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 C 0.125 0.125 0.125\n"
        );
        let s = parse_cif_text(&diamond_choice2, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.space_group_name, "F d -3 m :2");

        // Identity-only symmetry loop must not suppress the space group.
        let identity_only = format!(
            "{HALITE_HEADER}_symmetry_Int_Tables_number 225\nloop_\n_symmetry_equiv_pos_as_xyz\n'x,y,z'\n{HALITE_SITES}"
        );
        let s = parse_cif_text(&identity_only, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert!(s.warnings.contains("identity operation"));

        // Unknown symbol stays in P1 with the supplied sites.
        let unknown =
            format!("{HALITE_HEADER}_symmetry_space_group_name_H-M 'X y z'\n{HALITE_SITES}");
        let s = parse_cif_text(&unknown, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 2);
        assert_eq!(s.space_group_number, 0);

        // Multi data block: the block with a cell and atom sites wins.
        let multi = r#"data_empty
_cell_length_a 99
data_full
_cell_length_a 5.640
_cell_length_b 5.640
_cell_length_c 5.640
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_symmetry_Int_Tables_number 225
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Na1 Na 0 0 0
Cl1 Cl 0.5 0 0
"#;
        let s = parse_cif_text(multi, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.block_name, "data_full"[5..].to_string());
    }

    #[test]
    fn cif_merges_coincident_partial_occupancy_sites() {
        let cif = r#"data_disorder
_cell_length_a 5
_cell_length_b 5
_cell_length_c 5
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
_atom_site_occupancy
Mg1 Mg 0 0 0 0.68
Al1 Al 0 0 0 0.32
O1 O 0.5 0.5 0.5 1
"#;
        let s = parse_cif_text(cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.sites.len(), 2);
        assert_eq!(s.atoms.len(), 2);
        assert_eq!(s.atoms[0].z, 12);
        assert!(s.note.contains("coincident partial-occupancy"));
    }

    #[test]
    fn cif_handles_quirky_lexing() {
        // Semicolon text field, comments, quoted values spanning lines, split
        // symmetry triplets, row indices and CIF2 uncertainties.
        let cif = r#"# leading comment
data_quirk
_chemical_name_common
;
  A quirky
  structure
;
_cell_length_a 5.0(1)
_cell_length_b 5.0
_cell_length_c 5.0
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_symmetry_space_group_name_H-M 'P 1'
loop_
_symmetry_equiv_pos_as_xyz
1 x, y, z
2 -x,-y,-z
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
_atom_site_occupancy
C1 C 0.1 0.2 0.3 1.0
O1 O .4 .5 .6 0.5(2)
"#;
        let s = parse_cif_text(cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.title, "A quirky structure");
        assert_eq!(s.symmetry_ops.len(), 2);
        assert_eq!(s.atoms.len(), 4);
        assert_eq!(s.sites.len(), 2);
        let o = &s.sites[1];
        assert!((o.occupancy - 0.5).abs() < 1e-12);
        assert!((o.frac.x - 0.4).abs() < 1e-12);
    }

    #[test]
    fn cif_cartesian_block_and_errors() {
        let cif = r#"data_acetate
_cell_length_a 12
_cell_length_b 12
_cell_length_c 12
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_Cartn_x
_atom_site_Cartn_y
_atom_site_Cartn_z
C1 C  3.48 5.00 5.00
C2 C  5.00 5.00 5.00
O1 O  5.62 6.09 5.00
"#;
        let s = parse_cif_text(cif, &ParseOptions::default()).unwrap();
        assert_eq!(s.sites.len(), 3);
        assert!(s.sites[0].has_cartesian);
        assert_eq!(s.periodic, true);

        assert!(parse_cif_text("", &ParseOptions::default()).is_err());
        assert!(parse_cif_text("# just a comment\n", &ParseOptions::default()).is_err());
        assert!(parse_cif_text("data_x\n_cell_length_a 5\n", &ParseOptions::default()).is_err());
        let no_cell = r#"data_molecule
loop_
_atom_site_label
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
O1 0 0 0
H1 1 0 0
"#;
        let s = parse_cif_text(no_cell, &ParseOptions::default()).unwrap();
        assert!(!s.periodic);
        assert_eq!(s.atoms.len(), 2);
        assert!(s.note.contains("1 Å box"));
    }

    #[test]
    fn cif_respects_site_limits_and_filters() {
        let mut options = ParseOptions::default();
        options.max_sites = 2;
        let s = parse_cif_text(
            r#"data_many
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
C1 C 0 0 0
C2 C 0.1 0 0
C3 C 0.2 0 0
C4 C 0.3 0 0
"#,
            &options,
        )
        .unwrap();
        assert!(s.truncated);
        assert_eq!(s.sites.len(), 2);

        let mut no_h = ParseOptions::default();
        no_h.keep_hydrogen = false;
        let s = parse_cif_text(
            r#"data_water
loop_
_atom_site_label
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
O1 0 0 0
H1 0.1 0 0
H2 -0.1 0 0
"#,
            &no_h,
        )
        .unwrap();
        assert_eq!(s.sites.len(), 1);
        assert_eq!(s.atoms.len(), 1);
    }

    #[test]
    fn xyz_reads_plain_and_extended_files() {
        let text = "3\nwater (H2O)\nO    0.000000    0.000000    0.000000\nH    0.757000    0.586000    0.000000\nH   -0.757000    0.586000    0.000000\n";
        let s = parse_xyz_text(text, &ParseOptions::default()).unwrap();
        assert_eq!(s.format, SourceFormat::Xyz);
        assert_eq!(s.atoms.len(), 3);
        assert_eq!(s.sites.len(), 3);
        assert_eq!(s.sites[0].z, 8);
        assert_eq!(s.title, "water (H2O)");
        assert!(!s.periodic);

        let extended = "2\nmy cell Lattice=\"5.0 0 0 0 5.0 0 0 0 5.0\" Properties=species:S:1:pos:R:3\nNa 0 0 0\nCl 0.5 0.5 0.5\n";
        let s = parse_xyz_text(extended, &ParseOptions::default()).unwrap();
        assert!(s.periodic);
        assert!((s.cell.a - 5.0).abs() < 1e-9);
        assert_eq!(s.title, "my cell");
        assert_eq!(s.atoms.len(), 2);
        assert_eq!(s.symmetry_ops.len(), 0);

        let bad_lattice = "1\nno lattice here Lattice=\"1 2 3\"\nC 1 2 3\n";
        let s = parse_xyz_text(bad_lattice, &ParseOptions::default()).unwrap();
        assert!(!s.periodic);
        assert!(s.note.contains("Lattice="));

        // Comment / blank-line tolerance and trailing words on the count line.
        let weird = "\n\n2 atoms\n# comment\nC 1 2 3 # trailing\n\nO 0 0 0\n";
        let s = parse_xyz_text(weird, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 2);

        assert!(parse_xyz_text("", &ParseOptions::default()).is_err());
        assert!(parse_xyz_text("2\ntitle\nC 1 2\n", &ParseOptions::default()).is_err());
        assert!(parse_xyz_text("2\ntitle\nC 1 2 3\nO 1 2 x\n", &ParseOptions::default()).is_err());
        assert!(parse_xyz_text("3\ntitle\nC 1 2 3\n", &ParseOptions::default()).is_err());
        assert!(parse_xyz_text("0\ntitle\n", &ParseOptions::default()).is_err());
    }

    #[test]
    fn vesta_reads_uppercase_struc_and_symops() {
        let vesta = r#"#VESTA_FORMAT_VERSION 3.5.4
TITLE
DIAMOND CARBON
CELLP
3.567 3.567 3.567 90 90 90
0 0 0 0 0 0
STRUC
C 0.0 0.0 0.0
0 0 0 0 0 0 0
"#;
        let s = parse_vesta_text(vesta, &ParseOptions::default()).unwrap();
        assert_eq!(s.sites.len(), 1);
        assert_eq!(s.sites[0].z, 6);
        assert_eq!(s.atoms.len(), 1);
        assert_eq!(s.title, "DIAMOND CARBON");
        assert!(s.periodic);

        let nacl = r#"#VESTA_FORMAT_VERSION 3.5.4

CRYSTAL

TITLE
Rock salt (NaCl)

CELLP
  5.640200   5.640200   5.640200  90.000000  90.000000  90.000000
  0.000000   0.000000   0.000000   0.000000   0.000000   0.000000

GROUP
225 1 F m -3 m

SYMOP
  0.000000  0.000000  0.000000  1  0  0   0  1  0   0  0  1   1
  0.000000  0.500000  0.500000  1  0  0   0  1  0   0  0  1   1
  0.500000  0.000000  0.500000  1  0  0   0  1  0   0  0  1   1
  0.500000  0.500000  0.000000  1  0  0   0  1  0   0  0  1   1

STRUC
  1 Na Na1 1.0000  0.000000  0.000000  0.000000  4a  1
                            0.000000  0.000000  0.000000  0.00
  2 Cl Cl1 1.0000  0.500000  0.000000  0.000000  4b  1
                            0.000000  0.000000  0.000000  0.00
  0 0 0 0 0 0 0
"#;
        let s = parse_vesta_text(nacl, &ParseOptions::default()).unwrap();
        assert_eq!(s.sites.len(), 2);
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.symmetry_ops.len(), 4);
        assert_eq!(s.space_group_number, 225);
        assert_eq!(s.space_group_name, "F m -3 m");
        assert_eq!(s.title, "Rock salt (NaCl)");

        // GROUP fallback without SYMOP rows.
        let group_only = "#VESTA_FORMAT_VERSION 3.5.4\nCELLP\n5.64 5.64 5.64 90 90 90\nGROUP\n225 1 F m -3 m\nSTRUC\n1 Na Na1 1.0 0 0 0 4a 1\n1 Cl Cl1 1.0 0.5 0.5 0.5 4b 1\n0 0 0 0 0 0 0\n";
        let s = parse_vesta_text(group_only, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 8);
        assert_eq!(s.symmetry_ops.len(), 192);

        // Degenerate SYMOP row is ignored with a warning.
        let degenerate = "#VESTA_FORMAT_VERSION 3.5.4\nCELLP\n5 5 5 90 90 90\nSYMOP\n0 0 0 2 0 0 0 1 0 0 0 1 1\n0 0 0 1 0 0 0 1 0 0 0 1 1\nSTRUC\nC 0 0 0\n0 0 0 0 0 0 0\n";
        let s = parse_vesta_text(degenerate, &ParseOptions::default()).unwrap();
        assert_eq!(s.symmetry_ops.len(), 1);
        assert!(s.warnings.contains("degenerate SYMOP"));

        assert!(parse_vesta_text("", &ParseOptions::default()).is_err());
        assert!(parse_vesta_text("#VESTA_FORMAT_VERSION 3\n", &ParseOptions::default()).is_err());
        assert!(parse_vesta_text(
            "#VESTA\nCELLP\n5 5 5 90 90 90\nSTRUC\n0 0 0 0 0 0 0\n",
            &ParseOptions::default()
        )
        .is_err());
    }

    #[test]
    fn poscar_reads_direct_cartesian_and_negative_volume() {
        let poscar = "Silicon diamond conventional cell\n1.0\n  5.4309500000  0.0000000000  0.0000000000\n  0.0000000000  5.4309500000  0.0000000000\n  0.0000000000  0.0000000000  5.4309500000\n  Si\n  8\nDirect\n  0.0 0.0 0.0\n  0.0 0.5 0.5\n  0.5 0.0 0.5\n  0.5 0.5 0.0\n  0.25 0.25 0.25\n  0.25 0.75 0.75\n  0.75 0.25 0.75\n  0.75 0.75 0.25\n";
        let s = parse_poscar_text(poscar, &ParseOptions::default()).unwrap();
        assert_eq!(s.format, SourceFormat::Poscar);
        assert_eq!(s.atoms.len(), 8);
        assert!((s.cell.a - 5.43095).abs() < 1e-4);
        assert_eq!(s.space_group_name, "P 1");
        assert_eq!(s.space_group_number, 1);

        let cart_poscar = "NaCl Cartesian negative-volume test\n-179.406144\n 1.0 0.0 0.0\n 0.0 1.0 0.0\n 0.0 0.0 1.0\nNa Cl\n1 1\nSelective dynamics\nCartesian\n0.0 0.0 0.0 T T T\n0.5 0.5 0.5 T T T\n";
        let s = parse_poscar_text(cart_poscar, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 2);
        assert!((s.cell.volume - 179.406144).abs() < 1e-3);
        let positions: Vec<DVec3> = s.atoms.iter().map(|a| a.frac).collect();
        assert!((positions[0].x).abs() < 1e-6);
        assert!((positions[1].x - 0.5).abs() < 1e-6);

        // VASP 4: counts on line 6 and species from the comment line.
        let vasp4 = "Fe2 O3 hematite\n1.0\n5 0 0\n0 5 0\n0 0 5\n2 3\nDirect\n0 0 0\n0.5 0.5 0.5\n0.25 0.25 0.25\n0.75 0.75 0.75\n0.1 0.2 0.3\n";
        let s = parse_poscar_text(vasp4, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 5);
        assert_eq!(s.sites[0].z, 26);
        assert_eq!(s.sites[2].z, 8);

        assert!(parse_poscar_text("short\n", &ParseOptions::default()).is_err());
        assert!(parse_poscar_text(
            "t\n0\n1 0 0\n0 1 0\n0 0 1\nC\n1\nDirect\n0 0 0\n",
            &ParseOptions::default()
        )
        .is_err());
    }

    #[test]
    fn pdb_reads_molecules_and_periodic_crystals() {
        let benzene = r#"HEADER    MOLECULAR CRYSTAL EXAMPLE               13-DEC-26   BNZ1
TITLE     BENZENE MOLECULE (PDB EXAMPLE)
HETATM    1  C1  BNZ A   1       1.396   0.000   0.000  1.00 12.00           C
HETATM    2  C2  BNZ A   1       0.698   1.209   0.000  1.00 12.00           C
HETATM    3  H1  BNZ A   1       2.482   0.000   0.000  1.00 18.00           H
HETATM    4  H2  BNZ A   1       1.241   2.149   0.000  1.00 18.00           H
END
"#;
        let s = parse_pdb_text(benzene, &ParseOptions::default()).unwrap();
        assert_eq!(s.format, SourceFormat::Pdb);
        assert_eq!(s.atoms.len(), 4);
        assert!(!s.periodic);
        assert!(!s.cell.valid);
        // The first TITLE/HEADER piece wins, matching the C++ reader.
        assert!(
            s.title.starts_with("MOLECULAR CRYSTAL EXAMPLE"),
            "title={}",
            s.title
        );
        assert_eq!(s.sites[0].z, 6);
        assert!(s.sites[0].has_uiso);
        assert!(
            (s.sites[0].uiso - 12.0 / (8.0 * std::f64::consts::PI * std::f64::consts::PI)).abs()
                < 1e-9
        );

        // Atom-name element inference when columns 77-78 are blank.
        let inferred = "ATOM      1  CA  ALA A   1       1.000   2.000   3.000  1.00  0.00\nATOM      2  O   HOH A   2       4.000   5.000   6.000  1.00  0.00\n";
        let s = parse_pdb_text(inferred, &ParseOptions::default()).unwrap();
        assert_eq!(s.sites[0].z, 6); // CA is a carbon alpha, not calcium
        assert_eq!(s.sites[1].z, 8);

        // Periodic CRYST1 file.
        let periodic = "CRYST1   10.000   10.000   10.000  90.00  90.00  90.00 P 1           1\nATOM      1  Na  NA  A   1       0.000   0.000   0.000  1.00  0.00          Na\nATOM      2  Cl  CL  A   1       5.000   5.000   5.000  1.00  0.00          Cl\nEND\n";
        let s = parse_pdb_text(periodic, &ParseOptions::default()).unwrap();
        assert!(s.periodic);
        assert_eq!(s.atoms.len(), 2);
        assert!((s.cell.a - 10.0).abs() < 1e-9);
        assert!((s.sites[1].frac.x - 0.5).abs() < 1e-6);

        assert!(parse_pdb_text("HEADER only\n", &ParseOptions::default()).is_err());
    }

    #[test]
    fn round_trip_writers_and_loaders() {
        let source = parse_cif_text(
            &format!("{HALITE_HEADER}_symmetry_space_group_name_H-M 'F m -3 m'\n{HALITE_SITES}"),
            &ParseOptions::default(),
        )
        .unwrap();
        assert_eq!(source.atoms.len(), 8);

        // CIF round trip preserves the asymmetric unit and space group.
        let cif_path = temp_path("cif");
        save_structure_to_cif(&source, &cif_path).unwrap();
        let back = load_structure_file(&cif_path, &ParseOptions::default()).unwrap();
        assert_eq!(back.atoms.len(), source.atoms.len());
        assert_eq!(back.space_group_number, 225);
        assert_eq!(back.format, SourceFormat::Cif);
        assert_eq!(back.sites.len(), source.sites.len());
        let _ = std::fs::remove_file(&cif_path);

        // XYZ round trip carries the 8 expanded atoms.
        let xyz_path = temp_path("xyz");
        save_structure_to_xyz(&source, &xyz_path).unwrap();
        let back = load_structure_file(&xyz_path, &ParseOptions::default()).unwrap();
        assert_eq!(back.atoms.len(), source.atoms.len());
        assert_eq!(back.format, SourceFormat::Xyz);
        assert!(!back.periodic);
        let _ = std::fs::remove_file(&xyz_path);

        // POSCAR round trip.
        let poscar_path = temp_path("vasp");
        save_structure_to_poscar(&source, &poscar_path).unwrap();
        let back = load_structure_file(&poscar_path, &ParseOptions::default()).unwrap();
        assert_eq!(back.atoms.len(), 8);
        assert!((back.cell.a - 5.6401).abs() < 1e-3);
        assert_eq!(back.format, SourceFormat::Poscar);
        let _ = std::fs::remove_file(&poscar_path);

        // PDB round trip keeps periodicity and atom count.
        let pdb_path = temp_path("pdb");
        save_structure_to_pdb(&source, &pdb_path).unwrap();
        let back = load_structure_file(&pdb_path, &ParseOptions::default()).unwrap();
        assert!(back.periodic);
        assert_eq!(back.atoms.len(), 8);
        assert!((back.cell.a - 5.6401).abs() < 1e-2);
        let _ = std::fs::remove_file(&pdb_path);
    }

    #[test]
    fn non_periodic_cif_round_trip_stays_non_periodic() {
        let mut mol = Structure::default();
        mol.title = "water_molecule".to_string();
        mol.periodic = false;
        let mut o = AtomSite::new();
        o.label = "O1".to_string();
        o.element = "O".to_string();
        o.z = 8;
        o.cart = DVec3::new(0.0, 0.0, 0.0);
        o.has_cartesian = true;
        let mut h1 = AtomSite::new();
        h1.label = "H1".to_string();
        h1.element = "H".to_string();
        h1.z = 1;
        h1.cart = DVec3::new(0.9572, 0.0, 0.0);
        h1.has_cartesian = true;
        let mut h2 = AtomSite::new();
        h2.label = "H2".to_string();
        h2.element = "H".to_string();
        h2.z = 1;
        h2.cart = DVec3::new(-0.24, 0.927, 0.0);
        h2.has_cartesian = true;
        mol.sites = vec![o, h1, h2];
        expand_structure_symmetry(&mut mol, 1e-3);
        refresh_structure(&mut mol);

        let tmp = temp_path("cif");
        save_structure_to_cif(&mol, &tmp).unwrap();
        let loaded = load_structure_file(&tmp, &ParseOptions::default()).unwrap();
        assert!(!loaded.periodic);
        assert!(!loaded.cell.valid);
        assert_eq!(loaded.atoms.len(), 3);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn writers_reject_empty_structures_and_bad_paths() {
        let empty = Structure::default();
        let p = temp_path("cif");
        assert!(save_structure_to_cif(&empty, &p).is_err());
        assert!(save_structure_to_xyz(&empty, &p).is_err());
        assert!(save_structure_to_poscar(&empty, &p).is_err());
        assert!(save_structure_to_pdb(&empty, &p).is_err());
        assert!(save_structure_to_cif(&empty, Path::new("")).is_err());
        assert!(read_text_file(Path::new("")).is_err());
        assert!(read_text_file(Path::new("definitely/not/a/real/path.cif")).is_err());

        let source = parse_cif_text(
            &format!("{HALITE_HEADER}_symmetry_space_group_name_H-M 'F m -3 m'\n{HALITE_SITES}"),
            &ParseOptions::default(),
        )
        .unwrap();
        // A directory can never be opened for writing.
        assert!(save_structure_to_cif(&source, &std::env::temp_dir()).is_err());
        assert!(load_structure_file(
            Path::new("definitely/not/a/real/path.cif"),
            &ParseOptions::default()
        )
        .is_err());
    }

    #[test]
    fn parser_writer_is_atomic_and_cleans_up() {
        let dir = temp_path("atomicdir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let list_names = |dir: &Path| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        };
        let source = parse_cif_text(
            &format!("{HALITE_HEADER}_symmetry_space_group_name_H-M 'F m -3 m'\n{HALITE_SITES}"),
            &ParseOptions::default(),
        )
        .unwrap();

        // 1. First export creates the destination and leaves no temp file behind.
        let path = dir.join("structure.cif");
        save_structure_to_cif(&source, &path).expect("first export");
        let first = std::fs::read(&path).expect("read first");
        assert!(String::from_utf8_lossy(&first).contains("data_test"));
        assert_eq!(list_names(&dir), vec!["structure.cif".to_string()]);

        // 2. Overwriting an existing destination replaces it atomically, updates
        //    the content and leaves no temp file behind.
        let mut changed = source.clone();
        changed.title = "replaced title".to_string();
        save_structure_to_cif(&changed, &path).expect("overwrite export");
        let second = std::fs::read(&path).expect("read second");
        assert_ne!(first, second);
        assert!(String::from_utf8_lossy(&second).contains("replaced title"));
        assert_eq!(list_names(&dir), vec!["structure.cif".to_string()]);
        let reloaded =
            load_structure_file(&path, &ParseOptions::default()).expect("reload overwritten");
        assert_eq!(reloaded.title, "replaced title");
        assert_eq!(reloaded.space_group_number, 225);
        assert_eq!(reloaded.atoms.len(), 8);

        // The other three writers share the same atomic helper and leak no temp
        // files when created and overwritten.
        let xyz = dir.join("structure.xyz");
        let poscar = dir.join("structure.vasp");
        let pdb = dir.join("structure.pdb");
        save_structure_to_xyz(&source, &xyz).expect("write xyz");
        save_structure_to_poscar(&source, &poscar).expect("write poscar");
        save_structure_to_pdb(&source, &pdb).expect("write pdb");
        save_structure_to_xyz(&source, &xyz).expect("overwrite xyz");
        assert_eq!(
            load_structure_file(&xyz, &ParseOptions::default())
                .unwrap()
                .atoms
                .len(),
            8
        );
        assert_eq!(
            load_structure_file(&poscar, &ParseOptions::default())
                .unwrap()
                .atoms
                .len(),
            8
        );
        assert_eq!(
            load_structure_file(&pdb, &ParseOptions::default())
                .unwrap()
                .atoms
                .len(),
            8
        );
        assert!(list_names(&dir).iter().all(|n| !n.contains(".tmp-")));

        // 3. Failure: destination is an existing directory -> rename fails, the
        //    directory is untouched and the temp file is removed.
        let target_dir = dir.join("target-dir");
        std::fs::create_dir_all(&target_dir).expect("target dir");
        assert!(save_structure_to_cif(&source, &target_dir).is_err());
        assert!(target_dir.is_dir());
        assert_eq!(list_names(&target_dir), Vec::<String>::new());
        assert!(
            list_names(&dir).iter().all(|n| !n.contains(".tmp-")),
            "temp files leaked: {:?}",
            list_names(&dir)
        );

        // 4. Failure: parent directory does not exist -> open fails cleanly and
        //    nothing is created (the writer does not create parent directories).
        let missing = dir.join("missing").join("deeper").join("out.cif");
        let err = save_structure_to_cif(&source, &missing).unwrap_err();
        assert!(
            err.starts_with("could not write the file"),
            "unexpected error: {err}"
        );
        assert!(!missing.exists());
        assert!(!dir.join("missing").exists());

        // 5. Failure with an existing regular-file target: a read-only target
        //    cannot be replaced on Windows, so the old bytes must survive and
        //    the temp file must be removed. (POSIX rename would succeed, so the
        //    check is Windows-only.)
        #[cfg(windows)]
        {
            let readonly = dir.join("readonly.cif");
            std::fs::write(&readonly, b"previous content").expect("seed readonly target");
            let mut perms = std::fs::metadata(&readonly).expect("meta").permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(&readonly, perms).expect("set readonly");
            assert!(save_structure_to_cif(&source, &readonly).is_err());
            assert_eq!(
                std::fs::read(&readonly).expect("read readonly target"),
                b"previous content",
                "a failed export must not modify the existing target"
            );
            // Clearing the read-only bit is only done to delete the test file
            // on Windows (the lint fires for the POSIX world-writable meaning).
            #[allow(clippy::permissions_set_readonly_false)]
            {
                let mut perms = std::fs::metadata(&readonly).expect("meta").permissions();
                perms.set_readonly(false);
                std::fs::set_permissions(&readonly, perms).expect("clear readonly");
            }
            let _ = std::fs::remove_file(&readonly);
        }

        // The successfully overwritten destination is byte-identical after all
        // failed attempts, and no temp files are left anywhere in the folder.
        assert_eq!(std::fs::read(&path).expect("read final"), second);
        let names = list_names(&dir);
        assert!(
            names.iter().all(|n| !n.contains(".tmp-")),
            "temp files leaked: {names:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parser_temp_path_names_are_unique_and_same_directory() {
        let target = Path::new("some/dir/report.cif");
        let a = parser_temp_path_for(target, 1, 42);
        let b = parser_temp_path_for(target, 2, 42);
        assert_ne!(a, b);
        assert_eq!(a.parent(), target.parent());
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(".report.cif.tmp-"), "name={name}");
        assert!(
            name.contains(&format!("-{}-", std::process::id())),
            "name={name}"
        );
        assert!(name.ends_with("-42-1"), "name={name}");
        // A bare file name resolves the temp file in the current directory.
        let bare = parser_temp_path_for(Path::new("out.xyz"), 7, 9);
        assert_eq!(bare.parent(), Some(Path::new(".")));
        assert!(bare
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".out.xyz.tmp-"));
    }

    #[test]
    fn sniffing_and_extension_dispatch_work() {
        assert_eq!(
            sniff_format("#VESTA_FORMAT_VERSION 3\n"),
            SourceFormat::Vesta
        );
        assert_eq!(sniff_format("CELLP\n5 5 5 90 90 90\n"), SourceFormat::Vesta);
        assert_eq!(sniff_format("3\ntitle\nO 0 0 0\n"), SourceFormat::Xyz);
        assert_eq!(
            sniff_format("data_x\n_cell_length_a 5\n"),
            SourceFormat::Cif
        );
        assert_eq!(
            sniff_format("HEADER x\nATOM      1  C   A\n"),
            SourceFormat::Pdb
        );
        assert_eq!(
            sniff_format("t\n1\n1 0 0\n0 1 0\n0 0 1\nC\n1\nDirect\n0 0 0\n"),
            SourceFormat::Poscar
        );
        assert_eq!(sniff_format("random text\n"), SourceFormat::Unknown);
        assert_eq!(format_from_path("poscar", ""), SourceFormat::Poscar);
        assert_eq!(format_from_path("x.vesta", ".vesta"), SourceFormat::Vesta);
        assert_eq!(format_from_path("x.ent", ".ent"), SourceFormat::Pdb);
        assert_eq!(format_from_path("x.txt", ".txt"), SourceFormat::Unknown);
    }

    #[test]
    fn arbitrary_text_never_panics() {
        let samples: &[&str] = &[
            "",
            "\0\0\0",
            "\u{feff}data_x\n",
            "loop_\n_atom_site_label\n_atom_site_fract_x\n",
            "data_x\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nA 'unterminated\n",
            "data_x\n_chemical_name_common\n;unterminated text field\n",
            "data_x\n_symmetry_equiv_pos_as_xyz 'x,y,z\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC 0 0 0\n",
            "2\ncell Lattice=\"1 2 3 4 5 6 7 8 9\nC 0 0 0\nC 1 1 1\n",
            "-1\nNaN\n",
            "POSCAR\n1\n0 0 0\n0 0 0\n0 0 0\nX\n1\nDirect\n0 0 0\n",
            "CELLP\n1e999 1 1 90 90 90\n",
            "\u{2013}\u{2212}x,\u{ff0c}y,z\n",
            "HETATM    1  C1  A A   1     NaN     inf    1.0\n",
            "data_x\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nX 1e999 0 0\n",
            &"\u{1f600}".repeat(64),
            &"loop_\n".repeat(1000),
            &"(".repeat(500),
        ];
        for sample in samples {
            let options = ParseOptions::default();
            let _ = parse_cif_text(sample, &options);
            let _ = parse_xyz_text(sample, &options);
            let _ = parse_vesta_text(sample, &options);
            let _ = parse_poscar_text(sample, &options);
            let _ = parse_pdb_text(sample, &options);
        }
    }

    #[test]
    fn loader_caps_and_utf16_decode() {
        let tmp = temp_path("xyz");
        // UTF-16 LE with BOM: "1\nmethane\nC 0 0 0\n"
        let text = "1\nmethane\nC 0 0 0\n";
        let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(&tmp, &bytes).unwrap();
        let loaded = load_structure_file(&tmp, &ParseOptions::default()).unwrap();
        assert_eq!(loaded.atoms.len(), 1);
        assert_eq!(loaded.title, "methane");
        let _ = std::fs::remove_file(&tmp);

        // Invalid UTF-8 bytes are decoded lossily without panicking.
        let tmp2 = temp_path("cif");
        let mut raw = b"data_x\n_cell_length_a 5\n_cell_length_".to_vec();
        raw.extend_from_slice(&[0xFF, 0xFE, 0x80, 0x80]);
        raw.extend_from_slice(b" 5\n");
        std::fs::write(&tmp2, &raw).unwrap();
        let result = load_structure_file(&tmp2, &ParseOptions::default());
        assert!(result.is_err() || result.is_ok());
        let _ = std::fs::remove_file(&tmp2);

        // UTF-16 BE with BOM loads the same way.
        let tmp3 = temp_path("xyz");
        let mut bytes: Vec<u8> = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        std::fs::write(&tmp3, &bytes).unwrap();
        let loaded = load_structure_file(&tmp3, &ParseOptions::default()).unwrap();
        assert_eq!(loaded.atoms.len(), 1);
        assert_eq!(loaded.title, "methane");
        let _ = std::fs::remove_file(&tmp3);
    }

    #[test]
    fn cif_symop_bomb_and_dedup_are_bounded() {
        // 3000 distinct operations: capped at MAX_SYMOPS with truncation flagged.
        let mut text = String::from(
            "data_ops\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\n_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\nloop_\n_symmetry_equiv_pos_as_xyz\n",
        );
        for index in 0..3000 {
            text.push_str(&format!("'x+{index}/3000,y,z'\n"));
        }
        text.push_str("loop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nNa1 Na 0.1 0.2 0.3\n");
        let options = ParseOptions {
            max_sites: 20_000,
            ..ParseOptions::default()
        };
        let s = parse_cif_text(&text, &options).unwrap();
        assert_eq!(s.symmetry_ops.len(), MAX_SYMOPS);
        assert!(s.truncated);
        assert!(s.warnings.contains("symmetry operation list exceeds"));
        assert!(s.atoms.len() <= 20_000);

        // 2000 near-duplicate operations collapse to one quickly (hash dedup).
        let mut dup = String::from("data_dup\nloop_\n_symmetry_equiv_pos_as_xyz\n");
        for index in 0..2000 {
            dup.push_str(&format!("'x+0.000000{},y,z'\n", (index % 8) + 1));
        }
        dup.push_str("loop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 0.1 0.2 0.3\n");
        let start = std::time::Instant::now();
        let s = parse_cif_text(&dup, &ParseOptions::default()).unwrap();
        assert_eq!(s.symmetry_ops.len(), 1);
        assert!(s.symmetry_ops[0].is_identity());
        assert!(s.atoms.len() == 1);
        assert!(start.elapsed().as_secs() < 20);

        // 2000 distinct operations stay distinct (well under the cap).
        let mut distinct = String::from("data_distinct\nloop_\n_symmetry_equiv_pos_as_xyz\n");
        for index in 1..=2000 {
            distinct.push_str(&format!("'x+{index}/2000,y,z'\n"));
        }
        distinct.push_str("loop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 0.1 0.2 0.3\n");
        let s = parse_cif_text(&distinct, &ParseOptions::default()).unwrap();
        assert_eq!(s.symmetry_ops.len(), 2000);
        assert!(!s.truncated);
    }

    #[test]
    fn metadata_is_clamped_on_code_point_boundaries() {
        let long_title = "é".repeat(300);
        let long_formula = "F".repeat(300);
        let long_label = "L".repeat(200);
        let cif = format!(
            "data_{}\n_chemical_name_common '{long_title}'\n_chemical_formula_sum '{long_formula}'\n_cell_length_a 5\n_cell_length_b 5\n_cell_length_c 5\n_cell_angle_alpha 90\n_cell_angle_beta 90\n_cell_angle_gamma 90\nloop_\n_atom_site_label\n_atom_site_type_symbol\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\n{long_label} C 0 0 0\n",
            "B".repeat(200)
        );
        let s = parse_cif_text(&cif, &ParseOptions::default()).unwrap();
        assert!(s.title.chars().count() <= TITLE_MAX_CHARS);
        assert!(s.title.ends_with('\u{2026}'));
        assert!(s.formula.chars().count() <= FORMULA_MAX_CHARS);
        assert!(s.block_name.chars().count() <= BLOCK_MAX_CHARS);
        assert!(s.sites[0].label.chars().count() <= LABEL_MAX_CHARS);
        assert!(s.note.contains("long text fields were truncated"));
        assert!(s.note.chars().count() <= NOTE_MAX_CHARS);
        assert!(s.warnings.chars().count() <= WARNINGS_MAX_CHARS);

        // XYZ and POSCAR titles and labels are clamped as well.
        let xyz = format!("1\n{}\n{} 0 0 0\n", "x".repeat(1000), "E".repeat(200));
        let s = parse_xyz_text(&xyz, &ParseOptions::default()).unwrap();
        assert!(s.title.chars().count() <= TITLE_MAX_CHARS);
        assert!(s.sites[0].label.chars().count() <= LABEL_MAX_CHARS);
        let poscar = format!(
            "{}\n1\n5 0 0\n0 5 0\n0 0 5\nC\n1\nDirect\n0 0 0\n",
            "y".repeat(1000)
        );
        let s = parse_poscar_text(&poscar, &ParseOptions::default()).unwrap();
        assert!(s.title.chars().count() <= TITLE_MAX_CHARS);
        let vesta = format!(
            "#VESTA_FORMAT_VERSION 3.5.4\nTITLE\n{}\nCELLP\n5 5 5 90 90 90\nSTRUC\nC 0 0 0\n0 0 0 0 0 0 0\n",
            "z".repeat(1000)
        );
        let s = parse_vesta_text(&vesta, &ParseOptions::default()).unwrap();
        assert!(s.title.chars().count() <= TITLE_MAX_CHARS);
    }

    #[test]
    fn cif_token_loop_and_block_caps_are_enforced() {
        // Token length cap (64 KiB) with UTF-8 boundary handling.
        let big = format!(
            "data_x\n_chemical_name_common {}\n",
            "é".repeat((MAX_CIF_TOKEN_BYTES + 512) / 2)
        );
        let (tokens, stats) = tokenize_cif(&big);
        assert!(stats.truncated_tokens);
        assert!(!stats.dropped_tokens);
        assert!(tokens.iter().all(|t| t.text.len() <= MAX_CIF_TOKEN_BYTES));
        let _ = parse_cif_text(&big, &ParseOptions::default());

        // Token count cap.
        let many = "a ".repeat(MAX_CIF_TOKENS + 10);
        let start = std::time::Instant::now();
        let (tokens, stats) = tokenize_cif(&many);
        assert!(stats.dropped_tokens);
        assert_eq!(tokens.len(), MAX_CIF_TOKENS);
        assert!(start.elapsed().as_secs() < 30);

        // A loop with too many columns is dropped with a warning.
        let mut wide = String::from("data_wide\nloop_\n");
        for index in 0..(MAX_CIF_LOOP_HEADERS + 10) {
            wide.push_str(&format!("_col_{index}\n"));
        }
        wide.push_str("value\ndata_ok\n_cell_length_a 5\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 0 0 0\n");
        let s = parse_cif_text(&wide, &ParseOptions::default()).unwrap();
        assert!(s.warnings.contains("columns were ignored"));
        assert_eq!(s.block_name, "ok");
        assert_eq!(s.atoms.len(), 1);

        // Extra data blocks beyond the cap are ignored.
        let mut blocks = String::from(
            "data_first\n_cell_length_a 5\nloop_\n_atom_site_label\n_atom_site_fract_x\n_atom_site_fract_y\n_atom_site_fract_z\nC1 0 0 0\n",
        );
        for index in 0..(MAX_CIF_BLOCKS + 5) {
            blocks.push_str(&format!("data_b{index}\n_cell_length_a 5\n"));
        }
        let s = parse_cif_text(&blocks, &ParseOptions::default()).unwrap();
        assert!(s.warnings.contains("data blocks"));
        assert_eq!(s.atoms.len(), 1);
    }

    #[test]
    fn loader_tries_at_most_one_fallback_and_ignores_sidecars() {
        let dir = temp_path("loaderdir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // POSCAR content behind a misleading .cif extension: the extension
        // parser fails, then the single sniffed fallback succeeds.
        let mislabeled = dir.join("poscar_named.cif");
        std::fs::write(
            &mislabeled,
            "silicon\n1.0\n5 0 0\n0 5 0\n0 0 5\nSi\n1\nDirect\n0 0 0\n",
        )
        .unwrap();
        let s = load_structure_file(&mislabeled, &ParseOptions::default()).unwrap();
        assert_eq!(s.format, SourceFormat::Poscar);
        assert_eq!(s.atoms.len(), 1);

        // A .cif of pure garbage fails fast instead of being retried as every
        // other format.
        let garbage = dir.join("garbage.cif");
        std::fs::write(&garbage, "this is not a structure file at all\njust text\n").unwrap();
        assert!(load_structure_file(&garbage, &ParseOptions::default()).is_err());

        // A CIF behind an unknown extension is found by content sniffing.
        let sniffed = dir.join("halite_data.txt");
        std::fs::write(
            &sniffed,
            format!("{HALITE_HEADER}_symmetry_Int_Tables_number 225\n{HALITE_SITES}"),
        )
        .unwrap();
        let s = load_structure_file(&sniffed, &ParseOptions::default()).unwrap();
        assert_eq!(s.format, SourceFormat::Cif);
        assert_eq!(s.atoms.len(), 8);

        // A sibling .clnet sidecar is never read implicitly.
        let xyz = dir.join("molecule.xyz");
        std::fs::write(
            &xyz,
            "3\nwater\nO 0 0 0\nH 0.757 0.586 0\nH -0.757 0.586 0\n",
        )
        .unwrap();
        std::fs::write(dir.join("molecule.clnet"), "@@@ garbage sidecar\n").unwrap();
        let s = load_structure_file(&xyz, &ParseOptions::default()).unwrap();
        assert_eq!(s.atoms.len(), 3);
        assert_eq!(s.format, SourceFormat::Xyz);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
