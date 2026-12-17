//! Asymmetric unit, expanded unit cell and periodic bond table.

use crate::cell::Cell;
use crate::elements::{element_symbol, get_element};
use crate::math::{DVec3, IVec3};
use crate::symmetry::SymOp;
use std::collections::{BTreeMap, HashMap};

pub const MAX_EXPANDED_ATOMS: usize = 400_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceFormat {
    #[default]
    Unknown,
    Cif,
    Xyz,
    Vesta,
    Poscar,
    Pdb,
}

impl SourceFormat {
    pub fn name(self) -> &'static str {
        match self {
            SourceFormat::Cif => "CIF",
            SourceFormat::Xyz => "XYZ",
            SourceFormat::Vesta => "VESTA",
            SourceFormat::Poscar => "POSCAR",
            SourceFormat::Pdb => "PDB",
            SourceFormat::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AtomSite {
    pub label: String,
    pub element: String,
    pub z: i32,
    pub frac: DVec3,
    pub cart: DVec3,
    pub occupancy: f64,
    pub uiso: f64,
    pub has_uiso: bool,
    pub disorder_group: String,
    pub disorder_assembly: String,
    pub has_cartesian: bool,
}

impl AtomSite {
    pub fn new() -> Self {
        Self {
            element: "X".to_string(),
            occupancy: 1.0,
            ..Default::default()
        }
    }
}

/// One atom in the expanded unit cell.
#[derive(Clone, Debug, Default)]
pub struct Atom {
    pub frac: DVec3,
    pub cart: DVec3,
    pub z: i32,
    pub site: usize,
    pub sym_op: usize,
    pub occupancy: f32,
    pub generated: bool,
}

/// A periodic bond inside the unit cell: `b` participates through lattice shift.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bond {
    pub a: usize,
    pub b: usize,
    pub shift: IVec3,
    pub length: f32,
    pub order: u8,
    pub flags: u8,
}

impl Bond {
    pub fn new(a: usize, b: usize, shift: IVec3, length: f32) -> Self {
        Self {
            a,
            b,
            shift,
            length,
            order: 1,
            flags: 0,
        }
    }
}

pub mod bond_flags {
    pub const HYDROGEN: u8 = 1 << 0;
    pub const IMAGE: u8 = 1 << 1;
    pub const VALENCE_CAPPED: u8 = 1 << 2;
    pub const MANUAL: u8 = 1 << 3;
}

#[derive(Clone, Debug, Default)]
pub struct Structure {
    pub format: SourceFormat,
    pub title: String,
    pub block_name: String,
    pub space_group_name: String,
    pub hall_name: String,
    pub formula: String,
    pub cell_contents: String,
    pub source_path: String,
    pub note: String,
    pub warnings: String,
    pub cell: Cell,
    pub periodic: bool,
    pub symmetry_expanded: bool,
    pub truncated: bool,
    pub space_group_number: i32,
    pub symmetry_op_count: usize,
    pub sites: Vec<AtomSite>,
    pub symmetry_ops: Vec<SymOp>,
    pub atoms: Vec<Atom>,
    pub bonds: Vec<Bond>,
    pub element_counts: BTreeMap<i32, usize>,
    pub element_order: Vec<i32>,
    pub center: DVec3,
    pub bound_radius: f64,
}

impl Structure {
    pub fn is_empty(&self) -> bool {
        self.atoms.is_empty() && self.sites.is_empty()
    }

    pub fn atom_count(&self) -> usize {
        self.atoms.len()
    }
}

fn wrap_to_unit(frac: DVec3) -> DVec3 {
    let mut out = [0.0f64; 3];
    for i in 0..3 {
        let mut value = frac[i];
        if !value.is_finite() {
            value = 0.0;
        }
        value -= value.floor();
        if value >= 1.0 {
            value -= 1.0;
        }
        if value < 0.0 {
            value = 0.0;
        }
        out[i] = value;
    }
    DVec3::from_array(out)
}

fn wrap_delta_half(delta: DVec3) -> DVec3 {
    let mut out = [0.0f64; 3];
    for i in 0..3 {
        let mut value = delta[i];
        value -= (value + 0.5).floor();
        out[i] = value;
    }
    DVec3::from_array(out)
}

fn same_fractional_position(a: DVec3, b: DVec3, tolerance: f64) -> bool {
    let d = wrap_delta_half(a - b);
    d.x.abs() <= tolerance && d.y.abs() <= tolerance && d.z.abs() <= tolerance
}

struct FractionalGrid {
    size: [i32; 3],
    buckets: HashMap<(i32, i32, i32), Vec<usize>>,
}

impl FractionalGrid {
    fn configure(tolerance: f64) -> Self {
        let clamped = tolerance.clamp(1e-9, 0.5);
        let mut size = 1i32;
        if clamped < 0.5 {
            let edges = (1.0 / clamped).floor();
            if (1.0..1e6).contains(&edges) {
                size = edges as i32;
            }
        }
        Self {
            size: [size.max(1); 3],
            buckets: HashMap::new(),
        }
    }

    fn wrap(value: i32, modulo: i32) -> i32 {
        if modulo <= 1 {
            return 0;
        }
        let mut wrapped = value % modulo;
        if wrapped < 0 {
            wrapped += modulo;
        }
        wrapped
    }

    fn bucket_of(&self, frac: DVec3) -> (i32, i32, i32) {
        let mut out = [0i32; 3];
        for i in 0..3 {
            let scaled = (frac[i] * self.size[i] as f64).floor();
            let index = scaled.clamp(-1.0e9, 1.0e9) as i32;
            out[i] = Self::wrap(index, self.size[i]);
        }
        (out[0], out[1], out[2])
    }

    fn insert(&mut self, frac: DVec3, index: usize) {
        let key = self.bucket_of(frac);
        self.buckets.entry(key).or_default().push(index);
    }

    fn find_near(&self, frac: DVec3, tolerance: f64, positions: &[DVec3]) -> Option<usize> {
        let (bx, by, bz) = self.bucket_of(frac);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let key = (
                        Self::wrap(bx + dx, self.size[0]),
                        Self::wrap(by + dy, self.size[1]),
                        Self::wrap(bz + dz, self.size[2]),
                    );
                    if let Some(candidates) = self.buckets.get(&key) {
                        for &candidate in candidates {
                            if candidate < positions.len()
                                && same_fractional_position(frac, positions[candidate], tolerance)
                            {
                                return Some(candidate);
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

/// Expands the asymmetric unit through the symmetry operations, de-duplicating
/// special-position copies and capping pathological growth.
pub fn expand_structure_symmetry(structure: &mut Structure, merge_tolerance: f64) {
    structure.symmetry_op_count = structure.symmetry_ops.len();
    structure.symmetry_expanded = structure.symmetry_ops.iter().any(|op| !op.is_identity());
    if structure.sites.is_empty() {
        return;
    }
    structure.atoms.clear();
    let tolerance = merge_tolerance.max(1e-9);

    if !structure.cell.valid {
        structure.symmetry_expanded = false;
        structure.atoms.reserve(structure.sites.len());
        for (site_index, site) in structure.sites.iter().enumerate() {
            if !(site.occupancy > 0.0) {
                continue;
            }
            let cart = if site.has_cartesian {
                site.cart
            } else {
                structure.cell.to_cart(site.frac)
            };
            structure.atoms.push(Atom {
                frac: site.frac,
                cart,
                z: site.z,
                site: site_index,
                sym_op: 0,
                occupancy: site.occupancy as f32,
                generated: false,
            });
        }
        return;
    }

    let identity_only;
    let operations: &[SymOp] = if structure.symmetry_ops.is_empty() {
        structure.symmetry_expanded = false;
        identity_only = vec![SymOp::identity()];
        &identity_only
    } else {
        &structure.symmetry_ops
    };

    struct Copy {
        frac: DVec3,
        site: usize,
        op_index: usize,
        z: i32,
        occupancy: f64,
    }

    let op_is_identity: Vec<bool> = operations.iter().map(|op| op.is_identity()).collect();
    let mut grids: HashMap<i32, FractionalGrid> = HashMap::new();
    let mut copies: Vec<Copy> = Vec::new();
    let mut positions: Vec<DVec3> = Vec::new();
    let reserve = structure
        .sites
        .len()
        .saturating_mul(operations.len())
        .min(MAX_EXPANDED_ATOMS);
    copies.reserve(reserve);

    'sites: for (site_index, site) in structure.sites.iter().enumerate() {
        if !(site.occupancy > 0.0) {
            continue;
        }
        let grid = grids
            .entry(site.z)
            .or_insert_with(|| FractionalGrid::configure(tolerance));
        for (op_index, op) in operations.iter().enumerate() {
            let frac = wrap_to_unit(op.apply(site.frac));
            if let Some(existing) = grid.find_near(frac, tolerance, &positions) {
                let copy = &mut copies[existing];
                copy.occupancy = copy.occupancy.max(site.occupancy);
                if op_is_identity[op_index] && !op_is_identity[copy.op_index] {
                    copy.site = site_index;
                    copy.op_index = op_index;
                }
                continue;
            }
            if copies.len() >= MAX_EXPANDED_ATOMS {
                structure.truncated = true;
                break 'sites;
            }
            let new_index = copies.len();
            grid.insert(frac, new_index);
            copies.push(Copy {
                frac,
                site: site_index,
                op_index,
                z: site.z,
                occupancy: site.occupancy,
            });
            positions.push(frac);
        }
    }

    structure.atoms.reserve(copies.len());
    for copy in copies {
        structure.atoms.push(Atom {
            frac: copy.frac,
            cart: structure.cell.to_cart(copy.frac),
            z: copy.z,
            site: copy.site,
            sym_op: copy.op_index,
            occupancy: copy.occupancy as f32,
            generated: !op_is_identity[copy.op_index],
        });
    }
}

/// Recomputes Cartesian positions, element counts, formula, center and radius.
pub fn refresh_structure(structure: &mut Structure) {
    if structure.cell.valid {
        let cell = structure.cell;
        for atom in &mut structure.atoms {
            atom.cart = cell.to_cart(atom.frac);
        }
    }
    structure.element_counts.clear();
    structure.element_order.clear();
    for atom in &structure.atoms {
        let count = structure.element_counts.entry(atom.z).or_insert(0);
        *count += 1;
        if *count == 1 {
            structure.element_order.push(atom.z);
        }
    }
    structure.cell_contents =
        formula_from_counts(&structure.element_counts, &structure.element_order);
    if structure.formula.is_empty() {
        structure.formula = structure.cell_contents.clone();
    }
    if structure.atoms.is_empty() {
        structure.center = if structure.cell.valid {
            structure.cell.center()
        } else {
            DVec3::ZERO
        };
        structure.bound_radius = if structure.cell.valid {
            (structure.cell.diagonal() * 0.5 + 1.0).max(1.0)
        } else {
            8.0
        };
        return;
    }
    let mut sum = DVec3::ZERO;
    for atom in &structure.atoms {
        sum += atom.cart;
    }
    structure.center = sum / structure.atoms.len() as f64;
    let mut max_distance_sq = 0.0f64;
    for atom in &structure.atoms {
        max_distance_sq = max_distance_sq.max((atom.cart - structure.center).length_sq());
    }
    structure.bound_radius = (max_distance_sq.sqrt() + 1.0).max(1.0);
}

pub fn sites_are_disordered(a: &AtomSite, b: &AtomSite) -> bool {
    fn is_active_group(g: &str) -> bool {
        !g.is_empty() && g != "." && g != "?" && g != "0"
    }
    if !is_active_group(&a.disorder_group) || !is_active_group(&b.disorder_group) {
        return false;
    }
    fn norm_assembly(s: &str) -> &str {
        if s == "." || s == "?" {
            ""
        } else {
            s
        }
    }
    norm_assembly(&a.disorder_assembly) == norm_assembly(&b.disorder_assembly)
        && a.disorder_group != b.disorder_group
}

fn append_subscript(out: &mut String, count: usize) {
    if count <= 1 {
        return;
    }
    for digit in count.to_string().chars() {
        if let Some(d) = digit.to_digit(10) {
            if let Some(ch) = char::from_u32(0x2080 + d) {
                out.push(ch);
            }
        }
    }
}

/// Hill-like ranking: carbon first, hydrogen second, then alphabetical symbol.
fn hill_rank(z: i32) -> i32 {
    if z == 6 {
        0
    } else if z == 1 {
        1
    } else {
        2
    }
}

pub fn formula_from_counts(counts: &BTreeMap<i32, usize>, order: &[i32]) -> String {
    let mut ordered: Vec<i32> = Vec::new();
    for &z in order {
        if counts.contains_key(&z) && !ordered.contains(&z) {
            ordered.push(z);
        }
    }
    let mut remaining: Vec<i32> = counts
        .keys()
        .copied()
        .filter(|z| !ordered.contains(z))
        .collect();
    remaining.sort_by(|&a, &b| {
        hill_rank(a)
            .cmp(&hill_rank(b))
            .then_with(|| element_symbol(a).cmp(element_symbol(b)))
    });
    let mut out = String::new();
    for z in ordered.into_iter().chain(remaining) {
        if let Some(&count) = counts.get(&z) {
            if count == 0 {
                continue;
            }
            out.push_str(element_symbol(z));
            append_subscript(&mut out, count);
        }
    }
    out
}

/// A short one-line summary for tooltips and the window title.
pub fn structure_summary_line(structure: &Structure) -> String {
    let mut parts: Vec<String> = Vec::new();
    let formula = if !structure.cell_contents.is_empty() {
        &structure.cell_contents
    } else {
        &structure.formula
    };
    if !formula.is_empty() {
        parts.push(formula.clone());
    }
    if !structure.space_group_name.is_empty() {
        parts.push(structure.space_group_name.clone());
    } else if structure.space_group_number > 0 {
        parts.push(format!("SG #{}", structure.space_group_number));
    }
    let atom_count = structure.atom_count();
    if atom_count > 0 {
        parts.push(format!(
            "{atom_count} {}",
            if atom_count == 1 { "atom" } else { "atoms" }
        ));
    }
    if parts.is_empty() {
        "Empty structure".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Density computed from cell contents and unit-cell volume (g/cm^3).
pub fn density_g_cm3(structure: &Structure) -> f64 {
    if !structure.cell.valid || structure.cell.volume <= 0.0 {
        return 0.0;
    }
    let mut mass = 0.0;
    for atom in &structure.atoms {
        mass += get_element(atom.z).atomic_mass * atom.occupancy as f64;
    }
    // g/mol / (A^3 * 1e-24 cm^3) * (1/NA) = mass / (volume * 0.602214076)
    mass / (structure.cell.volume * 0.602214076)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_uses_subscripts_and_hill_order() {
        let mut counts = BTreeMap::new();
        counts.insert(11, 4);
        counts.insert(17, 4);
        let order = vec![11, 17];
        assert_eq!(formula_from_counts(&counts, &order), "Na₄Cl₄");
    }

    #[test]
    fn wrap_handles_rounding_and_negative() {
        let f = wrap_to_unit(DVec3::new(-0.0000001, 1.0, 0.25));
        assert_eq!(f, DVec3::new(0.9999999, 0.0, 0.25));
    }
}
