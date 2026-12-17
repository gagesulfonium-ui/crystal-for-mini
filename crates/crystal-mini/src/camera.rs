//! Orbit / turntable camera shared by the interactive viewport and the software renderer.
//!
//! World space is right-handed with **+Y up**; the unit-cell `c` axis is roughly
//! vertical (see `crystal_core::cell`). Angles are radians unless a field name
//! ends in `_deg`.

use crystal_core::math::Vec3;

pub const DEFAULT_YAW: f32 = 0.62;
pub const DEFAULT_PITCH: f32 = 0.38;
pub const DEFAULT_FOV_DEG: f32 = 36.0;
pub const MIN_FOV_DEG: f32 = 20.0;
pub const MAX_FOV_DEG: f32 = 80.0;
/// Just under 90 degrees so the turntable never hits the pole singularity.
pub const MAX_PITCH: f32 = 1.5533;
pub const DEFAULT_ROTATE_SPEED: f32 = 18.0;
pub const MIN_DISTANCE: f32 = 0.12;
pub const MAX_DISTANCE: f32 = 6000.0;
const ORBIT_SENSITIVITY: f32 = 0.0072;

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn finite3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    [
        finite_or(v[0], fallback[0]),
        finite_or(v[1], fallback[1]),
        finite_or(v[2], fallback[2]),
    ]
}

/// Wrap an angle into `(-PI, PI]`.
#[inline]
pub fn wrap_angle(mut a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    if !a.is_finite() {
        return 0.0;
    }
    a %= TAU;
    if a > PI {
        a -= TAU;
    } else if a <= -PI {
        a += TAU;
    }
    a
}

/// Turntable orbit camera. All fields are public so the UI can drive toolbar
/// controls and keyboard shortcuts directly.
#[derive(Clone, Debug)]
pub struct OrbitCamera {
    /// Azimuth in radians. `0` looks from `+b` towards the origin, `PI/2` from `+a`.
    pub yaw: f32,
    /// Elevation in radians, clamped to `[-MAX_PITCH, MAX_PITCH]`.
    pub pitch: f32,
    /// Distance from the orbit target to the eye.
    pub distance: f32,
    /// World-space orbit target (Å).
    pub target: [f32; 3],
    /// Vertical field of view in degrees, clamped to `[20, 80]`.
    pub fov_deg: f32,
    /// Orthographic projection when true (zoom still uses `distance`).
    pub orthographic: bool,
    /// Spin the view automatically while the viewport is visible.
    pub auto_rotate: bool,
    /// Auto-rotation speed in degrees per second.
    pub rotate_speed: f32,
    /// Centre of the last fitted scene (used by `reset`).
    pub scene_center: [f32; 3],
    /// Bounding radius of the last fitted scene (used by `reset`).
    pub scene_radius: f32,
    /// Aspect ratio (width / height) used when fitting.
    pub viewport_aspect: f32,
    /// Viewport height in pixels (used for pan and fit).
    pub viewport_height: f32,
    pub min_distance: f32,
    pub max_distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl OrbitCamera {
    pub fn new() -> Self {
        Self {
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            distance: 18.0,
            target: [0.0; 3],
            fov_deg: DEFAULT_FOV_DEG,
            orthographic: false,
            auto_rotate: false,
            rotate_speed: DEFAULT_ROTATE_SPEED,
            scene_center: [0.0; 3],
            scene_radius: 8.0,
            viewport_aspect: 1.6,
            viewport_height: 900.0,
            min_distance: MIN_DISTANCE,
            max_distance: MAX_DISTANCE,
        }
    }

    /// Frame a bounding sphere: centres on `center` and pulls back until the
    /// sphere fits the viewport for the current aspect ratio and field of view.
    pub fn fit(&mut self, center: [f32; 3], radius: f32) {
        let c = finite3(center, [0.0; 3]);
        let r = if radius.is_finite() {
            radius.max(0.5)
        } else {
            8.0
        };
        self.scene_center = c;
        self.scene_radius = r;
        self.target = c;
        self.distance = self.fit_distance(r);
    }

    /// Restore the default orientation and re-fit the scene last passed to `fit`.
    pub fn reset(&mut self) {
        self.yaw = DEFAULT_YAW;
        self.pitch = DEFAULT_PITCH;
        self.target = self.scene_center;
        self.distance = self.fit_distance(self.scene_radius);
    }

    /// Orbit by a pointer delta in pixels (drag right spins the scene right).
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        let dx = finite_or(dx, 0.0);
        let dy = finite_or(dy, 0.0);
        self.yaw = wrap_angle(self.yaw - dx * ORBIT_SENSITIVITY);
        self.pitch = (self.pitch + dy * ORBIT_SENSITIVITY).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Pan the target in the screen plane by a pointer delta in pixels.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let dx = finite_or(dx, 0.0);
        let dy = finite_or(dy, 0.0);
        let (right, up, _forward) = self.basis();
        let world_per_pixel = self.world_per_pixel();
        let mut t = Vec3::from_array(finite3(self.target, [0.0; 3]));
        t = t - right * (dx * world_per_pixel);
        t = t + up * (dy * world_per_pixel);
        self.target = t.to_array();
    }

    /// Multiply the zoom by `factor` (`> 1` moves closer, `< 1` moves away).
    pub fn zoom(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let lo = finite_or(self.min_distance, MIN_DISTANCE).max(0.02);
        let hi = finite_or(self.max_distance, MAX_DISTANCE).max(lo + 1.0);
        self.distance = (self.distance / factor).clamp(lo, hi);
    }

    /// Rotate by explicit angles in degrees (keyboard / programmatic control).
    ///
    /// Part of the viewport contract; kept available for arrow-key bindings.
    #[allow(dead_code)]
    pub fn rotate_step(&mut self, yaw_deg: f32, pitch_deg: f32) {
        let dy = finite_or(yaw_deg, 0.0).to_radians();
        let dp = finite_or(pitch_deg, 0.0).to_radians();
        self.yaw = wrap_angle(self.yaw + dy);
        self.pitch = (self.pitch + dp).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Snap to a standard crystallographic view.
    ///
    /// `0` isometric, `1..=6` = `+a, -a, +b, -b, +c, -c`. Orientation only; the
    /// target and zoom distance are preserved.
    pub fn set_view_axis(&mut self, axis: usize) {
        let (yaw, pitch) = match axis {
            0 => (DEFAULT_YAW, DEFAULT_PITCH),
            1 => (std::f32::consts::FRAC_PI_2, 0.0), // +a = +X
            2 => (-std::f32::consts::FRAC_PI_2, 0.0), // -a = -X
            3 => (std::f32::consts::PI, 0.0),        // +b = -Z
            4 => (0.0, 0.0),                         // -b = +Z
            5 => (0.0, MAX_PITCH),                   // +c = +Y
            6 => (0.0, -MAX_PITCH),                  // -c = -Y
            _ => return,
        };
        self.yaw = yaw;
        self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Advance automatic rotation by `dt` seconds.
    pub fn tick_auto_rotate(&mut self, dt: f32) {
        if !self.auto_rotate || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.25);
        let speed = finite_or(self.rotate_speed, DEFAULT_ROTATE_SPEED);
        self.yaw = wrap_angle(self.yaw + speed.to_radians() * dt);
    }

    /// Set the vertical field of view in degrees (clamped to 20..=80).
    pub fn set_fov(&mut self, fov_deg: f32) {
        self.fov_deg = finite_or(fov_deg, DEFAULT_FOV_DEG).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
    }

    /// Record the current viewport so `fit`, `pan` and the projection use it.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        let w = finite_or(width, 1.0).max(1.0);
        let h = finite_or(height, 1.0).max(1.0);
        self.viewport_aspect = (w / h).clamp(0.05, 40.0);
        self.viewport_height = h;
    }

    /// Direction from the target towards the eye (unit length).
    pub fn orbit_direction(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, cy * cp).normalized()
    }

    /// World-space eye position.
    pub fn eye(&self) -> Vec3 {
        Vec3::from_array(self.target) + self.orbit_direction() * self.distance
    }

    /// Orthonormal camera basis `(right, up, forward)`; `forward` points from
    /// the eye towards the target.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let forward = -self.orbit_direction();
        let mut right = forward.cross(Vec3::new(0.0, 1.0, 0.0));
        if right.length_sq() < 1e-8 {
            right = Vec3::new(1.0, 0.0, 0.0);
        }
        let right = right.normalized();
        let up = right.cross(forward).normalized();
        (right, up, forward)
    }

    /// World units covered by one pixel at the target distance.
    pub fn world_per_pixel(&self) -> f32 {
        let h = finite_or(self.viewport_height, 900.0).max(1.0);
        let fov = finite_or(self.fov_deg, DEFAULT_FOV_DEG).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        2.0 * self.distance * (0.5 * fov.to_radians()).tan() / h
    }

    /// Camera distance at which a sphere of `radius` fills the viewport (with a
    /// small margin) for the current field of view and aspect ratio.
    pub fn fit_distance(&self, radius: f32) -> f32 {
        let safe_radius = if radius.is_finite() {
            radius.max(0.35)
        } else {
            8.0
        };
        let aspect = finite_or(self.viewport_aspect, 1.6).clamp(0.05, 40.0);
        let fov = finite_or(self.fov_deg, DEFAULT_FOV_DEG).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        let half_v = 0.5 * fov.to_radians();
        let half_h = (half_v.tan() * aspect).atan();
        let half_angle = half_v.min(half_h).max(0.02);
        // 1.12 leaves a comfortable border around the fitted sphere (the scene
        // radius already includes atom display radii and the cell wireframe
        // when fitted through `ViewState::fit_to_scene_and_structure`).
        let distance = safe_radius / half_angle.sin() * 1.12;
        let lo = finite_or(self.min_distance, MIN_DISTANCE).max(0.02);
        let hi = finite_or(self.max_distance, MAX_DISTANCE).max(lo + 1.0);
        distance.clamp(lo, hi)
    }

    /// Build the projection frame for a viewport of `width` × `height` pixels.
    pub fn frame(&self, width: f32, height: f32) -> CameraFrame {
        CameraFrame::new(self, width, height)
    }
}

/// Screen-space projection result for one world point.
#[derive(Clone, Copy, Debug, Default)]
pub struct Projected {
    /// X in pixels from the left edge of the viewport.
    pub x: f32,
    /// Y in pixels from the top edge of the viewport.
    pub y: f32,
    /// View-space depth (distance along the view direction); larger is farther.
    pub depth: f32,
    /// Pixels per world unit at this depth.
    pub scale: f32,
}

/// Immutable per-frame projection state derived from an [`OrbitCamera`].
#[derive(Clone, Copy, Debug)]
pub struct CameraFrame {
    pub width: f32,
    pub height: f32,
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub distance: f32,
    /// Focal length in pixels for the perspective projection.
    pub focal: f32,
    /// Pixels per world unit for the orthographic projection.
    pub ortho_scale: f32,
    pub orthographic: bool,
    /// Near clip distance (view-space depth).
    pub near: f32,
}

impl CameraFrame {
    pub fn new(camera: &OrbitCamera, width: f32, height: f32) -> Self {
        let w = finite_or(width, 1.0).max(1.0);
        let h = finite_or(height, 1.0).max(1.0);
        let fov_deg = finite_or(camera.fov_deg, DEFAULT_FOV_DEG).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        let fov_rad = fov_deg.to_radians();
        let focal = 0.5 * h / (0.5 * fov_rad).tan();
        let distance = finite_or(camera.distance, 18.0).max(0.02);
        let eye = camera.eye();
        let (right, up, forward) = camera.basis();
        Self {
            width: w,
            height: h,
            eye,
            right,
            up,
            forward,
            distance,
            focal,
            ortho_scale: focal / distance,
            orthographic: camera.orthographic,
            near: 0.04,
        }
    }

    #[inline]
    pub fn center(&self) -> (f32, f32) {
        (self.width * 0.5, self.height * 0.5)
    }

    /// Transform a world point into view space `(x right, y up, z depth)`.
    #[inline]
    pub fn view_space(&self, world: Vec3) -> Vec3 {
        let rel = world - self.eye;
        Vec3::new(rel.dot(self.right), rel.dot(self.up), rel.dot(self.forward))
    }

    /// Project a world point to screen pixels. Returns `None` when the point is
    /// behind the near plane or not finite.
    pub fn project(&self, world: Vec3) -> Option<Projected> {
        if !world.x.is_finite() || !world.y.is_finite() || !world.z.is_finite() {
            return None;
        }
        let v = self.view_space(world);
        if !(v.z > self.near) {
            return None;
        }
        let (cx, cy) = self.center();
        if self.orthographic {
            Some(Projected {
                x: cx + v.x * self.ortho_scale,
                y: cy - v.y * self.ortho_scale,
                depth: v.z,
                scale: self.ortho_scale,
            })
        } else {
            let s = self.focal / v.z;
            Some(Projected {
                x: cx + v.x * s,
                y: cy - v.y * s,
                depth: v.z,
                scale: s,
            })
        }
    }

    /// Direction from the scene towards the key light, in world space
    /// (upper-left-front relative to the camera).
    pub fn key_light_world(&self) -> Vec3 {
        (-self.right * 0.45 + self.up * 0.60 - self.forward * 0.66).normalized()
    }

    /// Rotate a world-space direction into the camera basis `(right, up, forward)`.
    #[inline]
    pub fn direction_basis(&self, dir: Vec3) -> Vec3 {
        Vec3::new(dir.dot(self.right), dir.dot(self.up), dir.dot(self.forward))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32, eps: f32) {
        assert!((a - b).abs() <= eps, "expected {a} ~= {b}");
    }

    #[test]
    fn target_projects_to_viewport_center() {
        let mut cam = OrbitCamera::new();
        cam.fit([1.0, 2.0, 3.0], 4.0);
        cam.set_viewport(800.0, 600.0);
        let frame = cam.frame(800.0, 600.0);
        let p = frame.project(Vec3::new(1.0, 2.0, 3.0)).unwrap();
        approx(p.x, 400.0, 0.01);
        approx(p.y, 300.0, 0.01);
        approx(p.depth, cam.distance, 0.01);
    }

    #[test]
    fn fit_frames_a_sphere_inside_the_viewport() {
        for (w, h) in [(1600.0, 1000.0), (600.0, 900.0), (800.0, 800.0)] {
            let mut cam = OrbitCamera::new();
            cam.set_viewport(w, h);
            cam.fit([0.0, 0.0, 0.0], 6.0);
            let frame = cam.frame(w, h);
            let radius = 6.0;
            for i in 0..24 {
                let a = i as f32 * std::f32::consts::TAU / 24.0;
                for &sy in &[-1.0f32, 1.0, 0.0] {
                    // Points on the sphere of radius `radius` in all directions.
                    let ring = radius * (1.0 - sy * sy).max(0.0).sqrt();
                    let p = Vec3::new(a.cos() * ring, sy * radius, a.sin() * ring);
                    let q = frame.project(p).unwrap();
                    assert!(q.x >= -1.0 && q.x <= w + 1.0, "x={} w={w}", q.x);
                    assert!(q.y >= -1.0 && q.y <= h + 1.0, "y={} h={h}", q.y);
                }
            }
        }
    }

    #[test]
    fn axis_views_look_from_the_expected_directions() {
        let mut cam = OrbitCamera::new();
        cam.fit([0.0; 3], 5.0);
        let eye_dir = |c: &OrbitCamera| c.orbit_direction();
        cam.set_view_axis(1);
        assert!(eye_dir(&cam).x > 0.99, "+a view comes from +X");
        cam.set_view_axis(2);
        assert!(eye_dir(&cam).x < -0.99, "-a view comes from -X");
        cam.set_view_axis(3);
        assert!(eye_dir(&cam).z < -0.99, "+b view comes from -Z (b = -Z)");
        cam.set_view_axis(4);
        assert!(eye_dir(&cam).z > 0.99, "-b view comes from +Z");
        cam.set_view_axis(5);
        assert!(eye_dir(&cam).y > 0.99, "+c view comes from +Y");
        cam.set_view_axis(6);
        assert!(eye_dir(&cam).y < -0.99, "-c view comes from -Y");
        cam.set_view_axis(0);
        approx(cam.yaw, DEFAULT_YAW, 1e-6);
        approx(cam.pitch, DEFAULT_PITCH, 1e-6);
        // Unknown axes are ignored.
        let (yaw, pitch) = (cam.yaw, cam.pitch);
        cam.set_view_axis(99);
        approx(cam.yaw, yaw, 1e-6);
        approx(cam.pitch, pitch, 1e-6);
    }

    #[test]
    fn orbit_pan_and_zoom_behave() {
        let mut cam = OrbitCamera::new();
        cam.fit([0.0; 3], 5.0);
        cam.set_viewport(1000.0, 800.0);
        let yaw0 = cam.yaw;
        cam.orbit(100.0, 0.0);
        assert!(cam.yaw < yaw0, "dragging right decreases yaw");
        let pitch0 = cam.pitch;
        cam.orbit(0.0, 10_000.0);
        assert!(cam.pitch <= MAX_PITCH && cam.pitch > pitch0);
        let t0 = cam.target;
        cam.pan(100.0, 0.0);
        assert!(cam.target[0] < t0[0], "pan right moves the target left");
        let t1 = cam.target;
        cam.pan(0.0, 50.0);
        assert!(cam.target[1] > t1[1], "pan down moves the target up");
        let d0 = cam.distance;
        cam.zoom(2.0);
        approx(cam.distance, d0 * 0.5, 1e-4);
        cam.zoom(1e9);
        assert!(cam.distance >= cam.min_distance);
        cam.zoom(1e-9);
        assert!(cam.distance <= cam.max_distance);
        cam.zoom(f32::NAN);
        cam.zoom(-3.0);
        assert!(cam.distance.is_finite() && cam.distance > 0.0);
    }

    #[test]
    fn rotate_step_and_auto_rotation() {
        let mut cam = OrbitCamera::new();
        let yaw0 = cam.yaw;
        cam.rotate_step(10.0, 5.0);
        approx(cam.yaw, wrap_angle(yaw0 + 10.0f32.to_radians()), 1e-5);
        approx(cam.pitch, DEFAULT_PITCH + 5.0f32.to_radians(), 1e-5);
        let yaw1 = cam.yaw;
        cam.tick_auto_rotate(0.5);
        approx(cam.yaw, yaw1, 1e-6); // disabled by default
        cam.auto_rotate = true;
        cam.rotate_speed = 20.0;
        cam.tick_auto_rotate(0.25);
        approx(cam.yaw, wrap_angle(yaw1 + 5.0f32.to_radians()), 1e-5);
        cam.auto_rotate = false;
        let yaw2 = cam.yaw;
        cam.tick_auto_rotate(1.0);
        approx(cam.yaw, yaw2, 1e-6);
    }

    #[test]
    fn fov_and_aspect_are_clamped_and_fit_responds() {
        let mut cam = OrbitCamera::new();
        cam.set_fov(5.0);
        approx(cam.fov_deg, MIN_FOV_DEG, 1e-6);
        cam.set_fov(500.0);
        approx(cam.fov_deg, MAX_FOV_DEG, 1e-6);
        cam.set_fov(60.0);
        let d60 = cam.fit_distance(5.0);
        cam.set_fov(30.0);
        let d30 = cam.fit_distance(5.0);
        assert!(d30 > d60, "narrower field of view needs more distance");
        cam.reset();
        assert!(cam.distance.is_finite() && cam.distance > 0.0);
    }

    #[test]
    fn projection_matches_orthographic_zoom() {
        let mut cam = OrbitCamera::new();
        cam.fit([0.0; 3], 5.0);
        cam.orthographic = true;
        let (right, _up, _fwd) = cam.basis();
        let target = Vec3::from_array(cam.target);
        let offset_world = 1.0;
        let frame = cam.frame(800.0, 600.0);
        let p0 = frame.project(target).unwrap();
        let p1 = frame.project(target + right * offset_world).unwrap();
        approx(p1.x - p0.x, offset_world * frame.ortho_scale, 0.01);
        let before = p1.x - p0.x;
        cam.zoom(2.0);
        let frame2 = cam.frame(800.0, 600.0);
        let p2 = frame2.project(target + right * offset_world).unwrap();
        let after = (p2.x - frame2.project(target).unwrap().x).abs();
        assert!(after > before.abs() * 1.9, "ortho zoom magnifies");
    }

    #[test]
    fn points_behind_the_camera_are_rejected() {
        let mut cam = OrbitCamera::new();
        cam.fit([0.0; 3], 5.0);
        let eye = cam.eye();
        let beyond = eye + cam.orbit_direction() * 5.0;
        let frame = cam.frame(800.0, 600.0);
        assert!(frame.project(beyond).is_none());
        assert!(frame.project(Vec3::new(f32::NAN, 0.0, 0.0)).is_none());
    }
}
