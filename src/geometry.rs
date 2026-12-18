//! Procedural layers. Distances are in layer-local units; times are in seconds.
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::result::Result;

use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::magic_fx::random;
use crate::magic_fx_variant::MagicFxStyle;

/// Only these styles consume an externally authored mesh.
pub fn needs_mesh(style: MagicFxStyle) -> bool {
    matches!(
        style,
        MagicFxStyle::Standard | MagicFxStyle::Billboard | MagicFxStyle::BillboardVertically
    )
}

/// Geometry parameters for one layer. Unused settings can be omitted from RON.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Geometry {
    /// Full strip width, sprite size or spark thickness.
    pub width: f32,
    /// Beam: draw a traveling flare instead of a continuous tether. Use both
    /// layers together for a pulse over a persistent beam.
    pub pulse: bool,
    /// Arc/lightning subdivisions and maximum trail segment count.
    pub segments: usize,
    /// Trail: how long a sample remains in world space.
    pub trail_seconds: f32,
    /// Ribbon: ordered layer-local polyline, including both endpoints.
    pub points: Vec<Vec3>,
    /// Arc: signed midpoint displacement toward local +Y, or +X for vertical arcs.
    pub arc_height: f32,
    /// Lightning: maximum transverse displacement of the main bolt.
    pub jitter: f32,
    /// Lightning: number of tapered forks attached to the main bolt.
    pub branches: usize,
    /// Lightning: reshuffles per second; zero freezes the pattern.
    pub flicker_hz: f32,
    /// Orbit radius or ground decal half-extent.
    pub radius: f32,
    /// Orbit sprite count or number of sparks per emitter burst.
    pub count: usize,
    /// Orbit: radians per second in the local XZ plane.
    pub angular_speed: f32,
    /// Emitter: maximum initial speed in the upper hemisphere.
    pub speed: f32,
    /// Emitter: acceleration toward local -Y, in units per second squared.
    pub gravity: f32,
    /// GroundDecal: lift from the local XZ plane to avoid z-fighting.
    pub decal_offset: f32,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            width: 0.15,
            pulse: false,
            segments: 32,
            trail_seconds: 0.35,
            points: Vec::new(),
            arc_height: 1.0,
            jitter: 0.15,
            branches: 3,
            flicker_hz: 12.0,
            radius: 1.0,
            count: 8,
            angular_speed: 2.0,
            speed: 4.0,
            gravity: 9.81,
            decal_offset: 0.005,
        }
    }
}

impl Geometry {
    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            ("width", self.width),
            ("trail_seconds", self.trail_seconds),
            ("radius", self.radius),
            ("speed", self.speed),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("geometry.{field} must be finite and positive"));
            }
        }
        for (field, value) in [("jitter", self.jitter), ("flicker_hz", self.flicker_hz)] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("geometry.{field} must be finite and nonnegative"));
            }
        }
        for (field, value) in [
            ("arc_height", self.arc_height),
            ("angular_speed", self.angular_speed),
            ("gravity", self.gravity),
            ("decal_offset", self.decal_offset),
        ] {
            if !value.is_finite() {
                return Err(format!("geometry.{field} must be finite"));
            }
        }
        // Bound per-layer work and keep all vertex indices within u16.
        if !(2..=256).contains(&self.segments) {
            return Err("geometry.segments must be in 2..=256".into());
        }
        if self.branches > 32 {
            return Err("geometry.branches must be at most 32".into());
        }
        if !(1..=1024).contains(&self.count) {
            return Err("geometry.count must be in 1..=1024".into());
        }
        if self.points.len() > 4096 || self.points.len() == 1 {
            return Err("geometry.points must be empty or have 2..=4096 entries".into());
        }
        for (i, point) in self.points.iter().enumerate() {
            if !point.is_finite() || (i > 0 && *point == self.points[i - 1]) {
                return Err(format!(
                    "geometry.points[{i}] must be finite and differ from its predecessor"
                ));
            }
        }
        Ok(())
    }

    pub fn validate_for(&self, style: MagicFxStyle) -> Result<(), String> {
        self.validate()?;
        if matches!(style, MagicFxStyle::Ribbon) && self.points.is_empty() {
            return Err("Ribbon requires at least two geometry.points".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GeometryFrame {
    pub root: GlobalTransform,
    pub target: Option<Vec3>,
    pub camera: Option<Vec3>,
    pub age: f32,
    pub progress: f32,
    pub seed: u64,
}

#[derive(Component, Default)]
pub(crate) struct GeometryState {
    generated: Option<(MagicFxStyle, AssetId<Mesh>)>,
    history: VecDeque<(f32, Vec3)>,
    path: Vec<Vec3>,
}

impl GeometryState {
    pub(crate) fn clear_history(&mut self) {
        self.history.clear();
    }

    /// `transform` starts each frame as the sampled layer transform relative to
    /// `root`. Beams and decals pose a static unit quad; other styles reuse the
    /// mesh's vertex buffers and keep the authored transform.
    pub(crate) fn update(
        &mut self,
        config: &Geometry,
        style: MagicFxStyle,
        frame: GeometryFrame,
        transform: &mut Transform,
        mesh: &mut Mesh3d,
        meshes: &mut Assets<Mesh>,
    ) -> bool {
        use MagicFxStyle::*;
        let quad = matches!(style, Beam | GroundDecal);
        let world = if quad {
            frame.root
        } else {
            frame.root.mul_transform(*transform)
        };
        let affine = world.affine();
        let det = affine.matrix3.determinant();
        if !det.is_finite() || det == 0.0 {
            return false;
        }
        let inverse = affine.inverse();
        let camera = frame
            .camera
            .map(|p| inverse.transform_point3(p))
            .filter(|p| p.is_finite());
        let endpoint = if matches!(style, Beam | Arc | Lightning) {
            let Some(target) = frame.target else {
                return false;
            };
            let end = inverse.transform_point3(target);
            let start = if style == Beam {
                transform.translation
            } else {
                Vec3::ZERO
            };
            let distance_squared = end.distance_squared(start);
            if !distance_squared.is_finite() || distance_squared < 1e-12 {
                return false;
            }
            Some(end)
        } else {
            None
        };

        self.path.clear();
        match style {
            Beam => pose_beam(transform, config, endpoint.unwrap(), camera, frame.progress),
            Arc => {
                let end = endpoint.unwrap();
                let axis = end.normalize();
                let up = (Vec3::Y - axis * axis.y).normalize_or(Vec3::X);
                self.path.reserve(config.segments + 1);
                for i in 0..=config.segments {
                    let t = i as f32 / config.segments as f32;
                    self.path
                        .push(end * t + up * (4.0 * t * (1.0 - t) * config.arc_height));
                }
            }
            Trail => {
                self.sample_trail(frame.age, world.translation(), config);
                if self.history.len() < 2 {
                    return false;
                }
                self.path.extend(
                    self.history
                        .iter()
                        .map(|&(_, p)| inverse.transform_point3(p)),
                );
            }
            Ribbon if config.points.len() < 2 => return false,
            GroundDecal => {
                transform.translation += transform.rotation * Vec3::Y * config.decal_offset;
                transform.rotation *= Quat::from_rotation_x(-FRAC_PI_2);
                let diameter = 2.0 * config.radius;
                transform.scale = Vec3::new(
                    transform.scale.x * diameter,
                    transform.scale.z * diameter,
                    1.0,
                );
            }
            Emitter if frame.progress >= 1.0 => return false,
            Orbit | Emitter | Ribbon | Lightning => (),
            Standard | Billboard | BillboardVertically => return false,
        }

        // Never edit the original handle: a legacy beam may reference a mesh
        // shared with ordinary layers. Mesh3d keeps the generated asset alive.
        if self.generated != Some((style, mesh.0.id())) || !meshes.contains(&mesh.0) {
            mesh.0 = meshes.add(if quad {
                Mesh::from(Rectangle::new(1.0, 1.0))
            } else {
                Mesh::new(PrimitiveTopology::TriangleList, default())
            });
            self.generated = Some((style, mesh.0.id()));
        }
        if quad {
            return true;
        }
        let mut asset = meshes.get_mut(&mesh.0).unwrap();
        let mut surface = Surface::take(&mut asset);
        let width = config.width;
        match style {
            Trail => surface.strip(&self.path, camera, 0.0, width),
            Ribbon => surface.strip(&config.points, camera, width, width),
            Arc => surface.strip(&self.path, camera, width, width),
            Lightning => {
                surface.lightning(&mut self.path, endpoint.unwrap(), camera, config, frame)
            }
            Orbit => {
                for i in 0..config.count {
                    let angle =
                        config.angular_speed * frame.age + TAU * i as f32 / config.count as f32;
                    let (sin, cos) = angle.sin_cos();
                    let center = Vec3::new(cos, 0.0, sin) * config.radius;
                    let (_, up, _) = billboard_axes(center, camera);
                    let half = up * (0.5 * width);
                    surface.strip(&[center - half, center + half], camera, width, width);
                }
            }
            Emitter => surface.sparks(config, frame, camera),
            _ => unreachable!("only procedural strips reach this point"),
        }
        surface.write(&mut asset);
        true
    }

    fn sample_trail(&mut self, age: f32, position: Vec3, config: &Geometry) {
        if let Some(&(last, _)) = self.history.back() {
            if age == last {
                return;
            }
            if age < last {
                self.clear_history();
            }
        }
        while self
            .history
            .front()
            .is_some_and(|&(t, _)| age - t >= config.trail_seconds)
        {
            self.history.pop_front();
        }
        // Keep the head live between samples without shortening the trail at high FPS.
        let n = self.history.len();
        let interval = config.trail_seconds / config.segments as f32;
        if n >= 2 && self.history[n - 1].0 - self.history[n - 2].0 < interval {
            self.history.pop_back();
        }
        if let Some((time, prev)) = self.history.back_mut()
            && *prev == position
        {
            *time = age;
        } else {
            self.history.push_back((age, position));
        }
    }
}

fn billboard_axes(center: Vec3, camera: Option<Vec3>) -> (Vec3, Vec3, Vec3) {
    let normal = camera.map_or(Vec3::Z, |p| (p - center).normalize_or(Vec3::Z));
    let right = Vec3::Y.cross(normal).normalize_or(Vec3::X);
    (right, normal.cross(right), normal)
}

fn strip_right(axis: Vec3, point: Vec3, camera: Option<Vec3>) -> Vec3 {
    let view = camera.map_or(Vec3::Z, |p| p - point);
    let side = axis.cross(view);
    if side.length_squared() <= 1e-10 * view.length_squared() {
        axis.any_orthonormal_vector()
    } else {
        side.normalize()
    }
}

fn pose_beam(
    transform: &mut Transform,
    config: &Geometry,
    end: Vec3,
    camera: Option<Vec3>,
    progress: f32,
) {
    let start = transform.translation;
    let width = config.width * transform.scale.x.abs();
    let (x, y, z) = if config.pulse {
        transform.translation = start.lerp(end, progress);
        transform.scale = Vec3::new(width, width, 1.0);
        billboard_axes(transform.translation, camera)
    } else {
        transform.translation = start.lerp(end, 0.5);
        let delta = end - start;
        let length = delta.length();
        transform.scale = Vec3::new(width, length, 1.0);
        let y = delta / length;
        let x = strip_right(y, start, camera);
        (x, y, x.cross(y))
    };
    transform.rotation = Quat::from_mat3(&Mat3::from_cols(x, y, z));
}

#[derive(Default)]
struct Surface {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u16>,
}

impl Surface {
    // Move the four backing vectors out and back, retaining capacity between frames.
    fn take(mesh: &mut Mesh) -> Self {
        use VertexAttributeValues::{Float32x2, Float32x3};
        let (
            Some(Float32x3(mut positions)),
            Some(Float32x3(mut normals)),
            Some(Float32x2(mut uvs)),
            Some(Indices::U16(mut indices)),
        ) = (
            mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.remove_attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.remove_attribute(Mesh::ATTRIBUTE_UV_0),
            mesh.remove_indices(),
        )
        else {
            return Self::default();
        };
        positions.clear();
        normals.clear();
        uvs.clear();
        indices.clear();
        Self {
            positions,
            normals,
            uvs,
            indices,
        }
    }

    fn write(self, mesh: &mut Mesh) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_indices(Indices::U16(self.indices));
    }

    fn strip(&mut self, points: &[Vec3], camera: Option<Vec3>, start_width: f32, end_width: f32) {
        let last = points.len() - 1;
        for (i, &point) in points.iter().enumerate() {
            let next = points[(i + 1).min(last)];
            let prev = points[i.saturating_sub(1)];
            // A ribbon can fold exactly back on itself at a control point.
            let axis = (next - prev)
                .try_normalize()
                .unwrap_or_else(|| (next - point).normalize_or(Vec3::Y));
            let right = strip_right(axis, point, camera);
            let t = i as f32 / last as f32;
            let offset = right * (0.5 * (start_width + (end_width - start_width) * t));
            let k = self.positions.len() as u16;
            self.positions
                .extend([(point - offset).to_array(), (point + offset).to_array()]);
            self.normals.extend([right.cross(axis).to_array(); 2]);
            self.uvs.extend([[0.0, 1.0 - t], [1.0, 1.0 - t]]);
            if i > 0 {
                self.indices.extend([k - 2, k - 1, k, k, k - 1, k + 1]);
            }
        }
    }

    fn lightning(
        &mut self,
        path: &mut Vec<Vec3>,
        end: Vec3,
        camera: Option<Vec3>,
        config: &Geometry,
        frame: GeometryFrame,
    ) {
        let tick = (frame.age * config.flicker_hz).floor() as u64;
        let seed = frame.seed ^ tick.wrapping_mul(0xa076_1d64_78bd_642f);
        let mut index = 0;
        let mut rand = || {
            index += 1;
            random(seed, index)
        };
        let main_axis = end.normalize();
        let side = main_axis.any_orthonormal_vector();
        let across = main_axis.cross(side);
        let length = end.length();
        path.reserve(config.segments + 1);
        for branch in 0..=config.branches {
            let (start, tip, segments, width, tip_width) = if branch == 0 {
                (Vec3::ZERO, end, config.segments, config.width, config.width)
            } else {
                // Attach at an actual displaced vertex, not the ideal straight axis.
                let at = 1 + (rand() * (config.segments - 1) as f32) as usize;
                let start = path[at];
                let (sin, cos) = (TAU * rand()).sin_cos();
                let tip = start + (side * cos + across * sin + main_axis * 0.6) * (length * 0.25);
                (
                    start,
                    tip,
                    (config.segments / 4).max(2),
                    config.width * 0.6,
                    0.0,
                )
            };
            let base = path.len();
            let delta = tip - start;
            let axis = delta.normalize();
            let x = axis.any_orthonormal_vector();
            let y = axis.cross(x);
            let jitter = config.jitter.min(delta.length() * 0.2);
            path.push(start);
            for i in 1..segments {
                let (sin, cos) = (TAU * rand()).sin_cos();
                let offset = (x * cos + y * sin) * (jitter * rand());
                path.push(start + delta * (i as f32 / segments as f32) + offset);
            }
            path.push(tip);
            self.strip(&path[base..], camera, width, tip_width);
            if branch != 0 {
                path.truncate(base);
            }
        }
    }

    fn sparks(&mut self, config: &Geometry, frame: GeometryFrame, camera: Option<Vec3>) {
        let age = frame.age;
        let acceleration = -Vec3::Y * config.gravity;
        let width = config.width * (1.0 - frame.progress);
        for i in 0..config.count as u64 {
            let y = random(frame.seed, 3 * i);
            let radial = (1.0 - y * y).sqrt();
            let (sin, cos) = (TAU * random(frame.seed, 3 * i + 1)).sin_cos();
            let speed = config.speed * (0.5 + 0.5 * random(frame.seed, 3 * i + 2));
            let velocity = Vec3::new(radial * cos, y, radial * sin) * speed;
            let head = (velocity + acceleration * (0.5 * age)) * age;
            let direction = (velocity + acceleration * age).normalize_or(Vec3::Y);
            self.strip(
                &[head - direction * (3.0 * width), head],
                camera,
                0.0,
                width,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MagicFxStyle::*;

    const FRAME: GeometryFrame = GeometryFrame {
        root: GlobalTransform::IDENTITY,
        target: None,
        camera: None,
        age: 0.0,
        progress: 0.0,
        seed: 42,
    };

    #[derive(Default)]
    struct Layer {
        state: GeometryState,
        meshes: Assets<Mesh>,
        mesh: Mesh3d,
        pose: Transform,
    }

    impl Layer {
        fn update(&mut self, style: MagicFxStyle, config: &Geometry, frame: GeometryFrame) -> bool {
            self.pose = Transform::IDENTITY;
            self.state.update(
                config,
                style,
                frame,
                &mut self.pose,
                &mut self.mesh,
                &mut self.meshes,
            )
        }

        fn vertices(&self) -> &[[f32; 3]] {
            self.meshes
                .get(&self.mesh.0)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
        }

        fn center(&self, row: usize) -> Vec3 {
            let p = self.vertices();
            0.5 * (Vec3::from(p[2 * row]) + Vec3::from(p[2 * row + 1]))
        }
    }

    #[test]
    fn beam_tracks_both_ends_through_scaled_parent_and_parallel_views() {
        let root = GlobalTransform::from(
            Transform::from_xyz(1.0, 2.0, 3.0)
                .with_rotation(Quat::from_rotation_y(0.5))
                .with_scale(Vec3::new(0.5, 2.0, 3.0)),
        );
        let mut layer = Layer::default();
        let config = Geometry::default();
        let mut frame = GeometryFrame { root, ..FRAME };
        assert!(!layer.update(Beam, &config, frame));
        for end in [Vec3::Y, -Vec3::Y, Vec3::new(1.0, 2.0, -4.0)] {
            let target = root.transform_point(end);
            frame.target = Some(target);
            for camera in [None, Some(root.translation()), Some(target), Some(Vec3::X)] {
                frame.camera = camera;
                assert!(layer.update(Beam, &config, frame));
                let world = root.mul_transform(layer.pose);
                assert!(
                    world
                        .transform_point(-0.5 * Vec3::Y)
                        .abs_diff_eq(root.translation(), 1e-5)
                );
                assert!(
                    world
                        .transform_point(0.5 * Vec3::Y)
                        .abs_diff_eq(target, 1e-5)
                );
            }
        }
        frame.target = Some(root.translation());
        assert!(!layer.update(Beam, &config, frame));
        frame.target = Some(Vec3::NAN);
        assert!(!layer.update(Beam, &config, frame));
    }

    #[test]
    fn pulse_reaches_the_moving_endpoint_at_layer_end() {
        let mut layer = Layer::default();
        let config = Geometry {
            pulse: true,
            ..default()
        };
        for progress in [0.0, 0.25, 1.0] {
            let end = Vec3::Y * (2.0 + progress);
            let frame = GeometryFrame {
                target: Some(end),
                camera: Some(Vec3::Y),
                progress,
                ..FRAME
            };
            assert!(layer.update(Beam, &config, frame));
            assert_eq!(layer.pose.translation, end * progress);
            assert!(layer.pose.rotation.is_normalized());
        }
    }

    #[test]
    fn trail_stays_in_world_space_then_expires_and_resets_on_rewind() {
        let mut layer = Layer::default();
        let config = Geometry {
            trail_seconds: 1.0,
            ..default()
        };
        assert!(!layer.update(Trail, &config, FRAME));
        let root = GlobalTransform::from_translation(Vec3::X);
        let mut frame = GeometryFrame {
            root,
            age: 0.25,
            ..FRAME
        };
        assert!(layer.update(Trail, &config, frame));
        assert_eq!(root.transform_point(layer.center(0)), Vec3::ZERO);
        assert_eq!(root.transform_point(layer.center(1)), Vec3::X);
        frame.age = 1.5;
        assert!(!layer.update(Trail, &config, frame));
        frame.root = GlobalTransform::from_translation(Vec3::Z);
        frame.age = 1.75;
        assert!(layer.update(Trail, &config, frame));
        assert!(!layer.update(Trail, &config, FRAME));
    }

    #[test]
    fn ribbon_accepts_a_hairpin_but_rejects_duplicate_controls() {
        let mut config: Geometry =
            ron::from_str("(points: [(0.0,0.0,0.0),(0.0,1.0,0.0),(0.0,0.0,0.0)])").unwrap();
        config.validate_for(Ribbon).unwrap();
        let mut layer = Layer::default();
        assert!(layer.update(Ribbon, &config, FRAME));
        assert!(layer.vertices().iter().flatten().all(|v| v.is_finite()));
        assert_eq!(layer.center(1), Vec3::Y);
        config.points.push(Vec3::ZERO);
        assert!(config.validate().is_err());
        assert!(Geometry::default().validate_for(Ribbon).is_err());
        assert!(
            Geometry {
                segments: 0,
                ..default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Geometry {
                width: f32::NAN,
                ..default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn vertical_arc_bends_and_lightning_forks_stay_attached_when_scrubbing() {
        let mut layer = Layer::default();
        let config = Geometry {
            segments: 8,
            branches: 1,
            ..default()
        };
        let frame = GeometryFrame {
            target: Some(Vec3::Y * 4.0),
            ..FRAME
        };
        assert!(layer.update(Arc, &config, frame));
        assert!(layer.center(4).abs_diff_eq(Vec3::new(1.0, 2.0, 0.0), 1e-6));
        assert!(layer.update(Lightning, &config, frame));
        assert_eq!(layer.center(0), Vec3::ZERO);
        assert!(layer.center(8).abs_diff_eq(Vec3::Y * 4.0, 1e-6));
        assert!((1..8).any(|i| layer.center(i).abs_diff_eq(layer.center(9), 1e-6)));
        let vertices = layer.vertices().to_vec();
        let next = GeometryFrame { age: 1.0, ..frame };
        assert!(layer.update(Lightning, &config, next));
        assert_ne!(layer.vertices(), vertices);
        assert!(layer.update(Lightning, &config, frame));
        assert_eq!(layer.vertices(), vertices);
    }

    #[test]
    fn orbit_and_gravity_are_sampled_from_local_time() {
        let mut layer = Layer::default();
        let config = Geometry {
            count: 1,
            angular_speed: FRAC_PI_2,
            ..default()
        };
        let frame = GeometryFrame {
            age: 1.0,
            progress: 0.5,
            ..FRAME
        };
        assert!(layer.update(Orbit, &config, frame));
        assert!(((layer.center(0) + layer.center(1)) * 0.5).abs_diff_eq(Vec3::Z, 1e-6));
        assert!(layer.update(Emitter, &config, frame));
        let falling = layer.center(1);
        assert!(layer.update(
            Emitter,
            &Geometry {
                gravity: 0.0,
                ..config
            },
            frame
        ));
        assert!((layer.center(1) - falling).abs_diff_eq(Vec3::Y * 4.905, 1e-5));
    }

    #[test]
    fn decal_faces_up_and_keeps_the_authored_lift() {
        let mut layer = Layer::default();
        let config = Geometry {
            radius: 2.0,
            decal_offset: 0.01,
            ..default()
        };
        assert!(layer.update(GroundDecal, &config, FRAME));
        assert!((layer.pose.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-6));
        assert_eq!(layer.pose.translation, Vec3::Y * 0.01);
        assert_eq!(layer.pose.scale.x, 4.0);
    }
}
