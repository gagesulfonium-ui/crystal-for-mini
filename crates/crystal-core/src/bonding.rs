//! Periodic bond inference and manual bond editing.
//!
//! Direct port of the crystal++ 1.7.0 `Bonding.cpp` engine:
//!
//! 1. exact lattice-shift enumeration for arbitrary triclinic cells (no
//!    minimum-image shortcut that would miss long bonds);
//! 2. per-pair covalent radii with a tolerance band, a hard lower bound and an
//!    extra ionic (Shannon) window for cation-anion contacts;
//! 3. chemical valence saturation by normalised bond length, keeping ties at
//!    the cap boundary so symmetric coordination shells are never cut in half;
//! 4. disorder awareness: mutually exclusive disorder groups never bond;
//! 5. oxyanion cleanup (sulfate/carbonate/phosphate/silicate centres bond only
//!    through oxygen, never directly to metals);
//! 6. optional hydrogen bonds recorded with order 0.
//!
//! The search uses a fractional (periodic) or Cartesian (cluster) cell list so
//! large cells stay near-linear. Everything is safe Rust with explicit bounds.

use crate::cell::canonical_bond_order;
use crate::elements::get_element;
use crate::math::{DVec3, IVec3};
use crate::structure::{bond_flags, sites_are_disordered, Bond, Structure};
use std::collections::HashSet;
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct BondingOptions {
    pub tolerance: f32,
    pub min_factor: f32,
    pub h_bond_min: f32,
    pub h_bond_max: f32,
    pub respect_disorder: bool,
    pub include_hydrogen_bonds: bool,
    pub valence_saturation: bool,
    pub extra_coordination: i32,
}

impl Default for BondingOptions {
    fn default() -> Self {
        Self {
            tolerance: 1.18,
            min_factor: 0.55,
            h_bond_min: 2.20,
            h_bond_max: 3.30,
            respect_disorder: true,
            include_hydrogen_bonds: false,
            valence_saturation: true,
            extra_coordination: 1,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct BondingReport {
    pub candidates: usize,
    pub accepted: usize,
    pub rejected_short: usize,
    pub rejected_long: usize,
    pub rejected_disorder: usize,
    pub capped_by_valence: usize,
    pub hydrogen_bonds: usize,
    pub unbonded_atoms: usize,
    pub elapsed_ms: f64,
    pub summary: String,
}

// Hard safety cap for the unit-cell bond table (matches the C++ engine).
const MAX_BONDS: usize = 2_000_000;
const FRACTIONAL_BUCKET_CAP: i32 = 64;
const CARTESIAN_BUCKET_CAP: i32 = 96;
const SHIFT_LIMIT: i32 = 10_000;

// ------------------------------------------------------------------ chemistry tables

#[inline]
fn clamp_int(value: i32, lo: i32, hi: i32) -> i32 {
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

#[inline]
fn clamp_f32(value: f32, lo: f32, hi: f32) -> f32 {
    if !value.is_finite() {
        return lo;
    }
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

#[inline]
fn element_radius(z: i32) -> f32 {
    let info = get_element(z);
    let mut radius = info.covalent_radius as f32;
    if !(radius > 0.05) || !radius.is_finite() {
        radius = 0.77;
    }
    clamp_f32(radius, 0.20, 2.60)
}

/// Effective ionic radii (Shannon, six-coordinate unless noted) for common
/// cations. Used only as a second acceptance window for cation-anion contacts.
fn cation_radius(z: i32) -> f32 {
    match z {
        3 => 0.76,
        4 => 0.45,
        5 => 0.27,
        11 => 1.02,
        12 => 0.72,
        13 => 0.535,
        19 => 1.38,
        20 => 1.00,
        21 => 0.745,
        22 => 0.605,
        23 => 0.64,
        24 => 0.615,
        25 => 0.83,
        26 => 0.645,
        27 => 0.745,
        28 => 0.69,
        29 => 0.73,
        30 => 0.74,
        31 => 0.62,
        32 => 0.73,
        37 => 1.52,
        38 => 1.18,
        39 => 0.90,
        40 => 0.72,
        41 => 0.64,
        42 => 0.65,
        44 => 0.62,
        45 => 0.665,
        46 => 0.86,
        47 => 1.15,
        48 => 0.95,
        49 => 0.80,
        50 => 0.69,
        51 => 0.76,
        52 => 0.56,
        55 => 1.67,
        56 => 1.35,
        57 => 1.032,
        58 => 1.01,
        59 => 0.99,
        60 => 0.983,
        62 => 0.958,
        63 => 0.947,
        64 => 0.938,
        65 => 0.923,
        66 => 0.912,
        67 => 0.901,
        68 => 0.890,
        69 => 0.880,
        70 => 0.868,
        71 => 0.861,
        72 => 0.71,
        73 => 0.64,
        74 => 0.66,
        75 => 0.63,
        76 => 0.63,
        77 => 0.625,
        78 => 0.625,
        79 => 0.85,
        80 => 1.02,
        81 => 1.50,
        82 => 1.19,
        83 => 1.03,
        90 => 1.05,
        92 => 1.00,
        _ => 0.0,
    }
}

fn anion_radius(z: i32) -> f32 {
    match z {
        7 => 1.46,
        8 => 1.40,
        9 => 1.33,
        15 => 2.12,
        16 => 1.84,
        17 => 1.81,
        34 => 1.98,
        35 => 1.96,
        53 => 2.20,
        _ => 0.0,
    }
}

fn ionic_radius_sum(zi: i32, zj: i32) -> Option<f64> {
    let ri = cation_radius(zi) as f64;
    let rj = cation_radius(zj) as f64;
    let ai = anion_radius(zi) as f64;
    let aj = anion_radius(zj) as f64;
    if ri > 0.0 && aj > 0.0 {
        return Some(ri + aj);
    }
    if rj > 0.0 && ai > 0.0 {
        return Some(rj + ai);
    }
    None
}

fn is_metal_like(z: i32) -> bool {
    if z == 1 {
        return false;
    }
    let info = get_element(z);
    info.electronegativity > 0.0 && info.electronegativity < 2.0
}

/// Oxyanion formers: S/P/C/N/B/Si/As/Se.
fn is_oxyanion_former(z: i32) -> bool {
    matches!(z, 5 | 6 | 7 | 14 | 15 | 16 | 33 | 34)
}

fn is_hydrogen_bond_acceptor(z: i32) -> bool {
    matches!(z, 7 | 8 | 9)
}

/// Alkali and alkaline-earth cations.
fn is_ionic_cation(z: i32) -> bool {
    matches!(z, 3 | 4 | 11 | 12 | 19 | 20 | 37 | 38 | 55 | 56 | 87 | 88)
}

fn is_anion(z: i32) -> bool {
    matches!(z, 7 | 8 | 9 | 15 | 16 | 17 | 34 | 35 | 53)
}

/// Rounds a coordinate into `[0, 1)` without ever producing `1.0` for values
/// that only round up to an integer.
#[inline]
fn wrap_frac01(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let wrapped = value - value.floor();
    if !(0.0..1.0).contains(&wrapped) {
        0.0
    } else {
        wrapped
    }
}

/// Typical maximum coordination used by the valence saturation pass. The
/// values are deliberately generous: the cap only removes implausible long
/// contacts. `0` disables the cap (noble gases); the caller substitutes 12.
pub fn max_coordination_for_element(z: i32) -> i32 {
    if !(1..=118).contains(&z) {
        return 4; // unknown element: harmless fallback
    }
    match z {
        1 => return 1,   // H
        5 => return 4,   // B
        6 => return 4,   // C
        7 => return 4,   // N
        8 => return 4,   // O
        9 => return 2,   // F
        13 => return 6,  // Al
        14 => return 4,  // Si
        15 => return 6,  // P
        16 => return 6,  // S
        17 => return 6,  // Cl (ionic chlorides are six-coordinate, e.g. NaCl)
        31 => return 6,  // Ga
        32 => return 4,  // Ge
        33 => return 6,  // As
        34 => return 6,  // Se
        35 => return 3,  // Br
        49 => return 6,  // In
        50 => return 6,  // Sn
        51 => return 6,  // Sb
        52 => return 6,  // Te
        53 => return 3,  // I
        81 => return 6,  // Tl
        82 => return 12, // Pb (anglesite/barite-group is 12-coordinate)
        83 => return 6,  // Bi
        84 => return 6,  // Po
        85 => return 1,  // At
        _ => {}
    }
    // Noble gases: no chemistry in this model.
    if matches!(z, 2 | 10 | 18 | 36 | 54 | 86 | 118) {
        return 0;
    }
    // Alkali and alkaline-earth metals.
    if matches!(z, 3 | 11 | 19 | 37 | 55 | 87) {
        return 8;
    }
    if matches!(z, 4 | 12) {
        return 6; // Be, Mg
    }
    if z == 20 {
        return 10; // Ca
    }
    if z == 38 {
        return 12; // Sr
    }
    if matches!(z, 56 | 88) {
        return 12; // Ba, Ra
    }
    // Transition metals, lanthanides and actinides.
    if (21..=30).contains(&z)
        || (39..=48).contains(&z)
        || (57..=80).contains(&z)
        || (89..=112).contains(&z)
    {
        return 12;
    }
    6
}

// ------------------------------------------------------------------ engine

struct Engine<'a> {
    tolerance: f32,
    min_factor: f32,
    extra_coordination: i32,
    zs: Vec<i32>,
    radius: Vec<f32>,
    frac: Vec<DVec3>,
    cart: Vec<DVec3>,
    periodic: bool,
    av: DVec3,
    bv: DVec3,
    cv: DVec3,
    recip: [DVec3; 3],
    recip_len: [f64; 3],
    any_disorder: bool,
    site_count: usize,
    has_anion: bool,
    structure: &'a Structure,
    bonds: Vec<Bond>,
    seen: HashSet<(i32, i32, i32, i32, i32)>,
    rep: BondingReport,
}

impl<'a> Engine<'a> {
    fn disordered(&self, i: usize, j: usize) -> bool {
        if !self.any_disorder || i == j {
            return false;
        }
        let site_a = self.structure.atoms[i].site;
        let site_b = self.structure.atoms[j].site;
        if site_a >= self.site_count || site_b >= self.site_count {
            return false;
        }
        sites_are_disordered(&self.structure.sites[site_a], &self.structure.sites[site_b])
    }

    fn accept_bond(&mut self, i: usize, j: usize, nx: i32, ny: i32, nz: i32, distance: f64) {
        // Non-finite distances can only come from corrupt coordinates; never
        // record them in the bond table.
        if !distance.is_finite() {
            return;
        }
        let mut a = i as i32;
        let mut b = j as i32;
        let mut shift = IVec3::new(nx, ny, nz);
        canonical_bond_order(&mut a, &mut b, &mut shift);
        let key = (a, b, shift.x, shift.y, shift.z);
        if !self.seen.insert(key) {
            return;
        }
        if self.bonds.len() >= MAX_BONDS {
            return;
        }
        let flags = if shift.x != 0 || shift.y != 0 || shift.z != 0 {
            bond_flags::IMAGE
        } else {
            0
        };
        self.bonds.push(Bond {
            a: a.max(0) as usize,
            b: b.max(0) as usize,
            shift,
            length: distance as f32,
            order: 1,
            flags,
        });
    }

    fn process_pair(&mut self, i: usize, j: usize) {
        let zi = self.zs[i];
        let zj = self.zs[j];
        let radius_sum = self.radius[i] as f64 + self.radius[j] as f64;
        let mut max_cut = self.tolerance as f64 * radius_sum;
        let min_cut = self.min_factor as f64 * radius_sum;
        if let Some(ionic_sum) = ionic_radius_sum(zi, zj) {
            let ionic_max = self.tolerance as f64 * ionic_sum + 0.28;
            if ionic_max > max_cut {
                max_cut = ionic_max;
            }
        }
        if !(max_cut > 0.25) {
            return;
        }
        if self.disordered(i, j) {
            self.rep.rejected_disorder += 1;
            return;
        }
        if self.has_anion && is_metal_like(zi) && is_metal_like(zj) {
            self.rep.rejected_long += 1;
            return;
        }
        let delta = self.cart[j] - self.cart[i];
        if !delta.is_finite() || !self.frac[i].is_finite() || !self.frac[j].is_finite() {
            // Corrupt (non-finite) coordinates never yield a bond.
            self.rep.candidates += 1;
            self.rep.rejected_long += 1;
            return;
        }
        if !self.periodic {
            let d2 = delta.length_sq();
            self.rep.candidates += 1;
            if d2 > max_cut * max_cut {
                self.rep.rejected_long += 1;
                return;
            }
            if d2 < min_cut * min_cut {
                self.rep.rejected_short += 1;
                return;
            }
            self.accept_bond(i, j, 0, 0, 0, d2.sqrt());
            return;
        }

        // Exact lower bound for the distance to the nearest lattice image.
        let df = self.frac[j] - self.frac[i];
        let mut lower_bound = 0.0f64;
        for k in 0..3 {
            let nearest = df[k] - df[k].round();
            let bound = nearest.abs() / self.recip_len[k];
            if bound > lower_bound {
                lower_bound = bound;
            }
        }
        if lower_bound > max_cut {
            self.rep.candidates += 1;
            self.rep.rejected_long += 1;
            return;
        }
        self.rep.candidates += 1;

        let mut lo = [0i32; 3];
        let mut hi = [0i32; 3];
        for k in 0..3 {
            let centre = -self.recip[k].dot(delta);
            let half_width = (max_cut + 1e-9) * self.recip_len[k] + 1e-9;
            lo[k] = clamp_int(
                (centre - half_width).ceil() as i32,
                -SHIFT_LIMIT,
                SHIFT_LIMIT,
            );
            hi[k] = clamp_int(
                (centre + half_width).floor() as i32,
                -SHIFT_LIMIT,
                SHIFT_LIMIT,
            );
        }
        let max_sq = max_cut * max_cut;
        let min_sq = min_cut * min_cut;
        for nz in lo[2]..=hi[2] {
            let base_z = self.cv * (nz as f64);
            for ny in lo[1]..=hi[1] {
                let base_yz = base_z + self.bv * (ny as f64);
                for nx in lo[0]..=hi[0] {
                    if i == j && nx == 0 && ny == 0 && nz == 0 {
                        continue;
                    }
                    let shifted = delta + self.av * (nx as f64) + base_yz;
                    let d2 = shifted.length_sq();
                    if d2 > max_sq {
                        self.rep.rejected_long += 1;
                        continue;
                    }
                    if d2 < min_sq {
                        self.rep.rejected_short += 1;
                        continue;
                    }
                    self.accept_bond(i, j, nx, ny, nz, d2.sqrt());
                }
            }
        }
    }
}

#[inline]
fn wrap_index(value: i32, count: i32) -> i32 {
    if count <= 0 {
        return 0;
    }
    let m = value % count;
    if m < 0 {
        m + count
    } else {
        m
    }
}

/// Bucket offsets covering every image within `radius` of a bucket centre.
fn fill_offsets(
    bins: [i32; 3],
    periodic: bool,
    cart_step: [f64; 3],
    recip_len: [f64; 3],
    radius: f64,
) -> [Vec<i32>; 3] {
    let mut offsets: [Vec<i32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for k in 0..3 {
        let axis_bins = bins[k];
        if axis_bins <= 1 {
            offsets[k].push(0);
            continue;
        }
        if !periodic {
            let span = radius / cart_step[k];
            let mut expand = span.ceil() as i32;
            if expand < 1 {
                expand = 1;
            }
            if expand > axis_bins {
                expand = axis_bins;
            }
            offsets[k].reserve((2 * expand + 1) as usize);
            for v in -expand..=expand {
                offsets[k].push(v);
            }
            continue;
        }
        let span = radius * recip_len[k] * (axis_bins as f64);
        let mut expand = span.ceil() as i32;
        if expand < 1 {
            expand = 1;
        }
        if 2 * expand + 1 >= axis_bins {
            offsets[k].reserve(axis_bins as usize);
            for v in 0..axis_bins {
                offsets[k].push(v);
            }
        } else {
            offsets[k].reserve((2 * expand + 1) as usize);
            for v in -expand..=expand {
                offsets[k].push(v);
            }
        }
    }
    offsets
}

struct CellList {
    periodic: bool,
    bins: [i32; 3],
    atom_bucket: Vec<i32>,
    bucket_start: Vec<i32>,
    bucket_atoms: Vec<i32>,
    cart_step: [f64; 3],
}

impl CellList {
    fn build(engine: &Engine<'_>, max_cutoff: f64) -> Self {
        let atom_count = engine.zs.len();
        let periodic = engine.periodic;
        let mut bins = [1i32; 3];
        let mut cart_step = [1.0f64; 3];
        let mut atom_bucket = vec![0i32; atom_count];
        if periodic {
            let mut max_axis = (atom_count as f64 * 8.0).cbrt() as i32;
            max_axis = clamp_int(max_axis, 8, FRACTIONAL_BUCKET_CAP);
            for k in 0..3 {
                let spacing = 1.0 / engine.recip_len[k];
                bins[k] = clamp_int((spacing / max_cutoff).floor() as i32, 1, max_axis);
            }
            let total = bins[0] as usize * bins[1] as usize * bins[2] as usize;
            let mut bucket_start = vec![0i32; total + 1];
            for i in 0..atom_count {
                let x = clamp_int(
                    (wrap_frac01(engine.frac[i].x) * bins[0] as f64) as i32,
                    0,
                    bins[0] - 1,
                );
                let y = clamp_int(
                    (wrap_frac01(engine.frac[i].y) * bins[1] as f64) as i32,
                    0,
                    bins[1] - 1,
                );
                let z = clamp_int(
                    (wrap_frac01(engine.frac[i].z) * bins[2] as f64) as i32,
                    0,
                    bins[2] - 1,
                );
                let bucket = (z * bins[1] + y) * bins[0] + x;
                atom_bucket[i] = bucket;
                bucket_start[bucket as usize + 1] += 1;
            }
            for b in 0..total {
                bucket_start[b + 1] += bucket_start[b];
            }
            let mut bucket_atoms = vec![0i32; atom_count];
            let mut cursor = bucket_start[..total].to_vec();
            for i in 0..atom_count {
                let bucket = atom_bucket[i] as usize;
                bucket_atoms[cursor[bucket] as usize] = i as i32;
                cursor[bucket] += 1;
            }
            Self {
                periodic,
                bins,
                atom_bucket,
                bucket_start,
                bucket_atoms,
                cart_step,
            }
        } else {
            let mut lo = DVec3::splat(f64::MAX);
            let mut hi = DVec3::splat(f64::MIN);
            for p in &engine.cart {
                lo.x = lo.x.min(p.x);
                lo.y = lo.y.min(p.y);
                lo.z = lo.z.min(p.z);
                hi.x = hi.x.max(p.x);
                hi.y = hi.y.max(p.y);
                hi.z = hi.z.max(p.z);
            }
            let cell_size = max_cutoff.max(0.5);
            let mut cart_lo = [0.0f64; 3];
            let lo_arr = [lo.x, lo.y, lo.z];
            let hi_arr = [hi.x, hi.y, hi.z];
            for k in 0..3 {
                let extent = (hi_arr[k] - lo_arr[k]).max(0.0);
                bins[k] = clamp_int((extent / cell_size).ceil() as i32, 1, CARTESIAN_BUCKET_CAP);
                cart_lo[k] = lo_arr[k];
                cart_step[k] = if extent > 1e-9 {
                    extent / bins[k] as f64
                } else {
                    1.0
                };
            }
            let total = bins[0] as usize * bins[1] as usize * bins[2] as usize;
            let mut bucket_start = vec![0i32; total + 1];
            for i in 0..atom_count {
                let mut bucket_coord = [0i32; 3];
                let p = engine.cart[i];
                let coords = [p.x, p.y, p.z];
                for k in 0..3 {
                    bucket_coord[k] = clamp_int(
                        ((coords[k] - cart_lo[k]) / cart_step[k]).floor() as i32,
                        0,
                        bins[k] - 1,
                    );
                }
                let bucket =
                    (bucket_coord[2] * bins[1] + bucket_coord[1]) * bins[0] + bucket_coord[0];
                atom_bucket[i] = bucket;
                bucket_start[bucket as usize + 1] += 1;
            }
            for b in 0..total {
                bucket_start[b + 1] += bucket_start[b];
            }
            let mut bucket_atoms = vec![0i32; atom_count];
            let mut cursor = bucket_start[..total].to_vec();
            for i in 0..atom_count {
                let bucket = atom_bucket[i] as usize;
                bucket_atoms[cursor[bucket] as usize] = i as i32;
                cursor[bucket] += 1;
            }
            Self {
                periodic,
                bins,
                atom_bucket,
                bucket_start,
                bucket_atoms,
                cart_step,
            }
        }
    }

    /// Visits every bucket within the offset range around the bucket of
    /// `centre_index`, calling `visit` for each stored atom.
    fn visit_neighbors(
        &self,
        centre_index: usize,
        offsets: &[Vec<i32>; 3],
        visit: &mut dyn FnMut(usize),
    ) {
        let bucket = self.atom_bucket[centre_index];
        let bx = bucket % self.bins[0];
        let by = (bucket / self.bins[0]) % self.bins[1];
        let bz = bucket / (self.bins[0] * self.bins[1]);
        for &oz in &offsets[2] {
            let tz = if self.periodic {
                wrap_index(bz + oz, self.bins[2])
            } else {
                bz + oz
            };
            if tz < 0 || tz >= self.bins[2] {
                continue;
            }
            for &oy in &offsets[1] {
                let ty = if self.periodic {
                    wrap_index(by + oy, self.bins[1])
                } else {
                    by + oy
                };
                if ty < 0 || ty >= self.bins[1] {
                    continue;
                }
                for &ox in &offsets[0] {
                    let tx = if self.periodic {
                        wrap_index(bx + ox, self.bins[0])
                    } else {
                        bx + ox
                    };
                    if tx < 0 || tx >= self.bins[0] {
                        continue;
                    }
                    let target = (tz * self.bins[1] + ty) * self.bins[0] + tx;
                    let start = self.bucket_start[target as usize] as usize;
                    let end = self.bucket_start[target as usize + 1] as usize;
                    for slot in start..end {
                        visit(self.bucket_atoms[slot] as usize);
                    }
                }
            }
        }
    }
}

/// Collects every lattice image of pair `(i, j)` whose distance lies in
/// `[min_dist, max_dist]` (inclusive bounds, matching the reference engine).
fn enumerate_window_range(
    engine: &Engine<'_>,
    i: usize,
    j: usize,
    min_dist: f64,
    max_dist: f64,
    pending: &mut Vec<(usize, usize, i32, i32, i32, f64)>,
) {
    if engine.disordered(i, j) {
        return;
    }
    let raw_delta = engine.cart[j] - engine.cart[i];
    if !raw_delta.is_finite() || !engine.frac[i].is_finite() || !engine.frac[j].is_finite() {
        return;
    }
    if !engine.periodic {
        let d2 = (engine.cart[j] - engine.cart[i]).length_sq();
        if d2 < min_dist * min_dist || d2 > max_dist * max_dist {
            return;
        }
        pending.push((i, j, 0, 0, 0, d2.sqrt()));
        return;
    }
    let delta = engine.cart[j] - engine.cart[i];
    let df = engine.frac[j] - engine.frac[i];
    let mut lower_bound = 0.0f64;
    for k in 0..3 {
        let nearest = df[k] - df[k].round();
        let bound = nearest.abs() / engine.recip_len[k];
        if bound > lower_bound {
            lower_bound = bound;
        }
    }
    if lower_bound > max_dist {
        return;
    }
    let mut lo = [0i32; 3];
    let mut hi = [0i32; 3];
    for k in 0..3 {
        let centre = -engine.recip[k].dot(delta);
        let half_width = (max_dist + 1e-9) * engine.recip_len[k] + 1e-9;
        lo[k] = clamp_int(
            (centre - half_width).ceil() as i32,
            -SHIFT_LIMIT,
            SHIFT_LIMIT,
        );
        hi[k] = clamp_int(
            (centre + half_width).floor() as i32,
            -SHIFT_LIMIT,
            SHIFT_LIMIT,
        );
    }
    let min_sq = min_dist * min_dist;
    let max_sq = max_dist * max_dist;
    for nz in lo[2]..=hi[2] {
        let base_z = engine.cv * (nz as f64);
        for ny in lo[1]..=hi[1] {
            let base_yz = base_z + engine.bv * (ny as f64);
            for nx in lo[0]..=hi[0] {
                if i == j && nx == 0 && ny == 0 && nz == 0 {
                    continue;
                }
                let shifted = delta + engine.av * (nx as f64) + base_yz;
                let d2 = shifted.length_sq();
                if d2 < min_sq || d2 > max_sq {
                    continue;
                }
                pending.push((i, j, nx, ny, nz, d2.sqrt()));
            }
        }
    }
}

/// Appends the collected hydrogen-bond candidates to the table, skipping any
/// pair that already has a covalent bond or was already added as an H-bond.
fn apply_hydrogen_bonds(
    engine: &mut Engine<'_>,
    pending: &[(usize, usize, i32, i32, i32, f64)],
    covalent_keys: &HashSet<(i32, i32, i32, i32, i32)>,
    hydrogen_keys: &mut HashSet<(i32, i32, i32, i32, i32)>,
) {
    for &(i, j, nx, ny, nz, distance) in pending {
        let mut a = i as i32;
        let mut b = j as i32;
        let mut shift = IVec3::new(nx, ny, nz);
        canonical_bond_order(&mut a, &mut b, &mut shift);
        let key = (a, b, shift.x, shift.y, shift.z);
        if covalent_keys.contains(&key) {
            continue;
        }
        if !hydrogen_keys.insert(key) {
            continue;
        }
        if engine.bonds.len() >= MAX_BONDS {
            continue;
        }
        let mut flags = bond_flags::HYDROGEN;
        if shift.x != 0 || shift.y != 0 || shift.z != 0 {
            flags |= bond_flags::IMAGE;
        }
        engine.bonds.push(Bond {
            a: a.max(0) as usize,
            b: b.max(0) as usize,
            shift,
            length: distance as f32,
            order: 0,
            flags,
        });
        engine.rep.hydrogen_bonds += 1;
    }
}

fn summary_line(rep: &BondingReport, bond_count: usize) -> String {
    if rep.hydrogen_bonds > 0 {
        format!(
            "{} bonds ({} H) · {} capped · {:.2} ms",
            bond_count, rep.hydrogen_bonds, rep.capped_by_valence, rep.elapsed_ms
        )
    } else {
        format!(
            "{} bonds · {} capped · {:.2} ms",
            bond_count, rep.capped_by_valence, rep.elapsed_ms
        )
    }
}

pub fn build_periodic_bonds(
    structure: &Structure,
    options: &BondingOptions,
) -> (Vec<Bond>, BondingReport) {
    let start_time = Instant::now();
    let mut rep = BondingReport::default();
    let atom_count = structure.atoms.len();
    if atom_count == 0 {
        rep.elapsed_ms = 0.0;
        rep.summary = "0 bonds · 0 capped · 0.00 ms".to_string();
        return (Vec::new(), rep);
    }

    let tolerance = clamp_f32(options.tolerance, 0.6, 3.0);
    let min_factor = clamp_f32(options.min_factor, 0.0, tolerance * 0.98);
    let extra_coordination = clamp_int(options.extra_coordination, 0, 8);

    let mut zs = vec![0i32; atom_count];
    let mut radius = vec![0.0f32; atom_count];
    let mut max_radius = 0.0f32;
    let mut max_cation_radius = 0.0f32;
    let mut max_anion_radius = 0.0f32;
    for i in 0..atom_count {
        zs[i] = structure.atoms[i].z;
        radius[i] = element_radius(zs[i]);
        max_radius = max_radius.max(radius[i]);
        max_cation_radius = max_cation_radius.max(cation_radius(zs[i]));
        max_anion_radius = max_anion_radius.max(anion_radius(zs[i]));
    }
    let mut max_cutoff = 2.0 * tolerance as f64 * max_radius as f64;
    if max_cation_radius > 0.0 && max_anion_radius > 0.0 {
        let ionic_max =
            tolerance as f64 * (max_cation_radius as f64 + max_anion_radius as f64) + 0.28;
        max_cutoff = max_cutoff.max(ionic_max);
    }
    if !(max_cutoff > 0.2) {
        rep.elapsed_ms = 0.0;
        rep.summary = "0 bonds · 0 capped · 0.00 ms".to_string();
        return (Vec::new(), rep);
    }

    let cell = structure.cell;
    let periodic = cell.valid
        && cell.volume > 1e-8
        && (structure.periodic || structure.symmetry_expanded || structure.space_group_number > 0);

    let mut frac = vec![DVec3::ZERO; atom_count];
    let mut cart = vec![DVec3::ZERO; atom_count];
    for i in 0..atom_count {
        let atom = &structure.atoms[i];
        frac[i] = atom.frac;
        cart[i] = if periodic {
            cell.to_cart(atom.frac)
        } else {
            atom.cart
        };
    }

    let av = if periodic { cell.av } else { DVec3::ZERO };
    let bv = if periodic { cell.bv } else { DVec3::ZERO };
    let cv = if periodic { cell.cv } else { DVec3::ZERO };
    let mut recip = [DVec3::ZERO; 3];
    let mut recip_len = [1.0f64; 3];
    if periodic {
        for k in 0..3 {
            recip[k] = cell.reciprocal_vector(k);
            let length = recip[k].length();
            recip_len[k] = if length > 1e-12 { length } else { 1e-12 };
        }
    }

    // Disorder awareness.
    let mut any_disorder = false;
    if options.respect_disorder {
        for site in &structure.sites {
            if !site.disorder_group.is_empty()
                && site.disorder_group != "."
                && site.disorder_group != "?"
            {
                any_disorder = true;
                break;
            }
        }
    }
    let site_count = structure.sites.len();

    let mut has_anion = false;
    for &z in &zs {
        if is_anion(z) {
            has_anion = true;
            break;
        }
    }

    let mut engine = Engine {
        tolerance,
        min_factor,
        extra_coordination,
        zs,
        radius,
        frac,
        cart,
        periodic,
        av,
        bv,
        cv,
        recip,
        recip_len,
        any_disorder,
        site_count,
        has_anion,
        structure,
        bonds: Vec::new(),
        seen: HashSet::with_capacity(atom_count * 2 + 16),
        rep,
    };

    // ---------------------------------------------------------- pair search
    let grid = CellList::build(&engine, max_cutoff);
    let pair_offsets = fill_offsets(
        grid.bins,
        grid.periodic,
        grid.cart_step,
        engine.recip_len,
        max_cutoff,
    );
    {
        for i in 0..atom_count {
            let bucket = grid.atom_bucket[i];
            let bx = bucket % grid.bins[0];
            let by = (bucket / grid.bins[0]) % grid.bins[1];
            let bz = bucket / (grid.bins[0] * grid.bins[1]);
            for &oz in &pair_offsets[2] {
                let tz = if periodic {
                    wrap_index(bz + oz, grid.bins[2])
                } else {
                    bz + oz
                };
                if tz < 0 || tz >= grid.bins[2] {
                    continue;
                }
                for &oy in &pair_offsets[1] {
                    let ty = if periodic {
                        wrap_index(by + oy, grid.bins[1])
                    } else {
                        by + oy
                    };
                    if ty < 0 || ty >= grid.bins[1] {
                        continue;
                    }
                    for &ox in &pair_offsets[0] {
                        let tx = if periodic {
                            wrap_index(bx + ox, grid.bins[0])
                        } else {
                            bx + ox
                        };
                        if tx < 0 || tx >= grid.bins[0] {
                            continue;
                        }
                        let target = (tz * grid.bins[1] + ty) * grid.bins[0] + tx;
                        let start = grid.bucket_start[target as usize] as usize;
                        let end = grid.bucket_start[target as usize + 1] as usize;
                        for slot in start..end {
                            let j = grid.bucket_atoms[slot] as usize;
                            if j <= i {
                                continue;
                            }
                            engine.process_pair(i, j);
                        }
                    }
                }
            }
            // Self-image bonds (one periodic edge per +-n pair).
            if periodic {
                engine.process_pair(i, i);
            }
        }
    }

    // ---------------------------------------------------------- oxyanion cleanup
    if !engine.bonds.is_empty() {
        let mut oxygen_neighbours = vec![0i32; atom_count];
        for bond in &engine.bonds {
            if bond.a < atom_count && engine.zs[bond.a] == 8 {
                if bond.b < atom_count {
                    oxygen_neighbours[bond.b] += 1;
                }
            }
            if bond.b < atom_count && engine.zs[bond.b] == 8 {
                if bond.a < atom_count {
                    oxygen_neighbours[bond.a] += 1;
                }
            }
        }
        let mut oxyanion_centre = vec![false; atom_count];
        let mut any_centre = false;
        for i in 0..atom_count {
            if is_oxyanion_former(engine.zs[i]) && oxygen_neighbours[i] >= 2 {
                oxyanion_centre[i] = true;
                any_centre = true;
            }
        }
        if any_centre {
            let is_metal_partner = |z: i32| {
                !is_oxyanion_former(z)
                    && (is_metal_like(z) || is_ionic_cation(z) || cation_radius(z) > 0.0)
            };
            let mut kept = Vec::with_capacity(engine.bonds.len());
            for bond in engine.bonds.drain(..) {
                let centre_a = oxyanion_centre[bond.a];
                let centre_b = oxyanion_centre[bond.b];
                let drop_a = centre_a && is_metal_partner(engine.zs[bond.b]);
                let drop_b = centre_b && is_metal_partner(engine.zs[bond.a]);
                if drop_a || drop_b {
                    engine.rep.rejected_long += 1;
                    continue;
                }
                kept.push(bond);
            }
            engine.bonds = kept;
        }
    }

    // ---------------------------------------------------------- saturation
    if options.valence_saturation && !engine.bonds.is_empty() {
        let bond_count = engine.bonds.len();
        let mut degree = vec![0i32; atom_count + 1];
        for bond in &engine.bonds {
            degree[bond.a] += 1;
            degree[bond.b] += 1;
        }
        let mut offset = vec![0i32; atom_count + 1];
        for i in 0..atom_count {
            offset[i + 1] = offset[i] + degree[i];
        }
        let mut adjacency = vec![0i32; offset[atom_count] as usize];
        let mut cursor: Vec<i32> = offset[..atom_count].to_vec();
        for (k, bond) in engine.bonds.iter().enumerate() {
            adjacency[cursor[bond.a] as usize] = k as i32;
            cursor[bond.a] += 1;
            adjacency[cursor[bond.b] as usize] = k as i32;
            cursor[bond.b] += 1;
        }
        let mut capped = vec![false; atom_count];
        let mut drop = vec![false; bond_count];
        let mut ranked: Vec<(f32, i32)> = Vec::new();
        for i in 0..atom_count {
            let begin = offset[i];
            let end = offset[i + 1];
            let count = end - begin;
            let table = max_coordination_for_element(engine.zs[i]);
            let cap = (if table > 0 { table } else { 12 }) + engine.extra_coordination;
            if count <= cap {
                continue;
            }
            ranked.clear();
            ranked.reserve(count as usize);
            for slot in begin..end {
                let index = adjacency[slot as usize];
                let bond = &engine.bonds[index as usize];
                let sum = engine.radius[bond.a] as f64 + engine.radius[bond.b] as f64;
                let normalised = if sum > 1e-4 {
                    (bond.length as f64 / sum) as f32
                } else {
                    1e9f32
                };
                ranked.push((normalised, index));
            }
            ranked.sort_by(|lhs, rhs| {
                lhs.0
                    .partial_cmp(&rhs.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| lhs.1.cmp(&rhs.1))
            });
            capped[i] = true;
            // Keep every bond tied with the last bond under the cap.
            let limit = ranked[(cap - 1) as usize].0 + 1e-4f32;
            for k in cap..count {
                if ranked[k as usize].0 <= limit {
                    continue;
                }
                drop[ranked[k as usize].1 as usize] = true;
            }
        }
        // Capping must never leave an atom without a bond.
        {
            let mut kept = vec![0i32; atom_count];
            for k in 0..bond_count {
                if drop[k] {
                    continue;
                }
                kept[engine.bonds[k].a] += 1;
                if engine.bonds[k].b != engine.bonds[k].a {
                    kept[engine.bonds[k].b] += 1;
                }
            }
            let normalised = |engine: &Engine<'_>, index: usize| -> f32 {
                let bond = &engine.bonds[index];
                let sum = engine.radius[bond.a] as f64 + engine.radius[bond.b] as f64;
                if sum > 1e-4 {
                    (bond.length as f64 / sum) as f32
                } else {
                    1e9f32
                }
            };
            for i in 0..atom_count {
                if kept[i] > 0 {
                    continue;
                }
                let begin = offset[i];
                let end = offset[i + 1];
                let mut best: i32 = -1;
                let mut best_key = 1e9f32;
                for slot in begin..end {
                    let index = adjacency[slot as usize];
                    let key = normalised(&engine, index as usize);
                    if key < best_key {
                        best_key = key;
                        best = index;
                    }
                }
                if best < 0 || !drop[best as usize] {
                    continue;
                }
                drop[best as usize] = false;
                kept[engine.bonds[best as usize].a] += 1;
                if engine.bonds[best as usize].b != engine.bonds[best as usize].a {
                    kept[engine.bonds[best as usize].b] += 1;
                }
            }
        }
        let mut write = 0usize;
        for k in 0..bond_count {
            if drop[k] {
                engine.rep.capped_by_valence += 1;
                continue;
            }
            let kept_bond = engine.bonds[k].clone();
            engine.bonds[write] = kept_bond;
            write += 1;
        }
        engine.bonds.truncate(write);
        if engine.rep.capped_by_valence > 0 {
            for bond in &mut engine.bonds {
                if capped[bond.a] || capped[bond.b] {
                    bond.flags |= bond_flags::VALENCE_CAPPED;
                }
            }
        }
    }

    // ---------------------------------------------------------- hydrogen bonds
    if options.include_hydrogen_bonds {
        let h_min = (options.h_bond_min.min(options.h_bond_max).max(0.0f32)) as f64;
        let h_max = options.h_bond_min.max(options.h_bond_max) as f64;
        if h_max > h_min + 1e-3 {
            let mut covalent_keys: HashSet<(i32, i32, i32, i32, i32)> =
                HashSet::with_capacity(engine.bonds.len() * 2 + 16);
            for bond in &engine.bonds {
                covalent_keys.insert((
                    bond.a as i32,
                    bond.b as i32,
                    bond.shift.x,
                    bond.shift.y,
                    bond.shift.z,
                ));
            }
            let mut hydrogen_keys: HashSet<(i32, i32, i32, i32, i32)> = HashSet::new();

            // The enumeration window is collected per centre atom and applied
            // immediately so working memory stays proportional to one atom's
            // neighbourhood even for very large cells.
            let mut pending: Vec<(usize, usize, i32, i32, i32, f64)> = Vec::new();
            let query_offsets = fill_offsets(
                grid.bins,
                grid.periodic,
                grid.cart_step,
                engine.recip_len,
                h_max,
            );
            let any_hydrogen = engine.zs.iter().any(|&z| z == 1);
            if any_hydrogen {
                // D-H...A: the covalent partner of H is the donor.
                let ha_min = 1.15f64.max(h_min - 1.05);
                let ha_max = (ha_min + 0.2).max(h_max - 0.75);
                let mut donor_of = vec![-1i32; atom_count];
                for bond in &engine.bonds {
                    if engine.zs[bond.a] == 1 && is_hydrogen_bond_acceptor(engine.zs[bond.b]) {
                        donor_of[bond.a] = bond.b as i32;
                    }
                    if engine.zs[bond.b] == 1 && is_hydrogen_bond_acceptor(engine.zs[bond.a]) {
                        donor_of[bond.b] = bond.a as i32;
                    }
                }
                let mut visits: Vec<usize> = Vec::new();
                for i in 0..atom_count {
                    if engine.zs[i] != 1 || donor_of[i] < 0 {
                        continue;
                    }
                    visits.clear();
                    grid.visit_neighbors(i, &query_offsets, &mut |j| visits.push(j));
                    pending.clear();
                    for &j in &visits {
                        if !is_hydrogen_bond_acceptor(engine.zs[j]) {
                            continue;
                        }
                        enumerate_window_range(&engine, i, j, ha_min, ha_max, &mut pending);
                    }
                    apply_hydrogen_bonds(&mut engine, &pending, &covalent_keys, &mut hydrogen_keys);
                }
            } else {
                // No hydrogen in the model: direct N/O/F...N/O/F contacts.
                let mut visits: Vec<usize> = Vec::new();
                for i in 0..atom_count {
                    if !is_hydrogen_bond_acceptor(engine.zs[i]) {
                        continue;
                    }
                    visits.clear();
                    grid.visit_neighbors(i, &query_offsets, &mut |j| visits.push(j));
                    pending.clear();
                    for &j in &visits {
                        if j < i || !is_hydrogen_bond_acceptor(engine.zs[j]) {
                            continue;
                        }
                        enumerate_window_range(&engine, i, j, h_min, h_max, &mut pending);
                    }
                    apply_hydrogen_bonds(&mut engine, &pending, &covalent_keys, &mut hydrogen_keys);
                }
            }
        }
    }

    // ---------------------------------------------------------- report
    engine.rep.accepted = engine.bonds.len();
    let mut bonded = vec![false; atom_count];
    for bond in &engine.bonds {
        if bond.order == 0 {
            continue;
        }
        if bond.a < atom_count {
            bonded[bond.a] = true;
        }
        if bond.b < atom_count {
            bonded[bond.b] = true;
        }
    }
    engine.rep.unbonded_atoms = bonded.iter().filter(|&&b| !b).count();
    engine.rep.elapsed_ms = start_time.elapsed().as_secs_f64() * 1000.0;
    engine.rep.summary = summary_line(&engine.rep, engine.bonds.len());
    (engine.bonds, engine.rep)
}

// ------------------------------------------------------------------ convenience

/// Appends the bonding summary to `structure.note`, replacing a previous
/// bonding summary in place so repeated rebuilds do not accumulate duplicates.
fn append_bond_summary(note: &mut String, summary: &str) {
    if summary.is_empty() {
        return;
    }
    if let Some(prev) = note.find(" bonds") {
        let bytes = note.as_bytes();
        let mut start = prev;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b' ') {
            start -= 1;
        }
        if start == 0 || bytes[start - 1] == b'.' || bytes[start - 1] == b' ' {
            if note.is_char_boundary(start) {
                note.truncate(start);
            }
            while note.ends_with(' ') {
                note.pop();
            }
        }
    }
    if !note.is_empty() {
        note.push_str("  ");
    }
    note.push_str(summary);
}

pub fn rebuild_bond_table(structure: &mut Structure, options: &BondingOptions) -> BondingReport {
    let (bonds, report) = build_periodic_bonds(structure, options);
    structure.bonds = bonds;
    append_bond_summary(&mut structure.note, &report.summary);
    report
}

// ------------------------------------------------------------------ manual bond editing

fn is_periodic(structure: &Structure) -> bool {
    structure.cell.valid && structure.periodic
}

/// Adds a manual bond between unit-cell atoms `(atom_a, atom_b)` with lattice
/// shift `shift` (atom_b + shift relative to atom_a). If the bond already
/// exists its order/flags are updated in place. Returns false only for invalid
/// atom indices or a zero-shift self-bond.
pub fn add_manual_bond(
    structure: &mut Structure,
    atom_a: usize,
    atom_b: usize,
    shift: IVec3,
    order: u8,
) -> bool {
    let n = structure.atoms.len();
    if atom_a >= n || atom_b >= n {
        return false;
    }
    let periodic = is_periodic(structure);
    let mut s = if periodic { shift } else { IVec3::ZERO };
    if atom_a == atom_b && s == IVec3::ZERO {
        return false;
    }
    let mut a = atom_a as i32;
    let mut b = atom_b as i32;
    canonical_bond_order(&mut a, &mut b, &mut s);
    let a = a.max(0) as usize;
    let b = b.max(0) as usize;
    let cell = structure.cell;
    let pa = if periodic {
        cell.to_cart(structure.atoms[a].frac)
    } else {
        structure.atoms[a].cart
    };
    let pb = if periodic {
        cell.to_cart(structure.atoms[b].frac)
    } else {
        structure.atoms[b].cart
    };
    let shift_vec = if periodic {
        cell.av * s.x as f64 + cell.bv * s.y as f64 + cell.cv * s.z as f64
    } else {
        DVec3::ZERO
    };
    let dist = ((pb + shift_vec) - pa).length() as f32;
    if !(dist > 1e-4) {
        return false;
    }
    let mut flags = bond_flags::MANUAL;
    if order == 0 {
        flags |= bond_flags::HYDROGEN;
    }
    if s != IVec3::ZERO {
        flags |= bond_flags::IMAGE;
    }
    for existing in &mut structure.bonds {
        if existing.a == a && existing.b == b && existing.shift == s {
            existing.order = order;
            existing.length = dist;
            existing.flags = flags;
            return true;
        }
    }
    structure.bonds.push(Bond {
        a,
        b,
        shift: s,
        length: dist,
        order,
        flags,
    });
    true
}

/// Removes the exact bond matching `(atom_a, atom_b, shift)`. Returns true if removed.
pub fn remove_exact_bond(
    structure: &mut Structure,
    atom_a: usize,
    atom_b: usize,
    shift: IVec3,
) -> bool {
    let n = structure.atoms.len();
    if atom_a >= n || atom_b >= n {
        return false;
    }
    let mut a = atom_a as i32;
    let mut b = atom_b as i32;
    let mut s = if is_periodic(structure) {
        shift
    } else {
        IVec3::ZERO
    };
    canonical_bond_order(&mut a, &mut b, &mut s);
    let a = a.max(0) as usize;
    let b = b.max(0) as usize;
    if let Some(pos) = structure
        .bonds
        .iter()
        .position(|bond| bond.a == a && bond.b == b && bond.shift == s)
    {
        structure.bonds.remove(pos);
        return true;
    }
    false
}

/// Removes every bond connecting `atom_a` and `atom_b` (any periodic shift).
pub fn remove_bonds_between(structure: &mut Structure, atom_a: usize, atom_b: usize) -> usize {
    let n = structure.atoms.len();
    if atom_a >= n || atom_b >= n {
        return 0;
    }
    let before = structure.bonds.len();
    structure
        .bonds
        .retain(|b| !((b.a == atom_a && b.b == atom_b) || (b.a == atom_b && b.b == atom_a)));
    before - structure.bonds.len()
}

/// Removes every bond incident to `atom_index`.
pub fn remove_bonds_for_atom(structure: &mut Structure, atom_index: usize) -> usize {
    let n = structure.atoms.len();
    if atom_index >= n {
        return 0;
    }
    let before = structure.bonds.len();
    structure
        .bonds
        .retain(|b| b.a != atom_index && b.b != atom_index);
    before - structure.bonds.len()
}

pub fn remove_bond_at(structure: &mut Structure, bond_index: usize) -> bool {
    if bond_index >= structure.bonds.len() {
        return false;
    }
    structure.bonds.remove(bond_index);
    true
}

/// Updates the bond order (1=single, 2=double, 3=triple, 4=aromatic, 0=H-bond)
/// of `structure.bonds[bond_index]`.
pub fn set_bond_order_at(structure: &mut Structure, bond_index: usize, order: u8) -> bool {
    if bond_index >= structure.bonds.len() {
        return false;
    }
    let bond = &mut structure.bonds[bond_index];
    bond.order = order;
    bond.flags |= bond_flags::MANUAL;
    if order == 0 {
        bond.flags |= bond_flags::HYDROGEN;
    } else {
        bond.flags &= !bond_flags::HYDROGEN;
    }
    true
}

/// Removes all bonds between elements `z1` and `z2`.
pub fn remove_bonds_by_element_pair(structure: &mut Structure, z1: i32, z2: i32) -> usize {
    if z1 <= 0 || z2 <= 0 {
        return 0;
    }
    let n = structure.atoms.len();
    let before = structure.bonds.len();
    let zs: Vec<i32> = structure.atoms.iter().map(|a| a.z).collect();
    structure.bonds.retain(|b| {
        if b.a >= n || b.b >= n {
            return true;
        }
        let za = zs[b.a];
        let zb = zs[b.b];
        !((za == z1 && zb == z2) || (za == z2 && zb == z1))
    });
    before - structure.bonds.len()
}

/// Adds non-duplicate bonds between all `(z1, z2)` pairs within
/// `[min_dist, max_dist]` (Angstrom). Returns the number of new bonds added.
pub fn add_bonds_by_element_pair(
    structure: &mut Structure,
    z1: i32,
    z2: i32,
    min_dist: f64,
    max_dist: f64,
    order: u8,
) -> usize {
    if z1 <= 0 || z2 <= 0 || max_dist <= 1e-3 || max_dist <= min_dist {
        return 0;
    }
    let n = structure.atoms.len();
    if n == 0 {
        return 0;
    }
    let periodic = is_periodic(structure);
    let cell = structure.cell;
    let mut existing: HashSet<(i32, i32, i32, i32, i32)> =
        HashSet::with_capacity(structure.bonds.len() * 2 + 32);
    for b in &structure.bonds {
        existing.insert((b.a as i32, b.b as i32, b.shift.x, b.shift.y, b.shift.z));
    }
    let mut added = 0usize;
    let min_sq = min_dist.max(0.0) * min_dist.max(0.0);
    let max_sq = max_dist * max_dist;
    for i in 0..n {
        let zi = structure.atoms[i].z;
        if zi != z1 && zi != z2 {
            continue;
        }
        let pi = if periodic {
            cell.to_cart(structure.atoms[i].frac)
        } else {
            structure.atoms[i].cart
        };
        let j_start = if z1 == z2 { i } else { 0 };
        for j in j_start..n {
            let zj = structure.atoms[j].z;
            if !((zi == z1 && zj == z2) || (zi == z2 && zj == z1)) {
                continue;
            }
            if z1 != z2 && zi != z1 {
                continue; // visit each ordered (z1, z2) pair once
            }
            let pj = if periodic {
                cell.to_cart(structure.atoms[j].frac)
            } else {
                structure.atoms[j].cart
            };
            if !periodic {
                if i == j {
                    continue;
                }
                let d2 = (pj - pi).length_sq();
                if d2 < min_sq || d2 > max_sq {
                    continue;
                }
                let mut a = i as i32;
                let mut b = j as i32;
                let mut s = IVec3::ZERO;
                canonical_bond_order(&mut a, &mut b, &mut s);
                let key = (a, b, 0, 0, 0);
                if !existing.insert(key) {
                    continue;
                }
                if structure.bonds.len() >= MAX_BONDS {
                    return added;
                }
                let mut flags = bond_flags::MANUAL;
                if order == 0 {
                    flags |= bond_flags::HYDROGEN;
                }
                structure.bonds.push(Bond {
                    a: a.max(0) as usize,
                    b: b.max(0) as usize,
                    shift: s,
                    length: d2.sqrt() as f32,
                    order,
                    flags,
                });
                added += 1;
                continue;
            }
            let shifts = cell.enumerate_shifts(pi, pj, max_dist);
            for raw_s in shifts {
                if i == j && raw_s == IVec3::ZERO {
                    continue;
                }
                let d = (pj - pi)
                    + cell.av * raw_s.x as f64
                    + cell.bv * raw_s.y as f64
                    + cell.cv * raw_s.z as f64;
                let d2 = d.length_sq();
                if d2 < min_sq || d2 > max_sq {
                    continue;
                }
                let mut a = i as i32;
                let mut b = j as i32;
                let mut s = raw_s;
                canonical_bond_order(&mut a, &mut b, &mut s);
                let key = (a, b, s.x, s.y, s.z);
                if !existing.insert(key) {
                    continue;
                }
                if structure.bonds.len() >= MAX_BONDS {
                    return added;
                }
                let mut flags = bond_flags::MANUAL;
                if order == 0 {
                    flags |= bond_flags::HYDROGEN;
                }
                if s != IVec3::ZERO {
                    flags |= bond_flags::IMAGE;
                }
                structure.bonds.push(Bond {
                    a: a.max(0) as usize,
                    b: b.max(0) as usize,
                    shift: s,
                    length: d2.sqrt() as f32,
                    order,
                    flags,
                });
                added += 1;
            }
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{Atom, AtomSite, SourceFormat};
    use crate::symmetry::SymOp;

    /// Minimal structure builder for chemistry tests.
    pub(crate) fn make_structure(
        cell: Option<(f64, f64, f64)>,
        atoms: &[(i32, [f64; 3])],
    ) -> Structure {
        let mut structure = Structure {
            format: SourceFormat::Unknown,
            periodic: cell.is_some(),
            ..Default::default()
        };
        if let Some((a, b, c)) = cell {
            structure
                .cell
                .set_from_parameters(a, b, c, 90.0, 90.0, 90.0)
                .unwrap();
        }
        structure.symmetry_ops.push(SymOp::identity());
        for (z, frac) in atoms {
            let site = structure.sites.len();
            let cart = if structure.cell.valid {
                structure.cell.to_cart(DVec3::from_array(*frac))
            } else {
                DVec3::from_array(*frac)
            };
            structure.sites.push(AtomSite {
                label: format!("{}{}", get_element(*z).symbol, site + 1),
                element: get_element(*z).symbol.to_string(),
                z: *z,
                frac: DVec3::from_array(*frac),
                cart,
                occupancy: 1.0,
                ..Default::default()
            });
            structure.atoms.push(Atom {
                frac: DVec3::from_array(*frac),
                cart,
                z: *z,
                site,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            });
        }
        crate::structure::refresh_structure(&mut structure);
        structure
    }

    fn halite_structure() -> Structure {
        let mut s = make_structure(Some((5.64, 5.64, 5.64)), &[]);
        let entries: [(i32, [f64; 3]); 8] = [
            (11, [0.0, 0.0, 0.0]),
            (11, [0.0, 0.5, 0.5]),
            (11, [0.5, 0.0, 0.5]),
            (11, [0.5, 0.5, 0.0]),
            (17, [0.5, 0.5, 0.5]),
            (17, [0.5, 0.0, 0.0]),
            (17, [0.0, 0.5, 0.0]),
            (17, [0.0, 0.0, 0.5]),
        ];
        for (z, frac) in entries {
            let site = s.sites.len();
            let cart = s.cell.to_cart(DVec3::from_array(frac));
            s.sites.push(AtomSite {
                label: format!("{}{}", get_element(z).symbol, site + 1),
                element: get_element(z).symbol.to_string(),
                z,
                frac: DVec3::from_array(frac),
                cart,
                occupancy: 1.0,
                ..Default::default()
            });
            s.atoms.push(Atom {
                frac: DVec3::from_array(frac),
                cart,
                z,
                site,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            });
        }
        crate::structure::refresh_structure(&mut s);
        s
    }

    fn degree(structure: &Structure, atom: usize) -> usize {
        structure
            .bonds
            .iter()
            .filter(|b| b.a == atom || b.b == atom)
            .count()
    }

    #[test]
    fn coordination_caps_match_reference_table() {
        assert_eq!(max_coordination_for_element(1), 1);
        assert_eq!(max_coordination_for_element(6), 4);
        assert_eq!(max_coordination_for_element(8), 4);
        assert_eq!(max_coordination_for_element(11), 8);
        assert_eq!(max_coordination_for_element(12), 6);
        assert_eq!(max_coordination_for_element(13), 6);
        assert_eq!(max_coordination_for_element(17), 6);
        assert_eq!(max_coordination_for_element(26), 12);
        assert_eq!(max_coordination_for_element(82), 12);
        assert_eq!(max_coordination_for_element(2), 0);
        assert_eq!(max_coordination_for_element(118), 0);
        assert_eq!(max_coordination_for_element(0), 4);
        assert_eq!(max_coordination_for_element(200), 4);
        assert_eq!(max_coordination_for_element(92), 12);
    }

    #[test]
    fn water_molecule_bonds() {
        let mut s = make_structure(
            None,
            &[
                (8, [0.0, 0.0, 0.0]),
                (1, [0.96, 0.0, 0.0]),
                (1, [-0.24, 0.93, 0.0]),
            ],
        );
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(
            s.bonds.len(),
            2,
            "water has two O-H bonds, got {:?}",
            s.bonds
        );
        assert_eq!(report.accepted, 2);
        assert_eq!(report.unbonded_atoms, 0);
        assert!(s.bonds.iter().all(|b| b.order == 1));
        // The two H atoms are 1.51 A apart: no H-H bond.
        assert!(s.bonds.iter().all(|b| {
            let za = s.atoms[b.a].z;
            let zb = s.atoms[b.b].z;
            !(za == 1 && zb == 1)
        }));
    }

    #[test]
    fn halite_has_24_bonds_and_each_atom_is_six_coordinate() {
        let mut s = halite_structure();
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 24, "NaCl must have 24 bonds");
        assert_eq!(report.candidates > 0, true);
        for i in 0..s.atoms.len() {
            assert_eq!(degree(&s, i), 6, "atom {i} degree");
        }
        let bad: Vec<_> = s
            .bonds
            .iter()
            .filter(|b| s.atoms[b.a].z == s.atoms[b.b].z)
            .map(|b| (b.a, b.b, s.atoms[b.a].z, s.atoms[b.b].z, b.shift, b.length))
            .collect();
        assert!(bad.is_empty(), "same-element bonds: {:?}", bad);
        // The bond lengths are all a/2.
        assert!(s
            .bonds
            .iter()
            .all(|b| (b.length as f64 - 2.82).abs() < 1e-3));
    }

    #[test]
    fn diamond_has_16_bonds_with_zero_unbonded() {
        let a = 3.567;
        let positions: [(i32, [f64; 3]); 8] = [
            (6, [0.0, 0.0, 0.0]),
            (6, [0.0, 0.5, 0.5]),
            (6, [0.5, 0.0, 0.5]),
            (6, [0.5, 0.5, 0.0]),
            (6, [0.25, 0.25, 0.25]),
            (6, [0.25, 0.75, 0.75]),
            (6, [0.75, 0.25, 0.75]),
            (6, [0.75, 0.75, 0.25]),
        ];
        let mut s = make_structure(Some((a, a, a)), &positions);
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 16, "diamond must have 16 bonds");
        assert_eq!(report.unbonded_atoms, 0);
        for i in 0..s.atoms.len() {
            assert_eq!(degree(&s, i), 4, "diamond atom {i} degree");
        }
        let expected = a * 3.0f64.sqrt() / 4.0;
        assert!(s
            .bonds
            .iter()
            .all(|b| (b.length as f64 - expected).abs() < 1e-3));
    }

    #[test]
    fn ionic_window_bonds_pb_o_beyond_covalent_sum() {
        // Pb-O at 2.60 A: the covalent window is 1.18*(1.46+0.66)=2.50 A, the
        // ionic window is 1.18*(1.19+1.40)+0.28=3.34 A.
        let mut s = make_structure(None, &[(82, [0.0, 0.0, 0.0]), (8, [2.60, 0.0, 0.0])]);
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 1, "Pb-O ionic contact must bond");
        assert_eq!(report.accepted, 1);
    }

    #[test]
    fn metal_metal_contacts_are_suppressed_when_anions_are_present() {
        // Na-Na at 2.0 A would bond by radii (2*1.66*1.18=3.92) but both atoms
        // are metal-like and an anion is present.
        let mut s = make_structure(
            None,
            &[
                (11, [0.0, 0.0, 0.0]),
                (11, [2.0, 0.0, 0.0]),
                (8, [20.0, 0.0, 0.0]),
            ],
        );
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert!(s.bonds.is_empty(), "no Na-Na bond expected");
        assert!(report.rejected_long >= 1);
        // Without an anion the metallic contact survives.
        let mut metal = make_structure(None, &[(11, [0.0, 0.0, 0.0]), (11, [2.0, 0.0, 0.0])]);
        rebuild_bond_table(&mut metal, &BondingOptions::default());
        assert_eq!(
            metal.bonds.len(),
            1,
            "alkali metal contact kept without anions"
        );
    }

    #[test]
    fn oxyanion_centre_does_not_bond_to_metal() {
        // Sulfate-like S with four O; Sr at 3.4 A from S (inside the covalent
        // window 1.18*(1.05+1.95)=3.54 but outside any Sr-O contact).
        let mut s = make_structure(
            None,
            &[
                (16, [0.0, 0.0, 0.0]),
                (8, [1.47, 0.0, 0.0]),
                (8, [-1.47, 0.0, 0.0]),
                (8, [0.0, 1.47, 0.0]),
                (8, [0.0, -1.47, 0.0]),
                (38, [0.0, 0.0, 3.40]),
            ],
        );
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        let has_sr_s = s.bonds.iter().any(|b| {
            let (za, zb) = (s.atoms[b.a].z, s.atoms[b.b].z);
            (za == 38 && zb == 16) || (za == 16 && zb == 38)
        });
        assert!(!has_sr_s, "oxyanion centre must not bond to Sr");
        let s_o = s
            .bonds
            .iter()
            .filter(|b| {
                (s.atoms[b.a].z == 16 && s.atoms[b.b].z == 8)
                    || (s.atoms[b.a].z == 8 && s.atoms[b.b].z == 16)
            })
            .count();
        assert_eq!(s_o, 4, "four S-O bonds");
        assert!(report.rejected_long >= 1);
    }

    /// Central carbon with five oxygen ligands (three equatorial + two axial so
    /// the O...O distances stay outside the O-O bond window), each oxygen also
    /// carrying a hydrogen so that capping a C-O contact never leaves the
    /// oxygen isolated (the reference engine restores bonds of isolated atoms).
    fn overcoordinated_carbon_atoms() -> Vec<(i32, [f64; 3])> {
        let mut atoms: Vec<(i32, [f64; 3])> = vec![(6, [0.0, 0.0, 0.0])];
        let ligands: [(f64, [f64; 3]); 5] = [
            (1.32, [1.0, 0.0, 0.0]),
            (1.32, [0.0, 1.0, 0.0]),
            (1.32, [-1.0, 0.0, 0.0]),
            (1.32, [0.0, -1.0, 0.0]),
            (1.47, [0.0, 0.0, 1.0]),
        ];
        for (d, dir) in ligands {
            let o = [d * dir[0], d * dir[1], d * dir[2]];
            atoms.push((8, o));
            atoms.push((
                1,
                [
                    o[0] + 0.98 * dir[0],
                    o[1] + 0.98 * dir[1],
                    o[2] + 0.98 * dir[2],
                ],
            ));
        }
        atoms
    }

    #[test]
    fn valence_saturation_caps_long_bonds_and_flags_kept_ones() {
        let atoms = overcoordinated_carbon_atoms();
        let mut s = make_structure(None, &atoms);
        let opts = BondingOptions {
            extra_coordination: 0, // carbon cap = 4 + 0
            ..Default::default()
        };
        let report = rebuild_bond_table(&mut s, &opts);
        let c_degree = degree(&s, 0);
        assert_eq!(c_degree, 4, "carbon cap is 4; bonds: {:?}", s.bonds);
        assert_eq!(report.capped_by_valence, 1);
        // The longest C-O contact (1.47 A) is the one that was dropped.
        assert!(!s
            .bonds
            .iter()
            .any(|b| (b.a == 0 || b.b == 0) && (b.length - 1.47).abs() < 0.02));
        // Every oxygen keeps at least its O-H bond; the four bonded oxygens
        // have degree 2, the stripped axial oxygen degree 1, every H degree 1.
        for i in 1..=10 {
            let expected = if i == 9 {
                1
            } else if i % 2 == 1 {
                2
            } else {
                1
            };
            assert_eq!(degree(&s, i), expected, "ligand {i}");
        }
        assert!(s
            .bonds
            .iter()
            .any(|b| b.flags & bond_flags::VALENCE_CAPPED != 0));
        // Disabling saturation keeps every candidate.
        let mut s2 = make_structure(None, &atoms);
        let opts2 = BondingOptions {
            valence_saturation: false,
            ..Default::default()
        };
        rebuild_bond_table(&mut s2, &opts2);
        assert_eq!(degree(&s2, 0), 5);
    }

    #[test]
    fn valence_saturation_keeps_bonds_tied_at_the_cap_boundary() {
        // Five identical C-O contacts: a cap of four must not break the tie.
        let mut atoms: Vec<(i32, [f64; 3])> = vec![(6, [0.0, 0.0, 0.0])];
        let dirs: [[f64; 3]; 5] = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        for dir in dirs {
            atoms.push((8, [1.32 * dir[0], 1.32 * dir[1], 1.32 * dir[2]]));
            atoms.push((
                1,
                [
                    1.32 * dir[0] + 0.98 * dir[0],
                    1.32 * dir[1] + 0.98 * dir[1],
                    1.32 * dir[2] + 0.98 * dir[2],
                ],
            ));
        }
        let mut s = make_structure(None, &atoms);
        let opts = BondingOptions {
            extra_coordination: 0,
            ..Default::default()
        };
        let report = rebuild_bond_table(&mut s, &opts);
        assert_eq!(degree(&s, 0), 5, "tied shell must be kept intact");
        assert_eq!(report.capped_by_valence, 0);
    }

    #[test]
    fn disorder_groups_never_bond() {
        let mut s = make_structure(None, &[(13, [0.0, 0.0, 0.0]), (12, [1.5, 0.0, 0.0])]);
        s.sites[0].disorder_group = "1".into();
        s.sites[1].disorder_group = "2".into();
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert!(s.bonds.is_empty(), "disordered sites must not bond");
        assert!(report.rejected_disorder >= 1);
        // Same group is allowed to bond.
        s.sites[1].disorder_group = "1".into();
        rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 1);
    }

    #[test]
    fn hydrogen_bond_is_added_with_order_zero() {
        // O-H...O geometry: O1 at origin, H at 0.96 A, acceptor O2 at 2.80 A.
        let mut s = make_structure(
            None,
            &[
                (8, [0.0, 0.0, 0.0]),
                (1, [0.96, 0.0, 0.0]),
                (8, [2.80, 0.0, 0.0]),
            ],
        );
        let opts = BondingOptions {
            include_hydrogen_bonds: true,
            ..Default::default()
        };
        let report = rebuild_bond_table(&mut s, &opts);
        let h_bonds: Vec<&Bond> = s.bonds.iter().filter(|b| b.order == 0).collect();
        assert_eq!(
            h_bonds.len(),
            1,
            "one O-H...O hydrogen bond, got {:?}",
            s.bonds
        );
        assert_eq!(report.hydrogen_bonds, 1);
        assert_eq!(
            h_bonds[0].flags & bond_flags::HYDROGEN,
            bond_flags::HYDROGEN
        );
        assert!((h_bonds[0].length as f64 - 1.84).abs() < 1e-3);
        // Without the option no hydrogen bond is recorded.
        let mut s2 = make_structure(
            None,
            &[
                (8, [0.0, 0.0, 0.0]),
                (1, [0.96, 0.0, 0.0]),
                (8, [2.80, 0.0, 0.0]),
            ],
        );
        rebuild_bond_table(&mut s2, &BondingOptions::default());
        assert!(s2.bonds.iter().all(|b| b.order != 0));
        // Hydrogen bonds (order 0) do not count as covalent bonds, so the
        // acceptor O2 is reported as unbonded while the donor O1 and H are not.
        assert_eq!(report.unbonded_atoms, 1);
    }

    #[test]
    fn self_image_bonds_are_canonical_and_unique() {
        // Linear chain along a: carbon at 0 with cell a=2.5 A; its own images
        // at +-a are within the C-C window (1.18*1.52=1.79 A)? 2.5 > 1.79 so
        // use a = 1.6 A: self images at +-1.6 A are bonded, recorded once.
        let mut s = make_structure(Some((1.6, 10.0, 10.0)), &[(6, [0.0, 0.0, 0.0])]);
        let report = rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(
            s.bonds.len(),
            1,
            "+-a self image collapses to one periodic edge"
        );
        assert_eq!(s.bonds[0].a, 0);
        assert_eq!(s.bonds[0].b, 0);
        assert_eq!(s.bonds[0].shift, IVec3::new(1, 0, 0));
        assert_eq!(report.accepted, 1);
        assert_eq!(report.unbonded_atoms, 0);
    }

    #[test]
    fn manual_bond_editing_round_trip() {
        let mut s = halite_structure();
        rebuild_bond_table(&mut s, &BondingOptions::default());
        let initial = s.bonds.len();
        assert_eq!(initial, 24);
        assert_eq!(remove_bonds_by_element_pair(&mut s, 11, 17), 24);
        assert!(s.bonds.is_empty());
        assert_eq!(add_bonds_by_element_pair(&mut s, 11, 17, 0.5, 3.0, 1), 24);
        assert_eq!(s.bonds.len(), 24);
        assert!(add_manual_bond(&mut s, 0, 1, IVec3::ZERO, 2));
        assert!(s
            .bonds
            .iter()
            .any(|b| b.a == 0 && b.b == 1 && b.shift == IVec3::ZERO && b.order == 2));
        assert!(s
            .bonds
            .iter()
            .any(|b| b.a == 0 && b.b == 1 && b.order == 2 && b.flags & bond_flags::MANUAL != 0));
        assert!(remove_exact_bond(&mut s, 0, 1, IVec3::ZERO));
        assert!(!s
            .bonds
            .iter()
            .any(|b| b.a == 0 && b.b == 1 && b.shift == IVec3::ZERO && b.order == 2));
        // Reject invalid indices and zero-shift self bonds.
        assert!(!add_manual_bond(&mut s, 0, 0, IVec3::ZERO, 1));
        assert!(!add_manual_bond(&mut s, 99, 0, IVec3::ZERO, 1));
        assert!(!remove_exact_bond(&mut s, 99, 0, IVec3::ZERO));
        // RemoveBondsForAtom clears every incident bond.
        let before = s.bonds.len();
        let removed = remove_bonds_for_atom(&mut s, 0);
        assert!(removed > 0);
        assert_eq!(s.bonds.len(), before - removed);
        assert!(s.bonds.iter().all(|b| b.a != 0 && b.b != 0));
        // set_bond_order_at / remove_bond_at / remove_bonds_between.
        let len = s.bonds.len();
        assert!(set_bond_order_at(&mut s, 0, 3));
        assert_eq!(s.bonds[0].order, 3);
        assert_eq!(s.bonds[0].flags & bond_flags::MANUAL, bond_flags::MANUAL);
        assert!(!set_bond_order_at(&mut s, len, 1));
        assert!(!remove_bond_at(&mut s, len));
        assert!(remove_bond_at(&mut s, 0));
        assert_eq!(s.bonds.len(), len - 1);
        let between = remove_bonds_between(&mut s, 1, 4);
        assert!(between <= s.bonds.len());
    }

    #[test]
    fn empty_structure_reports_zero_bonds() {
        let s = make_structure(None, &[]);
        let (bonds, report) = build_periodic_bonds(&s, &BondingOptions::default());
        assert!(bonds.is_empty());
        assert_eq!(report.accepted, 0);
        assert_eq!(report.summary, "0 bonds · 0 capped · 0.00 ms");
    }

    #[test]
    fn non_finite_atom_coordinates_never_produce_bonds() {
        let mut s = halite_structure();
        s.atoms[0].frac = DVec3::new(f64::NAN, 0.0, 0.0);
        s.atoms[0].cart = DVec3::new(f64::NAN, 0.0, 0.0);
        let (bonds, report) = build_periodic_bonds(&s, &BondingOptions::default());
        assert!(
            bonds.iter().all(|b| b.length.is_finite()),
            "bonds = {bonds:?}"
        );
        assert!(bonds
            .iter()
            .all(|b| b.a < s.atoms.len() && b.b < s.atoms.len()));
        assert!(report.elapsed_ms.is_finite());
        // Non-finite option values fall back to the safe defaults.
        let opts = BondingOptions {
            tolerance: f32::NAN,
            min_factor: f32::INFINITY,
            ..Default::default()
        };
        let mut s2 = halite_structure();
        let (bonds2, _) = build_periodic_bonds(&s2, &opts);
        assert!(bonds2.iter().all(|b| b.length.is_finite()));
        s2.bonds = bonds2;
    }

    #[test]
    fn note_replaces_previous_summary() {
        let mut s = halite_structure();
        s.note = "Parsed CIF.".to_string();
        rebuild_bond_table(&mut s, &BondingOptions::default());
        let first = s.note.clone();
        assert!(first.starts_with("Parsed CIF.  "));
        assert!(first.contains("24 bonds"));
        rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.note.matches("24 bonds").count(), 1, "note was {}", s.note);
        assert!(s.note.starts_with("Parsed CIF.  "));
    }
}
