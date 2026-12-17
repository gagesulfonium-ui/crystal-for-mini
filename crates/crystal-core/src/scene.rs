//! Display-scene construction (port of crystal++ 1.7.0 `SceneBuilder.cpp`).
//!
//! The builder materialises exactly the conventions the renderer relies on:
//!   * world positions are centred on the supercell block;
//!   * every periodic bond is emitted once per a-cell, so grid-crossing bonds
//!     stick out of the block; both forward and reverse (incoming) boundary
//!     bonds are materialised so face atoms never lose a neighbour;
//!   * boundary images are created on demand while bonds are materialised, so
//!     every drawn bond ends on a visible atom whenever the budget allows;
//!   * with boundary images off, atoms on an outer face are folded back onto
//!     the opposite face ("wrapped" copies) to complete the textbook cell;
//!   * coordination polyhedra are built from the materialised bond list (both
//!     endpoints inspected), falling back to the periodic bond table so that
//!     every polyhedron vertex has a displayed ligand atom and a connecting
//!     bond; multi-element centre lists are supported;
//!   * ambient occlusion is baked with a hashed cell list.
//!
//! Everything is safe Rust, single-threaded and deterministic (the reference
//! engine parallelises the same deterministic work).

use crate::bonding::{build_periodic_bonds, BondingOptions};
use crate::cell::Cell;
use crate::elements::get_element;
use crate::math::{Aabb, DVec3, IVec3, Vec3};
use crate::structure::{bond_flags, Bond, Structure};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

pub mod scene_flags {
    pub const BOUNDARY: u32 = 1 << 0;
    pub const SURFACE: u32 = 1 << 1;
    pub const DISORDER_MINOR: u32 = 1 << 2;
    pub const WRAP: u32 = 1 << 3;
}

#[derive(Clone, Debug, Default)]
pub struct SceneAtom {
    pub pos: Vec3,
    pub z: i32,
    pub site: i32,
    pub cell: IVec3,
    pub flags: u32,
    pub occupancy: f32,
    pub ao: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SceneBond {
    pub a: Vec3,
    pub b: Vec3,
    pub atom_a: i32,
    pub atom_b: i32,
    pub za: i32,
    pub zb: i32,
    pub source_bond: i32,
    pub shift: IVec3,
    pub length: f32,
    pub order: u8,
    pub flags: u8,
}

#[derive(Clone, Debug, Default)]
pub struct ScenePolyhedron {
    pub center_atom: i32,
    pub center_z: i32,
    pub center: Vec3,
    pub ligand_atoms: Vec<i32>,
    pub vertices: Vec<Vec3>,
    pub faces: Vec<u32>,
    pub edges: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct SceneStats {
    pub atoms: usize,
    pub boundary_atoms: usize,
    pub bonds: usize,
    pub polyhedra: usize,
    pub supercell_x: i32,
    pub supercell_y: i32,
    pub supercell_z: i32,
    pub unit_cell_atoms: usize,
    pub unit_cell_bonds: usize,
    pub complete_cell: bool,
    pub truncated: bool,
    pub polyhedra_limited: bool,
    pub build_ms: f64,
    pub bond_ms: f64,
    pub poly_ms: f64,
    pub threads_used: i32,
}

#[derive(Clone, Debug)]
pub struct SceneModel {
    pub atoms: Vec<SceneAtom>,
    pub bonds: Vec<SceneBond>,
    pub polyhedra: Vec<ScenePolyhedron>,
    pub bounds: Aabb,
    pub center: Vec3,
    pub radius: f32,
    pub stats: SceneStats,
}

impl Default for SceneModel {
    fn default() -> Self {
        Self {
            atoms: Vec::new(),
            bonds: Vec::new(),
            polyhedra: Vec::new(),
            bounds: Aabb::default(),
            center: Vec3::ZERO,
            radius: 1.0,
            stats: SceneStats::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SceneParams {
    pub supercell: IVec3,
    pub include_boundary: bool,
    pub complete_cell: bool,
    pub bonding: BondingOptions,
    pub auto_bond_if_empty: bool,
    pub build_polyhedra: bool,
    pub polyhedron_center_z: i32,
    pub polyhedron_center_zs: Vec<i32>,
    pub polyhedron_complete_shells: bool,
    pub polyhedron_include_wrapped: bool,
    pub max_polyhedra: usize,
    pub max_atoms: usize,
    pub compute_ambient_occlusion: bool,
    pub ao_radius: f32,
}

impl Default for SceneParams {
    fn default() -> Self {
        Self {
            supercell: IVec3::new(1, 1, 1),
            include_boundary: false,
            complete_cell: true,
            bonding: BondingOptions::default(),
            auto_bond_if_empty: true,
            build_polyhedra: true,
            polyhedron_center_z: 0,
            polyhedron_center_zs: Vec::new(),
            polyhedron_complete_shells: true,
            polyhedron_include_wrapped: true,
            max_polyhedra: 4000,
            max_atoms: 250_000,
            compute_ambient_occlusion: true,
            ao_radius: 4.2,
        }
    }
}

// Hard safety limits independent of the caller-supplied parameters.
const BOND_LIMIT: usize = 1_500_000;
const MAX_SCENE_ATOMS: usize = 2_000_000;
const LIGAND_DEDUP_SQ: f32 = 1e-6;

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
    if value < lo {
        lo
    } else if value > hi {
        hi
    } else {
        value
    }
}

/// Packed key for boundary images: (unit-cell atom index, supercell cell).
fn boundary_key(site: usize, cx: i32, cy: i32, cz: i32) -> i64 {
    let ax = (clamp_int(cx, -4096, 4095) + 4096) as u64;
    let ay = (clamp_int(cy, -4096, 4095) + 4096) as u64;
    let az = (clamp_int(cz, -4096, 4095) + 4096) as u64;
    (((site as u32 as u64) << 39) | (ax << 26) | (ay << 13) | az) as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WrappedKey {
    site: i32,
    qx: i64,
    qy: i64,
    qz: i64,
}

fn make_wrapped_key(site: i32, gp: DVec3) -> WrappedKey {
    WrappedKey {
        site,
        qx: (gp.x * 10000.0).round() as i64,
        qy: (gp.y * 10000.0).round() as i64,
        qz: (gp.z * 10000.0).round() as i64,
    }
}

// ------------------------------------------------------------------ convex hull helpers
#[derive(Clone, Copy)]
struct HullPoint2D {
    x: f32,
    y: f32,
    index: u32,
}

/// Convex polygon (counter-clockwise in the (x, y) plane) of a face's points.
fn convex_hull_2d(mut points: Vec<HullPoint2D>) -> Vec<u32> {
    points.sort_by(|a, b| {
        if a.x != b.x {
            a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal)
        }
    });
    let mut unique: Vec<HullPoint2D> = Vec::with_capacity(points.len());
    for p in points {
        if let Some(last) = unique.last() {
            if (p.x - last.x).abs() <= 1e-7 && (p.y - last.y).abs() <= 1e-7 {
                continue;
            }
        }
        unique.push(p);
    }
    let n = unique.len();
    let mut out: Vec<u32> = Vec::new();
    if n < 3 {
        out.reserve(n);
        for p in &unique {
            out.push(p.index);
        }
        return out;
    }
    let cross = |o: &HullPoint2D, a: &HullPoint2D, b: &HullPoint2D| -> f32 {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    };
    let mut stack = vec![0u32; 2 * n];
    let mut k = 0usize;
    for i in 0..n {
        while k >= 2
            && cross(
                &unique[stack[k - 2] as usize],
                &unique[stack[k - 1] as usize],
                &unique[i],
            ) <= 0.0
        {
            k -= 1;
        }
        stack[k] = i as u32;
        k += 1;
    }
    let lower = k + 1;
    let mut i = n - 1;
    while i > 0 {
        i -= 1;
        while k >= lower
            && cross(
                &unique[stack[k - 2] as usize],
                &unique[stack[k - 1] as usize],
                &unique[i],
            ) <= 0.0
        {
            k -= 1;
        }
        stack[k] = i as u32;
        k += 1;
    }
    if k < 2 {
        return out;
    }
    out.reserve(k - 1);
    for i in 0..(k - 1) {
        out.push(unique[stack[i] as usize].index);
    }
    out
}

/// Builds a convex hull from up to ~24 points. Returns triangle indices (CCW
/// seen from outside) and unique edge index pairs.
pub fn build_convex_hull(points: &[Vec3]) -> (Vec<u32>, Vec<u32>) {
    let mut triangles: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    if points.len() < 4 {
        return (triangles, edges);
    }

    // Work in a local, normalised frame: a 1e-6 side test is only meaningful
    // when the coordinates are order one.
    let mut centroid = Vec3::ZERO;
    for p in points {
        centroid += *p;
    }
    centroid = centroid * (1.0 / points.len() as f32);
    let mut scale = 0.0f32;
    for p in points {
        scale = scale.max((*p - centroid).length());
    }
    if !(scale > 1e-6) {
        return (triangles, edges);
    }

    let mut local: Vec<Vec3> = Vec::with_capacity(points.len());
    let mut source: Vec<u32> = Vec::with_capacity(points.len());
    const MERGE_SQ: f32 = 1e-8;
    for (i, p) in points.iter().enumerate() {
        let p = (*p - centroid) * (1.0 / scale);
        let mut duplicate = false;
        for q in &local {
            if (p - *q).length_sq() <= MERGE_SQ {
                duplicate = true;
                break;
            }
        }
        if duplicate {
            continue;
        }
        local.push(p);
        source.push(i as u32);
    }
    let n = local.len();
    if n < 4 {
        return (triangles, edges);
    }

    struct Face {
        normal: Vec3,
        distance: f32,
        points: Vec<u32>,
    }
    const EPS: f32 = 1e-6;
    let mut faces: Vec<Face> = Vec::new();
    faces.reserve(2 * n);
    let mut degenerate = false;
    for i in 0..n {
        for j in (i + 1)..n {
            for k in (j + 1)..n {
                let mut normal = (local[j] - local[i]).cross(local[k] - local[i]);
                let length = normal.length();
                if !(length > 1e-9) {
                    continue;
                }
                normal = normal / length;
                let mut distance = normal.dot(local[i]);
                let mut above = 0i32;
                let mut below = 0i32;
                for m in 0..n {
                    let side = normal.dot(local[m]) - distance;
                    if side > EPS {
                        above += 1;
                    } else if side < -EPS {
                        below += 1;
                    }
                }
                if above > 0 && below > 0 {
                    continue; // not a hull plane
                }
                if above == 0 && below == 0 {
                    degenerate = true; // coplanar input
                    continue;
                }
                if above > 0 {
                    normal = -normal;
                    distance = -distance;
                }
                let mut face_index: Option<usize> = None;
                for (fi, candidate) in faces.iter().enumerate() {
                    if candidate.normal.dot(normal) > 1.0 - 1e-5
                        && (candidate.distance - distance).abs() <= 1e-5
                    {
                        face_index = Some(fi);
                        break;
                    }
                }
                let fi = match face_index {
                    Some(fi) => fi,
                    None => {
                        faces.push(Face {
                            normal,
                            distance,
                            points: Vec::new(),
                        });
                        faces.len() - 1
                    }
                };
                for m in 0..n {
                    if (normal.dot(local[m]) - distance).abs() > EPS {
                        continue;
                    }
                    let index = m as u32;
                    if !faces[fi].points.contains(&index) {
                        faces[fi].points.push(index);
                    }
                }
            }
        }
    }
    if degenerate || faces.len() < 4 {
        return (triangles, edges);
    }

    for face in &faces {
        if face.points.len() < 3 {
            continue;
        }
        let in_plane =
            (local[face.points[1] as usize] - local[face.points[0] as usize]).normalized();
        if in_plane.length_sq() < 1e-12 {
            continue;
        }
        let tangent = face.normal.cross(in_plane); // (u, v, n) is right handed
        let mut center = Vec3::ZERO;
        for &index in &face.points {
            center += local[index as usize];
        }
        center = center * (1.0 / face.points.len() as f32);
        let mut flat: Vec<HullPoint2D> = Vec::with_capacity(face.points.len());
        for &index in &face.points {
            let relative = local[index as usize] - center;
            flat.push(HullPoint2D {
                x: relative.dot(in_plane),
                y: relative.dot(tangent),
                index,
            });
        }
        let polygon = convex_hull_2d(flat);
        if polygon.len() < 3 {
            continue;
        }
        for t in 1..(polygon.len() - 1) {
            triangles.push(source[polygon[0] as usize]);
            triangles.push(source[polygon[t] as usize]);
            triangles.push(source[polygon[t + 1] as usize]);
        }
        for t in 0..polygon.len() {
            let a = source[polygon[t] as usize];
            let b = source[polygon[(t + 1) % polygon.len()] as usize];
            if a == b {
                continue;
            }
            let lo = a.min(b);
            let hi = a.max(b);
            let mut exists = false;
            let mut e = 0usize;
            while e + 1 < edges.len() {
                if edges[e] == lo && edges[e + 1] == hi {
                    exists = true;
                    break;
                }
                e += 2;
            }
            if exists {
                continue;
            }
            edges.push(lo);
            edges.push(hi);
        }
    }
    (triangles, edges)
}

// ------------------------------------------------------------------ ambient occlusion
fn hash_cell(x: i32, y: i32, z: i32, table_size: usize) -> usize {
    let mut h = (x as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= (y as u32 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= (z as u32 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 29;
    (h & (table_size as u64 - 1)) as usize
}

/// Scalar bucket accumulator: `sum (1 - d/R)^2` for neighbours inside `R`.
fn bake_ao_bucket(
    px: f32,
    py: f32,
    pz: f32,
    radius_sq: f32,
    inv_radius: f32,
    bx: &[f32],
    by: &[f32],
    bz: &[f32],
) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..bx.len() {
        let dx = bx[i] - px;
        let dy = by[i] - py;
        let dz = bz[i] - pz;
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 <= 1e-8 || d2 >= radius_sq {
            continue;
        }
        let t = 1.0 - d2.sqrt() * inv_radius;
        sum += t * t;
    }
    sum
}

/// Bakes `ao` for every atom in place using a hashed cell list. The
/// reference engine runs the identical per-atom computation on a thread pool;
/// this deterministic single-threaded pass returns the same values.
fn bake_ambient_occlusion(atoms: &mut [SceneAtom], radius: f32) {
    let count = atoms.len();
    if count == 0 {
        return;
    }
    let safe_radius = radius.max(0.25);
    let inv_radius = 1.0 / safe_radius;
    let radius_sq = safe_radius * safe_radius;

    let mut table_size = 1024usize;
    while table_size < count * 2 {
        table_size <<= 1;
    }

    let mut cell_of: Vec<[i32; 3]> = vec![[0; 3]; count];
    let mut slot_of: Vec<usize> = vec![0; count];
    let mut bucket_start = vec![0u32; table_size + 1];
    for i in 0..count {
        let p = atoms[i].pos;
        let cx = (p.x * inv_radius).floor() as i32;
        let cy = (p.y * inv_radius).floor() as i32;
        let cz = (p.z * inv_radius).floor() as i32;
        cell_of[i] = [cx, cy, cz];
        let slot = hash_cell(cx, cy, cz, table_size);
        slot_of[i] = slot;
        bucket_start[slot + 1] += 1;
    }
    for s in 0..table_size {
        bucket_start[s + 1] += bucket_start[s];
    }
    let mut cursor: Vec<u32> = bucket_start[..table_size].to_vec();
    let mut bx = vec![0.0f32; count];
    let mut by = vec![0.0f32; count];
    let mut bz = vec![0.0f32; count];
    for i in 0..count {
        let slot = slot_of[i];
        let dst = cursor[slot] as usize;
        cursor[slot] += 1;
        let p = atoms[i].pos;
        bx[dst] = p.x;
        by[dst] = p.y;
        bz[dst] = p.z;
    }

    let mut ao_values = vec![1.0f32; count];
    let mut unique_slots = [0usize; 27];
    for i in 0..count {
        let p = atoms[i].pos;
        let c = cell_of[i];
        let mut n_unique = 0usize;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let slot = hash_cell(c[0] + dx, c[1] + dy, c[2] + dz, table_size);
                    if bucket_start[slot] == bucket_start[slot + 1] {
                        continue;
                    }
                    if !unique_slots[..n_unique].contains(&slot) {
                        unique_slots[n_unique] = slot;
                        n_unique += 1;
                    }
                }
            }
        }
        let mut occlusion = 0.0f64;
        for k in 0..n_unique {
            let slot = unique_slots[k];
            let s0 = bucket_start[slot] as usize;
            let s1 = bucket_start[slot + 1] as usize;
            occlusion += bake_ao_bucket(
                p.x,
                p.y,
                p.z,
                radius_sq,
                inv_radius,
                &bx[s0..s1],
                &by[s0..s1],
                &bz[s0..s1],
            ) as f64;
        }
        let ao = 1.0 / (1.0 + occlusion * 0.32);
        // Documented range is (0.25, 1]; the floor stays strictly above 0.25.
        ao_values[i] = clamp_f32(ao as f32, 0.2501, 1.0);
    }
    for i in 0..count {
        atoms[i].ao = ao_values[i];
    }
}

// ------------------------------------------------------------------ default centre
/// Default polyhedron centre for a given bond table: the least electronegative
/// non-hydrogen element whose coordination is between 3 and 8.
fn pick_default_center_z(structure: &Structure, bonds: &[Bond]) -> i32 {
    let atom_count = structure.atoms.len();
    if atom_count == 0 {
        return 0;
    }
    let mut coordination = vec![0i32; atom_count];
    for bond in bonds {
        if bond.order == 0 {
            continue;
        }
        if bond.a < atom_count {
            coordination[bond.a] += 1;
        }
        if bond.b < atom_count && bond.b != bond.a {
            coordination[bond.b] += 1;
        }
    }
    let mut best_z = 0i32;
    let mut best_electronegativity = f64::MAX;
    let mut best_count = 0usize;
    for i in 0..atom_count {
        let z = structure.atoms[i].z;
        if z <= 1 {
            continue; // hydrogen is never a polyhedron centre
        }
        let value = coordination[i];
        if !(3..=8).contains(&value) {
            continue;
        }
        let mut electronegativity = get_element(z).electronegativity;
        if !(electronegativity > 0.0) {
            electronegativity = 4.0;
        }
        let element_count = structure.element_counts.get(&z).copied().unwrap_or(0);
        let better = best_z == 0
            || electronegativity < best_electronegativity - 1e-6
            || ((electronegativity - best_electronegativity).abs() <= 1e-6
                && element_count > best_count);
        if better {
            best_z = z;
            best_electronegativity = electronegativity;
            best_count = element_count;
        }
    }
    if best_z != 0 {
        return best_z;
    }
    // Fall back to the most abundant non-hydrogen element.
    let mut fallback_z = 0i32;
    let mut fallback_count = 0usize;
    if !structure.element_counts.is_empty() {
        for (&z, &count) in &structure.element_counts {
            if z <= 1 {
                continue;
            }
            if count > fallback_count {
                fallback_count = count;
                fallback_z = z;
            }
        }
    } else {
        let mut counts = vec![0usize; 119];
        for atom in &structure.atoms {
            if atom.z > 0 && atom.z < 119 {
                counts[atom.z as usize] += 1;
            }
        }
        for z in 1..119usize {
            if z == 1 {
                continue;
            }
            if counts[z] > fallback_count {
                fallback_count = counts[z];
                fallback_z = z as i32;
            }
        }
    }
    fallback_z
}

/// Picks the default polyhedron centre element for a structure.
pub fn default_polyhedron_center_z(structure: &Structure) -> i32 {
    pick_default_center_z(structure, &structure.bonds)
}

pub fn scene_minimum_image_delta(cell: &Cell, from_cart: DVec3, to_cart: DVec3) -> Vec3 {
    if !cell.valid {
        return (to_cart - from_cart).as_f32();
    }
    cell.minimum_image(from_cart, to_cart).0.as_f32()
}

// ------------------------------------------------------------------ scene building helpers

#[allow(clippy::too_many_arguments)]
fn emit_connected_bond(
    out: &mut SceneModel,
    emitted_pairs: &mut HashSet<u64>,
    truncated: &mut bool,
    aborted: &mut bool,
    using_structure_bonds: bool,
    atom_a: i32,
    atom_b: i32,
    pos_a: Vec3,
    pos_b: Vec3,
    za: i32,
    zb: i32,
    source_bond: i32,
    bond_shift: IVec3,
    bond_len: f32,
    order: u8,
    flags: u8,
    is_image_bond: bool,
) {
    if out.bonds.len() >= BOND_LIMIT {
        *truncated = true;
        *aborted = true;
        return;
    }
    if atom_a >= 0 && atom_b >= 0 {
        if atom_a == atom_b {
            return;
        }
        let lo = atom_a.min(atom_b) as u32;
        let hi = atom_a.max(atom_b) as u32;
        let key = ((lo as u64) << 32) | hi as u64;
        if !emitted_pairs.insert(key) {
            return;
        }
    }
    let mut sb = SceneBond {
        a: pos_a,
        b: pos_b,
        atom_a,
        atom_b,
        za,
        zb,
        source_bond: if using_structure_bonds {
            source_bond
        } else {
            -1
        },
        shift: bond_shift,
        length: if bond_len > 0.0 {
            bond_len
        } else {
            (pos_b - pos_a).length()
        },
        order,
        flags,
    };
    if is_image_bond {
        sb.flags |= bond_flags::IMAGE;
    }
    out.bonds.push(sb);
}

/// Resolves the endpoint of a bond that leaves the primary supercell block.
/// Returns `(position, atom index or -1, is_boundary)`.
#[allow(clippy::too_many_arguments)]
fn resolve_outside_endpoint(
    structure: &Structure,
    params: &SceneParams,
    out: &mut SceneModel,
    lattice: bool,
    nx: i32,
    ny: i32,
    nz: i32,
    atom_budget: usize,
    block_center: DVec3,
    av: DVec3,
    bv: DVec3,
    cv: DVec3,
    unit_cart: &[DVec3],
    wrapped_atom_map: &mut HashMap<WrappedKey, i32>,
    boundary_atoms: &mut HashMap<i64, i32>,
    boundary_count: &mut i32,
    boundary_budget: i32,
    budget_exhausted: &mut bool,
    truncated: &mut bool,
    partner_site: usize,
    cell_x: i32,
    cell_y: i32,
    cell_z: i32,
) -> (Vec3, i32, bool) {
    let mut out_atom = -1i32;
    let mut is_boundary = false;
    let world =
        unit_cart[partner_site] + av * cell_x as f64 + bv * cell_y as f64 + cv * cell_z as f64
            - block_center;
    let out_pos = Vec3::new(world.x as f32, world.y as f32, world.z as f32);

    if params.complete_cell && !params.include_boundary && lattice {
        let source = &structure.atoms[partner_site];
        let gp = DVec3::new(
            cell_x as f64 + source.frac.x,
            cell_y as f64 + source.frac.y,
            cell_z as f64 + source.frac.z,
        );
        let eps = 1e-5;
        let on_closed_box = gp.x >= -eps
            && gp.x <= nx as f64 + eps
            && gp.y >= -eps
            && gp.y <= ny as f64 + eps
            && gp.z >= -eps
            && gp.z <= nz as f64 + eps;
        if on_closed_box {
            let key = make_wrapped_key(partner_site as i32, gp);
            if let Some(&found) = wrapped_atom_map.get(&key) {
                out_atom = found;
            } else if out.atoms.len() < atom_budget {
                let copy = SceneAtom {
                    pos: out_pos,
                    z: source.z,
                    site: partner_site as i32,
                    cell: IVec3::new(cell_x, cell_y, cell_z),
                    flags: scene_flags::SURFACE | scene_flags::WRAP,
                    occupancy: source.occupancy,
                    ao: 1.0,
                };
                out_atom = out.atoms.len() as i32;
                out.atoms.push(copy);
                wrapped_atom_map.insert(key, out_atom);
            }
        }
        return (out_pos, out_atom, is_boundary);
    }
    if params.include_boundary {
        let key = boundary_key(partner_site, cell_x, cell_y, cell_z);
        if let Some(&found) = boundary_atoms.get(&key) {
            out_atom = found;
            is_boundary = true;
        } else if !*budget_exhausted
            && *boundary_count < boundary_budget
            && out.atoms.len() < atom_budget
        {
            let source = &structure.atoms[partner_site];
            let image = SceneAtom {
                pos: out_pos,
                z: source.z,
                site: partner_site as i32,
                cell: IVec3::new(cell_x, cell_y, cell_z),
                flags: scene_flags::BOUNDARY,
                occupancy: source.occupancy,
                ao: 1.0,
            };
            out_atom = out.atoms.len() as i32;
            out.atoms.push(image);
            boundary_atoms.insert(key, out_atom);
            *boundary_count += 1;
            is_boundary = true;
        } else {
            *budget_exhausted = true;
            *truncated = true;
        }
    }
    (out_pos, out_atom, is_boundary)
}

/// Emits the bond between a folded face atom and its partner on a wrapped
/// atom when both endpoints are displayed.
#[allow(clippy::too_many_arguments)]
fn try_wrapped_face_bond(
    structure: &Structure,
    out: &mut SceneModel,
    wrapped_atom_map: &HashMap<WrappedKey, i32>,
    emitted_pairs: &mut HashSet<u64>,
    truncated: &mut bool,
    aborted: &mut bool,
    using_structure_bonds: bool,
    nx: i32,
    ny: i32,
    nz: i32,
    w_idx: usize,
    w_pos: Vec3,
    w_z: i32,
    g_w: DVec3,
    self_frac: DVec3,
    bond: &Bond,
    b_idx: usize,
    partner_site: usize,
    sx: i32,
    sy: i32,
    sz: i32,
) {
    let eps = 1e-5;
    let p_frac = structure.atoms[partner_site].frac;
    let gp = g_w + (p_frac - self_frac) + DVec3::new(sx as f64, sy as f64, sz as f64);
    if gp.x < -eps
        || gp.x > nx as f64 + eps
        || gp.y < -eps
        || gp.y > ny as f64 + eps
        || gp.z < -eps
        || gp.z > nz as f64 + eps
    {
        return;
    }
    let key = make_wrapped_key(partner_site as i32, gp);
    let Some(&partner_idx) = wrapped_atom_map.get(&key) else {
        return;
    };
    let partner_pos = out.atoms[partner_idx as usize].pos;
    let partner_z = out.atoms[partner_idx as usize].z;
    emit_connected_bond(
        out,
        emitted_pairs,
        truncated,
        aborted,
        using_structure_bonds,
        w_idx as i32,
        partner_idx,
        w_pos,
        partner_pos,
        w_z,
        partner_z,
        b_idx as i32,
        IVec3::new(sx, sy, sz),
        bond.length,
        bond.order,
        bond.flags,
        false,
    );
}

/// Resolves the displayed atom for a polyhedron ligand, materialising a
/// boundary image when complete shells are requested.
#[allow(clippy::too_many_arguments)]
fn resolve_or_create_ligand(
    out: &mut SceneModel,
    structure: &Structure,
    params: &SceneParams,
    lattice: bool,
    wrapped_atom_map: &HashMap<WrappedKey, i32>,
    boundary_atoms: &mut HashMap<i64, i32>,
    nx: i32,
    ny: i32,
    nz: i32,
    atom_budget: usize,
    partner_site: usize,
    lx: i32,
    ly: i32,
    lz: i32,
    lig_pos: Vec3,
) -> i32 {
    if lx >= 0 && lx < nx && ly >= 0 && ly < ny && lz >= 0 && lz < nz {
        let index = ((lz as i64 * ny as i64 + ly as i64) * nx as i64 + lx as i64)
            * structure.atoms.len() as i64
            + partner_site as i64;
        return index as i32;
    }
    if params.complete_cell && !params.include_boundary && lattice {
        let p_atom = &structure.atoms[partner_site];
        let gp = DVec3::new(
            lx as f64 + p_atom.frac.x,
            ly as f64 + p_atom.frac.y,
            lz as f64 + p_atom.frac.z,
        );
        if let Some(&found) = wrapped_atom_map.get(&make_wrapped_key(partner_site as i32, gp)) {
            return found;
        }
    }
    let b_key = boundary_key(partner_site, lx, ly, lz);
    if let Some(&found) = boundary_atoms.get(&b_key) {
        return found;
    }
    if params.polyhedron_complete_shells && out.atoms.len() < atom_budget {
        let p_atom = &structure.atoms[partner_site];
        let image = SceneAtom {
            pos: lig_pos,
            z: p_atom.z,
            site: partner_site as i32,
            cell: IVec3::new(lx, ly, lz),
            flags: scene_flags::BOUNDARY,
            occupancy: p_atom.occupancy,
            ao: 1.0,
        };
        let new_idx = out.atoms.len() as i32;
        out.atoms.push(image);
        boundary_atoms.insert(b_key, new_idx);
        return new_idx;
    }
    -1
}

#[derive(Clone, Copy, Default)]
struct Ligand {
    pos: Vec3,
    atom: i32,
}

// ------------------------------------------------------------------ public builder

/// Builds the render scene for a structure. Returns an error message when the
/// request is invalid (empty structure, zero budget) or the supercell cannot
/// fit in the atom budget; over-budget detail is truncated and reported
/// through `SceneStats::truncated`.
pub fn build_scene(structure: &Structure, params: &SceneParams) -> Result<SceneModel, String> {
    let build_start = Instant::now();
    let mut out = SceneModel::default();

    let unit_atoms = structure.atoms.len();
    if unit_atoms == 0 {
        return Err("structure has no atoms".to_string());
    }
    if params.max_atoms == 0 {
        return Err("atom budget must be positive".to_string());
    }

    let cell = structure.cell;
    let lattice = cell.valid && cell.volume > 1e-8;
    let mut nx = params.supercell.x.max(1);
    let mut ny = params.supercell.y.max(1);
    let mut nz = params.supercell.z.max(1);
    if !lattice {
        nx = 1;
        ny = 1;
        nz = 1;
    }
    // Hard cap the budget so hostile parameters cannot allocate unbounded memory.
    let atom_budget = params.max_atoms.min(MAX_SCENE_ATOMS).max(1);
    if nx as i64 > atom_budget as i64
        || ny as i64 > atom_budget as i64
        || nz as i64 > atom_budget as i64
    {
        return Err("supercell exceeds the atom budget".to_string());
    }
    let mut cell_count: i64 = 1;
    for value in [nx as i64, ny as i64, nz as i64] {
        if value > atom_budget as i64 || cell_count > atom_budget as i64 / value {
            return Err("supercell exceeds the atom budget".to_string());
        }
        cell_count *= value;
    }
    if unit_atoms as i64 > atom_budget as i64 / cell_count {
        return Err("supercell exceeds the atom budget".to_string());
    }
    let core_count64 = cell_count * unit_atoms as i64;
    if core_count64 > i32::MAX as i64 - 16 {
        return Err("scene atom count overflows".to_string());
    }
    let core_count = core_count64 as usize;

    // ---------------------------------------------------- unit cell data
    let mut unit_cart = vec![DVec3::ZERO; unit_atoms];
    for i in 0..unit_atoms {
        let atom = &structure.atoms[i];
        unit_cart[i] = if lattice {
            cell.to_cart(atom.frac)
        } else {
            atom.cart
        };
    }
    let block_center = if lattice {
        cell.to_cart(DVec3::new(
            nx as f64 * 0.5,
            ny as f64 * 0.5,
            nz as f64 * 0.5,
        ))
    } else {
        let mut lo = DVec3::splat(f64::MAX);
        let mut hi = DVec3::splat(f64::MIN);
        for p in &unit_cart {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            lo.z = lo.z.min(p.z);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
            hi.z = hi.z.max(p.z);
        }
        (lo + hi) * 0.5
    };
    let av = if lattice { cell.av } else { DVec3::ZERO };
    let bv = if lattice { cell.bv } else { DVec3::ZERO };
    let cv = if lattice { cell.cv } else { DVec3::ZERO };

    // ---------------------------------------------------- core atoms
    out.atoms.resize(core_count, SceneAtom::default());
    for linear in 0..cell_count as usize {
        let cx = (linear % nx as usize) as i32;
        let cy = ((linear / nx as usize) % ny as usize) as i32;
        let cz = (linear / (nx as usize * ny as usize)) as i32;
        let offset = av * cx as f64 + bv * cy as f64 + cv * cz as f64;
        let cell_on_face = (nx == 1 || cx == 0 || cx == nx - 1)
            || (ny == 1 || cy == 0 || cy == ny - 1)
            || (nz == 1 || cz == 0 || cz == nz - 1);
        let base = linear * unit_atoms;
        for s in 0..unit_atoms {
            let atom = &structure.atoms[s];
            let world = unit_cart[s] + offset - block_center;
            let target = &mut out.atoms[base + s];
            target.pos = Vec3::new(world.x as f32, world.y as f32, world.z as f32);
            target.z = atom.z;
            target.site = s as i32;
            target.cell = IVec3::new(cx, cy, cz);
            target.occupancy = atom.occupancy;
            target.ao = 1.0;
            let mut flags = 0u32;
            let mut surface = cell_on_face;
            if !surface {
                let copy = atom.frac + DVec3::new(cx as f64, cy as f64, cz as f64);
                const FACE_EPS: f64 = 1e-6;
                surface = copy.x <= FACE_EPS
                    || copy.x >= nx as f64 - FACE_EPS
                    || copy.y <= FACE_EPS
                    || copy.y >= ny as f64 - FACE_EPS
                    || copy.z <= FACE_EPS
                    || copy.z >= nz as f64 - FACE_EPS;
            }
            if surface {
                flags |= scene_flags::SURFACE;
            }
            if atom.occupancy < 0.999 && atom.occupancy > 0.001 {
                flags |= scene_flags::DISORDER_MINOR;
            }
            target.flags = flags;
        }
    }

    // ---------------------------------------------------- wrapped face copies
    let mut wrapped_atom_map: HashMap<WrappedKey, i32> = HashMap::new();
    let mut wrapped_fracs: Vec<DVec3> = Vec::new();
    let mut wrap_truncated = false;
    if params.complete_cell && !params.include_boundary && lattice {
        let core_atoms = out.atoms.len();
        wrapped_atom_map.reserve(core_atoms * 2 + 64);
        for i in 0..core_atoms {
            let base = &out.atoms[i];
            let site = base.site;
            if site < 0 || site as usize >= unit_atoms {
                continue;
            }
            let atom = &structure.atoms[site as usize];
            let g = DVec3::new(
                base.cell.x as f64 + atom.frac.x,
                base.cell.y as f64 + atom.frac.y,
                base.cell.z as f64 + atom.frac.z,
            );
            wrapped_atom_map
                .entry(make_wrapped_key(site, g))
                .or_insert(i as i32);
        }
        let eps = 1e-6;
        let extents = [nx as f64, ny as f64, nz as f64];
        'wrap: for i in 0..core_atoms {
            if out.atoms.len() >= atom_budget {
                wrap_truncated = true;
                break;
            }
            let base = out.atoms[i].clone();
            if base.site < 0 || base.site as usize >= unit_atoms {
                continue;
            }
            let atom = &structure.atoms[base.site as usize];
            let g = DVec3::new(
                base.cell.x as f64 + atom.frac.x,
                base.cell.y as f64 + atom.frac.y,
                base.cell.z as f64 + atom.frac.z,
            );
            let mut options = [[0.0f64; 3]; 3];
            let mut cell_opts = [[0i32; 3]; 3];
            let mut option_count = [1usize; 3];
            let base_cell = [base.cell.x, base.cell.y, base.cell.z];
            let frac = [atom.frac.x, atom.frac.y, atom.frac.z];
            for axis in 0..3 {
                options[axis][0] = g[axis];
                cell_opts[axis][0] = base_cell[axis];
                if g[axis].abs() < eps {
                    options[axis][1] = extents[axis];
                    cell_opts[axis][1] = (extents[axis] - frac[axis]).round() as i32;
                    option_count[axis] = 2;
                } else if (g[axis] - extents[axis]).abs() < eps {
                    options[axis][1] = 0.0;
                    cell_opts[axis][1] = (0.0 - frac[axis]).round() as i32;
                    option_count[axis] = 2;
                }
            }
            for ox in 0..option_count[0] {
                for oy in 0..option_count[1] {
                    for oz in 0..option_count[2] {
                        if ox == 0 && oy == 0 && oz == 0 {
                            continue;
                        }
                        if out.atoms.len() >= atom_budget {
                            wrap_truncated = true;
                            break 'wrap;
                        }
                        let gp = DVec3::new(options[0][ox], options[1][oy], options[2][oz]);
                        let key = make_wrapped_key(base.site, gp);
                        if wrapped_atom_map.contains_key(&key) {
                            continue;
                        }
                        let world = cell.to_cart(gp) - block_center;
                        let pos = Vec3::new(world.x as f32, world.y as f32, world.z as f32);
                        let copy = SceneAtom {
                            pos,
                            z: base.z,
                            site: base.site,
                            cell: IVec3::new(cell_opts[0][ox], cell_opts[1][oy], cell_opts[2][oz]),
                            occupancy: base.occupancy,
                            ao: 1.0,
                            flags: scene_flags::SURFACE | scene_flags::WRAP,
                        };
                        let new_idx = out.atoms.len() as i32;
                        out.atoms.push(copy);
                        wrapped_fracs.push(gp);
                        wrapped_atom_map.insert(key, new_idx);
                    }
                }
            }
        }
    }
    let wrapped_end = out.atoms.len();

    // ---------------------------------------------------- bond table
    let mut local_bonds: Vec<Bond> = Vec::new();
    let mut using_structure_bonds = true;
    let mut bond_ms = 0.0f64;
    if structure.bonds.is_empty() && params.auto_bond_if_empty {
        let bond_start = Instant::now();
        let (bonds, _report) = build_periodic_bonds(structure, &params.bonding);
        bond_ms += bond_start.elapsed().as_secs_f64() * 1000.0;
        local_bonds = bonds;
        using_structure_bonds = false;
    }
    let bond_table: &[Bond] = if using_structure_bonds {
        &structure.bonds
    } else {
        &local_bonds
    };
    let table_bonds = bond_table.len();

    // Per-site periodic bond adjacency CSR for wrapped face bonds and polyhedra.
    let mut site_start = vec![0i32; unit_atoms + 1];
    for bond in bond_table {
        if bond.a >= unit_atoms || bond.b >= unit_atoms {
            continue;
        }
        site_start[bond.a + 1] += 1;
        if bond.b != bond.a {
            site_start[bond.b + 1] += 1;
        }
    }
    for i in 0..unit_atoms {
        site_start[i + 1] += site_start[i];
    }
    let mut site_bonds = vec![0i32; site_start[unit_atoms] as usize];
    {
        let mut cursor = site_start[..unit_atoms].to_vec();
        for (b, bond) in bond_table.iter().enumerate() {
            if bond.a >= unit_atoms || bond.b >= unit_atoms {
                continue;
            }
            site_bonds[cursor[bond.a] as usize] = b as i32;
            cursor[bond.a] += 1;
            if bond.b != bond.a {
                site_bonds[cursor[bond.b] as usize] = b as i32;
                cursor[bond.b] += 1;
            }
        }
    }

    // ---------------------------------------------------- materialise bonds
    // Emit both forward (a inside -> b inside/outside) and reverse incoming
    // boundary bonds (b inside -> a outside) so atoms on -x/-y/-z faces and
    // wrapped +x/+y/+z faces never suffer missing bonds.
    let materialise_start = Instant::now();
    let mut boundary_atoms: HashMap<i64, i32> = HashMap::new();
    let mut emitted_pairs: HashSet<u64> = HashSet::with_capacity(
        (table_bonds
            .saturating_mul(cell_count as usize)
            .saturating_mul(2)
            + 128)
            .min(BOND_LIMIT),
    );
    let boundary_budget = if params.include_boundary {
        atom_budget.saturating_sub(out.atoms.len()) as i32
    } else {
        0
    };
    let mut boundary_count = 0i32;
    let mut truncated = wrap_truncated;
    let mut budget_exhausted = !params.include_boundary;
    let mut aborted = false;
    if params.include_boundary || (params.build_polyhedra && params.polyhedron_complete_shells) {
        boundary_atoms.reserve(256);
    }
    let allow_dangling_stubs =
        !params.include_boundary && !(params.build_polyhedra && params.polyhedron_complete_shells);
    let bond_count = bond_table.len();

    'cells: for cz in 0..nz {
        for cy in 0..ny {
            for cx in 0..nx {
                if aborted {
                    break 'cells;
                }
                let cell_linear = (cz as i64 * ny as i64 + cy as i64) * nx as i64 + cx as i64;
                let base_index = (cell_linear * unit_atoms as i64) as usize;
                for b in 0..bond_count {
                    if aborted {
                        break 'cells;
                    }
                    let bond = &bond_table[b];
                    if bond.a >= unit_atoms || bond.b >= unit_atoms {
                        continue;
                    }
                    let has_shift = bond.shift != IVec3::ZERO;
                    if !lattice && has_shift {
                        continue;
                    }
                    let za = structure.atoms[bond.a].z;
                    let zb = structure.atoms[bond.b].z;

                    // 1. Forward bond: atomA in (cx,cy,cz) -> atomB in (cx+sx, cy+sy, cz+sz).
                    {
                        let cell_bx = cx + bond.shift.x;
                        let cell_by = cy + bond.shift.y;
                        let cell_bz = cz + bond.shift.z;
                        let inside = cell_bx >= 0
                            && cell_bx < nx
                            && cell_by >= 0
                            && cell_by < ny
                            && cell_bz >= 0
                            && cell_bz < nz;
                        let atom_a = base_index + bond.a;
                        let pos_a = out.atoms[atom_a].pos;
                        if inside {
                            let atom_b = (((cell_bz as i64 * ny as i64 + cell_by as i64)
                                * nx as i64
                                + cell_bx as i64)
                                * unit_atoms as i64
                                + bond.b as i64) as usize;
                            let pos_b = out.atoms[atom_b].pos;
                            emit_connected_bond(
                                &mut out,
                                &mut emitted_pairs,
                                &mut truncated,
                                &mut aborted,
                                using_structure_bonds,
                                atom_a as i32,
                                atom_b as i32,
                                pos_a,
                                pos_b,
                                za,
                                zb,
                                b as i32,
                                bond.shift,
                                bond.length,
                                bond.order,
                                bond.flags,
                                false,
                            );
                        } else {
                            let (pos_b, atom_b, is_boundary) = resolve_outside_endpoint(
                                structure,
                                params,
                                &mut out,
                                lattice,
                                nx,
                                ny,
                                nz,
                                atom_budget,
                                block_center,
                                av,
                                bv,
                                cv,
                                &unit_cart,
                                &mut wrapped_atom_map,
                                &mut boundary_atoms,
                                &mut boundary_count,
                                boundary_budget,
                                &mut budget_exhausted,
                                &mut truncated,
                                bond.b,
                                cell_bx,
                                cell_by,
                                cell_bz,
                            );
                            if atom_b >= 0 || allow_dangling_stubs {
                                emit_connected_bond(
                                    &mut out,
                                    &mut emitted_pairs,
                                    &mut truncated,
                                    &mut aborted,
                                    using_structure_bonds,
                                    atom_a as i32,
                                    atom_b,
                                    pos_a,
                                    pos_b,
                                    za,
                                    zb,
                                    b as i32,
                                    bond.shift,
                                    bond.length,
                                    bond.order,
                                    bond.flags,
                                    is_boundary,
                                );
                            }
                        }
                    }

                    // 2. Reverse periodic bond: atomB in (cx,cy,cz) -> atomA in (cx-sx, ...).
                    if lattice && has_shift && !aborted {
                        let cell_ax = cx - bond.shift.x;
                        let cell_ay = cy - bond.shift.y;
                        let cell_az = cz - bond.shift.z;
                        let inside_a = cell_ax >= 0
                            && cell_ax < nx
                            && cell_ay >= 0
                            && cell_ay < ny
                            && cell_az >= 0
                            && cell_az < nz;
                        if !inside_a {
                            let atom_b = base_index + bond.b;
                            let pos_b = out.atoms[atom_b].pos;
                            let (pos_a, atom_a, is_boundary) = resolve_outside_endpoint(
                                structure,
                                params,
                                &mut out,
                                lattice,
                                nx,
                                ny,
                                nz,
                                atom_budget,
                                block_center,
                                av,
                                bv,
                                cv,
                                &unit_cart,
                                &mut wrapped_atom_map,
                                &mut boundary_atoms,
                                &mut boundary_count,
                                boundary_budget,
                                &mut budget_exhausted,
                                &mut truncated,
                                bond.a,
                                cell_ax,
                                cell_ay,
                                cell_az,
                            );
                            if atom_a >= 0 || allow_dangling_stubs {
                                let rev_shift =
                                    IVec3::new(-bond.shift.x, -bond.shift.y, -bond.shift.z);
                                emit_connected_bond(
                                    &mut out,
                                    &mut emitted_pairs,
                                    &mut truncated,
                                    &mut aborted,
                                    using_structure_bonds,
                                    atom_b as i32,
                                    atom_a,
                                    pos_b,
                                    pos_a,
                                    zb,
                                    za,
                                    b as i32,
                                    rev_shift,
                                    bond.length,
                                    bond.order,
                                    bond.flags,
                                    is_boundary,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. Complete face-to-face bonds between wrapped atoms on the +x/+y/+z faces.
    if params.complete_cell && !params.include_boundary && lattice && !aborted {
        for w_idx in core_count..wrapped_end {
            if aborted {
                break;
            }
            let w_atom = out.atoms[w_idx].clone();
            if w_atom.flags & scene_flags::WRAP == 0 {
                continue;
            }
            let site = w_atom.site;
            if site < 0 || site as usize >= unit_atoms {
                continue;
            }
            let site = site as usize;
            let Some(&g_w) = wrapped_fracs.get(w_idx - core_count) else {
                continue;
            };
            let self_frac = structure.atoms[site].frac;
            let begin = site_start[site] as usize;
            let end = site_start[site + 1] as usize;
            for slot in begin..end {
                if aborted {
                    break;
                }
                let b_idx = site_bonds[slot] as usize;
                let bond = &bond_table[b_idx];
                if bond.a == bond.b {
                    try_wrapped_face_bond(
                        structure,
                        &mut out,
                        &wrapped_atom_map,
                        &mut emitted_pairs,
                        &mut truncated,
                        &mut aborted,
                        using_structure_bonds,
                        nx,
                        ny,
                        nz,
                        w_idx,
                        w_atom.pos,
                        w_atom.z,
                        g_w,
                        self_frac,
                        bond,
                        b_idx,
                        bond.b,
                        bond.shift.x,
                        bond.shift.y,
                        bond.shift.z,
                    );
                    try_wrapped_face_bond(
                        structure,
                        &mut out,
                        &wrapped_atom_map,
                        &mut emitted_pairs,
                        &mut truncated,
                        &mut aborted,
                        using_structure_bonds,
                        nx,
                        ny,
                        nz,
                        w_idx,
                        w_atom.pos,
                        w_atom.z,
                        g_w,
                        self_frac,
                        bond,
                        b_idx,
                        bond.b,
                        -bond.shift.x,
                        -bond.shift.y,
                        -bond.shift.z,
                    );
                } else if bond.a == site {
                    try_wrapped_face_bond(
                        structure,
                        &mut out,
                        &wrapped_atom_map,
                        &mut emitted_pairs,
                        &mut truncated,
                        &mut aborted,
                        using_structure_bonds,
                        nx,
                        ny,
                        nz,
                        w_idx,
                        w_atom.pos,
                        w_atom.z,
                        g_w,
                        self_frac,
                        bond,
                        b_idx,
                        bond.b,
                        bond.shift.x,
                        bond.shift.y,
                        bond.shift.z,
                    );
                } else {
                    try_wrapped_face_bond(
                        structure,
                        &mut out,
                        &wrapped_atom_map,
                        &mut emitted_pairs,
                        &mut truncated,
                        &mut aborted,
                        using_structure_bonds,
                        nx,
                        ny,
                        nz,
                        w_idx,
                        w_atom.pos,
                        w_atom.z,
                        g_w,
                        self_frac,
                        bond,
                        b_idx,
                        bond.a,
                        -bond.shift.x,
                        -bond.shift.y,
                        -bond.shift.z,
                    );
                }
            }
        }
    }
    bond_ms += materialise_start.elapsed().as_secs_f64() * 1000.0;
    if aborted && out.bonds.len() >= BOND_LIMIT {
        truncated = true;
    }

    // ---------------------------------------------------- polyhedra
    let mut poly_ms = 0.0f64;
    let mut polyhedra_limited = false;
    if params.build_polyhedra && params.max_polyhedra > 0 && !bond_table.is_empty() {
        let poly_start = Instant::now();
        let mut center_zs: Vec<i32> = Vec::new();
        if !params.polyhedron_center_zs.is_empty() {
            for &z in &params.polyhedron_center_zs {
                if z > 0 && !center_zs.contains(&z) {
                    center_zs.push(z);
                }
            }
        } else {
            let cz_single = if params.polyhedron_center_z != 0 {
                params.polyhedron_center_z
            } else {
                pick_default_center_z(structure, bond_table)
            };
            if cz_single > 0 {
                center_zs.push(cz_single);
            }
        }
        if !center_zs.is_empty() {
            let initial_atom_count = out.atoms.len();
            let mut center_slot = vec![-1i32; initial_atom_count];
            let mut centers: Vec<i32> = Vec::new();
            let max_polyhedra = params.max_polyhedra;
            let include_wrapped_centers = params.polyhedron_include_wrapped
                && params.complete_cell
                && !params.include_boundary
                && params.polyhedron_complete_shells;
            let scan_limit = if include_wrapped_centers {
                wrapped_end
            } else {
                core_count
            };
            for i in 0..scan_limit.min(initial_atom_count) {
                if !center_zs.contains(&out.atoms[i].z) {
                    continue;
                }
                if !include_wrapped_centers && (out.atoms[i].flags & scene_flags::WRAP) != 0 {
                    continue;
                }
                if centers.len() >= max_polyhedra {
                    polyhedra_limited = true;
                    break;
                }
                center_slot[i] = centers.len() as i32;
                centers.push(i as i32);
            }

            if !centers.is_empty() {
                let mut shells: Vec<Vec<Ligand>> = vec![Vec::new(); centers.len()];
                for scene_bond in &out.bonds {
                    if scene_bond.order == 0 {
                        continue;
                    }
                    if scene_bond.atom_a >= 0 && (scene_bond.atom_a as usize) < center_slot.len() {
                        let slot = center_slot[scene_bond.atom_a as usize];
                        if slot >= 0 {
                            shells[slot as usize].push(Ligand {
                                pos: scene_bond.b,
                                atom: scene_bond.atom_b,
                            });
                        }
                    }
                    if scene_bond.atom_b >= 0 && (scene_bond.atom_b as usize) < center_slot.len() {
                        let slot = center_slot[scene_bond.atom_b as usize];
                        if slot >= 0 {
                            shells[slot as usize].push(Ligand {
                                pos: scene_bond.a,
                                atom: scene_bond.atom_a,
                            });
                        }
                    }
                }

                let mut unique: Vec<Ligand> = Vec::new();
                let mut vertices: Vec<Vec3> = Vec::new();
                for c in 0..centers.len() {
                    let center_index = centers[c];
                    // Copy fields before out.atoms may grow while adding ligands.
                    let center_copy = out.atoms[center_index as usize].clone();
                    let center = center_copy.pos;
                    let site = center_copy.site;
                    unique.clear();
                    for ligand in &shells[c] {
                        let mut merged = false;
                        for kept in unique.iter_mut() {
                            if (kept.pos - ligand.pos).length_sq() <= LIGAND_DEDUP_SQ {
                                if kept.atom < 0 && ligand.atom >= 0 {
                                    kept.atom = ligand.atom;
                                }
                                merged = true;
                                break;
                            }
                        }
                        if !merged {
                            unique.push(*ligand);
                        }
                    }

                    // Complete the periodic coordination shell from the bond
                    // table and make sure every vertex has a displayed ligand.
                    let mut all_ligands_displayed = true;
                    if site >= 0 && (site as usize) < unit_atoms {
                        let center_offset = av * center_copy.cell.x as f64
                            + bv * center_copy.cell.y as f64
                            + cv * center_copy.cell.z as f64;
                        let site_idx = site as usize;
                        let begin = site_start[site_idx] as usize;
                        let end = site_start[site_idx + 1] as usize;
                        for slot in begin..end {
                            let b_idx = site_bonds[slot] as usize;
                            let bond = &bond_table[b_idx];
                            if bond.order == 0 {
                                continue;
                            }
                            let mut tasks: [(usize, i32, i32, i32); 2] = [(0, 0, 0, 0); 2];
                            let mut task_count = 0usize;
                            if bond.a == bond.b {
                                tasks[task_count] =
                                    (bond.b, bond.shift.x, bond.shift.y, bond.shift.z);
                                task_count += 1;
                                tasks[task_count] =
                                    (bond.b, -bond.shift.x, -bond.shift.y, -bond.shift.z);
                                task_count += 1;
                            } else if bond.a == site_idx {
                                tasks[task_count] =
                                    (bond.b, bond.shift.x, bond.shift.y, bond.shift.z);
                                task_count += 1;
                            } else {
                                tasks[task_count] =
                                    (bond.a, -bond.shift.x, -bond.shift.y, -bond.shift.z);
                                task_count += 1;
                            }
                            for &(partner_site, sx, sy, sz) in tasks.iter().take(task_count) {
                                let world = unit_cart[partner_site]
                                    + center_offset
                                    + av * sx as f64
                                    + bv * sy as f64
                                    + cv * sz as f64
                                    - block_center;
                                let lig_pos =
                                    Vec3::new(world.x as f32, world.y as f32, world.z as f32);
                                let lx = center_copy.cell.x + sx;
                                let ly = center_copy.cell.y + sy;
                                let lz = center_copy.cell.z + sz;
                                let ligand_atom = resolve_or_create_ligand(
                                    &mut out,
                                    structure,
                                    params,
                                    lattice,
                                    &wrapped_atom_map,
                                    &mut boundary_atoms,
                                    nx,
                                    ny,
                                    nz,
                                    atom_budget,
                                    partner_site,
                                    lx,
                                    ly,
                                    lz,
                                    lig_pos,
                                );
                                let ligand_z = structure.atoms[partner_site].z;
                                let ligand = Ligand {
                                    pos: lig_pos,
                                    atom: ligand_atom,
                                };
                                if ligand_atom < 0 {
                                    all_ligands_displayed = false;
                                } else if params.polyhedron_complete_shells {
                                    let is_img = (out.atoms[ligand_atom as usize].flags
                                        & scene_flags::BOUNDARY)
                                        != 0;
                                    emit_connected_bond(
                                        &mut out,
                                        &mut emitted_pairs,
                                        &mut truncated,
                                        &mut aborted,
                                        using_structure_bonds,
                                        center_index,
                                        ligand_atom,
                                        center,
                                        lig_pos,
                                        center_copy.z,
                                        ligand_z,
                                        b_idx as i32,
                                        IVec3::new(sx, sy, sz),
                                        bond.length,
                                        bond.order,
                                        bond.flags,
                                        is_img,
                                    );
                                }
                                let mut merged = false;
                                for kept in unique.iter_mut() {
                                    if (kept.pos - ligand.pos).length_sq() <= LIGAND_DEDUP_SQ {
                                        if kept.atom < 0 && ligand.atom >= 0 {
                                            kept.atom = ligand.atom;
                                        }
                                        merged = true;
                                        break;
                                    }
                                }
                                if !merged {
                                    unique.push(ligand);
                                }
                            }
                        }
                    }

                    if !params.polyhedron_complete_shells && !all_ligands_displayed {
                        continue;
                    }
                    if unique.len() < 4 {
                        continue;
                    }
                    if unique.len() > 24 {
                        unique.sort_by(|lhs, rhs| {
                            (lhs.pos - center)
                                .length_sq()
                                .partial_cmp(&(rhs.pos - center).length_sq())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        unique.truncate(24);
                    }
                    vertices.clear();
                    vertices.reserve(unique.len());
                    for ligand in &unique {
                        vertices.push(ligand.pos);
                    }
                    let (triangles, hull_edges) = build_convex_hull(&vertices);
                    if triangles.is_empty() || hull_edges.is_empty() {
                        continue;
                    }
                    let polyhedron = ScenePolyhedron {
                        center_atom: center_index,
                        center_z: center_copy.z,
                        center,
                        ligand_atoms: unique.iter().map(|ligand| ligand.atom).collect(),
                        vertices: vertices.clone(),
                        faces: triangles,
                        edges: hull_edges,
                    };
                    out.polyhedra.push(polyhedron);
                }
            }
        }
        poly_ms = poly_start.elapsed().as_secs_f64() * 1000.0;
    }

    let boundary_total = out
        .atoms
        .iter()
        .filter(|atom| atom.flags & scene_flags::BOUNDARY != 0)
        .count();

    // ---------------------------------------------------- ambient occlusion
    let mut threads_used = 1i32;
    if params.compute_ambient_occlusion && !out.atoms.is_empty() {
        bake_ambient_occlusion(&mut out.atoms, params.ao_radius);
        threads_used = 1;
    }

    // ---------------------------------------------------- bounds & stats
    for atom in &out.atoms {
        out.bounds.expand(atom.pos);
    }
    if !out.bounds.is_valid() {
        out.bounds.reset();
        out.bounds.expand(Vec3::ZERO);
    }
    out.center = out.bounds.center();
    let mut radius = 0.0f32;
    for atom in &out.atoms {
        radius = radius.max((atom.pos - out.center).length());
    }
    if !(radius > 1e-4) {
        radius = 1.0f32.max(out.bounds.radius());
    }
    out.radius = radius;

    out.stats.atoms = out.atoms.len();
    out.stats.boundary_atoms = boundary_total;
    out.stats.bonds = out.bonds.len();
    out.stats.polyhedra = out.polyhedra.len();
    out.stats.supercell_x = nx;
    out.stats.supercell_y = ny;
    out.stats.supercell_z = nz;
    out.stats.complete_cell = params.complete_cell;
    out.stats.unit_cell_atoms = unit_atoms;
    out.stats.unit_cell_bonds = bond_table.len();
    out.stats.truncated = truncated;
    out.stats.polyhedra_limited = polyhedra_limited;
    out.stats.bond_ms = bond_ms;
    out.stats.poly_ms = poly_ms;
    out.stats.build_ms = build_start.elapsed().as_secs_f64() * 1000.0;
    out.stats.threads_used = threads_used;
    Ok(out)
}

pub fn scene_stage_name(stage: i32) -> &'static str {
    match stage {
        0 => "Idle",
        1 => "Preparing",
        2 => "Atoms",
        3 => "Bonds",
        4 => "Polyhedra",
        5 => "Occlusion",
        6 => "Finished",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonding::rebuild_bond_table;
    use crate::elements::element_symbol;
    use crate::structure::{refresh_structure, Atom, AtomSite, SourceFormat};
    use crate::symmetry::SymOp;

    fn make_structure(
        cell: Option<(f64, f64, f64)>,
        sites: &[(i32, [f64; 3], &str)],
        atoms: &[(i32, [f64; 3], usize)],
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
        for (z, frac, label) in sites {
            let frac_vec = DVec3::from_array(*frac);
            let cart = if structure.cell.valid {
                structure.cell.to_cart(frac_vec)
            } else {
                frac_vec
            };
            structure.sites.push(AtomSite {
                label: label.to_string(),
                element: element_symbol(*z).to_string(),
                z: *z,
                frac: frac_vec,
                cart,
                occupancy: 1.0,
                ..Default::default()
            });
        }
        for (z, frac, site) in atoms {
            let frac_vec = DVec3::from_array(*frac);
            let cart = if structure.cell.valid {
                structure.cell.to_cart(frac_vec)
            } else {
                frac_vec
            };
            structure.atoms.push(Atom {
                frac: frac_vec,
                cart,
                z: *z,
                site: *site,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            });
        }
        refresh_structure(&mut structure);
        structure
    }

    fn halite() -> Structure {
        let a = 5.64;
        let sites = [(11, [0.0, 0.0, 0.0], "Na1"), (17, [0.5, 0.5, 0.5], "Cl1")];
        let atoms = [
            (11, [0.0, 0.0, 0.0], 0),
            (11, [0.0, 0.5, 0.5], 0),
            (11, [0.5, 0.0, 0.5], 0),
            (11, [0.5, 0.5, 0.0], 0),
            (17, [0.5, 0.5, 0.5], 1),
            (17, [0.5, 0.0, 0.0], 1),
            (17, [0.0, 0.5, 0.0], 1),
            (17, [0.0, 0.0, 0.5], 1),
        ];
        let mut s = make_structure(Some((a, a, a)), &sites, &atoms);
        rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 24);
        s
    }

    fn diamond() -> Structure {
        let a = 3.567;
        let sites = [(6, [0.0, 0.0, 0.0], "C1")];
        let atoms = [
            (6, [0.0, 0.0, 0.0], 0),
            (6, [0.0, 0.5, 0.5], 0),
            (6, [0.5, 0.0, 0.5], 0),
            (6, [0.5, 0.5, 0.0], 0),
            (6, [0.25, 0.25, 0.25], 0),
            (6, [0.25, 0.75, 0.75], 0),
            (6, [0.75, 0.25, 0.75], 0),
            (6, [0.75, 0.75, 0.25], 0),
        ];
        let mut s = make_structure(Some((a, a, a)), &sites, &atoms);
        rebuild_bond_table(&mut s, &BondingOptions::default());
        assert_eq!(s.bonds.len(), 16);
        s
    }

    /// Rocksalt-type mixed Mg/Al oxide used to exercise multi-element polyhedra:
    /// four cation sites (two Mg, two Al) octahedrally coordinated by O at a/2.
    fn mixed_oxide() -> Structure {
        let a = 5.0;
        let sites = [
            (12, [0.0, 0.0, 0.0], "Mg1"),
            (13, [0.0, 0.5, 0.5], "Al1"),
            (8, [0.5, 0.5, 0.5], "O1"),
        ];
        let atoms = [
            (12, [0.0, 0.0, 0.0], 0),
            (12, [0.5, 0.5, 0.0], 0),
            (13, [0.0, 0.5, 0.5], 1),
            (13, [0.5, 0.0, 0.5], 1),
            (8, [0.5, 0.5, 0.5], 2),
            (8, [0.5, 0.0, 0.0], 2),
            (8, [0.0, 0.5, 0.0], 2),
            (8, [0.0, 0.0, 0.5], 2),
        ];
        let mut s = make_structure(Some((a, a, a)), &sites, &atoms);
        rebuild_bond_table(&mut s, &BondingOptions::default());
        s
    }

    fn scene_degree(scene: &SceneModel, atom: i32) -> usize {
        scene
            .bonds
            .iter()
            .filter(|b| b.atom_a == atom || b.atom_b == atom)
            .count()
    }

    fn bond_pairs(scene: &SceneModel) -> HashSet<(i32, i32)> {
        scene
            .bonds
            .iter()
            .filter(|b| b.atom_a >= 0 && b.atom_b >= 0)
            .map(|b| (b.atom_a.min(b.atom_b), b.atom_a.max(b.atom_b)))
            .collect()
    }

    #[test]
    fn halite_2x2x2_boundary_scene_matches_reference_counts() {
        let s = halite();
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(2, 2, 2);
        params.include_boundary = true;
        params.build_polyhedra = true;
        let scene = build_scene(&s, &params).expect("scene build");
        assert_eq!(scene.stats.atoms, 160, "scene atoms");
        assert_eq!(scene.stats.boundary_atoms, 96, "boundary atoms");
        assert_eq!(scene.stats.bonds, 240, "scene bonds");
        assert_eq!(scene.stats.polyhedra, 32, "scene polyhedra");
        assert_eq!(scene.stats.unit_cell_atoms, 8);
        assert_eq!(scene.stats.unit_cell_bonds, 24);
        assert_eq!(
            (
                scene.stats.supercell_x,
                scene.stats.supercell_y,
                scene.stats.supercell_z
            ),
            (2, 2, 2)
        );
        assert!(scene.stats.complete_cell);
        assert!(!scene.stats.truncated);
        assert!(scene.bounds.is_valid());
        assert!(scene.radius > 1.0);
        // Deterministic: a second build gives identical counts and positions.
        let again = build_scene(&s, &params).expect("second build");
        assert_eq!(again.stats.atoms, scene.stats.atoms);
        assert_eq!(again.stats.bonds, scene.stats.bonds);
        assert_eq!(again.stats.polyhedra, scene.stats.polyhedra);
        assert_eq!(again.stats.boundary_atoms, scene.stats.boundary_atoms);
        for (a, b) in scene.atoms.iter().zip(again.atoms.iter()) {
            assert_eq!(a.pos, b.pos);
            assert_eq!(a.flags, b.flags);
            assert_eq!(a.cell, b.cell);
            assert_eq!(a.ao, b.ao);
        }
        // Auto-bonded: the unit-cell bond table was empty.
        assert!(s.bonds.len() == 24, "halite helper already has bonds");
    }

    #[test]
    fn halite_1x1x1_boundary_gives_every_core_atom_six_bonds() {
        let mut s = halite();
        s.bonds.clear(); // exercise the auto-bond path as the C++ test does on an empty table
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(1, 1, 1);
        params.include_boundary = true;
        params.build_polyhedra = false;
        let scene = build_scene(&s, &params).expect("boundary scene");
        // Each of the 8 core atoms has three contacts leaving the cell; every
        // outside endpoint is a distinct image atom (8 x 3 = 24).
        assert_eq!(
            scene.stats.boundary_atoms, 24,
            "1x1x1 halite boundary images"
        );
        for i in 0..8i32 {
            assert_eq!(scene_degree(&scene, i), 6, "core atom {i} degree");
        }
        // Every core atom sits at its lattice position (Na at origin cell, Cl at half cell).
        assert_eq!(scene.stats.atoms, 8 + scene.stats.boundary_atoms);
        // All bonds end on a displayed atom (no dangling stubs with boundary ON).
        assert!(scene.bonds.iter().all(|b| b.atom_a >= 0 && b.atom_b >= 0));
    }

    #[test]
    fn halite_polyhedra_have_displayed_ligands_and_bonds() {
        let s = halite();
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(1, 1, 1);
        params.include_boundary = false;
        params.complete_cell = true;
        params.build_polyhedra = true;
        params.polyhedron_complete_shells = true;
        params.polyhedron_center_zs = vec![11];
        let scene = build_scene(&s, &params).expect("polyhedra scene");
        assert!(!scene.polyhedra.is_empty(), "halite polyhedra built");
        let pairs = bond_pairs(&scene);
        for poly in &scene.polyhedra {
            assert_eq!(poly.center_z, 11);
            assert_eq!(poly.ligand_atoms.len(), 6, "octahedron has six ligands");
            for &lig in &poly.ligand_atoms {
                assert!(lig >= 0, "ligand must reference a displayed atom");
                let key = (poly.center_atom.min(lig), poly.center_atom.max(lig));
                assert!(
                    pairs.contains(&key),
                    "polyhedron vertex {lig} is not bonded to centre {}",
                    poly.center_atom
                );
            }
            assert!(!poly.faces.is_empty());
            assert!(!poly.edges.is_empty());
            assert_eq!(poly.faces.len() % 3, 0);
            assert_eq!(poly.edges.len() % 2, 0);
            assert_eq!(poly.vertices.len(), poly.ligand_atoms.len());
        }
        // Boundary atoms were created as complete-shell ligands.
        assert!(scene.stats.boundary_atoms > 0);
        // Complete cell: wrapped +x/+y/+z face atoms exist.
        assert!(scene.atoms.iter().any(|a| a.flags & scene_flags::WRAP != 0));
    }

    #[test]
    fn spinel_style_multi_element_polyhedra() {
        let s = mixed_oxide();
        assert!(!s.bonds.is_empty());
        // Default centre: least electronegative element with plausible coordination (Mg).
        assert_eq!(default_polyhedron_center_z(&s), 12);
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(1, 1, 1);
        params.build_polyhedra = true;
        params.polyhedron_complete_shells = true;
        params.polyhedron_center_zs = vec![12, 13];
        let scene = build_scene(&s, &params).expect("multi-element polyhedra");
        let has_mg = scene.polyhedra.iter().any(|p| p.center_z == 12);
        let has_al = scene.polyhedra.iter().any(|p| p.center_z == 13);
        assert!(has_mg && has_al, "both Mg and Al polyhedra built");
        for poly in &scene.polyhedra {
            assert_eq!(poly.ligand_atoms.len(), 6, "both cations are octahedral");
            assert!(poly.ligand_atoms.iter().all(|&l| l >= 0));
            for &lig in &poly.ligand_atoms {
                assert_eq!(s.atoms[scene.atoms[lig as usize].site as usize].z, 8);
            }
        }
    }

    #[test]
    fn diamond_complete_cell_builds_eight_tetrahedra() {
        let s = diamond();
        let params = SceneParams::default();
        // Wrapped outer-face centres are included by default: the 8 cell atoms
        // plus 10 folded face copies (atom 0 on the origin corner yields 7).
        let scene = build_scene(&s, &params).expect("diamond scene");
        assert_eq!(scene.polyhedra.len(), 18, "8 cell + 10 wrapped tetrahedra");
        let mut core_only = params.clone();
        core_only.polyhedron_include_wrapped = false;
        let core_scene = build_scene(&s, &core_only).expect("diamond core scene");
        assert_eq!(
            core_scene.polyhedra.len(),
            8,
            "one tetrahedron per cell carbon"
        );
        let pairs = bond_pairs(&scene);
        for poly in &scene.polyhedra {
            assert_eq!(poly.center_z, 6);
            assert_eq!(poly.ligand_atoms.len(), 4, "tetrahedral carbon");
            for &lig in &poly.ligand_atoms {
                assert!(lig >= 0);
                let key = (poly.center_atom.min(lig), poly.center_atom.max(lig));
                assert!(
                    pairs.contains(&key),
                    "ligand {lig} must be bonded to centre"
                );
            }
            assert_eq!(poly.faces.len(), 12, "tetrahedron hull has 4 triangles");
            assert_eq!(poly.edges.len(), 12, "6 edges = 12 indices");
        }
        // Wrapped atoms complete the unit-cell boundary.
        assert!(scene.atoms.len() > 8);
        assert!(scene.atoms.iter().any(|a| a.flags & scene_flags::WRAP != 0));
    }

    #[test]
    fn convex_hull_of_platonic_solids() {
        // Octahedron: 8 triangles, 12 edges.
        let oct = vec![
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
        ];
        let (tri, edges) = build_convex_hull(&oct);
        assert_eq!(tri.len(), 24, "octahedron has 8 triangles");
        assert_eq!(edges.len(), 24, "octahedron has 12 edges");
        assert!(tri.iter().all(|&i| (i as usize) < oct.len()));
        assert!(edges.iter().all(|&i| (i as usize) < oct.len()));

        // Tetrahedron: 4 triangles, 6 edges.
        let tet = vec![
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(-1.0, 1.0, -1.0),
            Vec3::new(-1.0, -1.0, 1.0),
        ];
        let (tri, edges) = build_convex_hull(&tet);
        assert_eq!(tri.len(), 12);
        assert_eq!(edges.len(), 12);

        // Cube (coplanar quad faces): 12 triangles, 12 edges.
        let mut cube = Vec::new();
        for x in [-1.0f32, 1.0] {
            for y in [-1.0f32, 1.0] {
                for z in [-1.0f32, 1.0] {
                    cube.push(Vec3::new(x, y, z));
                }
            }
        }
        let (tri, edges) = build_convex_hull(&cube);
        assert_eq!(tri.len(), 36, "cube: 6 faces x 2 triangles");
        assert_eq!(edges.len(), 24, "cube: 12 edges");
        // Every triangle is non-degenerate and uses distinct vertices.
        for t in tri.chunks(3) {
            assert!(t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
        }
        // Triangles of the octahedron have outward-facing normals.
        let (tri, _) = build_convex_hull(&oct);
        for t in tri.chunks(3) {
            let a = oct[t[0] as usize];
            let b = oct[t[1] as usize];
            let c = oct[t[2] as usize];
            let n = (b - a).cross(c - a);
            let centroid = (a + b + c) * (1.0 / 3.0);
            assert!(n.dot(centroid) > 0.0, "triangle normal points outward");
        }

        // Degenerate inputs.
        let (tri, edges) = build_convex_hull(&[]);
        assert!(tri.is_empty() && edges.is_empty());
        let (tri, edges) = build_convex_hull(&[Vec3::ZERO; 5]);
        assert!(tri.is_empty() && edges.is_empty());
        let planar = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
        ];
        let (tri, edges) = build_convex_hull(&planar);
        assert!(
            tri.is_empty() && edges.is_empty(),
            "coplanar input is degenerate"
        );
        // Duplicate points collapse and leave fewer than four unique vertices.
        let dup = vec![
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let (tri, _) = build_convex_hull(&dup);
        assert!(tri.is_empty());
    }

    #[test]
    fn ambient_occlusion_is_baked_and_bounded() {
        // Two carbon atoms 1.4 A apart: each occludes the other slightly.
        let s = make_structure(
            None,
            &[(6, [0.0, 0.0, 0.0], "C1")],
            &[(6, [0.0, 0.0, 0.0], 0), (6, [1.4, 0.0, 0.0], 0)],
        );
        let mut params = SceneParams::default();
        params.compute_ambient_occlusion = true;
        params.ao_radius = 4.2;
        let scene = build_scene(&s, &params).expect("molecule scene");
        assert_eq!(scene.stats.atoms, 2);
        assert_eq!(scene.stats.bonds, 1, "C-C distance 1.4 A bonds");
        for atom in &scene.atoms {
            assert!(atom.ao > 0.2501, "ao floor: {}", atom.ao);
            assert!(atom.ao < 1.0, "neighbour occludes: {}", atom.ao);
        }
        // Expected value from the reference formula.
        let expected = (1.0f64 / (1.0 + (1.0f64 - 1.4 / 4.2).powi(2) * 0.32)) as f32;
        assert!(
            (scene.atoms[0].ao - expected).abs() < 1e-3,
            "ao {}",
            scene.atoms[0].ao
        );
        // A lonely atom has no occlusion and stays at 1.0.
        let single = make_structure(
            None,
            &[(6, [0.0, 0.0, 0.0], "C1")],
            &[(6, [0.0, 0.0, 0.0], 0)],
        );
        let scene = build_scene(&single, &params).expect("single atom scene");
        assert_eq!(scene.atoms[0].ao, 1.0);
        // AO can be disabled.
        let mut no_ao = params.clone();
        no_ao.compute_ambient_occlusion = false;
        let scene = build_scene(&s, &no_ao).expect("no-ao scene");
        assert_eq!(scene.atoms[0].ao, 1.0);
        // Non-finite / tiny radii are clamped safely.
        let mut tiny = params.clone();
        tiny.ao_radius = -5.0;
        let scene = build_scene(&s, &tiny).expect("tiny radius");
        assert!(scene.atoms.iter().all(|a| a.ao > 0.25 && a.ao <= 1.0));
    }

    #[test]
    fn non_periodic_molecule_scene_and_centering() {
        // Water molecule at an offset: non-lattice scenes ignore the supercell
        // and centre the block on the molecule's bounding box.
        let s = make_structure(
            None,
            &[(8, [5.0, 5.0, 5.0], "O1")],
            &[
                (8, [5.0, 5.0, 5.0], 0),
                (1, [5.96, 5.0, 5.0], 0),
                (1, [4.76, 5.93, 5.0], 0),
            ],
        );
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(3, 3, 3); // ignored for non-lattice structures
        params.build_polyhedra = false;
        let scene = build_scene(&s, &params).expect("molecule scene");
        assert_eq!(scene.stats.atoms, 3);
        assert_eq!(scene.stats.bonds, 2);
        assert_eq!(
            (
                scene.stats.supercell_x,
                scene.stats.supercell_y,
                scene.stats.supercell_z
            ),
            (1, 1, 1)
        );
        assert!(scene.bounds.is_valid());
        assert!(scene
            .atoms
            .iter()
            .all(|a| a.flags & scene_flags::BOUNDARY == 0));
        // The scene is centred on its bounding box.
        assert!(scene.center.length() < 1.0);
        let mut no_auto = params.clone();
        no_auto.auto_bond_if_empty = false;
        let scene = build_scene(&s, &no_auto).expect("no auto bond");
        assert_eq!(
            scene.stats.bonds, 0,
            "auto_bond_if_empty=false keeps the empty table"
        );
        assert_eq!(scene.stats.unit_cell_bonds, 0);
    }

    #[test]
    fn invalid_requests_return_errors_instead_of_panicking() {
        let empty = Structure::default();
        assert!(build_scene(&empty, &SceneParams::default()).is_err());

        let s = halite();
        let mut params = SceneParams::default();
        params.max_atoms = 0;
        assert!(build_scene(&s, &params).is_err());

        // Huge supercells are rejected before any allocation.
        let mut huge = SceneParams::default();
        huge.supercell = IVec3::new(1000, 1000, 1000);
        huge.max_atoms = 1000;
        assert!(build_scene(&s, &huge).is_err());
        // Huge budget is still capped: 8 atoms x 100^3 exceeds the hard cap.
        let mut huge_budget = SceneParams::default();
        huge_budget.supercell = IVec3::new(100, 100, 100);
        huge_budget.max_atoms = 1_000_000_000;
        assert!(build_scene(&s, &huge_budget).is_err());
        // Negative / zero supercell components clamp to 1.
        let mut zero_reps = SceneParams::default();
        zero_reps.supercell = IVec3::new(0, -4, 1);
        zero_reps.build_polyhedra = false;
        let scene = build_scene(&s, &zero_reps).expect("clamped supercell");
        assert_eq!(
            (
                scene.stats.supercell_x,
                scene.stats.supercell_y,
                scene.stats.supercell_z
            ),
            (1, 1, 1)
        );
        // Polyhedra limits are honoured and reported.
        let mut limited = SceneParams::default();
        limited.supercell = IVec3::new(2, 2, 2);
        limited.include_boundary = true;
        limited.build_polyhedra = true;
        limited.max_polyhedra = 3;
        let scene = build_scene(&s, &limited).expect("limited polyhedra");
        assert_eq!(scene.stats.polyhedra, 3);
        assert!(scene.stats.polyhedra_limited);
    }

    #[test]
    fn tight_atom_budget_truncates_gracefully() {
        let s = halite();
        let mut params = SceneParams::default();
        params.supercell = IVec3::new(1, 1, 1);
        params.include_boundary = false;
        params.complete_cell = true;
        params.build_polyhedra = false;
        params.max_atoms = 10;
        let scene = build_scene(&s, &params).expect("budgeted scene");
        assert!(
            scene.atoms.len() <= 10,
            "atom budget respected: {}",
            scene.atoms.len()
        );
        assert!(scene.stats.truncated, "budget exhaustion sets truncated");
        assert!(scene.stats.atoms >= 8, "core atoms retained");
        // Every scene atom index stays in range for the bonds that reference it.
        for bond in &scene.bonds {
            assert!(bond.atom_a >= 0 && (bond.atom_a as usize) < scene.atoms.len());
            if bond.atom_b >= 0 {
                assert!((bond.atom_b as usize) < scene.atoms.len());
            }
        }
    }

    #[test]
    fn minimum_image_delta_and_stage_names() {
        let mut cell = Cell::default();
        cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .unwrap();
        let a = cell.to_cart(DVec3::new(0.1, 0.1, 0.1));
        let b = cell.to_cart(DVec3::new(0.9, 0.9, 0.9));
        let delta = scene_minimum_image_delta(&cell, a, b);
        assert!((delta.x - (-1.0)).abs() < 1e-4, "delta = {delta:?}");
        assert!((delta.length() - 3.0f32.sqrt()).abs() < 1e-4);
        // Invalid cell: plain difference.
        let delta = scene_minimum_image_delta(
            &Cell::default(),
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(1.0, 2.0, 3.0),
        );
        assert_eq!(delta, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(scene_stage_name(0), "Idle");
        assert_eq!(scene_stage_name(4), "Polyhedra");
        assert_eq!(scene_stage_name(6), "Finished");
        assert_eq!(scene_stage_name(99), "Unknown");
    }
}
