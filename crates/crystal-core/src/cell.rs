//! Unit-cell geometry and periodic-connection primitives.
//! Axis convention (right-handed, Y up): a -> +X, b in XZ plane, c mostly +Y.

use crate::math::{clamp_f64, DMat3, DVec3, IVec3, DEG_TO_RAD, RAD_TO_DEG};

const MIN_VOLUME: f64 = 1e-9;
const SINGULARITY_EPSILON: f64 = 1e-10;
const MAX_SHIFT_BOX_CELLS: i64 = 4_000_000;
const MAX_SHIFT: f64 = 1.0e9;

#[inline]
fn snap_zero(value: f64) -> f64 {
    if value.abs() < 1e-15 {
        0.0
    } else {
        value
    }
}

fn clamp_shift(value: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    clamp_f64(value, -MAX_SHIFT, MAX_SHIFT).round() as i64
}

fn shift_bounds(cell: &Cell, fd: DVec3, radius: f64) -> ([i64; 3], [i64; 3]) {
    let mut lo = [0i64; 3];
    let mut hi = [0i64; 3];
    for i in 0..3 {
        let reciprocal_length = cell.reciprocal_vector(i).length();
        let bound = (radius + 1e-9) * reciprocal_length + 1e-9;
        let center = -fd[i];
        if !center.is_finite() || !bound.is_finite() {
            lo[i] = 0;
            hi[i] = 0;
            continue;
        }
        let lo_val = clamp_f64((center - bound).ceil(), -MAX_SHIFT, MAX_SHIFT);
        let hi_val = clamp_f64((center + bound).floor(), -MAX_SHIFT, MAX_SHIFT);
        lo[i] = lo_val as i64;
        hi[i] = hi_val as i64;
        if hi[i] < lo[i] {
            lo[i] = clamp_shift(center);
            hi[i] = lo[i];
        }
    }
    (lo, hi)
}

fn limit_box(lo: &mut [i64; 3], hi: &mut [i64; 3]) {
    loop {
        let nx = (hi[0] - lo[0]) as f64 + 1.0;
        let ny = (hi[1] - lo[1]) as f64 + 1.0;
        let nz = (hi[2] - lo[2]) as f64 + 1.0;
        if nx * ny * nz <= MAX_SHIFT_BOX_CELLS as f64 {
            return;
        }
        let mut shrunk = false;
        for i in 0..3 {
            let width = hi[i] - lo[i] + 1;
            if width <= 1 {
                continue;
            }
            let keep = (width / 2).max(1);
            let trim = (width - keep) / 2;
            lo[i] += trim;
            hi[i] -= width - keep - trim;
            shrunk = true;
        }
        if !shrunk {
            return;
        }
    }
}

/// Unit cell with lattice matrix, reciprocal helpers and exact periodic searches.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub valid: bool,
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    pub av: DVec3,
    pub bv: DVec3,
    pub cv: DVec3,
    pub to_cart: DMat3,
    pub to_frac: DMat3,
    pub volume: f64,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            valid: false,
            a: 1.0,
            b: 1.0,
            c: 1.0,
            alpha: 90.0,
            beta: 90.0,
            gamma: 90.0,
            av: DVec3::new(1.0, 0.0, 0.0),
            bv: DVec3::new(0.0, 0.0, -1.0),
            cv: DVec3::new(0.0, 1.0, 0.0),
            to_cart: DMat3::identity(),
            to_frac: DMat3::identity(),
            volume: 1.0,
        }
    }
}

impl Cell {
    pub fn set_from_parameters(
        &mut self,
        a: f64,
        b: f64,
        c: f64,
        alpha: f64,
        beta: f64,
        gamma: f64,
    ) -> Result<(), String> {
        if ![a, b, c, alpha, beta, gamma].iter().all(|v| v.is_finite()) {
            return Err("unit-cell parameters must be finite numbers".into());
        }
        if !(a > 0.0) || !(b > 0.0) || !(c > 0.0) {
            return Err("unit-cell edge lengths must be positive".into());
        }
        if !(alpha > 0.0 && alpha < 180.0)
            || !(beta > 0.0 && beta < 180.0)
            || !(gamma > 0.0 && gamma < 180.0)
        {
            return Err("unit-cell angles must lie strictly between 0 and 180 degrees".into());
        }
        let ca = snap_zero((alpha * DEG_TO_RAD).cos());
        let cb = snap_zero((beta * DEG_TO_RAD).cos());
        let cg = snap_zero((gamma * DEG_TO_RAD).cos());
        let sg = snap_zero((gamma * DEG_TO_RAD).sin());
        if sg.abs() < SINGULARITY_EPSILON {
            return Err("unit-cell angle gamma is degenerate".into());
        }
        let cx = c * cb;
        let h = c * (ca - cb * cg) / sg;
        let height_sq = c * c - cx * cx - h * h;
        let cy = height_sq.max(0.0).sqrt();
        let a_vec = DVec3::new(a, 0.0, 0.0);
        let b_vec = DVec3::new(b * cg, 0.0, -b * sg);
        let c_vec = DVec3::new(cx, cy, -h);
        let cart = DMat3::from_columns(a_vec, b_vec, c_vec);
        let volume_candidate = cart.determinant().abs();
        if !volume_candidate.is_finite() || !(volume_candidate > MIN_VOLUME) {
            return Err("the unit-cell parameters do not span a valid cell (zero volume)".into());
        }
        let inverse = cart
            .inverse()
            .ok_or_else(|| "the unit-cell lattice matrix is singular".to_string())?;
        self.a = a;
        self.b = b;
        self.c = c;
        self.alpha = alpha;
        self.beta = beta;
        self.gamma = gamma;
        self.av = a_vec;
        self.bv = b_vec;
        self.cv = c_vec;
        self.to_cart = cart;
        self.to_frac = inverse;
        self.volume = volume_candidate;
        self.valid = true;
        Ok(())
    }

    pub fn set_from_vectors(
        &mut self,
        a_vec: DVec3,
        b_vec: DVec3,
        c_vec: DVec3,
    ) -> Result<(), String> {
        if !a_vec.is_finite() || !b_vec.is_finite() || !c_vec.is_finite() {
            return Err("lattice vectors must be finite numbers".into());
        }
        let det = a_vec.dot(b_vec.cross(c_vec));
        if !det.is_finite() || !(det > MIN_VOLUME) {
            return Err(
                "lattice vectors must form a right-handed frame (positive determinant)".into(),
            );
        }
        let a_length = a_vec.length();
        let b_length = b_vec.length();
        let c_length = c_vec.length();
        if !(a_length > MIN_VOLUME) || !(b_length > MIN_VOLUME) || !(c_length > MIN_VOLUME) {
            return Err("lattice vectors must have non-zero length".into());
        }
        let cart = DMat3::from_columns(a_vec, b_vec, c_vec);
        let inverse = cart
            .inverse()
            .ok_or_else(|| "the unit-cell lattice matrix is singular".to_string())?;
        self.av = a_vec;
        self.bv = b_vec;
        self.cv = c_vec;
        self.to_cart = cart;
        self.to_frac = inverse;
        self.volume = det;
        self.a = a_length;
        self.b = b_length;
        self.c = c_length;
        self.alpha = (b_vec.dot(c_vec) / (b_length * c_length))
            .clamp(-1.0, 1.0)
            .acos()
            * RAD_TO_DEG;
        self.beta = (a_vec.dot(c_vec) / (a_length * c_length))
            .clamp(-1.0, 1.0)
            .acos()
            * RAD_TO_DEG;
        self.gamma = (a_vec.dot(b_vec) / (a_length * b_length))
            .clamp(-1.0, 1.0)
            .acos()
            * RAD_TO_DEG;
        self.valid = true;
        Ok(())
    }

    pub fn set_orthogonal(&mut self, a: f64, b: f64, c: f64) {
        if self.set_from_parameters(a, b, c, 90.0, 90.0, 90.0).is_err() {
            *self = Cell::default();
            let aa = if a.is_finite() && a > 1e-6 { a } else { 1e-6 };
            let bb = if b.is_finite() && b > 1e-6 { b } else { 1e-6 };
            let cc = if c.is_finite() && c > 1e-6 { c } else { 1e-6 };
            self.a = aa;
            self.b = bb;
            self.c = cc;
            self.av = DVec3::new(aa, 0.0, 0.0);
            self.bv = DVec3::new(0.0, 0.0, -bb);
            self.cv = DVec3::new(0.0, cc, 0.0);
            self.to_cart = DMat3::from_columns(self.av, self.bv, self.cv);
            if let Some(inv) = self.to_cart.inverse() {
                self.to_frac = inv;
            }
            self.volume = aa * bb * cc;
            self.alpha = 90.0;
            self.beta = 90.0;
            self.gamma = 90.0;
            self.valid = self.volume > MIN_VOLUME;
        }
    }

    pub fn is_orthogonal(&self, tolerance: f64) -> bool {
        if !self.valid {
            return false;
        }
        let tol = tolerance.abs();
        let ab = self.av.normalized().dot(self.bv.normalized());
        let ac = self.av.normalized().dot(self.cv.normalized());
        let bc = self.bv.normalized().dot(self.cv.normalized());
        ab.abs() <= tol && ac.abs() <= tol && bc.abs() <= tol
    }

    pub fn is_hexagonal(&self, tolerance: f64) -> bool {
        if !self.valid {
            return false;
        }
        let tol = tolerance.abs();
        let ab = self.av.normalized().dot(self.bv.normalized());
        let ac = self.av.normalized().dot(self.cv.normalized());
        let bc = self.bv.normalized().dot(self.cv.normalized());
        (ab + 0.5).abs() <= tol && ac.abs() <= tol && bc.abs() <= tol
    }

    pub fn reciprocal(&self) -> DMat3 {
        let det = self.av.dot(self.bv.cross(self.cv));
        if !det.is_finite() || det.abs() < 1e-14 {
            return DMat3::identity();
        }
        let scale = 1.0 / det;
        DMat3::from_columns(
            self.bv.cross(self.cv) * scale,
            self.cv.cross(self.av) * scale,
            self.av.cross(self.bv) * scale,
        )
    }

    pub fn reciprocal_vector(&self, axis: usize) -> DVec3 {
        let det = self.av.dot(self.bv.cross(self.cv));
        if !det.is_finite() || det.abs() < 1e-14 {
            return DVec3::ZERO;
        }
        let scale = 1.0 / det;
        match axis {
            0 => self.bv.cross(self.cv) * scale,
            1 => self.cv.cross(self.av) * scale,
            2 => self.av.cross(self.bv) * scale,
            _ => DVec3::ZERO,
        }
    }

    #[inline]
    pub fn to_cart(&self, frac: DVec3) -> DVec3 {
        self.to_cart * frac
    }

    #[inline]
    pub fn to_frac(&self, cart: DVec3) -> DVec3 {
        self.to_frac * cart
    }

    pub fn wrap_fractional(&self, frac: DVec3) -> (DVec3, IVec3) {
        let mut out = [0.0f64; 3];
        let mut shift = [0i32; 3];
        for i in 0..3 {
            let value = if frac[i].is_finite() { frac[i] } else { 0.0 };
            let mut base = value.floor();
            let mut wrapped = value - base;
            if wrapped >= 1.0 {
                wrapped -= 1.0;
                base += 1.0;
            } else if wrapped < 0.0 {
                wrapped += 1.0;
                base -= 1.0;
            }
            if wrapped >= 1.0 - 1e-15 {
                wrapped = 0.0;
                base += 1.0;
            }
            out[i] = wrapped;
            shift[i] = clamp_f64(base, -MAX_SHIFT, MAX_SHIFT) as i32;
        }
        (
            DVec3::from_array(out),
            IVec3::new(shift[0], shift[1], shift[2]),
        )
    }

    /// Minimum-image displacement `to - from` with an optional applied shift.
    pub fn minimum_image(&self, from_cart: DVec3, to_cart: DVec3) -> (DVec3, IVec3) {
        let delta = to_cart - from_cart;
        if !self.valid {
            return (delta, IVec3::ZERO);
        }
        let fd = self.to_frac * delta;
        if !fd.is_finite() {
            return (delta, IVec3::ZERO);
        }
        let base = [clamp_shift(-fd.x), clamp_shift(-fd.y), clamp_shift(-fd.z)];
        let mut best = delta
            + self.av * (base[0] as f64)
            + self.bv * (base[1] as f64)
            + self.cv * (base[2] as f64);
        let mut best_sq = best.length_sq();
        let (mut lo, mut hi) = shift_bounds(self, fd, best_sq.sqrt());
        limit_box(&mut lo, &mut hi);
        let mut best_shift = base;
        for nz in lo[2]..=hi[2] {
            let base_z = self.cv * (nz as f64);
            for ny in lo[1]..=hi[1] {
                let base_yz = base_z + self.bv * (ny as f64);
                for nx in lo[0]..=hi[0] {
                    let candidate = delta + self.av * (nx as f64) + base_yz;
                    let length_sq = candidate.length_sq();
                    if length_sq < best_sq {
                        best_sq = length_sq;
                        best = candidate;
                        best_shift = [nx, ny, nz];
                    }
                }
            }
        }
        (
            best,
            IVec3::new(
                best_shift[0] as i32,
                best_shift[1] as i32,
                best_shift[2] as i32,
            ),
        )
    }

    /// All lattice shifts `n` with `|to + n - from| <= cutoff`, sorted by distance.
    pub fn enumerate_shifts(&self, from_cart: DVec3, to_cart: DVec3, cutoff: f64) -> Vec<IVec3> {
        let mut result = Vec::new();
        if !(cutoff >= 0.0) || !cutoff.is_finite() {
            return result;
        }
        let delta = to_cart - from_cart;
        if !self.valid {
            if delta.length() <= cutoff {
                result.push(IVec3::ZERO);
            }
            return result;
        }
        let fd = self.to_frac * delta;
        if !fd.is_finite() {
            return result;
        }
        let (mut lo, mut hi) = shift_bounds(self, fd, cutoff);
        limit_box(&mut lo, &mut hi);
        let limit_sq = (cutoff + 1e-9) * (cutoff + 1e-9);
        let mut found: Vec<(f64, IVec3)> = Vec::new();
        for iz in lo[2]..=hi[2] {
            let base_z = self.cv * (iz as f64);
            for iy in lo[1]..=hi[1] {
                let base_yz = base_z + self.bv * (iy as f64);
                for ix in lo[0]..=hi[0] {
                    let candidate = delta + self.av * (ix as f64) + base_yz;
                    let length_sq = candidate.length_sq();
                    if length_sq <= limit_sq {
                        found.push((length_sq, IVec3::new(ix as i32, iy as i32, iz as i32)));
                    }
                }
            }
        }
        found.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        result.extend(found.into_iter().map(|(_, shift)| shift));
        result
    }

    pub fn center(&self) -> DVec3 {
        self.to_cart * DVec3::new(0.5, 0.5, 0.5)
    }

    pub fn corners(&self) -> [DVec3; 8] {
        let mut out = [DVec3::ZERO; 8];
        let mut index = 0;
        for z in 0..=1 {
            for y in 0..=1 {
                for x in 0..=1 {
                    out[index] = self.to_cart * DVec3::new(x as f64, y as f64, z as f64);
                    index += 1;
                }
            }
        }
        out
    }

    pub fn edge_vectors(&self) -> [DVec3; 3] {
        [self.av, self.bv, self.cv]
    }

    pub fn diagonal(&self) -> f64 {
        (self.to_cart * DVec3::new(1.0, 1.0, 1.0)).length()
    }
}

/// Canonicalizes a bond so the same periodic edge is never recorded twice.
pub fn canonical_bond_order(a: &mut i32, b: &mut i32, shift: &mut IVec3) {
    if *a > *b {
        std::mem::swap(a, b);
        *shift = -*shift;
        return;
    }
    if *a != *b {
        return;
    }
    if shift.x != 0 {
        if shift.x < 0 {
            *shift = -*shift;
        }
        return;
    }
    if shift.y != 0 {
        if shift.y < 0 {
            *shift = -*shift;
        }
        return;
    }
    if shift.z < 0 {
        *shift = -*shift;
    }
}

/// Minimum-image distance between two fractional coordinates, in Angstrom.
pub fn periodic_distance(cell: &Cell, frac_a: DVec3, frac_b: DVec3) -> f64 {
    let cart_a = cell.to_cart(frac_a);
    let cart_b = cell.to_cart(frac_b);
    if !cell.valid {
        return (cart_b - cart_a).length();
    }
    cell.minimum_image(cart_a, cart_b).0.length()
}
