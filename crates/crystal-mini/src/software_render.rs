//! Deterministic CPU software renderer used for PNG export and CLI screenshots.
//!
//! Design goals:
//! * pixel-identical output for identical inputs (no time, no randomness, no
//!   GPU state),
//! * shaded sphere impostors with a z-buffer, cylindrical bonds, translucent
//!   depth-sorted polyhedra and lattice planes, depth-tested cell wireframe,
//! * optional transparent background and 1x / 2x2 supersampling,
//! * crisp text (atom labels, measurement labels, legend, axis gizmo) using the
//!   bundled egui font outlines through a tiny coverage-atlas text rasterizer.

use std::path::Path;
use std::sync::OnceLock;

use crystal_core::elements::{get_element, ElementInfo};
use crystal_core::math::Vec3;
use crystal_core::scene::SceneModel;
use crystal_core::structure::Structure;
use eframe::egui::epaint::text::{FontDefinitions, Fonts};
use eframe::egui::{Color32, FontId};
use image::RgbaImage;

use crate::camera::{CameraFrame, Projected};
use crate::viewport::{
    atom_radius_world, axis_directions, background_color, cell_segments, displayed_bond_endpoints,
    element_rgb, legend_entries, linear_to_srgb, palette, smoothstep, srgb_to_linear,
    vignette_factor, BgPalette, DisplayStyle, ViewOverlays, ViewState,
};

const MAX_DIMENSION: u32 = 8192;
/// Upper bound on internal (supersampled) pixels. At 2×2 supersampling this is
/// 5 000 000 output pixels; at 1× it is 20 000 000. Keeps the f32 canvas
/// (8 floats per internal pixel) below ~400 MB even for hostile size inputs.
const MAX_INTERNAL_PIXELS: u64 = 20_000_000;

/// Clamp a requested output size to `MAX_DIMENSION` and the internal pixel
/// budget, preserving the aspect ratio when the budget forces a reduction.
fn clamp_output_size(size: [u32; 2], ss: u32) -> (u32, u32) {
    let w = size[0].clamp(1, MAX_DIMENSION);
    let h = size[1].clamp(1, MAX_DIMENSION);
    let ss2 = (ss.clamp(1, 2) as u64) * (ss.clamp(1, 2) as u64);
    let internal = (w as u64) * (h as u64) * ss2;
    if internal <= MAX_INTERNAL_PIXELS {
        return (w, h);
    }
    let scale = (MAX_INTERNAL_PIXELS as f64 / internal as f64).sqrt();
    let nw = ((w as f64 * scale).floor() as u32).clamp(1, w);
    let nh = ((h as f64 * scale).floor() as u32).clamp(1, h);
    (nw, nh)
}

// ------------------------------------------------------------------ canvas

struct Canvas {
    w: u32,
    h: u32,
    /// Straight (non-premultiplied) RGBA, row-major.
    rgba: Vec<f32>,
    /// View-space depth; smaller is nearer. `INFINITY` means "empty".
    depth: Vec<f32>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        let n = (w as usize) * (h as usize);
        Self {
            w,
            h,
            rgba: vec![0.0; n * 4],
            depth: vec![f32::INFINITY; n],
        }
    }

    #[inline]
    fn idx(&self, x: u32, y: u32) -> usize {
        (y as usize) * (self.w as usize) + (x as usize)
    }

    /// Porter-Duff `source over` in straight alpha.
    #[inline]
    fn blend(&mut self, i: usize, rgb: [f32; 3], a: f32) {
        if !(a > 0.0) {
            return;
        }
        let a = a.min(1.0);
        let o = i * 4;
        let da = self.rgba[o + 3];
        let out_a = a + da * (1.0 - a);
        if out_a <= 1e-7 {
            return;
        }
        let k = da * (1.0 - a);
        self.rgba[o] = (rgb[0] * a + self.rgba[o] * k) / out_a;
        self.rgba[o + 1] = (rgb[1] * a + self.rgba[o + 1] * k) / out_a;
        self.rgba[o + 2] = (rgb[2] * a + self.rgba[o + 2] * k) / out_a;
        self.rgba[o + 3] = out_a;
    }
}

// ------------------------------------------------------------------ shading context

struct ShadeCtx {
    /// View-space unit vector pointing towards the key light (x right, y up, z to viewer).
    light: Vec3,
    fill: Vec3,
    half: Vec3,
    light_bg: bool,
    gem: bool,
    fog: [f32; 3],
    fog_strength: f32,
    fog_start: f32,
    fog_span: f32,
    /// Fused tone-map + linear→sRGB lookup table (see [`tonemap_lut`]).
    lut: &'static [f32; TONEMAP_LUT_LEN],
}

/// Combined filmic shoulder + linear→sRGB lookup table, indexed by linear
/// radiance in `[0, TONEMAP_MAX]`. Replaces three `powf` calls per shaded pixel
/// with one multiply and a table lookup; the maximum error is well below one
/// 8-bit step.
const TONEMAP_LUT_LEN: usize = 8192;
const TONEMAP_MAX: f32 = 4.0;
const TONEMAP_SCALE: f32 = (TONEMAP_LUT_LEN - 1) as f32 / TONEMAP_MAX;

fn tonemap_lut() -> &'static [f32; TONEMAP_LUT_LEN] {
    static LUT: OnceLock<[f32; TONEMAP_LUT_LEN]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; TONEMAP_LUT_LEN];
        for (i, slot) in t.iter_mut().enumerate() {
            let x = i as f32 / TONEMAP_SCALE;
            let tm = (x * (1.0 + 0.12 * x)) / (1.0 + 0.42 * x);
            *slot = linear_to_srgb(tm);
        }
        t
    })
}

fn shade_ctx(
    frame: &CameraFrame,
    pal: &BgPalette,
    view: &ViewState,
    scene: &SceneModel,
    transparent: bool,
) -> ShadeCtx {
    let light = Vec3::new(-0.38, 0.58, 0.72).normalized();
    let fill = Vec3::new(0.66, -0.22, 0.56).normalized();
    let half = (light + Vec3::new(0.0, 0.0, 1.0)).normalized();
    let radius = if scene.radius.is_finite() {
        scene.radius.clamp(1.0, 2000.0)
    } else {
        8.0
    };
    ShadeCtx {
        light,
        fill,
        half,
        light_bg: pal.light,
        gem: view.gem_mode,
        fog: pal.center,
        fog_strength: if transparent { 0.0 } else { 0.15 },
        fog_start: frame.distance - radius,
        fog_span: 2.0 * radius,
        lut: tonemap_lut(),
    }
}

/// Gentle filmic shoulder + gamma + depth haze → display sRGB.
#[inline]
fn finish_color(c: [f32; 3], depth: f32, ctx: &ShadeCtx) -> [f32; 3] {
    let lut = ctx.lut;
    let mut out = [0.0f32; 3];
    for i in 0..3 {
        let x = c[i];
        let idx = (x.max(0.0) * TONEMAP_SCALE) as usize;
        out[i] = if idx < TONEMAP_LUT_LEN { lut[idx] } else { 1.0 };
    }
    if ctx.fog_strength > 0.0 && ctx.fog_span > 1e-4 {
        let t = ((depth - ctx.fog_start) / ctx.fog_span).clamp(0.0, 1.0);
        let hz = ctx.fog_strength * t * t * (3.0 - 2.0 * t);
        out[0] += (ctx.fog[0] - out[0]) * hz;
        out[1] += (ctx.fog[1] - out[1]) * hz;
        out[2] += (ctx.fog[2] - out[2]) * hz;
    }
    [
        out[0].clamp(0.0, 1.0),
        out[1].clamp(0.0, 1.0),
        out[2].clamp(0.0, 1.0),
    ]
}

/// Scientific (non-gem) sphere shading. `n` is the view-space normal; returns linear RGB.
///
/// Uses integer-power chains instead of `powf`: `n·h` raised to 54 / 9 for the
/// specular lobes and `(1-nz)^3.25` (was 3.2) for the rim term — visually
/// equivalent within a fraction of a percent of the final pixel.
#[inline]
fn shade_scientific(n: Vec3, base: [f32; 3], ao: f32, ctx: &ShadeCtx) -> [f32; 3] {
    let ndl = n.dot(ctx.light).max(0.0);
    let ndf = n.dot(ctx.fill).max(0.0);
    let ndh = n.dot(ctx.half).max(0.0);
    let ao_mix = 0.52 + 0.48 * ao.clamp(0.0, 1.0);
    let amb = 0.21 * ao_mix;
    let diff = 0.92 * ndl * (0.72 + 0.28 * ao_mix);
    let fill = 0.22 * ndf * ao_mix;
    // ndh^54 = ndh^32 * ndh^16 * ndh^4 * ndh^2; ndh^9 = ndh^8 * ndh.
    let x2 = ndh * ndh;
    let x4 = x2 * x2;
    let x8 = x4 * x4;
    let x16 = x8 * x8;
    let x32 = x16 * x16;
    let spec = (x32 * x16 * x4 * x2 * 0.60 + x8 * ndh * 0.065) * (0.55 + 0.45 * ao_mix);
    // (1 - nz)^3.2 ≈ (1 - nz)^3 * sqrt(sqrt(1 - nz)).
    let t = 1.0 - n.z.clamp(0.0, 1.0);
    let fres = t * t * t * t.sqrt().sqrt();
    let rim_base = if ctx.light_bg { 0.30 } else { 0.16 };
    let rim_cool = if ctx.light_bg { 0.02 } else { 0.10 };
    let mut c = [0.0f32; 3];
    for i in 0..3 {
        c[i] = base[i] * (amb + diff + fill + rim_base * fres * 0.8)
            + spec
            + fres * rim_cool * [0.55, 0.72, 0.90][i];
    }
    c
}

fn hash_seed(index: u32, z: i32) -> u32 {
    let mut h = index
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((z as u32).wrapping_mul(0x85EB_CA6B));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

/// Gemstone sphere shading. Returns linear RGB.
fn shade_gem(
    n: Vec3,
    base: [f32; 3],
    ao: f32,
    info: &ElementInfo,
    seed: u32,
    ctx: &ShadeCtx,
) -> [f32; 3] {
    let ior = (info.ior as f32).clamp(1.05, 3.0);
    let disp = (info.dispersion as f32).clamp(0.0, 0.2);
    let rough = (info.roughness as f32).clamp(0.0, 1.0);
    let transmission = (info.transmission as f32).clamp(0.0, 1.0);
    let sparkle = (info.sparkle as f32).clamp(0.0, 1.0);
    let ndl = n.dot(ctx.light).max(0.0);
    let ndv = n.z.clamp(0.0, 1.0);
    let ndh = n.dot(ctx.half).max(0.0);
    let ao_mix = 0.55 + 0.45 * ao.clamp(0.0, 1.0);
    let f0 = ((ior - 1.0) / (ior + 1.0)).powi(2);
    let fres = f0 + (1.0 - f0) * (1.0 - ndv).powi(5);
    // Body colour: deeper and more saturated towards the silhouette.
    let body_k = (0.28 + 0.52 * ndl) * (1.0 - 0.34 * transmission * (1.0 - ndv)) * ao_mix;
    // Light scattered inside the stone near the lit side.
    let inner_k = (0.10 + 0.26 * ndl * ndl) * transmission * ao_mix;
    // Environment reflection: bright sky above, darker ground below.
    let env_up = (n.y * 0.5 + 0.5).clamp(0.0, 1.0);
    let (sky, ground) = if ctx.light_bg {
        ([0.98, 0.99, 1.0], [0.55, 0.52, 0.48])
    } else {
        ([0.56, 0.70, 0.88], [0.045, 0.055, 0.075])
    };
    // Dispersion fringes along the rim.
    let phase = (1.0 - ndv) * (6.0 + disp * 95.0);
    let fringe_amt = ((1.0 - ndv).powf(2.4)) * (0.30 + disp * 16.0).min(0.95) * 0.62;
    let spectral = [
        (0.5 + 0.5 * phase.cos()) * 0.6 + 0.3,
        (0.5 + 0.5 * (phase + 2.094).cos()) * 0.6 + 0.3,
        (0.5 + 0.5 * (phase + 4.188).cos()) * 0.6 + 0.3,
    ];
    let shin = 14.0 + (1.0 - rough) * 170.0;
    let spec = ndh.powf(shin) * (0.95 + 0.55 * sparkle) + ndh.powf(8.0) * 0.12;
    // Deterministic per-atom glint.
    let h = hash_seed(seed, 17);
    let gx = ((h & 0xffff) as f32 / 65535.0) * 2.0 - 1.0;
    let gy = (((h >> 16) & 0xffff) as f32 / 65535.0) * 2.0 - 1.0;
    let gdir = Vec3::new(gx, gy, 0.65).normalized();
    let glint = n.dot(gdir).max(0.0).powf(42.0) * sparkle * 2.4;
    let mut c = [0.0f32; 3];
    for i in 0..3 {
        let env = ground[i] + (sky[i] - ground[i]) * env_up;
        c[i] = base[i] * (body_k + inner_k)
            + env * fres * 1.15
            + spectral[i] * fringe_amt
            + spec * [1.0, 0.99, 0.97][i]
            + glint * 0.95;
    }
    c
}

// ------------------------------------------------------------------ background

/// Studio backdrop. The gradient is smooth, so it is evaluated (with the same
/// [`background_color`] function the interactive viewport uses) on a coarse
/// grid and bilinearly interpolated — visually identical, ~30x fewer samples.
fn fill_background(canvas: &mut Canvas, pal: &BgPalette) {
    let w = canvas.w as usize;
    let h = canvas.h as usize;
    if w == 0 || h == 0 {
        return;
    }
    const STEP: usize = 12;
    let gw = w / STEP + 2;
    let gh = h / STEP + 2;
    let inv_step = 1.0 / STEP as f32;
    let mut grid = vec![[0.0f32; 3]; gw * gh];
    for gy in 0..gh {
        let py = ((gy * STEP).min(h - 1) as f32 + 0.5) / h as f32 - 0.5;
        for gx in 0..gw {
            let px = ((gx * STEP).min(w - 1) as f32 + 0.5) / w as f32 - 0.5;
            grid[gy * gw + gx] = background_color(pal, px, py);
        }
    }
    // Per row: blend the two grid rows into one line of `gw` colours, then
    // stream the output row block by block (no per-pixel division, no clamps:
    // interpolating values inside [0, 1] stays inside [0, 1]).
    let mut col = vec![[0.0f32; 3]; gw];
    for y in 0..h {
        let j0 = y / STEP;
        let ty = (y % STEP) as f32 * inv_step;
        let row0 = j0 * gw;
        let row1 = row0 + gw;
        for gx in 0..gw {
            let a = grid[row0 + gx];
            let b = grid[row1 + gx];
            col[gx] = [
                a[0] + (b[0] - a[0]) * ty,
                a[1] + (b[1] - a[1]) * ty,
                a[2] + (b[2] - a[2]) * ty,
            ];
        }
        let start = y * w * 4;
        let row = &mut canvas.rgba[start..start + w * 4];
        let mut x = 0usize;
        for i0 in 0..gw - 1 {
            let c0 = col[i0];
            let c1 = col[i0 + 1];
            let dr = c1[0] - c0[0];
            let dg = c1[1] - c0[1];
            let db = c1[2] - c0[2];
            let end = (x + STEP).min(w);
            if end <= x {
                break;
            }
            let mut tx = 0.0f32;
            for px in row[x * 4..end * 4].chunks_exact_mut(4) {
                px[0] = c0[0] + dr * tx;
                px[1] = c0[1] + dg * tx;
                px[2] = c0[2] + db * tx;
                px[3] = 1.0;
                tx += inv_step;
            }
            x = end;
        }
    }
}

/// Vignette pass. The multiplier is a smooth radial falloff, sampled on a
/// coarse grid and bilinearly interpolated per pixel.
fn apply_vignette(canvas: &mut Canvas, pal: &BgPalette) {
    let w = canvas.w as usize;
    let h = canvas.h as usize;
    if w == 0 || h == 0 {
        return;
    }
    const STEP: usize = 16;
    let gw = w / STEP + 2;
    let gh = h / STEP + 2;
    let inv_step = 1.0 / STEP as f32;
    let mut grid = vec![0.0f32; gw * gh];
    for gy in 0..gh {
        let py = ((gy * STEP).min(h - 1) as f32 + 0.5) / h as f32 - 0.5;
        for gx in 0..gw {
            let px = ((gx * STEP).min(w - 1) as f32 + 0.5) / w as f32 - 0.5;
            grid[gy * gw + gx] = vignette_factor(pal, px, py);
        }
    }
    let mut col = vec![0.0f32; gw];
    for y in 0..h {
        let j0 = y / STEP;
        let ty = (y % STEP) as f32 * inv_step;
        let row0 = j0 * gw;
        let row1 = row0 + gw;
        for gx in 0..gw {
            let a = grid[row0 + gx];
            let b = grid[row1 + gx];
            col[gx] = a + (b - a) * ty;
        }
        let start = y * w * 4;
        let row = &mut canvas.rgba[start..start + w * 4];
        let mut x = 0usize;
        for i0 in 0..gw - 1 {
            let c0 = col[i0];
            let dv = col[i0 + 1] - c0;
            let end = (x + STEP).min(w);
            if end <= x {
                break;
            }
            let mut tx = 0.0f32;
            for px in row[x * 4..end * 4].chunks_exact_mut(4) {
                let v = c0 + dv * tx;
                if px[3] > 0.0 {
                    px[0] *= v;
                    px[1] *= v;
                    px[2] *= v;
                }
                tx += inv_step;
            }
            x = end;
        }
    }
}

// ------------------------------------------------------------------ atoms

fn draw_atoms(
    canvas: &mut Canvas,
    frame: &CameraFrame,
    view: &ViewState,
    scene: &SceneModel,
    ctx: &ShadeCtx,
) {
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    // Pre-project, cull off-screen atoms and draw near-to-far so the z-buffer
    // rejects hidden pixels before any shading work is done.
    let mut order: Vec<(f32, usize, Projected, f32)> = Vec::with_capacity(scene.atoms.len());
    for (ai, atom) in scene.atoms.iter().enumerate() {
        let r_world = atom_radius_world(view, atom.z, view.style);
        if r_world <= 0.0 {
            continue;
        }
        let Some(p) = frame.project(atom.pos) else {
            continue;
        };
        let r = (r_world * p.scale).max(0.9);
        if p.x + r + 1.5 < 0.0
            || p.x - r - 1.5 > cw as f32
            || p.y + r + 1.5 < 0.0
            || p.y - r - 1.5 > ch as f32
        {
            continue;
        }
        order.push((p.depth, ai, p, r_world));
    }
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (_, ai, p, r_world) in order {
        let atom = &scene.atoms[ai];
        let r = (r_world * p.scale).max(0.9);
        let r_eff_world = r / p.scale.max(1e-6);
        let cx = p.x;
        let cy = p.y;
        let x0 = ((cx - r - 1.0).floor() as i32).max(0);
        let y0 = ((cy - r - 1.0).floor() as i32).max(0);
        let x1 = ((cx + r + 1.5).ceil() as i32).min(cw - 1);
        let y1 = ((cy + r + 1.5).ceil() as i32).min(ch - 1);
        if x1 < x0 || y1 < y0 {
            continue;
        }
        let base = element_rgb(atom.z);
        let base_lin = [
            srgb_to_linear(base[0]),
            srgb_to_linear(base[1]),
            srgb_to_linear(base[2]),
        ];
        let info = get_element(atom.z);
        let ao = if view.show_ao && atom.ao.is_finite() && atom.ao > 0.0 {
            atom.ao.clamp(0.25, 1.0)
        } else {
            1.0
        };
        let seed = hash_seed(ai as u32, atom.z);
        let rmax = r + 1.0;
        let rmax2 = rmax * rmax;
        let inv_r = 1.0 / r;
        let inv_r2 = inv_r * inv_r;
        for y in y0..=y1 {
            let dy = (y as f32 + 0.5) - cy;
            let dy2 = dy * dy;
            for x in x0..=x1 {
                let dx = (x as f32 + 0.5) - cx;
                let d2 = dx * dx + dy2;
                if d2 > rmax2 {
                    continue;
                }
                let d = d2.sqrt();
                let cov = (r + 0.5 - d).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let idx = canvas.idx(x as u32, y as u32);
                let (u, v, nz) = if d < r {
                    let u = dx * inv_r;
                    let v = dy * inv_r;
                    let rr = (d2 * inv_r2).min(1.0);
                    (u, v, (1.0 - rr).sqrt())
                } else {
                    let inv = 1.0 / d.max(1e-6);
                    (dx * inv, dy * inv, 0.0)
                };
                let z = p.depth - r_eff_world * nz;
                if z >= canvas.depth[idx] {
                    continue;
                }
                let n = Vec3::new(u, -v, nz);
                let lin = if ctx.gem {
                    shade_gem(n, base_lin, ao, info, seed, ctx)
                } else {
                    shade_scientific(n, base_lin, ao, ctx)
                };
                let rgb = finish_color(lin, z, ctx);
                if cov >= 0.999 {
                    let o = idx * 4;
                    canvas.rgba[o] = rgb[0];
                    canvas.rgba[o + 1] = rgb[1];
                    canvas.rgba[o + 2] = rgb[2];
                    canvas.rgba[o + 3] = 1.0;
                } else {
                    canvas.blend(idx, rgb, cov);
                }
                if cov > 0.35 {
                    canvas.depth[idx] = z;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ bonds

/// Capsule bond rasterizer. Instead of walking the axis-aligned bounding box
/// (which for a diagonal bond is several times larger than the capsule), each
/// pixel column (or row) computes the exact capsule span and only visits those
/// pixels. Shading uses integer-power specular lobes and the tone-map LUT.
#[allow(clippy::too_many_arguments)]
fn raster_bond(
    canvas: &mut Canvas,
    qa: Projected,
    qb: Projected,
    r_world: f32,
    ca_lin: [f32; 3],
    cb_lin: [f32; 3],
    ctx: &ShadeCtx,
) {
    let ax = qa.x;
    let ay = qa.y;
    let bx = qb.x;
    let by = qb.y;
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    if len2 < 1e-6 {
        return;
    }
    let scale = 0.5 * (qa.scale + qb.scale);
    let r_px = (r_world * scale).max(0.55);
    // Coverage is positive for d < r_px + 0.5; 0.55 leaves a hair of margin.
    let pad = r_px + 0.55;
    let pad2 = pad * pad;
    let inv_len2 = 1.0 / len2;
    let inv_rpx = 1.0 / r_px;
    let len = len2.sqrt();
    let depth_a = qa.depth;
    let depth_b = qb.depth;

    macro_rules! bond_pixel {
        ($x:expr, $y:expr, $px:expr, $py:expr) => {{
            let px: f32 = $px;
            let py: f32 = $py;
            let t = (((px - ax) * dx + (py - ay) * dy) * inv_len2).clamp(0.0, 1.0);
            let qx = ax + dx * t;
            let qy = ay + dy * t;
            let ex = px - qx;
            let ey = py - qy;
            let d2 = ex * ex + ey * ey;
            if d2 <= pad2 {
                let d = d2.sqrt();
                let cov = (r_px + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let s = (d * inv_rpx).min(1.0);
                    let nz = (1.0 - s * s).max(0.0).sqrt();
                    let (nx, ny) = if d < r_px {
                        (ex * inv_rpx, -ey * inv_rpx)
                    } else if d > 1e-6 {
                        let inv = 1.0 / d;
                        (ex * inv, -ey * inv)
                    } else {
                        (0.0, 0.0)
                    };
                    let z = depth_a + (depth_b - depth_a) * t - r_world * nz;
                    let idx = canvas.idx($x as u32, $y as u32);
                    if z < canvas.depth[idx] {
                        let ndl = (nx * ctx.light.x + ny * ctx.light.y + nz * ctx.light.z).max(0.0);
                        let ndf = (nx * ctx.fill.x + ny * ctx.fill.y + nz * ctx.fill.z).max(0.0);
                        let ndh = (nx * ctx.half.x + ny * ctx.half.y + nz * ctx.half.z).max(0.0);
                        // ndh^30 = x^16 * x^8 * x^4 * x^2; ndh^6 = x^4 * x^2.
                        let h2 = ndh * ndh;
                        let h4 = h2 * h2;
                        let h8 = h4 * h4;
                        let h16 = h8 * h8;
                        let spec = h16 * h8 * h4 * h2 * 0.22 + h4 * h2 * 0.045;
                        let mix = smoothstep(0.46, 0.54, t);
                        let diffuse = 0.30 + 0.78 * ndl + 0.18 * ndf;
                        let r =
                            ((ca_lin[0] + (cb_lin[0] - ca_lin[0]) * mix) * diffuse + spec).max(0.0);
                        let g = ((ca_lin[1] + (cb_lin[1] - ca_lin[1]) * mix) * diffuse
                            + spec * 0.99)
                            .max(0.0);
                        let b = ((ca_lin[2] + (cb_lin[2] - ca_lin[2]) * mix) * diffuse
                            + spec * 0.97)
                            .max(0.0);
                        let rgb = finish_color([r, g, b], z, ctx);
                        if cov >= 0.999 {
                            let o = idx * 4;
                            canvas.rgba[o] = rgb[0];
                            canvas.rgba[o + 1] = rgb[1];
                            canvas.rgba[o + 2] = rgb[2];
                            canvas.rgba[o + 3] = 1.0;
                        } else {
                            canvas.blend(idx, rgb, cov);
                        }
                        if cov > 0.35 {
                            canvas.depth[idx] = z;
                        }
                    }
                }
            }
        }};
    }

    if dx.abs() >= dy.abs() {
        // Column scan: vertical capsule span for each pixel column.
        let min_x = ax.min(bx);
        let max_x = ax.max(bx);
        let xa = ((min_x - pad - 1.0).floor() as i32).max(0);
        let xb = ((max_x + pad + 1.0).ceil() as i32).min(cw - 1);
        if xb < xa {
            return;
        }
        let inv_dx = 1.0 / dx;
        let slope = dy * inv_dx;
        let span = pad * len * inv_dx.abs();
        for x in xa..=xb {
            let px = x as f32 + 0.5;
            let (ylo, yhi);
            if px < min_x || px > max_x {
                // End cap: circle around the nearer endpoint.
                let (ex, ey0) = if (px - ax).abs() <= (px - bx).abs() {
                    (px - ax, ay)
                } else {
                    (px - bx, by)
                };
                let rem = pad2 - ex * ex;
                if rem <= 0.0 {
                    continue;
                }
                let h = rem.sqrt();
                ylo = ey0 - h;
                yhi = ey0 + h;
            } else {
                let yc = ay + (px - ax) * slope;
                ylo = yc - span;
                yhi = yc + span;
            }
            let ya = ((ylo - 0.5).ceil() as i32).max(0);
            let yb = ((yhi + 0.5).floor() as i32).min(ch - 1);
            if yb < ya {
                continue;
            }
            for y in ya..=yb {
                bond_pixel!(x, y, px, y as f32 + 0.5);
            }
        }
    } else {
        // Row scan: horizontal capsule span for each pixel row.
        let min_y = ay.min(by);
        let max_y = ay.max(by);
        let ya0 = ((min_y - pad - 1.0).floor() as i32).max(0);
        let yb0 = ((max_y + pad + 1.0).ceil() as i32).min(ch - 1);
        if yb0 < ya0 {
            return;
        }
        let inv_dy = 1.0 / dy;
        let slope = dx * inv_dy;
        let span = pad * len * inv_dy.abs();
        for y in ya0..=yb0 {
            let py = y as f32 + 0.5;
            let (xlo, xhi);
            if py < min_y || py > max_y {
                let (ey, ex0) = if (py - ay).abs() <= (py - by).abs() {
                    (py - ay, ax)
                } else {
                    (py - by, bx)
                };
                let rem = pad2 - ey * ey;
                if rem <= 0.0 {
                    continue;
                }
                let h = rem.sqrt();
                xlo = ex0 - h;
                xhi = ex0 + h;
            } else {
                let xc = ax + (py - ay) * slope;
                xlo = xc - span;
                xhi = xc + span;
            }
            let xa = ((xlo - 0.5).ceil() as i32).max(0);
            let xb = ((xhi + 0.5).floor() as i32).min(cw - 1);
            if xb < xa {
                continue;
            }
            for x in xa..=xb {
                bond_pixel!(x, y, x as f32 + 0.5, py);
            }
        }
    }
}

fn draw_bonds(
    canvas: &mut Canvas,
    frame: &CameraFrame,
    view: &ViewState,
    structure: &Structure,
    scene: &SceneModel,
    ctx: &ShadeCtx,
) {
    if !(view.show_bonds && view.style == DisplayStyle::BallStick) || scene.bonds.is_empty() {
        return;
    }
    let r_world_base = view.bond_radius;
    let eye = frame.eye;
    struct PendingBond {
        depth: f32,
        index: usize,
        wa: Vec3,
        wb: Vec3,
        pa: Projected,
        pb: Projected,
        ca_lin: [f32; 3],
        cb_lin: [f32; 3],
        order: u8,
    }
    // Resolve, clip and project all bonds once, then draw near-to-far so the
    // z-buffer rejects occluded pixels before shading.
    let mut pending: Vec<PendingBond> = Vec::with_capacity(scene.bonds.len());
    for (bi, bond) in scene.bonds.iter().enumerate() {
        if !view.atom_visible(bond.za) || !view.atom_visible(bond.zb) {
            continue;
        }
        // Dangling half-bonds are clipped to the supercell box (crystal++ parity).
        let Some((wa, wb)) = displayed_bond_endpoints(bond, structure, scene) else {
            continue;
        };
        let (Some(pa), Some(pb)) = (frame.project(wa), frame.project(wb)) else {
            continue;
        };
        let ca = element_rgb(bond.za);
        let cb = element_rgb(bond.zb);
        pending.push(PendingBond {
            depth: 0.5 * (pa.depth + pb.depth),
            index: bi,
            wa,
            wb,
            pa,
            pb,
            ca_lin: [
                srgb_to_linear(ca[0]),
                srgb_to_linear(ca[1]),
                srgb_to_linear(ca[2]),
            ],
            cb_lin: [
                srgb_to_linear(cb[0]),
                srgb_to_linear(cb[1]),
                srgb_to_linear(cb[2]),
            ],
            order: bond.order.clamp(1, 3),
        });
    }
    pending.sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth).then(a.index.cmp(&b.index)));
    for bond in &pending {
        if bond.order == 1 {
            raster_bond(
                canvas,
                bond.pa,
                bond.pb,
                r_world_base,
                bond.ca_lin,
                bond.cb_lin,
                ctx,
            );
            continue;
        }
        // Perpendicular offset in world space for double / triple bonds.
        let axis = bond.wb - bond.wa;
        let alen = axis.length();
        if alen < 1e-6 {
            continue;
        }
        let mid = (bond.wa + bond.wb) * 0.5;
        let view_dir = (mid - eye).normalized();
        let mut perp = axis.cross(view_dir);
        if perp.length() < 1e-5 {
            perp = axis.cross(Vec3::new(0.0, 1.0, 0.0));
        }
        if perp.length() < 1e-5 {
            perp = axis.cross(Vec3::new(1.0, 0.0, 0.0));
        }
        let perp = perp.normalized();
        let (offsets, r_scale): (&[f32], f32) = if bond.order == 2 {
            (&[-0.62, 0.62], 0.62)
        } else {
            (&[-1.06, 0.0, 1.06], 0.48)
        };
        for &off in offsets {
            let shift = perp * (off * r_world_base);
            let (Some(qa), Some(qb)) = (
                frame.project(bond.wa + shift),
                frame.project(bond.wb + shift),
            ) else {
                continue;
            };
            raster_bond(
                canvas,
                qa,
                qb,
                r_world_base * r_scale,
                bond.ca_lin,
                bond.cb_lin,
                ctx,
            );
        }
    }
}

// ------------------------------------------------------------------ translucent faces

struct FaceItem {
    depth: f32,
    pts: [(f32, f32, f32); 3],
    color: [f32; 3],
    alpha: f32,
}

fn raster_face(canvas: &mut Canvas, f: &FaceItem) {
    let [(x0, y0, z0), (x1, y1, z1), (x2, y2, z2)] = f.pts;
    let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
    if area.abs() < 1e-4 {
        return;
    }
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    let minx = (x0.min(x1).min(x2).floor() as i32).max(0);
    let miny = (y0.min(y1).min(y2).floor() as i32).max(0);
    let maxx = (x0.max(x1).max(x2).ceil() as i32).min(cw - 1);
    let maxy = (y0.max(y1).max(y2).ceil() as i32).min(ch - 1);
    if maxx < minx || maxy < miny {
        return;
    }
    let inv = 1.0 / area;
    for y in miny..=maxy {
        let py = y as f32 + 0.5;
        for x in minx..=maxx {
            let px = x as f32 + 0.5;
            let w0 = ((x1 - px) * (y2 - py) - (x2 - px) * (y1 - py)) * inv;
            let w1 = ((x2 - px) * (y0 - py) - (x0 - px) * (y2 - py)) * inv;
            let w2 = 1.0 - w0 - w1;
            if w0 < -0.002 || w1 < -0.002 || w2 < -0.002 {
                continue;
            }
            let z = w0 * z0 + w1 * z1 + w2 * z2;
            let idx = canvas.idx(x as u32, y as u32);
            if z > canvas.depth[idx] + 1e-4 {
                continue; // hidden behind opaque geometry
            }
            canvas.blend(idx, f.color, f.alpha);
        }
    }
}

fn draw_translucent(
    canvas: &mut Canvas,
    frame: &CameraFrame,
    view: &ViewState,
    scene: &SceneModel,
    overlays: &ViewOverlays,
    ctx: &ShadeCtx,
) {
    let mut faces: Vec<FaceItem> = Vec::new();
    let show_poly = !scene.polyhedra.is_empty()
        && (view.show_polyhedra || view.style == DisplayStyle::Polyhedra);
    if show_poly {
        let alpha_base = view.polyhedron_opacity.clamp(0.02, 0.96);
        let light = frame.key_light_world();
        let eye = frame.eye;
        for poly in &scene.polyhedra {
            if !view.atom_visible(poly.center_z) {
                continue;
            }
            let n = poly.vertices.len();
            if n < 3 {
                continue;
            }
            let proj: Vec<Option<Projected>> =
                poly.vertices.iter().map(|&v| frame.project(v)).collect();
            let base = element_rgb(poly.center_z);
            for f in poly.faces.chunks_exact(3) {
                let (ia, ib, ic) = (f[0] as usize, f[1] as usize, f[2] as usize);
                if ia >= n || ib >= n || ic >= n {
                    continue;
                }
                let (Some(pa), Some(pb), Some(pc)) = (proj[ia], proj[ib], proj[ic]) else {
                    continue;
                };
                let a = poly.vertices[ia];
                let b = poly.vertices[ib];
                let c = poly.vertices[ic];
                let mut nrm = (b - a).cross(c - a);
                let len = nrm.length();
                if len < 1e-9 {
                    continue;
                }
                nrm = nrm / len;
                let centroid = (a + b + c) / 3.0;
                let front = nrm.dot(eye - centroid) >= 0.0;
                let nn = if front { nrm } else { -nrm };
                let ndl = nn.dot(light).max(0.0);
                let (shade, front_k) = if front {
                    (0.56 + 0.52 * ndl, 1.0)
                } else {
                    (0.42 + 0.34 * ndl, 0.55)
                };
                let color = [
                    (base[0] * shade + 0.05).clamp(0.0, 1.0),
                    (base[1] * shade + 0.05).clamp(0.0, 1.0),
                    (base[2] * shade + 0.05).clamp(0.0, 1.0),
                ];
                faces.push(FaceItem {
                    depth: (pa.depth + pb.depth + pc.depth) / 3.0,
                    pts: [
                        (pa.x, pa.y, pa.depth),
                        (pb.x, pb.y, pb.depth),
                        (pc.x, pc.y, pc.depth),
                    ],
                    color,
                    alpha: alpha_base * front_k,
                });
            }
        }
    }
    if let Some(plane) = &overlays.lattice_plane {
        let poly = &plane.polygon;
        if poly.len() >= 3 {
            let proj: Vec<Option<Projected>> = poly.iter().map(|&v| frame.project(v)).collect();
            let base = [
                plane.color.r.clamp(0.0, 1.0),
                plane.color.g.clamp(0.0, 1.0),
                plane.color.b.clamp(0.0, 1.0),
            ];
            let alpha = plane.color.a.clamp(0.0, 1.0);
            let light = frame.key_light_world();
            for i in 1..poly.len() - 1 {
                let (Some(p0), Some(p1), Some(p2)) = (proj[0], proj[i], proj[i + 1]) else {
                    continue;
                };
                let a = poly[0];
                let b = poly[i];
                let c = poly[i + 1];
                let mut nrm = (b - a).cross(c - a);
                let len = nrm.length();
                if len < 1e-9 {
                    continue;
                }
                nrm = nrm / len;
                let centroid = (a + b + c) / 3.0;
                let front = nrm.dot(frame.eye - centroid) >= 0.0;
                let nn = if front { nrm } else { -nrm };
                let ndl = nn.dot(light).max(0.0);
                let shade = 0.62 + 0.50 * ndl;
                faces.push(FaceItem {
                    depth: (p0.depth + p1.depth + p2.depth) / 3.0,
                    pts: [
                        (p0.x, p0.y, p0.depth),
                        (p1.x, p1.y, p1.depth),
                        (p2.x, p2.y, p2.depth),
                    ],
                    color: [
                        (base[0] * shade).clamp(0.0, 1.0),
                        (base[1] * shade).clamp(0.0, 1.0),
                        (base[2] * shade).clamp(0.0, 1.0),
                    ],
                    alpha: alpha * if front { 1.0 } else { 0.72 },
                });
            }
        }
    }
    if faces.is_empty() {
        return;
    }
    // Painter's algorithm: far faces first. `total_cmp` is deterministic even
    // if a depth were NaN (projection already filters non-finite points).
    faces.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    let _ = ctx;
    for f in &faces {
        raster_face(canvas, f);
    }
}

// ------------------------------------------------------------------ lines

#[allow(clippy::too_many_arguments)]
fn raster_line(
    canvas: &mut Canvas,
    x0: f32,
    y0: f32,
    z0: f32,
    x1: f32,
    y1: f32,
    z1: f32,
    width: f32,
    rgb: [f32; 3],
    alpha: f32,
    ztest: bool,
) {
    if alpha <= 0.0 || width <= 0.0 {
        return;
    }
    if !(x0.is_finite()
        && y0.is_finite()
        && x1.is_finite()
        && y1.is_finite()
        && z0.is_finite()
        && z1.is_finite())
    {
        return;
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    let half = width * 0.5;
    // Coverage is positive for d < half + 0.5; 0.55 leaves a hair of margin.
    let pad = half + 0.55;
    let pad2 = pad * pad;
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    let inv_len2 = if len2 > 1e-8 { 1.0 / len2 } else { 0.0 };

    macro_rules! line_pixel {
        ($x:expr, $y:expr) => {{
            let px = $x as f32 + 0.5;
            let py = $y as f32 + 0.5;
            let t = if inv_len2 > 0.0 {
                (((px - x0) * dx + (py - y0) * dy) * inv_len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let qx = x0 + dx * t;
            let qy = y0 + dy * t;
            let ex = px - qx;
            let ey = py - qy;
            let d = (ex * ex + ey * ey).sqrt();
            let cov = (half + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = canvas.idx($x as u32, $y as u32);
                let mut visible = true;
                if ztest {
                    let z = z0 + (z1 - z0) * t;
                    if z > canvas.depth[idx] + 1e-4 {
                        visible = false;
                    }
                }
                if visible {
                    canvas.blend(idx, rgb, alpha * cov);
                }
            }
        }};
    }

    if len2 < 1e-8 {
        // Degenerate (zero-length) line: a small disc.
        let xa = ((x0 - pad - 1.0).floor() as i32).max(0);
        let xb = ((x0 + pad + 1.0).ceil() as i32).min(cw - 1);
        let ya = ((y0 - pad - 1.0).floor() as i32).max(0);
        let yb = ((y0 + pad + 1.0).ceil() as i32).min(ch - 1);
        for y in ya..=yb {
            for x in xa..=xb {
                line_pixel!(x, y);
            }
        }
        return;
    }
    let len = len2.sqrt();
    if dx.abs() >= dy.abs() {
        // Column scan: only visit the thin band the line actually covers.
        let min_x = x0.min(x1);
        let max_x = x0.max(x1);
        let xa = ((min_x - pad - 1.0).floor() as i32).max(0);
        let xb = ((max_x + pad + 1.0).ceil() as i32).min(cw - 1);
        if xb < xa {
            return;
        }
        let inv_dx = 1.0 / dx;
        let slope = dy * inv_dx;
        let span = pad * len * inv_dx.abs();
        for x in xa..=xb {
            let px = x as f32 + 0.5;
            let (ylo, yhi);
            if px < min_x || px > max_x {
                let (ex, ey0) = if (px - x0).abs() <= (px - x1).abs() {
                    (px - x0, y0)
                } else {
                    (px - x1, y1)
                };
                let rem = pad2 - ex * ex;
                if rem <= 0.0 {
                    continue;
                }
                let h = rem.sqrt();
                ylo = ey0 - h;
                yhi = ey0 + h;
            } else {
                let yc = y0 + (px - x0) * slope;
                ylo = yc - span;
                yhi = yc + span;
            }
            let ya = ((ylo - 0.5).ceil() as i32).max(0);
            let yb = ((yhi + 0.5).floor() as i32).min(ch - 1);
            if yb < ya {
                continue;
            }
            for y in ya..=yb {
                line_pixel!(x, y);
            }
        }
    } else {
        // Row scan.
        let min_y = y0.min(y1);
        let max_y = y0.max(y1);
        let ya0 = ((min_y - pad - 1.0).floor() as i32).max(0);
        let yb0 = ((max_y + pad + 1.0).ceil() as i32).min(ch - 1);
        if yb0 < ya0 {
            return;
        }
        let inv_dy = 1.0 / dy;
        let slope = dx * inv_dy;
        let span = pad * len * inv_dy.abs();
        for y in ya0..=yb0 {
            let py = y as f32 + 0.5;
            let (xlo, xhi);
            if py < min_y || py > max_y {
                let (ey, ex0) = if (py - y0).abs() <= (py - y1).abs() {
                    (py - y0, x0)
                } else {
                    (py - y1, x1)
                };
                let rem = pad2 - ey * ey;
                if rem <= 0.0 {
                    continue;
                }
                let h = rem.sqrt();
                xlo = ex0 - h;
                xhi = ex0 + h;
            } else {
                let xc = x0 + (py - y0) * slope;
                xlo = xc - span;
                xhi = xc + span;
            }
            let xa = ((xlo - 0.5).ceil() as i32).max(0);
            let xb = ((xhi + 0.5).floor() as i32).min(cw - 1);
            if xb < xa {
                continue;
            }
            for x in xa..=xb {
                line_pixel!(x, y);
            }
        }
    }
}

fn draw_poly_and_plane_edges(
    canvas: &mut Canvas,
    frame: &CameraFrame,
    view: &ViewState,
    scene: &SceneModel,
    overlays: &ViewOverlays,
) {
    let show_poly = !scene.polyhedra.is_empty()
        && (view.show_polyhedra || view.style == DisplayStyle::Polyhedra);
    if show_poly && view.show_polyhedron_edges {
        for poly in &scene.polyhedra {
            if !view.atom_visible(poly.center_z) {
                continue;
            }
            let n = poly.vertices.len();
            let base = element_rgb(poly.center_z);
            let edge_rgb = [
                (base[0] * 0.58 + 0.38).clamp(0.0, 1.0),
                (base[1] * 0.58 + 0.38).clamp(0.0, 1.0),
                (base[2] * 0.58 + 0.38).clamp(0.0, 1.0),
            ];
            for e in poly.edges.chunks_exact(2) {
                let (ia, ib) = (e[0] as usize, e[1] as usize);
                if ia >= n || ib >= n {
                    continue;
                }
                let (Some(pa), Some(pb)) = (
                    frame.project(poly.vertices[ia]),
                    frame.project(poly.vertices[ib]),
                ) else {
                    continue;
                };
                raster_line(
                    canvas, pa.x, pa.y, pa.depth, pb.x, pb.y, pb.depth, 1.25, edge_rgb, 0.86, true,
                );
            }
        }
    }
    if let Some(plane) = &overlays.lattice_plane {
        let poly = &plane.polygon;
        if poly.len() >= 2 {
            let base = [
                plane.color.r.clamp(0.0, 1.0),
                plane.color.g.clamp(0.0, 1.0),
                plane.color.b.clamp(0.0, 1.0),
            ];
            let outline = [
                (base[0] * 0.55 + 0.42).clamp(0.0, 1.0),
                (base[1] * 0.55 + 0.42).clamp(0.0, 1.0),
                (base[2] * 0.55 + 0.42).clamp(0.0, 1.0),
            ];
            let oa = (plane.color.a.clamp(0.0, 1.0) * 2.4).clamp(0.35, 0.92);
            let n = poly.len();
            let count = if n >= 3 { n } else { 1 };
            for i in 0..count {
                let j = (i + 1) % n;
                if n < 3 && i + 1 >= n {
                    break;
                }
                let (Some(pa), Some(pb)) = (frame.project(poly[i]), frame.project(poly[j])) else {
                    continue;
                };
                raster_line(
                    canvas, pa.x, pa.y, pa.depth, pb.x, pb.y, pb.depth, 1.35, outline, oa, true,
                );
            }
        }
    }
}

/// Unit-cell / supercell wireframe drawn as an overlay above atoms and bonds
/// (crystal++ parity: the frame stays readable even when atoms sit on the cell
/// corners), with a faint dark casing for contrast and no depth test.
fn draw_cell_overlay(
    canvas: &mut Canvas,
    frame: &CameraFrame,
    view: &ViewState,
    structure: &Structure,
    scene: &SceneModel,
    pal: &BgPalette,
) {
    if !view.show_cell {
        return;
    }
    let segs = cell_segments(structure, scene, view.show_subcell);
    if segs.is_empty() {
        return;
    }
    // Pass 1: dark casing under the outer edges.
    let casing_alpha = if pal.light { 0.20 } else { 0.44 };
    for seg in &segs {
        if !seg.outer {
            continue;
        }
        let (Some(pa), Some(pb)) = (frame.project(seg.a), frame.project(seg.b)) else {
            continue;
        };
        raster_line(
            canvas,
            pa.x,
            pa.y,
            pa.depth,
            pb.x,
            pb.y,
            pb.depth,
            4.2,
            [0.0, 0.0, 0.0],
            casing_alpha,
            false,
        );
    }
    // Pass 2: the lines themselves (subcell first, outer edges on top).
    let outer_alpha = (pal.cell_outer_alpha * 1.3).clamp(0.55, 0.92);
    let inner_alpha = (pal.cell_inner_alpha * 1.15).clamp(0.20, 0.50);
    for seg in &segs {
        let (Some(pa), Some(pb)) = (frame.project(seg.a), frame.project(seg.b)) else {
            continue;
        };
        if seg.outer {
            raster_line(
                canvas,
                pa.x,
                pa.y,
                pa.depth,
                pb.x,
                pb.y,
                pb.depth,
                1.55,
                pal.cell_outer,
                outer_alpha,
                false,
            );
        } else {
            raster_line(
                canvas,
                pa.x,
                pa.y,
                pa.depth,
                pb.x,
                pb.y,
                pb.depth,
                1.0,
                pal.cell_inner,
                inner_alpha,
                false,
            );
        }
    }
}

fn draw_topology(canvas: &mut Canvas, frame: &CameraFrame, overlays: &ViewOverlays) {
    for (a, b, color) in &overlays.topology_lines {
        let (Some(pa), Some(pb)) = (
            frame.project(Vec3::from_array(*a)),
            frame.project(Vec3::from_array(*b)),
        ) else {
            continue;
        };
        let rgb = [
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
        ];
        raster_line(
            canvas, pa.x, pa.y, pa.depth, pb.x, pb.y, pb.depth, 5.6, rgb, 0.20, false,
        );
        raster_line(
            canvas, pa.x, pa.y, pa.depth, pb.x, pb.y, pb.depth, 2.3, rgb, 0.94, false,
        );
    }
}

// ------------------------------------------------------------------ text

struct Atlas {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let fonts = Fonts::new(1.0, 4096, FontDefinitions::default());
        fonts.begin_pass(1.0, 4096);
        fonts
    })
}

/// Lay out a single line of text. Characters missing from the bundled font are
/// replaced with visual ASCII equivalents so labels never render as tofu boxes.
fn layout_text(text: &str, size: f32) -> std::sync::Arc<eframe::egui::epaint::text::Galley> {
    let fonts = fonts();
    let size = if size.is_finite() {
        size.clamp(4.0, 256.0)
    } else {
        12.0
    };
    let font_id = FontId::proportional(size);
    let mut s = text.to_string();
    if !fonts.has_glyphs(&font_id, &s) {
        s = s
            .replace('\u{00C5}', "A")
            .replace('\u{00E5}', "a")
            .replace('\u{00B0}', "o")
            .replace('\u{2013}', "-")
            .replace('\u{2014}', "-")
            .replace('\u{2212}', "-")
            .replace('\u{00B7}', ".")
            .replace('\u{00D7}', "x");
    }
    fonts.layout_no_wrap(s, font_id, Color32::WHITE)
}

fn text_size(text: &str, size: f32) -> [f32; 2] {
    let g = layout_text(text, size);
    [g.rect.width(), g.rect.height()]
}

fn atlas_snapshot() -> Atlas {
    let img = fonts().image();
    Atlas {
        w: img.size[0],
        h: img.size[1],
        px: img.pixels,
    }
}

#[inline]
fn sample_atlas(atlas: &Atlas, u: f32, v: f32) -> f32 {
    if atlas.w == 0 || atlas.h == 0 {
        return 0.0;
    }
    let x = u - 0.5;
    let y = v - 0.5;
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0).clamp(0.0, 1.0);
    let fy = (y - y0).clamp(0.0, 1.0);
    let x0i = (x0 as i32).clamp(0, atlas.w as i32 - 1) as usize;
    let y0i = (y0 as i32).clamp(0, atlas.h as i32 - 1) as usize;
    let x1i = ((x0 as i32 + 1).clamp(0, atlas.w as i32 - 1)) as usize;
    let y1i = ((y0 as i32 + 1).clamp(0, atlas.h as i32 - 1)) as usize;
    let p = |xx: usize, yy: usize| atlas.px[yy * atlas.w + xx];
    let top = p(x0i, y0i) * (1.0 - fx) + p(x1i, y0i) * fx;
    let bot = p(x0i, y1i) * (1.0 - fx) + p(x1i, y1i) * fx;
    (top * (1.0 - fy) + bot * fy).clamp(0.0, 1.0)
}

fn raster_text_mesh(
    canvas: &mut Canvas,
    atlas: &Atlas,
    mesh: &eframe::egui::epaint::Mesh,
    ox: f32,
    oy: f32,
    color: [f32; 3],
    alpha: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let verts = &mesh.vertices;
    let cw = canvas.w as f32;
    let ch = canvas.h as f32;
    for t in mesh.indices.chunks_exact(3) {
        let (ia, ib, ic) = (t[0] as usize, t[1] as usize, t[2] as usize);
        if ia >= verts.len() || ib >= verts.len() || ic >= verts.len() {
            continue;
        }
        let va = verts[ia];
        let vb = verts[ib];
        let vc = verts[ic];
        let x0 = va.pos.x + ox;
        let y0 = va.pos.y + oy;
        let x1 = vb.pos.x + ox;
        let y1 = vb.pos.y + oy;
        let x2 = vc.pos.x + ox;
        let y2 = vc.pos.y + oy;
        let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if area.abs() < 1e-5 {
            continue;
        }
        let minx = (x0.min(x1).min(x2).floor() as i32).max(0);
        let miny = (y0.min(y1).min(y2).floor() as i32).max(0);
        let maxx = (x0.max(x1).max(x2).ceil() as i32).min(cw as i32 - 1);
        let maxy = (y0.max(y1).max(y2).ceil() as i32).min(ch as i32 - 1);
        if maxx < minx || maxy < miny {
            continue;
        }
        let inv = 1.0 / area;
        let u0 = va.uv.x;
        let v0 = va.uv.y;
        let u1 = vb.uv.x;
        let v1 = vb.uv.y;
        let u2 = vc.uv.x;
        let v2 = vc.uv.y;
        for y in miny..=maxy {
            let py = y as f32 + 0.5;
            for x in minx..=maxx {
                let px = x as f32 + 0.5;
                let w0 = ((x1 - px) * (y2 - py) - (x2 - px) * (y1 - py)) * inv;
                let w1 = ((x2 - px) * (y0 - py) - (x0 - px) * (y2 - py)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < -0.01 || w1 < -0.01 || w2 < -0.01 {
                    continue;
                }
                let u = w0 * u0 + w1 * u1 + w2 * u2;
                let v = w0 * v0 + w1 * v1 + w2 * v2;
                let cov = sample_atlas(atlas, u, v);
                let a = cov * alpha;
                if a <= 0.004 {
                    continue;
                }
                let idx = canvas.idx(x as u32, y as u32);
                canvas.blend(idx, color, a);
            }
        }
    }
}

/// Draw one line of text. `(x, y)` is the anchor point; `ax`/`ay` select the
/// anchor within the text box (`0.0` = left/top, `0.5` = centre, `1.0` = right/bottom).
/// Returns the text box size.
#[allow(clippy::too_many_arguments)]
fn draw_text(
    canvas: &mut Canvas,
    atlas: &Atlas,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: [f32; 3],
    alpha: f32,
    ax: f32,
    ay: f32,
) -> [f32; 2] {
    if text.is_empty() {
        return [0.0, 0.0];
    }
    let galley = layout_text(text, size);
    let w = galley.rect.width();
    let h = galley.rect.height();
    let ox = x - w * ax;
    let oy = y - h * ay;
    for row in &galley.rows {
        raster_text_mesh(canvas, atlas, &row.visuals.mesh, ox, oy, color, alpha);
    }
    [w, h]
}

// ------------------------------------------------------------------ overlay primitives

fn fill_circle(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, rgb: [f32; 3], alpha: f32) {
    if r <= 0.0 || alpha <= 0.0 {
        return;
    }
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    let x0 = ((cx - r - 1.0).floor() as i32).max(0);
    let y0 = ((cy - r - 1.0).floor() as i32).max(0);
    let x1 = ((cx + r + 1.0).ceil() as i32).min(cw - 1);
    let y1 = ((cy + r + 1.0).ceil() as i32).min(ch - 1);
    for y in y0..=y1 {
        let dy = (y as f32 + 0.5) - cy;
        for x in x0..=x1 {
            let dx = (x as f32 + 0.5) - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.003 {
                let idx = canvas.idx(x as u32, y as u32);
                canvas.blend(idx, rgb, alpha * cov);
            }
        }
    }
}

fn draw_ring(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    width: f32,
    rgb: [f32; 3],
    alpha: f32,
    glow: bool,
) {
    if radius <= 0.0 || width <= 0.0 || alpha <= 0.0 {
        return;
    }
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    let outer = radius + width * 0.5 + if glow { width * 2.6 } else { 1.0 } + 1.0;
    let x0 = ((cx - outer).floor() as i32).max(0);
    let y0 = ((cy - outer).floor() as i32).max(0);
    let x1 = ((cx + outer).ceil() as i32).min(cw - 1);
    let y1 = ((cy + outer).ceil() as i32).min(ch - 1);
    for y in y0..=y1 {
        let dy = (y as f32 + 0.5) - cy;
        for x in x0..=x1 {
            let dx = (x as f32 + 0.5) - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let dr = (d - radius).abs();
            let mut a = (width * 0.5 + 0.5 - dr).clamp(0.0, 1.0) * alpha;
            if glow {
                let g = (1.0 - (dr / (width * 2.2 + 1.0)).min(1.0)).powi(2) * 0.24 * alpha;
                if g > a {
                    a = g;
                }
            }
            if a > 0.003 {
                let idx = canvas.idx(x as u32, y as u32);
                canvas.blend(idx, rgb, a);
            }
        }
    }
}

fn fill_round_rect(
    canvas: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    rgba: [f32; 4],
) {
    if rgba[3] <= 0.0 || x1 <= x0 || y1 <= y0 {
        return;
    }
    let cw = canvas.w as i32;
    let ch = canvas.h as i32;
    let minx = (x0.floor() as i32).max(0);
    let miny = (y0.floor() as i32).max(0);
    let maxx = (x1.ceil() as i32).min(cw - 1);
    let maxy = (y1.ceil() as i32).min(ch - 1);
    let r = radius.min((x1 - x0) * 0.5).min((y1 - y0) * 0.5).max(0.0);
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5 - r).max(0.0);
    let hy = ((y1 - y0) * 0.5 - r).max(0.0);
    for y in miny..=maxy {
        let py = (y as f32 + 0.5) - cy;
        for x in minx..=maxx {
            let px = (x as f32 + 0.5) - cx;
            let qx = px.abs() - hx;
            let qy = py.abs() - hy;
            let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.003 {
                let idx = canvas.idx(x as u32, y as u32);
                canvas.blend(idx, [rgba[0], rgba[1], rgba[2]], rgba[3] * cov);
            }
        }
    }
}

fn fill_round_panel(
    canvas: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    bg: [f32; 4],
    border: [f32; 4],
) {
    fill_round_rect(canvas, x0, y0, x1, y1, radius, border);
    fill_round_rect(
        canvas,
        x0 + 1.0,
        y0 + 1.0,
        x1 - 1.0,
        y1 - 1.0,
        (radius - 1.0).max(0.0),
        bg,
    );
}

// ------------------------------------------------------------------ overlays

struct WarmList {
    items: Vec<(String, f32)>,
}

impl WarmList {
    fn new() -> Self {
        Self { items: Vec::new() }
    }
    fn add(&mut self, text: &str, size: f32) {
        if !text.is_empty() {
            self.items.push((text.to_string(), size));
        }
    }
    fn warm_and_snapshot(&mut self) -> Atlas {
        for (text, size) in &self.items {
            let _ = layout_text(text, *size);
        }
        self.items.clear();
        atlas_snapshot()
    }
}

struct OverlayCtx<'a> {
    canvas: &'a mut Canvas,
    atlas: &'a Atlas,
    frame: &'a CameraFrame,
    view: &'a ViewState,
    scene: &'a SceneModel,
    structure: &'a Structure,
    overlays: &'a ViewOverlays,
    pal: &'a BgPalette,
    /// Supersampling scale (1 or 2); logical pixels × scale = internal pixels.
    s: f32,
    /// Logical output size.
    out_w: f32,
    out_h: f32,
}

fn atom_label_size(r_logical: f32) -> f32 {
    ((r_logical * 0.82).clamp(9.0, 15.0)).round()
}

fn draw_overlay_rings(o: &mut OverlayCtx) {
    let s = o.s;
    let proj = |p: Vec3| o.frame.project(p);
    if let Some(sel) = o.overlays.selected_site {
        if sel < o.structure.atoms.len() {
            for atom in &o.scene.atoms {
                if atom.site < 0 || atom.site as usize != sel {
                    continue;
                }
                let r_world = atom_radius_world(o.view, atom.z, o.view.style);
                if r_world <= 0.0 {
                    continue;
                }
                if let Some(p) = proj(atom.pos) {
                    let r = (r_world * p.scale).max(1.0);
                    draw_ring(
                        o.canvas,
                        p.x,
                        p.y,
                        r + 4.0 * s,
                        2.2 * s,
                        o.pal.accent,
                        0.96,
                        true,
                    );
                }
            }
        }
    }
    if let Some(hov) = o.overlays.hovered_site {
        if Some(hov) != o.overlays.selected_site && hov < o.structure.atoms.len() {
            for atom in &o.scene.atoms {
                if atom.site < 0 || atom.site as usize != hov {
                    continue;
                }
                let r_world = atom_radius_world(o.view, atom.z, o.view.style);
                if r_world <= 0.0 {
                    continue;
                }
                if let Some(p) = proj(atom.pos) {
                    let r = (r_world * p.scale).max(1.0);
                    draw_ring(
                        o.canvas,
                        p.x,
                        p.y,
                        r + 2.6 * s,
                        1.4 * s,
                        o.pal.hover,
                        0.92,
                        false,
                    );
                }
            }
        }
    }
}

fn draw_overlay_measurements(o: &mut OverlayCtx) {
    if !o.view.show_measurements {
        return;
    }
    let s = o.s;
    let pal = *o.pal;
    let projected: Vec<Option<Projected>> = o
        .overlays
        .measurement_points
        .iter()
        .map(|p| o.frame.project(Vec3::new(p[0], p[1], p[2])))
        .collect();
    if projected.len() == 2 || projected.len() == 3 {
        for w in projected.windows(2) {
            if let (Some(a), Some(b)) = (w[0], w[1]) {
                raster_line(
                    o.canvas,
                    a.x,
                    a.y,
                    a.depth,
                    b.x,
                    b.y,
                    b.depth,
                    3.6 * s,
                    [0.0, 0.0, 0.0],
                    0.34,
                    false,
                );
                raster_line(
                    o.canvas,
                    a.x,
                    a.y,
                    a.depth,
                    b.x,
                    b.y,
                    b.depth,
                    1.9 * s,
                    pal.measure,
                    0.94,
                    false,
                );
            }
        }
    }
    if o.overlays.show_measurement_points {
        for p in projected.iter().flatten() {
            fill_circle(o.canvas, p.x, p.y, 5.4 * s, [0.03, 0.04, 0.05], 0.72);
            fill_circle(o.canvas, p.x, p.y, 3.7 * s, pal.measure, 0.98);
            fill_circle(o.canvas, p.x, p.y, 1.4 * s, [1.0, 1.0, 1.0], 0.95);
        }
    }
    let font_px = 12.0 * s;
    let pad_x = 7.0 * s;
    let pad_y = 4.0 * s;
    for (anchor, text) in &o.overlays.measurement_labels {
        if text.is_empty() {
            continue;
        }
        let Some(a) = o.frame.project(Vec3::new(anchor[0], anchor[1], anchor[2])) else {
            continue;
        };
        let sz = text_size(text, font_px);
        let w = sz[0] + pad_x * 2.0;
        let h = sz[1] + pad_y * 2.0;
        let mut x = a.x - w * 0.5;
        let mut y = a.y - h - 12.0 * s;
        let min_x = 4.0 * s;
        let max_x = (o.canvas.w as f32 - w - 4.0 * s).max(min_x);
        x = x.clamp(min_x, max_x);
        let min_y = 4.0 * s;
        let max_y = (o.canvas.h as f32 - h - 4.0 * s).max(min_y);
        y = y.clamp(min_y, max_y);
        fill_round_panel(
            o.canvas,
            x,
            y,
            x + w,
            y + h,
            6.0 * s,
            pal.pill_bg,
            [pal.measure[0], pal.measure[1], pal.measure[2], 0.62],
        );
        // Leader from the pill towards the anchor.
        let leader_x = a.x.clamp(x + 8.0 * s, x + w - 8.0 * s);
        raster_line(
            o.canvas,
            leader_x,
            y + h,
            a.depth,
            a.x,
            a.y,
            a.depth,
            1.0 * s,
            pal.measure,
            0.55,
            false,
        );
        draw_text(
            o.canvas,
            o.atlas,
            text,
            x + pad_x,
            y + pad_y,
            font_px,
            pal.text,
            1.0,
            0.0,
            0.0,
        );
    }
}

fn draw_overlay_axes(o: &mut OverlayCtx) {
    if !o.view.show_axes {
        return;
    }
    let s = o.s;
    let pal = *o.pal;
    let radius = ((o.out_h * 0.055).clamp(22.0, 40.0)) * s;
    let margin = 16.0 * s;
    let cx = margin + radius + 6.0 * s;
    let cy = o.canvas.h as f32 - margin - radius - 4.0 * s;
    let outer_r = radius + 8.0 * s;
    fill_circle(o.canvas, cx, cy, outer_r, pal.legend_border_rgb(), 0.82);
    fill_circle(
        o.canvas,
        cx,
        cy,
        outer_r - 1.0 * s,
        pal.legend_bg_rgb(),
        0.62,
    );
    let axes = axis_directions(o.structure);
    let mut order: Vec<(usize, f32)> = axes
        .iter()
        .enumerate()
        .map(|(i, (dir, _))| (i, o.frame.direction_basis(*dir).z))
        .collect();
    order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let label_px = 10.5 * s;
    for (i, bz) in order {
        let (dir, label) = axes[i];
        let b = o.frame.direction_basis(dir);
        let vx = b.x;
        let vy = -b.y;
        let len = (vx * vx + vy * vy).sqrt();
        if len < 0.06 {
            continue;
        }
        let alpha = if bz > 0.15 { 0.58 } else { 1.0 };
        let color = pal.axis[i % 3];
        let tip_x = cx + vx * (radius * 0.92);
        let tip_y = cy + vy * (radius * 0.92);
        raster_line(
            o.canvas,
            cx,
            cy,
            0.0,
            tip_x,
            tip_y,
            0.0,
            2.4 * s,
            color,
            alpha,
            false,
        );
        fill_circle(o.canvas, tip_x, tip_y, 2.6 * s, color, alpha);
        let lx = cx + vx * (radius * 0.92 + 11.0 * s);
        let ly = cy + vy * (radius * 0.92 + 11.0 * s);
        draw_text(
            o.canvas,
            o.atlas,
            label,
            lx,
            ly,
            label_px,
            pal.text_soft,
            (0.95 * alpha + 0.2).min(1.0),
            0.5,
            0.5,
        );
    }
}

fn draw_overlay_legend(o: &mut OverlayCtx) {
    if !o.view.show_legend || o.out_w < 240.0 || o.out_h < 120.0 {
        return;
    }
    let entries = legend_entries(o.view, o.scene, o.structure);
    if entries.is_empty() {
        return;
    }
    let s = o.s;
    let pal = *o.pal;
    let font_symbol = 12.0 * s;
    let font_small = 11.0 * s;
    struct Row {
        symbol: String,
        name: String,
        count: String,
        color: [f32; 3],
        symbol_w: f32,
        name_w: f32,
        count_w: f32,
    }
    let mut rows: Vec<Row> = Vec::with_capacity(entries.len());
    let mut content_w = 0.0f32;
    for (z, count) in entries {
        let info = get_element(z);
        let symbol = info.symbol.to_string();
        let name = info.name_en.to_string();
        let count_s = count.to_string();
        let symbol_w = text_size(&symbol, font_symbol)[0];
        let name_w = text_size(&name, font_small)[0];
        let count_w = text_size(&count_s, font_small)[0];
        let row_w = (11.0 + symbol_w + 7.0 + name_w + 16.0 + count_w) * s;
        if row_w > content_w {
            content_w = row_w;
        }
        rows.push(Row {
            symbol,
            name,
            count: count_s,
            color: element_rgb(z),
            symbol_w,
            name_w,
            count_w,
        });
    }
    let pad_x = 11.0 * s;
    let pad_y = 8.0 * s;
    let row_h = 21.0 * s;
    let avail_w = o.canvas.w as f32 - 28.0 * s;
    let panel_w = (content_w + pad_x * 2.0)
        .max(150.0 * s)
        .min(avail_w.max(40.0 * s));
    let panel_h = rows.len() as f32 * row_h + pad_y * 2.0;
    let x1 = o.canvas.w as f32 - 14.0 * s;
    let x0 = x1 - panel_w;
    let y0 = 14.0 * s;
    fill_round_panel(
        o.canvas,
        x0,
        y0,
        x1,
        y0 + panel_h,
        9.0 * s,
        pal.legend_bg,
        pal.legend_border,
    );
    for (i, row) in rows.iter().enumerate() {
        let cy = y0 + pad_y + row_h * (i as f32 + 0.5);
        let sx = x0 + pad_x + 5.0 * s;
        fill_circle(o.canvas, sx, cy, 4.6 * s, row.color, 1.0);
        draw_ring(
            o.canvas,
            sx,
            cy,
            4.6 * s,
            0.8 * s,
            [1.0, 1.0, 1.0],
            0.28,
            false,
        );
        draw_text(
            o.canvas,
            o.atlas,
            &row.symbol,
            sx + 11.0 * s,
            cy,
            font_symbol,
            pal.text,
            1.0,
            0.0,
            0.5,
        );
        let name_x = sx + 11.0 * s + row.symbol_w + 7.0 * s;
        if name_x + row.name_w + 14.0 * s + row.count_w <= x1 - pad_x + 0.5 {
            draw_text(
                o.canvas,
                o.atlas,
                &row.name,
                name_x,
                cy,
                font_small,
                pal.text_soft,
                0.92,
                0.0,
                0.5,
            );
        }
        draw_text(
            o.canvas,
            o.atlas,
            &row.count,
            x1 - pad_x,
            cy,
            font_small,
            pal.text_soft,
            0.95,
            1.0,
            0.5,
        );
    }
}

fn draw_overlay_atom_labels(o: &mut OverlayCtx) {
    if !o.view.show_labels || o.scene.atoms.is_empty() {
        return;
    }
    let s = o.s;
    let pal = *o.pal;
    let mut labels: Vec<(f32, f32, f32, String, f32)> = Vec::new(); // depth, x, y, symbol, size_internal
    for atom in &o.scene.atoms {
        let r_world = atom_radius_world(o.view, atom.z, o.view.style);
        if r_world <= 0.0 {
            continue;
        }
        let Some(p) = o.frame.project(atom.pos) else {
            continue;
        };
        let r = r_world * p.scale;
        if r < 0.9 * s {
            continue;
        }
        if p.x < -10.0 * s
            || p.y < -10.0 * s
            || p.x > o.canvas.w as f32 + 10.0 * s
            || p.y > o.canvas.h as f32 + 10.0 * s
        {
            continue;
        }
        let size_logical = atom_label_size(r / s);
        labels.push((
            p.depth,
            p.x,
            p.y,
            get_element(atom.z).symbol.to_string(),
            size_logical * s,
        ));
    }
    // Nearest labels win the count cap, drawn last (on top).
    labels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let max_labels = o.view.label_max_count.max(1);
    labels.truncate(max_labels);
    let mut draw_order = labels;
    draw_order.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, x, y, symbol, size) in draw_order {
        let sz = text_size(&symbol, size);
        let w = sz[0] + 6.0 * s;
        let h = sz[1] + 2.0 * s;
        fill_round_rect(
            o.canvas,
            x - w * 0.5,
            y - h * 0.5,
            x + w * 0.5,
            y + h * 0.5,
            4.0 * s,
            pal.pill_bg,
        );
        draw_text(
            o.canvas, o.atlas, &symbol, x, y, size, pal.text, 1.0, 0.5, 0.5,
        );
    }
}

fn draw_overlay_empty_hint(o: &mut OverlayCtx) {
    if !o.scene.atoms.is_empty() {
        return;
    }
    let s = o.s;
    let pal = *o.pal;
    let cx = o.canvas.w as f32 * 0.5;
    let cy = o.canvas.h as f32 * 0.5 - 10.0 * s;
    draw_text(
        o.canvas,
        o.atlas,
        "No structure loaded",
        cx,
        cy,
        18.0 * s,
        pal.text,
        0.82,
        0.5,
        0.5,
    );
    draw_text(
        o.canvas,
        o.atlas,
        "Open a structure file or pick one from the Library",
        cx,
        cy + 24.0 * s,
        12.0 * s,
        pal.text_soft,
        0.78,
        0.5,
        0.5,
    );
}

impl BgPalette {
    fn legend_border_rgb(&self) -> [f32; 3] {
        [
            self.legend_border[0],
            self.legend_border[1],
            self.legend_border[2],
        ]
    }
    fn legend_bg_rgb(&self) -> [f32; 3] {
        [self.legend_bg[0], self.legend_bg[1], self.legend_bg[2]]
    }
}

// ------------------------------------------------------------------ main render

/// Render the scene into an RGBA image of exactly `size` pixels.
///
/// Deterministic: the same inputs always produce the same bytes. When
/// `view.transparent_background` is set the backdrop is left transparent;
/// `view.supersample == 2` renders at 2× and box-filters down.
pub fn render_rgba(
    scene: &SceneModel,
    structure: &Structure,
    view: &ViewState,
    overlays: &ViewOverlays,
    size: [u32; 2],
) -> RgbaImage {
    let ss = view.supersample.clamp(1, 2);
    let (out_w, out_h) = clamp_output_size(size, ss);
    let iw = out_w * ss;
    let ih = out_h * ss;
    let s = ss as f32;

    let mut view2 = view.clone();
    view2.sync_camera();
    let mut camera = view2.camera.clone();
    camera.set_viewport(iw as f32, ih as f32);
    let frame = camera.frame(iw as f32, ih as f32);
    let pal = palette(view2.background);
    let transparent = view2.transparent_background;

    let mut canvas = Canvas::new(iw, ih);
    if !transparent {
        fill_background(&mut canvas, &pal);
    }
    let ctx = shade_ctx(&frame, &pal, &view2, scene, transparent);

    // Opaque geometry. Bonds are drawn before atoms (as before the optimization
    // round) so anti-aliased atom rims blend over bond pixels exactly like the
    // reference look; both passes are depth-sorted near-to-far internally so
    // occluded pixels are rejected before shading.
    draw_bonds(&mut canvas, &frame, &view2, structure, scene, &ctx);
    draw_atoms(&mut canvas, &frame, &view2, scene, &ctx);
    // Translucent polyhedra / lattice plane, depth sorted.
    draw_translucent(&mut canvas, &frame, &view2, scene, overlays, &ctx);
    // Cell wireframe as a readable overlay (above atoms and bonds).
    draw_cell_overlay(&mut canvas, &frame, &view2, structure, scene, &pal);
    // Polyhedra / lattice-plane edges stay crisp on top of the cell overlay.
    draw_poly_and_plane_edges(&mut canvas, &frame, &view2, scene, overlays);
    draw_topology(&mut canvas, &frame, overlays);

    if view2.show_vignette && !transparent {
        apply_vignette(&mut canvas, &pal);
    }

    // ---- overlays (text prepared before the atlas snapshot) ----
    let mut warm = WarmList::new();
    let axes_labels = ["a", "b", "c", "x", "y", "z"];
    for l in axes_labels {
        warm.add(l, 10.5 * s);
    }
    if view2.show_legend {
        for (z, count) in legend_entries(&view2, scene, structure) {
            let info = get_element(z);
            warm.add(info.symbol, 12.0 * s);
            warm.add(info.name_en, 11.0 * s);
            warm.add(&count.to_string(), 11.0 * s);
        }
    }
    if view2.show_measurements {
        for (_, text) in &overlays.measurement_labels {
            warm.add(text, 12.0 * s);
        }
    }
    if view2.show_labels {
        for atom in &scene.atoms {
            let r_world = atom_radius_world(&view2, atom.z, view2.style);
            if r_world <= 0.0 {
                continue;
            }
            let Some(p) = frame.project(atom.pos) else {
                continue;
            };
            let r = r_world * p.scale;
            if r < 0.9 * s {
                continue;
            }
            let size_logical = atom_label_size(r / s);
            warm.add(get_element(atom.z).symbol, size_logical * s);
        }
    }
    if scene.atoms.is_empty() {
        warm.add("No structure loaded", 18.0 * s);
        warm.add(
            "Open a structure file or pick one from the Library",
            12.0 * s,
        );
    }
    let atlas = warm.warm_and_snapshot();

    {
        let mut o = OverlayCtx {
            canvas: &mut canvas,
            atlas: &atlas,
            frame: &frame,
            view: &view2,
            scene,
            structure,
            overlays,
            pal: &pal,
            s,
            out_w: out_w as f32,
            out_h: out_h as f32,
        };
        draw_overlay_rings(&mut o);
        draw_overlay_measurements(&mut o);
        draw_overlay_atom_labels(&mut o);
        draw_overlay_axes(&mut o);
        draw_overlay_legend(&mut o);
        draw_overlay_empty_hint(&mut o);
    }

    downsample(&canvas, out_w, out_h, ss)
}

#[inline]
fn to_u8(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Convert the f32 canvas into 8-bit RGBA. The 1× path is a direct
/// straight-alpha conversion; the 2× path box-filters in premultiplied space
/// (4 samples per output pixel) and writes straight RGBA.
fn downsample(canvas: &Canvas, out_w: u32, out_h: u32, ss: u32) -> RgbaImage {
    let mut img = RgbaImage::new(out_w, out_h);
    let out = img.as_mut();
    let ow = out_w as usize;
    let cw = canvas.w as usize;
    let src = &canvas.rgba;
    if ss == 1 {
        for y in 0..out_h as usize {
            let src_row = y * cw;
            let dst_row = y * ow;
            for x in 0..ow {
                let o = (src_row + x) * 4;
                let d = (dst_row + x) * 4;
                let a = src[o + 3];
                if a >= 0.9995 {
                    out[d] = to_u8(src[o]);
                    out[d + 1] = to_u8(src[o + 1]);
                    out[d + 2] = to_u8(src[o + 2]);
                    out[d + 3] = 255;
                } else if a <= 0.0005 {
                    out[d] = 0;
                    out[d + 1] = 0;
                    out[d + 2] = 0;
                    out[d + 3] = 0;
                } else {
                    out[d] = to_u8(src[o]);
                    out[d + 1] = to_u8(src[o + 1]);
                    out[d + 2] = to_u8(src[o + 2]);
                    out[d + 3] = to_u8(a);
                }
            }
        }
        return img;
    }
    for y in 0..out_h as usize {
        let r0 = (2 * y) * cw;
        let r1 = r0 + cw;
        let dst_row = y * ow;
        for x in 0..ow {
            let i00 = (r0 + 2 * x) * 4;
            let i10 = i00 + 4;
            let i01 = (r1 + 2 * x) * 4;
            let i11 = i01 + 4;
            let a00 = src[i00 + 3];
            let a10 = src[i10 + 3];
            let a01 = src[i01 + 3];
            let a11 = src[i11 + 3];
            let pa = a00 + a10 + a01 + a11;
            let d = (dst_row + x) * 4;
            if pa > 1e-6 {
                let inv = 1.0 / pa;
                let r = (src[i00] * a00 + src[i10] * a10 + src[i01] * a01 + src[i11] * a11) * inv;
                let g = (src[i00 + 1] * a00
                    + src[i10 + 1] * a10
                    + src[i01 + 1] * a01
                    + src[i11 + 1] * a11)
                    * inv;
                let b = (src[i00 + 2] * a00
                    + src[i10 + 2] * a10
                    + src[i01 + 2] * a01
                    + src[i11 + 2] * a11)
                    * inv;
                out[d] = to_u8(r);
                out[d + 1] = to_u8(g);
                out[d + 2] = to_u8(b);
                out[d + 3] = to_u8(pa * 0.25);
            } else {
                out[d] = 0;
                out[d + 1] = 0;
                out[d + 2] = 0;
                out[d + 3] = 0;
            }
        }
    }
    img
}

/// Deterministic PNG export.
///
/// The frame is rendered and PNG-encoded in memory first, then written through
/// [`crate::export::write_bytes_atomic`]: a unique same-directory temp file is
/// written, flushed and `fsync`ed, then renamed over `path`. An existing
/// screenshot is therefore never truncated on failure, and no temp file is
/// left behind. Missing parent directories are created by the atomic writer.
pub fn save_png(
    path: &Path,
    scene: &SceneModel,
    structure: &Structure,
    view: &ViewState,
    overlays: &ViewOverlays,
    size: [u32; 2],
) -> Result<(), String> {
    if size[0] == 0 || size[1] == 0 {
        return Err("image size must be at least 1x1".into());
    }
    if size[0] > MAX_DIMENSION || size[1] > MAX_DIMENSION {
        return Err(format!(
            "image size {}x{} exceeds the {} pixel limit",
            size[0], size[1], MAX_DIMENSION
        ));
    }
    let ss = view.supersample.clamp(1, 2) as u64;
    if (size[0] as u64) * (size[1] as u64) * ss * ss > MAX_INTERNAL_PIXELS {
        return Err(format!(
            "image size {}x{} at {}x supersampling exceeds the {} output pixel budget",
            size[0],
            size[1],
            view.supersample.clamp(1, 2),
            MAX_INTERNAL_PIXELS / (ss * ss)
        ));
    }
    let img = render_rgba(scene, structure, view, overlays, size);
    // Lossless PNG, but with the fast deflate path: encoding drops from
    // ~60-100 ms to ~5-10 ms per 1600x1000 frame for ~15% larger files, and
    // the decoded pixels are identical. `Adaptive` rows give the best size
    // among the fast compression settings. Encoding goes to memory so the
    // destination file is touched only by the atomic writer.
    let mut png: Vec<u8> = Vec::with_capacity(256 * 1024);
    {
        let encoder = image::codecs::png::PngEncoder::new_with_quality(
            &mut png,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        );
        use image::ImageEncoder;
        encoder
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("cannot encode PNG {}: {e}", path.display()))?;
    }
    crate::export::write_bytes_atomic(path, &png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crystal_core::cell::Cell;
    use crystal_core::math::{DVec3, IVec3};
    use crystal_core::scene::{SceneAtom, SceneBond, ScenePolyhedron, SceneStats};
    use crystal_core::structure::{Atom, AtomSite};

    fn tiny_structure() -> Structure {
        let mut s = Structure::default();
        let mut cell = Cell::default();
        cell.set_orthogonal(4.0, 4.0, 4.0);
        s.cell = cell;
        s.periodic = true;
        for (i, (z, frac)) in [(11, [0.0, 0.0, 0.0]), (17, [0.25, 0.0, 0.0])]
            .into_iter()
            .enumerate()
        {
            let site = AtomSite {
                element: crystal_core::elements::element_symbol(z).to_string(),
                z,
                frac: DVec3::from_array(frac),
                cart: cell.to_cart(DVec3::from_array(frac)),
                occupancy: 1.0,
                ..Default::default()
            };
            let atom = Atom {
                frac: site.frac,
                cart: site.cart,
                z,
                site: i,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            };
            s.sites.push(site);
            s.atoms.push(atom);
        }
        s.element_order = vec![11, 17];
        s
    }

    fn tiny_scene() -> SceneModel {
        let s = tiny_structure();
        let mut scene = SceneModel::default();
        for (i, atom) in s.atoms.iter().enumerate() {
            scene.atoms.push(SceneAtom {
                pos: atom.cart.as_f32(),
                z: atom.z,
                site: i as i32,
                cell: IVec3::ZERO,
                flags: 0,
                occupancy: 1.0,
                ao: 0.9,
            });
        }
        let a = scene.atoms[0].pos;
        let b = scene.atoms[1].pos;
        scene.bonds.push(SceneBond {
            a,
            b,
            atom_a: 0,
            atom_b: 1,
            za: 11,
            zb: 17,
            length: (b - a).length(),
            order: 1,
            flags: 0,
            ..Default::default()
        });
        scene.polyhedra.push(ScenePolyhedron {
            center_atom: 0,
            center_z: 11,
            center: a,
            ligand_atoms: vec![1, 1, 1, 1],
            vertices: vec![
                a + Vec3::new(1.2, 0.0, 0.0),
                a + Vec3::new(0.0, 1.2, 0.0),
                a + Vec3::new(0.0, 0.0, 1.2),
                a + Vec3::new(-1.2, -1.2, -1.2),
            ],
            faces: vec![0, 1, 2, 0, 1, 3, 0, 2, 3, 1, 2, 3],
            edges: vec![0, 1, 0, 2, 0, 3, 1, 2, 1, 3, 2, 3],
        });
        scene.center = Vec3::new(2.0, 2.0, 2.0);
        scene.radius = 4.0;
        scene.stats = SceneStats {
            atoms: 2,
            bonds: 1,
            polyhedra: 1,
            supercell_x: 1,
            supercell_y: 1,
            supercell_z: 1,
            ..Default::default()
        };
        scene
    }

    fn view_for(scene: &SceneModel) -> ViewState {
        let mut v = ViewState::default();
        v.camera.set_viewport(320.0, 200.0);
        v.fit_to_scene(scene);
        v
    }

    #[test]
    fn empty_scene_renders_and_is_deterministic() {
        let s = Structure::default();
        let scene = SceneModel::default();
        let mut view = ViewState::default();
        view.fit_to_scene(&scene);
        let overlays = ViewOverlays::default();
        let a = render_rgba(&scene, &s, &view, &overlays, [96, 64]);
        let b = render_rgba(&scene, &s, &view, &overlays, [96, 64]);
        assert_eq!(a.dimensions(), (96, 64));
        assert_eq!(
            a.as_raw(),
            b.as_raw(),
            "software output must be deterministic"
        );
        // Background is opaque and not flat black for Obsidian.
        let px = a.get_pixel(48, 32);
        assert_eq!(px[3], 255);
        assert!(px[0] > 0 || px[1] > 0 || px[2] > 0);
    }

    #[test]
    fn degenerate_sizes_are_clamped() {
        let s = Structure::default();
        let scene = SceneModel::default();
        let view = ViewState::default();
        let overlays = ViewOverlays::default();
        let img = render_rgba(&scene, &s, &view, &overlays, [0, 0]);
        assert_eq!(img.dimensions(), (1, 1));
    }

    #[test]
    fn transparent_background_keeps_corners_clear() {
        let scene = tiny_scene();
        let s = tiny_structure();
        let mut view = view_for(&scene);
        view.transparent_background = true;
        let overlays = ViewOverlays::default();
        let img = render_rgba(&scene, &s, &view, &overlays, [320, 200]);
        let corner = img.get_pixel(0, 0);
        assert_eq!(corner[3], 0, "corner must stay transparent");
        let frame = view.camera.frame(320.0, 200.0);
        let p = frame.project(scene.atoms[0].pos).unwrap();
        let atom_px = img.get_pixel(p.x.round() as u32, p.y.round() as u32);
        assert_eq!(atom_px[3], 255, "atom centres are opaque");
    }

    #[test]
    fn supersampling_is_deterministic_and_matches_size() {
        let scene = tiny_scene();
        let s = tiny_structure();
        let mut view = view_for(&scene);
        view.supersample = 2;
        let overlays = ViewOverlays::default();
        let a = render_rgba(&scene, &s, &view, &overlays, [160, 100]);
        let b = render_rgba(&scene, &s, &view, &overlays, [160, 100]);
        assert_eq!(a.dimensions(), (160, 100));
        assert_eq!(a.as_raw(), b.as_raw());
        view.supersample = 9;
        let c = render_rgba(&scene, &s, &view, &overlays, [64, 48]);
        assert_eq!(c.dimensions(), (64, 48));
    }

    #[test]
    fn overlays_and_labels_render_without_panicking() {
        let scene = tiny_scene();
        let s = tiny_structure();
        let mut view = view_for(&scene);
        view.show_labels = true;
        view.show_legend = true;
        view.show_axes = true;
        view.gem_mode = true;
        view.show_measurements = true;
        let mut overlays = ViewOverlays::default();
        overlays.selected_site = Some(0);
        overlays.hovered_site = Some(1);
        overlays.measurement_points = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        overlays
            .measurement_labels
            .push(([0.5, 0.0, 0.0], "1.000 Å".to_string()));
        overlays
            .topology_lines
            .push(([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [255, 200, 80]));
        overlays.show_measurement_points = true;
        overlays.lattice_plane = Some(crystal_core::LatticePlaneMesh {
            polygon: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 2.0),
                Vec3::new(0.0, 0.0, 2.0),
            ],
            normal: Vec3::new(0.0, 1.0, 0.0),
            d_spacing: 4.0,
            color: crystal_core::math::Color::new(0.24, 0.72, 0.86, 0.34),
        });
        for preset in crate::viewport::ALL_BACKGROUNDS {
            view.background = preset;
            for style in crate::viewport::ALL_STYLES {
                view.style = style;
                let img = render_rgba(&scene, &s, &view, &overlays, [240, 160]);
                assert_eq!(img.dimensions(), (240, 160));
            }
        }
    }

    #[test]
    fn oversized_requests_are_bounded() {
        // Below the budget: untouched.
        assert_eq!(clamp_output_size([1600, 1000], 2), (1600, 1000));
        assert_eq!(clamp_output_size([1600, 1000], 1), (1600, 1000));
        // Above the budget: scaled down, aspect preserved, always >= 1 px.
        let (w, h) = clamp_output_size([8192, 8192], 2);
        assert!(
            (w as u64) * (h as u64) * 4 <= MAX_INTERNAL_PIXELS,
            "budget exceeded: {w}x{h}"
        );
        assert!(w >= 1 && h >= 1 && w <= 8192 && h <= 8192);
        assert!((w as i64 - h as i64).abs() <= 1);
        let (w, h) = clamp_output_size([8192, 100], 1);
        assert!((w as u64) * (h as u64) <= MAX_INTERNAL_PIXELS);
        assert!(w >= 1 && h >= 1);
        assert_eq!(clamp_output_size([0, 0], 2), (1, 1));
        // save_png refuses over-budget requests before allocating anything.
        let scene = tiny_scene();
        let s = tiny_structure();
        let mut view = view_for(&scene);
        view.supersample = 2;
        let overlays = ViewOverlays::default();
        let path = std::env::temp_dir()
            .join("crystal-mini-viewport-test")
            .join("too-big.png");
        let _ = std::fs::remove_file(&path);
        assert!(save_png(&path, &scene, &s, &view, &overlays, [8192, 8192]).is_err());
        assert!(!path.exists(), "rejected export must not create a file");
    }

    #[test]
    fn png_roundtrip_is_valid() {
        let scene = tiny_scene();
        let s = tiny_structure();
        let view = view_for(&scene);
        let overlays = ViewOverlays::default();
        let dir = std::env::temp_dir().join("crystal-mini-viewport-test");
        let path = dir.join("render-test.png");
        save_png(&path, &scene, &s, &view, &overlays, [96, 64]).unwrap();
        let img = image::open(&path).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (96, 64));
        // Second export must be byte-identical.
        let bytes1 = std::fs::read(&path).unwrap();
        save_png(&path, &scene, &s, &view, &overlays, [96, 64]).unwrap();
        let bytes2 = std::fs::read(&path).unwrap();
        assert_eq!(bytes1, bytes2, "PNG export must be deterministic");
        let _ = std::fs::remove_file(&path);
        assert!(save_png(&path, &scene, &s, &view, &overlays, [0, 10]).is_err());
    }
}
