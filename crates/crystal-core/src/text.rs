//! Text helpers shared by parsers and the UI. Everything here is defensive:
//! third-party structure files are untrusted input.

pub fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0c}' | '\u{0b}'))
}

pub fn trim_left(text: &str) -> &str {
    text.trim_start_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0c}' | '\u{0b}'))
}

pub fn trim_right(text: &str) -> &str {
    text.trim_end_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0c}' | '\u{0b}'))
}

pub fn to_lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

pub fn to_upper(text: &str) -> String {
    text.to_ascii_uppercase()
}

pub fn starts_with(text: &str, prefix: &str) -> bool {
    text.starts_with(prefix)
}

pub fn ends_with(text: &str, suffix: &str) -> bool {
    text.ends_with(suffix)
}

pub fn contains_insensitive(text: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

pub fn split(text: &str, separator: char) -> Vec<String> {
    text.split(separator).map(|s| s.to_string()).collect()
}

pub fn split_whitespace(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

// ---------------------------------------------------------------- CIF numbers
struct NumberPrefix {
    value: f64,
    decimals: i32,
    exponent: i32,
    consumed: usize,
}

fn parse_digits(bytes: &[u8], pos: &mut usize, digits: &mut String) -> bool {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
        digits.push(bytes[*pos] as char);
        *pos += 1;
    }
    *pos > start
}

fn parse_number_prefix(text: &[u8], pos0: usize) -> Option<NumberPrefix> {
    let mut pos = pos0;
    let mut negative = false;
    if pos < text.len() && (text[pos] == b'+' || text[pos] == b'-') {
        negative = text[pos] == b'-';
        pos += 1;
    }
    let mut digits = String::new();
    let int_digits = parse_digits(text, &mut pos, &mut digits);
    let mut any_digit = int_digits;
    let mut decimals: i32 = 0;
    if pos < text.len() && text[pos] == b'.' {
        pos += 1;
        let mut frac = String::new();
        if parse_digits(text, &mut pos, &mut frac) {
            digits.push_str(&frac);
            decimals = frac.len() as i32;
            any_digit = true;
        } else if !int_digits {
            return None;
        }
    }
    if !any_digit {
        return None;
    }
    let mut exponent: i32 = 0;
    let after_number = pos;
    if pos < text.len() && (text[pos] == b'e' || text[pos] == b'E') {
        let mut exp_pos = pos + 1;
        let mut exp_negative = false;
        if exp_pos < text.len() && (text[exp_pos] == b'+' || text[exp_pos] == b'-') {
            exp_negative = text[exp_pos] == b'-';
            exp_pos += 1;
        }
        let mut exp_digits = String::new();
        if parse_digits(text, &mut exp_pos, &mut exp_digits) {
            let mut value: i64 = 0;
            for c in exp_digits.bytes() {
                if value > 100_000 {
                    break;
                }
                value = value * 10 + (c - b'0') as i64;
            }
            exponent = if exp_negative {
                -value as i32
            } else {
                value as i32
            };
            pos = exp_pos;
        } else {
            pos = after_number;
        }
    }
    if digits.is_empty() {
        digits.push('0');
    }
    let mut literal = String::new();
    if negative {
        literal.push('-');
    }
    literal.push_str(&digits);
    let total_exponent = exponent - decimals;
    if total_exponent != 0 {
        literal.push('e');
        literal.push_str(&total_exponent.to_string());
    }
    let value: f64 = literal.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(NumberPrefix {
        value,
        decimals,
        exponent,
        consumed: pos - pos0,
    })
}

fn strip_quotes(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            return &text[1..text.len() - 1];
        }
    }
    text
}

/// Parses a CIF number with optional standard uncertainty, e.g. `1.234(5)`.
/// Returns `(value, sigma)`; sigma is `Some(0.0005)` when present.
pub fn parse_number_with_sigma(text: &str) -> Option<(f64, Option<f64>)> {
    let trimmed = trim(text);
    if trimmed.is_empty() {
        return None;
    }
    let body = strip_quotes(trimmed);
    if body.is_empty() || body == "." || body == "?" {
        return None;
    }
    let bytes = body.as_bytes();
    let number = parse_number_prefix(bytes, 0)?;
    let mut pos = number.consumed;
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let mut sigma = None;
    if pos < bytes.len() && bytes[pos] == b'(' {
        pos += 1;
        let mut digits = String::new();
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            digits.push(bytes[pos] as char);
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b')' {
            return None;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos != bytes.len() {
            return None;
        }
        if !digits.is_empty() {
            let mut raw: i64 = 0;
            for c in digits.bytes() {
                if raw > 1_000_000_000_000 {
                    break;
                }
                raw = raw * 10 + (c - b'0') as i64;
            }
            let scale = 10f64.powi(number.exponent - number.decimals - 1);
            sigma = Some(raw as f64 * scale);
        }
    } else if pos != bytes.len() {
        return None;
    }
    Some((number.value, sigma))
}

/// Lenient number parse that accepts and ignores a CIF standard uncertainty.
pub fn parse_double(text: &str) -> Option<f64> {
    let trimmed = trim(text);
    if trimmed.is_empty() {
        return None;
    }
    let body = strip_quotes(trimmed);
    if body.is_empty() || body == "." || body == "?" {
        return None;
    }
    let bytes = body.as_bytes();
    let number = parse_number_prefix(bytes, 0)?;
    let mut pos = number.consumed;
    if pos < bytes.len() && bytes[pos] == b'(' {
        if let Some(close) = body[pos + 1..].find(')') {
            pos = pos + 1 + close + 1;
        }
    }
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos != bytes.len() {
        return None;
    }
    Some(number.value)
}

pub fn parse_int(text: &str) -> Option<i32> {
    let trimmed = trim(text);
    if trimmed.is_empty() {
        return None;
    }
    let body = strip_quotes(trimmed);
    if body.is_empty() {
        return None;
    }
    // Rust's i32 parser rejects trailing garbage and overflow and accepts a sign.
    body.parse::<i32>().ok()
}

// ---------------------------------------------------------------- CIF lexical helpers
/// Removes an inline CIF comment (`#` outside quotes) and trailing whitespace.
pub fn strip_cif_comment(line: &str) -> String {
    // CIF 1.1 lexical rule (ported from Text.cpp): a quote opens a quoted value
    // only at the start of a token (preceded by whitespace) and closes it only
    // when followed by whitespace or the end of the line, so an apostrophe glued
    // to a label ("C1'") never swallows a trailing comment. A '#' starts a
    // comment only when it too begins a token.
    fn is_space(c: u8) -> bool {
        matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b)
    }
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    for i in 0..bytes.len() {
        let c = bytes[i];
        let prev_space = i == 0 || is_space(bytes[i - 1]);
        let next_space = i + 1 >= bytes.len() || is_space(bytes[i + 1]);
        if in_single {
            if c == b'\'' && next_space {
                in_single = false;
            }
        } else if in_double {
            if c == b'"' && next_space {
                in_double = false;
            }
        } else if c == b'\'' && prev_space {
            in_single = true;
        } else if c == b'"' && prev_space {
            in_double = true;
        } else if c == b'#' && prev_space {
            return trim_right(&line[..i]).to_string();
        }
    }
    trim_right(line).to_string()
}

/// Splits one CIF data line into values, honoring single and double quotes.
/// Semicolon text fields span lines and are handled by the CIF reader itself.
pub fn tokenize_cif_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q && (i + 1 >= chars.len() || chars[i + 1].is_whitespace()) {
                quote = None;
                out.push(std::mem::take(&mut current));
                has_token = false;
            } else {
                current.push(c);
            }
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            if has_token {
                out.push(std::mem::take(&mut current));
                has_token = false;
            }
            i += 1;
            continue;
        }
        if c == '#' {
            break;
        }
        if (c == '\'' || c == '"') && !has_token {
            quote = Some(c);
            has_token = true;
            i += 1;
            continue;
        }
        current.push(c);
        has_token = true;
        i += 1;
    }
    if has_token {
        out.push(current);
    }
    out
}

// ---------------------------------------------------------------- sanitising / formatting
/// Replaces invalid UTF-8 and ASCII control characters so untrusted text can
/// never corrupt the UI. Newlines and tabs are kept because notes use them.
pub fn sanitize_utf8_bytes(bytes: &[u8]) -> String {
    let lossy = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(lossy.len());
    for c in lossy.chars() {
        if c == '\n' || c == '\t' || c == '\r' {
            out.push(c);
        } else if c.is_control() {
            out.push(' ');
        } else if c == '\u{fffd}' {
            // keep replacement character only once; collapse runs
            if !out.ends_with('\u{fffd}') {
                out.push(c);
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn sanitize_utf8(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\n' || c == '\t' || c == '\r' {
            out.push(c);
        } else if c.is_control() {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// Fixed-decimal formatting without locale effects.
pub fn format_fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "n/a".to_string();
    }
    format!("{value:.decimals$}")
}

/// Fixed decimals with trailing zeros trimmed (keeps at least the integer part).
pub fn format_number(value: f64, decimals: usize) -> String {
    let fixed = format_fixed(value, decimals);
    if !value.is_finite() {
        return fixed;
    }
    if fixed.contains('.') {
        let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" || trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        fixed
    }
}

pub fn format_integer(value: i64) -> String {
    value.to_string()
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Decoding helper used by tests and UI: strips a UTF-8 BOM.
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cif_numbers_and_uncertainties() {
        let (value, sigma) = parse_number_with_sigma("1.234(5)").unwrap();
        assert!((value - 1.234).abs() < 1e-12);
        assert!((sigma.unwrap() - 0.0005).abs() < 1e-12);
        assert!(parse_number_with_sigma("1.234(5").is_none());
        assert!(parse_number_with_sigma(".").is_none());
        assert_eq!(parse_double("5.640(2)"), Some(5.640));
        assert_eq!(parse_double("\"1.2e-3\""), Some(0.0012));
        assert_eq!(parse_int("2/m"), None);
        assert_eq!(parse_int("12abc"), None);
        assert_eq!(parse_int("999999999999"), None);
        assert_eq!(parse_int("-42"), Some(-42));
    }

    #[test]
    fn strip_comment_honors_quotes() {
        let stripped = strip_cif_comment("_atom_site_label C1' # comment");
        assert!(!stripped.contains('#'));
        assert!(stripped.contains("C1'"));
    }

    #[test]
    fn formatting_is_locale_independent() {
        assert_eq!(format_fixed(1.23456, 2), "1.23");
        assert_eq!(format_number(1.2300, 4), "1.23");
        assert_eq!(format_number(-0.00001, 3), "0");
        assert_eq!(format_bytes(2048), "2.0 KB");
    }

    #[test]
    fn tokenize_quotes() {
        assert_eq!(
            tokenize_cif_line("_cell_length_a 5.640(2)"),
            vec!["_cell_length_a", "5.640(2)"]
        );
        assert_eq!(
            tokenize_cif_line("'hello world' 2 # c"),
            vec!["hello world", "2"]
        );
    }
}
