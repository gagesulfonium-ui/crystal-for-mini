//! Crystallographic symmetry operations and the 530-setting space-group database.
//!
//! Ported from `crystal++ 1.7.0` `Symmetry.cpp`: the recursive-descent
//! symmetry-operation parser, centering analysis, symbol/Hall resolution and
//! decoding of the bit-packed operation table generated in
//! `spacegroup_data.rs`. Implementation owner: core-parsers.

use crate::math::DVec3;
use crate::spacegroup_data::{
    CHOICES, DEFAULT_SETTING, FULL_NAMES, HALL_SYMBOLS, OPERATIONS, OPERATION_COUNT, SETTINGS,
    SETTING_COUNT, SHORT_NAMES,
};

const TRANSLATION_EPSILON: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
pub struct SymOp {
    pub r: [[i32; 3]; 3],
    pub t: [f64; 3],
    pub text: String,
}

impl Default for SymOp {
    fn default() -> Self {
        Self::identity()
    }
}

impl SymOp {
    pub fn identity() -> Self {
        Self {
            r: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            t: [0.0, 0.0, 0.0],
            text: "x,y,z".to_string(),
        }
    }

    pub fn apply(&self, frac: DVec3) -> DVec3 {
        let mut out = [0.0f64; 3];
        for row in 0..3 {
            let v = frac.x * self.r[row][0] as f64
                + frac.y * self.r[row][1] as f64
                + frac.z * self.r[row][2] as f64;
            out[row] = v + self.t[row];
        }
        DVec3::from_array(out)
    }

    /// Identity rotation and a translation that is an integer modulo one.
    pub fn is_identity(&self) -> bool {
        if !is_identity_rotation(&self.r) {
            return false;
        }
        for &value in &self.t {
            if !value.is_finite() {
                return false;
            }
            let wrapped = value - value.floor();
            let distance = (wrapped - (wrapped + 0.5).floor()).abs();
            if !distance.is_finite() || distance > TRANSLATION_EPSILON {
                return false;
            }
        }
        true
    }

    pub fn is_centering(&self) -> bool {
        is_identity_rotation(&self.r) && !self.is_identity()
    }

    /// Order of the rotation part (1..=6), or 0 when it is not a finite-order
    /// crystal rotation. Mirrors `SymOp::Order` in the C++ reference.
    pub fn order(&self) -> i32 {
        let mut current: [[i64; 3]; 3] = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
        for power in 1..=6 {
            let mut next = [[0i64; 3]; 3];
            for (i, row) in next.iter_mut().enumerate() {
                for (j, cell) in row.iter_mut().enumerate() {
                    let mut sum = 0i64;
                    for k in 0..3 {
                        sum = sum.wrapping_add(current[i][k].wrapping_mul(self.r[k][j] as i64));
                    }
                    *cell = sum;
                }
            }
            let mut identity = true;
            'check: for (i, row) in next.iter().enumerate() {
                for (j, &value) in row.iter().enumerate() {
                    let expected = if i == j { 1 } else { 0 };
                    if value != expected {
                        identity = false;
                        break 'check;
                    }
                }
            }
            if identity {
                return power;
            }
            current = next;
        }
        0
    }

    /// True when the linear part is improper (inversion, mirror, roto-inversion).
    pub fn has_inversion(&self) -> bool {
        determinant_of(&self.r) < 0
    }

    /// Canonical Hermann-Mauguin triplet built from the matrix and translation.
    pub fn to_string_repr(&self) -> String {
        symmetry_text_from_matrix(&self.r, &self.t)
    }
}

fn is_identity_rotation(r: &[[i32; 3]; 3]) -> bool {
    for (i, row) in r.iter().enumerate() {
        for (j, &value) in row.iter().enumerate() {
            let expected = if i == j { 1 } else { 0 };
            if value != expected {
                return false;
            }
        }
    }
    true
}

fn determinant_of(m: &[[i32; 3]; 3]) -> i64 {
    let a = |i: usize, j: usize| m[i][j] as i64;
    a(0, 0) * (a(1, 1) * a(2, 2) - a(2, 1) * a(1, 2))
        - a(1, 0) * (a(0, 1) * a(2, 2) - a(2, 1) * a(0, 2))
        + a(2, 0) * (a(0, 1) * a(1, 2) - a(1, 1) * a(0, 2))
}

fn wrap01(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let mut wrapped = value - value.floor();
    if !(wrapped >= 0.0) {
        wrapped = 0.0;
    }
    if wrapped >= 1.0 {
        wrapped -= 1.0;
    }
    wrapped
}

/// Wraps a translation into [0, 1) and snaps it onto the nearest small fraction
/// so that 0.3333333 and 1/3 deduplicate to the same operation.
fn normalize_translation(value: f64) -> f64 {
    let mut wrapped = wrap01(value);
    for denominator in 1..=24 {
        let scaled = wrapped * denominator as f64;
        let rounded = (scaled + 0.5).floor();
        if (scaled - rounded).abs() < 1e-9 {
            wrapped = rounded / denominator as f64;
            break;
        }
    }
    wrapped = wrap01(wrapped);
    if wrapped < 1e-12 || wrapped >= 1.0 - 1e-12 {
        return 0.0;
    }
    wrapped
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

fn format_fraction(value: f64) -> String {
    for denominator in 2..=24i64 {
        let scaled = value * denominator as f64;
        let rounded = (scaled + 0.5).floor();
        if (scaled - rounded).abs() > 1e-9 {
            continue;
        }
        let numerator = rounded as i64;
        if numerator <= 0 || numerator >= denominator {
            continue;
        }
        let divisor = gcd(numerator, denominator);
        return format!("{}/{}", numerator / divisor, denominator / divisor);
    }
    crate::text::format_number(value, 4)
}

/// Extended Hermann-Mauguin triplet built from the rotation matrix and
/// translation, matching `SymOp::ToString` in `Symmetry.cpp`.
fn symmetry_text_from_matrix(r: &[[i32; 3]; 3], t: &[f64; 3]) -> String {
    let mut out = String::new();
    for row in 0..3 {
        if row != 0 {
            out.push(',');
        }
        let mut first = true;
        for column in 0..3 {
            let coefficient = r[row][column];
            if coefficient == 0 {
                continue;
            }
            if first {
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
            first = false;
        }
        let translation = normalize_translation(t[row]);
        if translation > 0.0 {
            if !first {
                out.push('+');
            }
            out.push_str(&format_fraction(translation));
            first = false;
        }
        if first {
            out.push('0');
        }
    }
    out
}

pub fn same_operation(a: &SymOp, b: &SymOp, tolerance: f64) -> bool {
    if a.r != b.r {
        return false;
    }
    let tol = tolerance.abs();
    for i in 0..3 {
        if !a.t[i].is_finite() || !b.t[i].is_finite() {
            return false;
        }
        let mut delta = a.t[i] - b.t[i];
        delta -= (delta + 0.5).floor();
        if !delta.is_finite() || delta.abs() > tol {
            return false;
        }
    }
    true
}

// ------------------------------------------------------------------ parsing

fn is_space_byte(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn trim_ascii(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && is_space_byte(bytes[start]) {
        start += 1;
    }
    while end > start && is_space_byte(bytes[end - 1]) {
        end -= 1;
    }
    &text[start..end]
}

/// Maps unicode punctuation used by some CIF writers onto ASCII so the
/// evaluator only ever sees one spelling of each operator.
fn normalize_operation_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, cp) in text.char_indices() {
        if index == 0 && cp == '\u{feff}' {
            continue;
        }
        match cp {
            '\u{2212}' | '\u{2013}' | '\u{2014}' | '\u{ff0d}' => out.push('-'),
            '\u{ff0b}' => out.push('+'),
            '\u{ff0c}' | '\u{3001}' => out.push(','),
            '\u{00a0}' => out.push(' '),
            '\u{2044}' => out.push('/'),
            '\u{00d7}' => out.push('*'),
            '\u{fffd}' => {}
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201c}' | '\u{201d}' => out.push('"'),
            _ => out.push(cp),
        }
    }
    out
}

fn strip_surrounding_quotes(text: &str) -> String {
    let mut current = text.to_string();
    loop {
        if current.len() < 2 {
            return current;
        }
        let bytes = current.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        let quoted = (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"');
        if !quoted {
            return current;
        }
        let inner = trim_ascii(&current[1..current.len() - 1]).to_string();
        current = inner;
    }
}

/// Some files hand over a whole loop row ("1 x,y,z") or number their operations
/// ("2 -x,-y,-z"). Drop a leading integer when a triplet follows it.
fn strip_leading_operation_number(text: &str) -> String {
    let bytes = text.as_bytes();
    let size = bytes.len();
    let mut index = 0usize;
    while index < size && is_space_byte(bytes[index]) {
        index += 1;
    }
    let mut digits_end = index;
    while digits_end < size && bytes[digits_end].is_ascii_digit() {
        digits_end += 1;
    }
    if digits_end == index || digits_end >= size {
        return text.to_string();
    }
    if !is_space_byte(bytes[digits_end]) {
        return text.to_string();
    }
    let mut rest = digits_end;
    while rest < size && is_space_byte(bytes[rest]) {
        rest += 1;
    }
    if rest >= size {
        return text.to_string();
    }
    let first = bytes[rest];
    let plausible = matches!(
        first,
        b'x' | b'y' | b'z' | b'X' | b'Y' | b'Z' | b'-' | b'+' | b'(' | b'\'' | b'"'
    ) || first.is_ascii_digit();
    if !plausible {
        return text.to_string();
    }
    text[rest..].to_string()
}

#[derive(Clone, Copy, Debug, Default)]
struct Linear {
    c: [f64; 3],
    k: f64,
}

fn is_constant(value: &Linear) -> bool {
    value.c[0].abs() + value.c[1].abs() + value.c[2].abs() < 1e-12
}

fn linear_add(a: &Linear, b: &Linear) -> Linear {
    Linear {
        c: [a.c[0] + b.c[0], a.c[1] + b.c[1], a.c[2] + b.c[2]],
        k: a.k + b.k,
    }
}

fn linear_sub(a: &Linear, b: &Linear) -> Linear {
    Linear {
        c: [a.c[0] - b.c[0], a.c[1] - b.c[1], a.c[2] - b.c[2]],
        k: a.k - b.k,
    }
}

fn linear_scale(a: &Linear, factor: f64) -> Linear {
    Linear {
        c: [a.c[0] * factor, a.c[1] * factor, a.c[2] * factor],
        k: a.k * factor,
    }
}

struct ExprParser<'a> {
    source: &'a [u8],
    position: usize,
    failed: bool,
    depth: usize,
    error: Option<String>,
}

const MAX_EXPR_DEPTH: usize = 64;

impl<'a> ExprParser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source: source.as_bytes(),
            position: 0,
            failed: false,
            depth: 0,
            error: None,
        }
    }

    fn fail(&mut self, message: &str) {
        if !self.failed && self.error.is_none() {
            self.error = Some(message.to_string());
        }
        self.failed = true;
    }

    fn skip(&mut self) {
        while self.position < self.source.len() && is_space_byte(self.source[self.position]) {
            self.position += 1;
        }
    }

    fn at_end(&self) -> bool {
        self.position >= self.source.len()
    }

    fn peek(&self) -> u8 {
        if self.at_end() {
            0
        } else {
            self.source[self.position]
        }
    }

    fn parse(mut self) -> Result<Linear, String> {
        self.skip();
        let out = self.parse_expression();
        self.skip();
        if self.failed {
            return Err(self
                .error
                .unwrap_or_else(|| "invalid symmetry operation".to_string()));
        }
        if self.position != self.source.len() {
            self.fail("unexpected character in symmetry operation");
            return Err(self
                .error
                .unwrap_or_else(|| "unexpected character in symmetry operation".to_string()));
        }
        Ok(out)
    }

    fn parse_expression(&mut self) -> Linear {
        let mut value = self.parse_term();
        loop {
            self.skip();
            if self.at_end() || self.failed {
                break;
            }
            match self.peek() {
                b'+' => {
                    self.position += 1;
                    let term = self.parse_term();
                    value = linear_add(&value, &term);
                }
                b'-' => {
                    self.position += 1;
                    let term = self.parse_term();
                    value = linear_sub(&value, &term);
                }
                _ => break,
            }
        }
        value
    }

    fn parse_term(&mut self) -> Linear {
        let mut value = self.parse_factor();
        loop {
            self.skip();
            if self.at_end() || self.failed {
                break;
            }
            let c = self.peek();
            if c == b'*' {
                self.position += 1;
                let factor = self.parse_factor();
                value = self.multiply(&value, &factor);
            } else if c == b'/' {
                self.position += 1;
                let divisor = self.parse_factor();
                if self.failed {
                    return Linear::default();
                }
                if !is_constant(&divisor) || divisor.k.abs() < 1e-12 {
                    self.fail("division by non-constant in symmetry operation");
                    return Linear::default();
                }
                value = linear_scale(&value, 1.0 / divisor.k);
            } else if is_implicit_factor_start(c) {
                let factor = self.parse_factor();
                value = self.multiply(&value, &factor);
            } else {
                break;
            }
        }
        value
    }

    fn multiply(&mut self, a: &Linear, b: &Linear) -> Linear {
        if self.failed {
            return Linear::default();
        }
        let a_constant = is_constant(a);
        let b_constant = is_constant(b);
        if a_constant && b_constant {
            return Linear {
                c: [0.0; 3],
                k: a.k * b.k,
            };
        }
        if a_constant {
            return linear_scale(b, a.k);
        }
        if b_constant {
            return linear_scale(a, b.k);
        }
        self.fail("non-linear product in symmetry operation");
        Linear::default()
    }

    fn parse_factor(&mut self) -> Linear {
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH {
            self.fail("symmetry operation expression nested too deeply");
            self.depth -= 1;
            return Linear::default();
        }
        let result = self.parse_factor_inner();
        self.depth -= 1;
        result
    }

    fn parse_factor_inner(&mut self) -> Linear {
        self.skip();
        if self.at_end() {
            self.fail("incomplete symmetry operation expression");
            return Linear::default();
        }
        let c = self.peek();
        if c == b'+' {
            self.position += 1;
            return self.parse_factor();
        }
        if c == b'-' {
            self.position += 1;
            let inner = self.parse_factor();
            return linear_scale(&inner, -1.0);
        }
        if c == b'(' {
            self.position += 1;
            let inner = self.parse_expression();
            self.skip();
            if self.at_end() || self.peek() != b')' {
                self.fail("unbalanced parentheses in symmetry operation");
                return Linear::default();
            }
            self.position += 1;
            return inner;
        }
        let lower = c.to_ascii_lowercase();
        if lower == b'x' || lower == b'y' || lower == b'z' {
            self.position += 1;
            let mut out = Linear::default();
            out.c[if lower == b'x' {
                0
            } else if lower == b'y' {
                1
            } else {
                2
            }] = 1.0;
            return out;
        }
        if c.is_ascii_digit() || c == b'.' {
            let start = self.position;
            let mut dot_seen = false;
            while !self.at_end() {
                let d = self.peek();
                if d.is_ascii_digit() {
                    self.position += 1;
                } else if d == b'.' && !dot_seen {
                    dot_seen = true;
                    self.position += 1;
                } else {
                    break;
                }
            }
            let literal = std::str::from_utf8(&self.source[start..self.position]).unwrap_or("");
            match literal.parse::<f64>() {
                Ok(value) if value.is_finite() => Linear {
                    c: [0.0; 3],
                    k: value,
                },
                _ => {
                    self.fail("invalid number in symmetry operation");
                    Linear::default()
                }
            }
        } else {
            self.fail("unexpected character in symmetry operation");
            Linear::default()
        }
    }
}

fn is_implicit_factor_start(c: u8) -> bool {
    matches!(c, b'x' | b'y' | b'z' | b'X' | b'Y' | b'Z' | b'(' | b'.') || c.is_ascii_digit()
}

pub fn parse_symmetry_operation(text: &str) -> Result<SymOp, String> {
    let normalized = normalize_operation_text(text);
    let trimmed = trim_ascii(&normalized);
    let mut body = strip_surrounding_quotes(trimmed);
    body = strip_leading_operation_number(&body);
    body = strip_surrounding_quotes(&body);
    if body.is_empty() {
        return Err("empty symmetry operation".to_string());
    }

    // Split into exactly three top-level components on commas that are not
    // inside parentheses.
    let mut components: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in body.chars() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            if depth == 0 {
                return Err("unbalanced parentheses in symmetry operation".to_string());
            }
            depth -= 1;
        }
        if ch == ',' && depth == 0 {
            components.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    components.push(current);
    if components.len() != 3 {
        return Err("symmetry operation must have exactly three components".to_string());
    }

    let mut op = SymOp::default();
    for row in 0..3 {
        let linear = ExprParser::new(&components[row]).parse()?;
        for column in 0..3 {
            let coefficient = linear.c[column];
            if !coefficient.is_finite() {
                return Err("non-finite coefficient in symmetry operation".to_string());
            }
            let rounded = (coefficient + 0.5).floor();
            if (coefficient - rounded).abs() > 1e-6 {
                return Err(
                    "the rotation part of a symmetry operation must be integral".to_string()
                );
            }
            if rounded.abs() > 8.0 {
                return Err("unreasonably large rotation coefficient".to_string());
            }
            op.r[row][column] = rounded as i32;
        }
        if !linear.k.is_finite() {
            return Err("non-finite translation in symmetry operation".to_string());
        }
        op.t[row] = normalize_translation(linear.k);
    }
    let det = determinant_of(&op.r);
    if det != 1 && det != -1 {
        return Err(
            "the rotation part of a symmetry operation must be unimodular (det +/-1)".to_string(),
        );
    }
    op.text = symmetry_text_from_matrix(&op.r, &op.t);
    Ok(op)
}

// ------------------------------------------------------------------ centering

fn translation_distance_modulo_one(a: DVec3, b: DVec3) -> f64 {
    let mut worst = 0.0f64;
    for i in 0..3 {
        let mut delta = a[i] - b[i];
        delta -= (delta + 0.5).floor();
        worst = worst.max(delta.abs());
    }
    worst
}

fn is_translation_near(value: DVec3, x: f64, y: f64, z: f64, tolerance: f64) -> bool {
    translation_distance_modulo_one(value, DVec3::new(x, y, z)) <= tolerance
}

pub fn centering_type(ops: &[SymOp]) -> char {
    const TOLERANCE: f64 = 1e-4;
    let mut translations: Vec<DVec3> = Vec::new();
    for op in ops {
        if !is_identity_rotation(&op.r) {
            continue;
        }
        let shift = DVec3::new(wrap01(op.t[0]), wrap01(op.t[1]), wrap01(op.t[2]));
        if translation_distance_modulo_one(shift, DVec3::ZERO) <= TOLERANCE {
            continue;
        }
        let duplicate = translations
            .iter()
            .any(|existing| translation_distance_modulo_one(*existing, shift) <= TOLERANCE);
        if !duplicate {
            translations.push(shift);
        }
    }
    if translations.is_empty() {
        return 'P';
    }
    if translations.len() == 1 {
        let t = translations[0];
        if is_translation_near(t, 0.5, 0.5, 0.0, TOLERANCE) {
            return 'C';
        }
        if is_translation_near(t, 0.0, 0.5, 0.5, TOLERANCE) {
            return 'A';
        }
        if is_translation_near(t, 0.5, 0.0, 0.5, TOLERANCE) {
            return 'B';
        }
        if is_translation_near(t, 0.5, 0.5, 0.5, TOLERANCE) {
            return 'I';
        }
        return 'P';
    }
    if translations.len() == 2 {
        let is_r = |t: DVec3| {
            is_translation_near(t, 2.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, TOLERANCE)
                || is_translation_near(t, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, TOLERANCE)
        };
        if is_r(translations[0]) && is_r(translations[1]) {
            return 'R';
        }
        return 'P';
    }
    if translations.len() == 3 {
        let mut has_a = false;
        let mut has_b = false;
        let mut has_c = false;
        for &t in &translations {
            if is_translation_near(t, 0.0, 0.5, 0.5, TOLERANCE) {
                has_a = true;
            }
            if is_translation_near(t, 0.5, 0.0, 0.5, TOLERANCE) {
                has_b = true;
            }
            if is_translation_near(t, 0.5, 0.5, 0.0, TOLERANCE) {
                has_c = true;
            }
        }
        if has_a && has_b && has_c {
            return 'F';
        }
    }
    'P'
}

pub fn centering_translations(centering: char) -> Vec<DVec3> {
    match centering {
        'A' | 'a' => vec![DVec3::ZERO, DVec3::new(0.0, 0.5, 0.5)],
        'B' | 'b' => vec![DVec3::ZERO, DVec3::new(0.5, 0.0, 0.5)],
        'C' | 'c' => vec![DVec3::ZERO, DVec3::new(0.5, 0.5, 0.0)],
        'I' | 'i' => vec![DVec3::ZERO, DVec3::new(0.5, 0.5, 0.5)],
        'F' | 'f' => vec![
            DVec3::ZERO,
            DVec3::new(0.0, 0.5, 0.5),
            DVec3::new(0.5, 0.0, 0.5),
            DVec3::new(0.5, 0.5, 0.0),
        ],
        'R' | 'r' => vec![
            DVec3::ZERO,
            DVec3::new(2.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0),
            DVec3::new(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0),
        ],
        _ => vec![DVec3::ZERO],
    }
}

// ------------------------------------------------------------------ database

pub fn space_group_setting_count() -> usize {
    SETTING_COUNT
}

pub fn space_group_setting_it_number(setting_index: usize) -> i32 {
    SETTINGS
        .get(setting_index)
        .map(|s| s.it_number as i32)
        .unwrap_or(0)
}

pub fn space_group_setting_hall(setting_index: usize) -> String {
    HALL_SYMBOLS
        .get(setting_index)
        .copied()
        .unwrap_or("")
        .to_string()
}

pub fn space_group_setting_short_name(setting_index: usize) -> String {
    SHORT_NAMES
        .get(setting_index)
        .copied()
        .unwrap_or("")
        .to_string()
}

pub fn space_group_setting_choice(setting_index: usize) -> String {
    CHOICES
        .get(setting_index)
        .copied()
        .unwrap_or("")
        .to_string()
}

pub fn space_group_setting_label(setting_index: usize) -> String {
    if setting_index >= SETTING_COUNT {
        return String::new();
    }
    let mut label = space_group_setting_short_name(setting_index);
    if label.is_empty() {
        label = format!("#{}", space_group_setting_it_number(setting_index));
    }
    let choice = space_group_setting_choice(setting_index);
    if !choice.is_empty() {
        label.push_str(" (choice ");
        label.push_str(&choice);
        label.push(')');
    }
    label
}

pub fn space_group_settings_for_number(it_number: i32) -> Vec<usize> {
    let mut result = Vec::new();
    if !(1..=230).contains(&it_number) {
        return result;
    }
    for (index, record) in SETTINGS.iter().enumerate() {
        if record.it_number as i32 == it_number {
            result.push(index);
        }
    }
    result
}

pub fn space_group_default_setting(it_number: i32) -> i32 {
    if !(1..=230).contains(&it_number) {
        return -1;
    }
    let setting = DEFAULT_SETTING[it_number as usize] as i32;
    if setting < 0 || setting as usize >= SETTING_COUNT {
        return -1;
    }
    if SETTINGS[setting as usize].it_number as i32 != it_number {
        return -1;
    }
    setting
}

pub fn space_group_operations_for_setting(setting_index: usize) -> Vec<SymOp> {
    let record = match SETTINGS.get(setting_index) {
        Some(r) => r,
        None => return Vec::new(),
    };
    let offset = record.operation_offset as usize;
    let count = record.operation_count as usize;
    if offset + count > OPERATION_COUNT {
        return Vec::new();
    }
    let mut ops = Vec::with_capacity(count);
    for i in 0..count {
        let bits = OPERATIONS[offset + i];
        let mut op = SymOp::default();
        let mut index = 0u32;
        for row in 0..3 {
            for column in 0..3 {
                let code = (bits >> (index * 2)) & 0x3;
                if code == 3 {
                    return Vec::new();
                }
                op.r[row][column] = match code {
                    0 => 0,
                    1 => -1,
                    _ => 1,
                };
                index += 1;
            }
        }
        for axis in 0..3 {
            op.t[axis] = ((bits >> (18 + axis as u32 * 4)) & 0xF) as f64 / 12.0;
        }
        op.text = symmetry_text_from_matrix(&op.r, &op.t);
        ops.push(op);
    }
    ops
}

pub fn builtin_space_group_operations(it_number: i32) -> Vec<SymOp> {
    let setting = space_group_default_setting(it_number);
    if setting < 0 {
        return Vec::new();
    }
    space_group_operations_for_setting(setting as usize)
}

fn normalize_hall_text(text: &str) -> String {
    let mut trimmed = trim_ascii(text);
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            trimmed = trim_ascii(&trimmed[1..trimmed.len() - 1]);
        }
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut pending_space = false;
    for ch in trimmed.chars() {
        if ch == '\u{2212}' {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push('-');
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

fn normalize_symbol_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\u{2212}' {
            out.push('-');
            continue;
        }
        if matches!(ch, ' ' | '\t' | '\r' | '\n' | '_' | '"' | '\'' | '*') {
            continue;
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

fn setting_token_from_symbol(symbol: &str) -> String {
    if let Some(colon) = symbol.rfind(':') {
        return normalize_symbol_text(&symbol[colon + 1..]);
    }
    if let Some(open) = symbol.rfind('(') {
        if let Some(rel_close) = symbol[open..].find(')') {
            let close = open + rel_close;
            return normalize_symbol_text(&symbol[open + 1..close]);
        }
    }
    String::new()
}

fn symbol_without_setting(symbol: &str) -> String {
    let mut text = symbol;
    if let Some(colon) = text.rfind(':') {
        text = &text[..colon];
    }
    if let Some(open) = text.rfind('(') {
        text = &text[..open];
    }
    normalize_symbol_text(text)
}

fn choice_matches(choice: &str, token: &str) -> bool {
    if token.is_empty() {
        return true;
    }
    let normalized = normalize_symbol_text(choice);
    if normalized == token {
        return true;
    }
    if token == "h" && normalized == "hexagonal" {
        return true;
    }
    if token == "r" && normalized == "rhombohedral" {
        return true;
    }
    false
}

pub fn space_group_setting_from_hall(hall: &str) -> i32 {
    let normalized = normalize_hall_text(hall);
    if normalized.is_empty() {
        return -1;
    }
    for (index, symbol) in HALL_SYMBOLS.iter().enumerate() {
        if normalize_hall_text(symbol) == normalized {
            return index as i32;
        }
    }
    -1
}

pub fn space_group_number_from_symbol(symbol: &str) -> i32 {
    let raw = trim_ascii(symbol);
    if raw.is_empty() {
        return 0;
    }
    let first = raw.as_bytes()[0];
    if first == b'#' || first.is_ascii_digit() {
        let digits = if first == b'#' { &raw[1..] } else { raw };
        if let Ok(number) = digits.parse::<i32>() {
            if (1..=230).contains(&number) {
                return number;
            }
        }
    }
    let token = setting_token_from_symbol(raw);
    let base = symbol_without_setting(raw);
    if !base.is_empty() {
        for index in 0..SETTING_COUNT {
            if !choice_matches(CHOICES[index], &token) {
                continue;
            }
            if normalize_symbol_text(SHORT_NAMES[index]) == base
                || normalize_symbol_text(FULL_NAMES[index]) == base
            {
                return SETTINGS[index].it_number as i32;
            }
        }
        let hall_setting = space_group_setting_from_hall(raw);
        if hall_setting >= 0 {
            return SETTINGS[hall_setting as usize].it_number as i32;
        }
    }
    let normalized = normalize_symbol_text(raw);
    for index in 0..SETTING_COUNT {
        if normalize_symbol_text(SHORT_NAMES[index]) == normalized {
            return SETTINGS[index].it_number as i32;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn symmetry_key(op: &SymOp) -> [i32; 12] {
        let mut key = [0i32; 12];
        let mut index = 0;
        for row in 0..3 {
            for column in 0..3 {
                key[index] = op.r[row][column];
                index += 1;
            }
        }
        for axis in 0..3 {
            let mut quarters = (op.t[axis] * 24.0).round() as i32 % 24;
            if quarters < 0 {
                quarters += 24;
            }
            key[index] = quarters;
            index += 1;
        }
        key
    }

    fn compose_raw(a: &SymOp, b: &SymOp) -> SymOp {
        let mut c = SymOp::default();
        for row in 0..3 {
            for column in 0..3 {
                let mut value = 0i32;
                for k in 0..3 {
                    value += a.r[row][k] * b.r[k][column];
                }
                c.r[row][column] = value;
            }
            let mut translation = a.t[row];
            for k in 0..3 {
                translation += a.r[row][k] as f64 * b.t[k];
            }
            c.t[row] = translation - translation.floor();
        }
        c
    }

    #[test]
    fn all_settings_decode_with_invariants() {
        assert_eq!(space_group_setting_count(), 530);
        let mut total_ops = 0usize;
        for setting in 0..space_group_setting_count() {
            let ops = space_group_operations_for_setting(setting);
            let number = space_group_setting_it_number(setting);
            assert!(!ops.is_empty(), "setting {setting} has no operations");
            assert!((1..=230).contains(&number), "setting {setting} IT number");
            let mut identity = false;
            for op in &ops {
                if op.is_identity() {
                    identity = true;
                }
                for axis in 0..3 {
                    assert!(
                        op.t[axis] >= -1e-9 && op.t[axis] <= 1.0 + 1e-9,
                        "translation range in setting {setting}"
                    );
                }
            }
            assert!(identity, "identity present in setting {setting}");
            total_ops += ops.len();
        }
        assert_eq!(total_ops, OPERATION_COUNT);
    }

    #[test]
    fn every_space_group_default_group_is_closed() {
        let generic = DVec3::new(0.137, 0.283, 0.419);
        let mut group_count = 0;
        for number in 1..=230 {
            let ops = builtin_space_group_operations(number);
            assert!(
                !ops.is_empty(),
                "space group {number} has no default operations"
            );
            group_count += 1;
            let keys: HashSet<[i32; 12]> = ops.iter().map(symmetry_key).collect();
            assert_eq!(
                keys.len(),
                ops.len(),
                "distinct operations in group {number}"
            );
            let orbit: HashSet<[i32; 12]> = ops
                .iter()
                .map(|op| {
                    let p = op.apply(generic);
                    let mut point = SymOp::default();
                    point.t = [p.x, p.y, p.z];
                    symmetry_key(&point)
                })
                .collect();
            assert_eq!(
                orbit.len(),
                ops.len(),
                "general position multiplicity in group {number}"
            );
            let mut composed = 0usize;
            for a in &ops {
                for b in &ops {
                    let c = compose_raw(a, b);
                    if !keys.contains(&symmetry_key(&c)) {
                        composed += 1;
                    }
                }
            }
            assert_eq!(composed, 0, "space group {number} is not closed");
        }
        assert_eq!(group_count, 230);
    }

    #[test]
    fn symbol_resolution_matches_reference() {
        assert_eq!(space_group_number_from_symbol("F m -3 m"), 225);
        assert_eq!(space_group_number_from_symbol("Fm-3m"), 225);
        assert_eq!(space_group_number_from_symbol("P 21/c"), 14);
        assert_eq!(space_group_number_from_symbol("P 1 21/c 1"), 14);
        assert_eq!(space_group_number_from_symbol("R -3 c"), 167);
        assert_eq!(space_group_number_from_symbol("P n m a"), 62);
        assert_eq!(space_group_number_from_symbol("I a -3 d"), 230);
        assert_eq!(space_group_number_from_symbol("#227"), 227);
        assert_eq!(space_group_number_from_symbol("227"), 227);
        assert_eq!(space_group_number_from_symbol("Fd-3m :2"), 227);
        assert_eq!(space_group_number_from_symbol("P 3_1 2 1"), 152);
        assert_eq!(space_group_number_from_symbol("not a group"), 0);
        assert_eq!(space_group_number_from_symbol(""), 0);
    }

    #[test]
    fn hall_resolution_matches_reference() {
        let hall = space_group_setting_from_hall("-F 4 2 3");
        assert!(hall >= 0 && space_group_setting_it_number(hall as usize) == 225);

        let s162 = space_group_setting_from_hall("-P 3 2");
        let s164 = space_group_setting_from_hall("-P 3 2\"");
        let s149 = space_group_setting_from_hall("P 3 2");
        let s150 = space_group_setting_from_hall("P 3 2\"");
        let s166r = space_group_setting_from_hall("-P 3* 2");
        let s166h = space_group_setting_from_hall("-R 3 2\"");
        assert_eq!(space_group_setting_it_number(s162 as usize), 162);
        assert_eq!(space_group_setting_it_number(s164 as usize), 164);
        assert_eq!(space_group_setting_it_number(s149 as usize), 149);
        assert_eq!(space_group_setting_it_number(s150 as usize), 150);
        assert_eq!(space_group_setting_it_number(s166r as usize), 166);
        assert_eq!(space_group_setting_it_number(s166h as usize), 166);
        assert_ne!(s166r, s166h);
        assert_eq!(space_group_setting_from_hall(""), -1);
        assert_eq!(space_group_setting_from_hall("nonsense"), -1);
    }

    #[test]
    fn diamond_origin_choices_have_expected_orbits() {
        let settings = space_group_settings_for_number(227);
        assert_eq!(settings.len(), 2);
        let mut choice1 = None;
        let mut choice2 = None;
        for &setting in &settings {
            if space_group_setting_choice(setting) == "1" {
                choice1 = Some(setting);
            }
            if space_group_setting_choice(setting) == "2" {
                choice2 = Some(setting);
            }
        }
        let (choice1, choice2) = (choice1.expect("choice 1"), choice2.expect("choice 2"));
        let orbit_size = |setting: usize| {
            let mut unique = HashSet::new();
            for op in space_group_operations_for_setting(setting) {
                let p = op.apply(DVec3::ZERO);
                let mut point = SymOp::default();
                point.t = [p.x - p.x.floor(), p.y - p.y.floor(), p.z - p.z.floor()];
                unique.insert(symmetry_key(&point));
            }
            unique.len()
        };
        assert_eq!(orbit_size(choice1), 8);
        assert_eq!(orbit_size(choice2), 16);
    }

    #[test]
    fn parses_real_cif_spellings() {
        let identity = parse_symmetry_operation("x,y,z").unwrap();
        assert!(identity.is_identity());
        assert_eq!(identity.text, "x,y,z");

        let op = parse_symmetry_operation("-x+1/2,y,-z").unwrap();
        assert_eq!(op.r, [[-1, 0, 0], [0, 1, 0], [0, 0, -1]]);
        assert_eq!(op.t, [0.5, 0.0, 0.0]);
        assert_eq!(op.text, "-x+1/2,y,-z");
        let p = op.apply(DVec3::new(0.25, 0.5, 0.75));
        assert!(
            (p.x - 0.25).abs() < 1e-12 && (p.y - 0.5).abs() < 1e-12 && (p.z + 0.75).abs() < 1e-12
        );

        assert_eq!(
            parse_symmetry_operation("1/2+x,1/2-y").unwrap_err(),
            "symmetry operation must have exactly three components"
        );
        let op = parse_symmetry_operation("1/2+x,1/2-y,z").unwrap();
        assert_eq!(op.t, [0.5, 0.5, 0.0]);
        assert_eq!(op.text, "x+1/2,-y+1/2,z");

        let op = parse_symmetry_operation("x-y,x,1/3+z").unwrap();
        assert_eq!(op.r, [[1, -1, 0], [1, 0, 0], [0, 0, 1]]);
        assert!((op.t[2] - 1.0 / 3.0).abs() < 1e-12);

        let op = parse_symmetry_operation("+z,-x,-y").unwrap();
        assert_eq!(op.r, [[0, 0, 1], [-1, 0, 0], [0, -1, 0]]);

        // Unicode minus, quotes, leading row number, whitespace and decimals.
        let op = parse_symmetry_operation("\u{2212}x + 0.5, y, \u{2212}z").unwrap();
        assert_eq!(op.r, [[-1, 0, 0], [0, 1, 0], [0, 0, -1]]);
        assert_eq!(op.t, [0.5, 0.0, 0.0]);
        let op = parse_symmetry_operation("'1  x,y,z'").unwrap();
        assert!(op.is_identity());
        let op = parse_symmetry_operation("2 -x,-y,-z").unwrap();
        assert_eq!(op.r, [[-1, 0, 0], [0, -1, 0], [0, 0, -1]]);
        let op = parse_symmetry_operation("X, Y, Z").unwrap();
        assert!(op.is_identity());
        let op = parse_symmetry_operation("z,1/2-x,1/2+y").unwrap();
        assert_eq!(op.text, "z,-x+1/2,y+1/2");

        // Parenthesised factors, implicit multiplication and scalar division.
        let op = parse_symmetry_operation("(x+y),x,z").unwrap();
        assert_eq!(op.r, [[1, 1, 0], [1, 0, 0], [0, 0, 1]]);
        assert_eq!(op.text, "x+y,x,z");
        let op = parse_symmetry_operation("2(x+y)/2,z,x").unwrap();
        assert_eq!(op.r, [[1, 1, 0], [0, 0, 1], [1, 0, 0]]);
        // A non-unimodular product (determinant 4) is rejected.
        assert!(parse_symmetry_operation("2(x-y),z,-(x+y)").is_err());
    }

    #[test]
    fn rejects_malformed_operations() {
        assert!(parse_symmetry_operation("").is_err());
        assert!(parse_symmetry_operation("x,y").is_err());
        assert!(parse_symmetry_operation("x,y,z,w").is_err());
        assert!(parse_symmetry_operation("x,y,").is_err());
        assert!(parse_symmetry_operation("x,x,2x").is_err()); // non-unimodular
        assert!(parse_symmetry_operation("2x,y,z").is_err()); // det 2
        assert!(parse_symmetry_operation("x, y, z+").is_err());
        assert!(parse_symmetry_operation("x, y, 1/0").is_err());
        assert!(parse_symmetry_operation("x, y, z/2").is_err());
        assert!(parse_symmetry_operation("x, y, w").is_err());
        assert!(parse_symmetry_operation("x, y, z)").is_err());
        assert!(parse_symmetry_operation("x, y, 1.5z").is_err());
        // Unbalanced parentheses inside a component.
        assert!(parse_symmetry_operation("(x, y, z").is_err());
        assert!(parse_symmetry_operation("x, y, (z+1").is_err());
        // Deep nesting is rejected instead of exhausting the stack.
        let deep = format!("x,y,{}", "(".repeat(200) + "z" + &")".repeat(200));
        assert!(parse_symmetry_operation(&deep).is_err());
    }

    #[test]
    fn operation_predicates_and_centering() {
        let mirror = parse_symmetry_operation("x,-y,z").unwrap();
        assert_eq!(mirror.order(), 2);
        assert!(mirror.has_inversion());
        let four = parse_symmetry_operation("-y,x,z").unwrap();
        assert_eq!(four.order(), 4);
        assert!(!four.has_inversion());
        let three = parse_symmetry_operation("-y,x-y,z").unwrap();
        assert_eq!(three.order(), 3);
        let six = parse_symmetry_operation("x-y,x,z").unwrap();
        assert_eq!(six.order(), 6);
        let inversion = parse_symmetry_operation("-x,-y,-z").unwrap();
        assert!(inversion.has_inversion());
        assert_eq!(inversion.order(), 2);
        assert!(!inversion.is_identity());

        let centering = parse_symmetry_operation("x+1/2,y+1/2,z").unwrap();
        assert!(centering.is_centering());
        assert!(!centering.is_identity());
        let identity_with_integer_shift = parse_symmetry_operation("x+1,y,z").unwrap();
        assert!(identity_with_integer_shift.is_identity());
        assert!(!identity_with_integer_shift.is_centering());

        let ops = space_group_operations_for_setting(space_group_default_setting(225) as usize);
        assert_eq!(centering_type(&ops), 'F');
        let ops = space_group_operations_for_setting(space_group_default_setting(229) as usize);
        assert_eq!(centering_type(&ops), 'I');
        let ops = space_group_operations_for_setting(space_group_default_setting(1) as usize);
        assert_eq!(centering_type(&ops), 'P');
        let ops = space_group_operations_for_setting(space_group_default_setting(166) as usize);
        assert_eq!(centering_type(&ops), 'R');
        // IT 63 defaults to Cmcm (C-centred); the A-centred Amma setting is a
        // non-default setting of the same group.
        let ops = space_group_operations_for_setting(space_group_default_setting(63) as usize);
        assert_eq!(centering_type(&ops), 'C');
        let amma = space_group_setting_from_hall("-A 2a 2a");
        assert!(amma >= 0 && space_group_setting_it_number(amma as usize) == 63);
        let ops = space_group_operations_for_setting(amma as usize);
        assert_eq!(centering_type(&ops), 'A');

        assert_eq!(centering_translations('P'), vec![DVec3::ZERO]);
        assert_eq!(centering_translations('F').len(), 4);
        assert_eq!(centering_translations('R').len(), 3);
        assert_eq!(centering_translations('I')[1], DVec3::new(0.5, 0.5, 0.5));
    }

    #[test]
    fn same_operation_wraps_translations() {
        let a = parse_symmetry_operation("x+1/2,y,z").unwrap();
        let mut b = a.clone();
        b.t[0] = -0.5 + 1e-9;
        assert!(same_operation(&a, &b, 1e-4));
        b.t[0] = 0.25;
        assert!(!same_operation(&a, &b, 1e-4));
        b.t[0] = f64::NAN;
        assert!(!same_operation(&a, &b, 1e-4));
    }

    #[test]
    fn labels_are_human_readable() {
        let setting = space_group_default_setting(225) as usize;
        assert!(space_group_setting_label(setting).contains("Fm-3m"));
        let settings = space_group_settings_for_number(227);
        assert!(settings
            .iter()
            .any(|&s| space_group_setting_label(s).contains("(choice 2)")));
        assert_eq!(space_group_setting_label(9999), "");
        assert_eq!(space_group_default_setting(0), -1);
        assert_eq!(space_group_default_setting(231), -1);
    }
}
