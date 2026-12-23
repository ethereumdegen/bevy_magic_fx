//! Procedural layers. Distances are in layer-local units; times are in seconds.
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::result::Result;

use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::ground::Ground;
use crate::magic_fx::random;
use crate::magic_fx_variant::MagicFxStyle;

/// Only these styles consume an externally authored mesh.
pub fn needs_mesh(style: MagicFxStyle) -> bool {
    matches!(
        style,
        MagicFxStyle::Standard | MagicFxStyle::Billboard | MagicFxStyle::BillboardVertically
    )
}

/// Attach to an effect root to reconstruct its Trail layers without frame history.
/// Supply the current world-space motion at the sampled pose, including after a
/// seek or teleport. Acceleration is assumed constant over the trail's lifetime.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct MagicFxTrajectory {
    /// Current velocity in world units per second.
    pub velocity: Vec3,
    /// Acceleration in world units per second squared.
    pub acceleration: Vec3,
}

/// Dynamic, disconnected segments for `MagicFxStyle::Lines`. Coordinates are
/// layer-local, so an identity pose can take world-space terrain samples directly.
/// One mesh per layer, independent of the number of paths in the batch.
#[derive(Component, Default)]
pub struct MagicFxLines(Vec<Segment>);

struct Segment {
    ends: [Vec3; 2],
    colors: [LinearRgba; 2],
}

impl MagicFxLines {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn line(&mut self, start: Vec3, end: Vec3, color: Color) {
        self.line_gradient(start, end, color, color);
    }

    pub fn line_gradient(&mut self, start: Vec3, end: Vec3, from: Color, to: Color) {
        if start != end && start.is_finite() && end.is_finite() {
            self.0.push(Segment {
                ends: [start, end],
                colors: [from.to_linear(), to.to_linear()],
            });
        }
    }
}

/// A dynamic batch of camera-facing quads for `MagicFxStyle::Sprites`.
/// Refill on the root before `MagicFxSet`; layers share the point data,
/// but each has its own mesh, texture, width, tint and animation tracks.
#[derive(Component, Default)]
pub struct MagicFxSprites(Vec<SpritePoint>);

struct SpritePoint {
    center: Vec3,
    scale: Vec2,
    tint: LinearRgba,
}

impl MagicFxSprites {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Layer-local center and XY multipliers of the recipe's full `geometry.width`.
    pub fn sprite(&mut self, center: Vec3, scale: Vec2, tint: Color) {
        if center.is_finite() && scale.is_finite() && scale.min_element() > 0. {
            self.0.push(SpritePoint {
                center,
                scale,
                tint: tint.to_linear(),
            });
        }
    }
}

/// Live points for `MagicFxStyle::Path`. Refill on the root before `MagicFxSet`.
/// Unlike `MagicFxLines`, consecutive points share edges, so a texture runs unbroken
/// along the whole strip. One root can hold several strips.
#[derive(Component, Default)]
pub struct MagicFxPath {
    points: Vec<PathPoint>,
    strips: Vec<Strip>,
}

struct PathPoint {
    at: Vec3,
    width: f32,
    tint: LinearRgba,
}

struct Strip {
    start: usize,
    closed: bool,
}

impl MagicFxPath {
    pub fn clear(&mut self) {
        self.points.clear();
        self.strips.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Start another strip. A closed strip joins its last point to its first.
    pub fn begin(&mut self, closed: bool) {
        self.strips.push(Strip {
            start: self.points.len(),
            closed,
        });
    }

    /// Append a layer-local point. `width` multiplies `geometry.width`.
    /// Repeated and non-finite points are skipped.
    pub fn point(&mut self, at: Vec3, width: f32, tint: Color) {
        if self.strips.is_empty() {
            self.begin(false);
        }
        let start = self.strips.last().unwrap().start;
        if at.is_finite()
            && width.is_finite()
            && self.points[start..].last().is_none_or(|p| p.at != at)
        {
            self.points.push(PathPoint {
                at,
                width,
                tint: tint.to_linear(),
            });
        }
    }

    fn strips(&self) -> impl Iterator<Item = (&[PathPoint], bool)> {
        self.strips.iter().enumerate().map(|(i, strip)| {
            let end = self
                .strips
                .get(i + 1)
                .map_or(self.points.len(), |s| s.start);
            (&self.points[strip.start..end], strip.closed)
        })
    }
}

/// How a `Path` layer turns its strips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Facing {
    #[default]
    Camera,
    /// Stand up from the points along local +Y, like a curtain. UV.x runs from foot to top.
    Up,
}

/// Geometry parameters for one layer. Unused settings can be omitted from RON.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Geometry {
    /// Full strip width, sprite size or spark thickness.
    pub width: f32,
    /// Beam or Arc: draw a traveling flare instead of a continuous tether. Use both
    /// layers together for a pulse over a persistent beam.
    pub pulse: bool,
    /// Arc/lightning subdivisions and maximum trail segment count.
    pub segments: usize,
    /// Trail: how long a sample remains in world space.
    pub trail_seconds: f32,
    /// Ribbon: ordered layer-local polyline, including both endpoints.
    /// Emitter: optional local launch offsets. Particles cycle through the
    /// offsets and fly radially outward instead of from the upper hemisphere.
    pub points: Vec<Vec3>,
    /// Arc: signed midpoint displacement toward local +Y, or +X for vertical arcs.
    pub arc_height: f32,
    /// Lightning: maximum transverse displacement of the main bolt.
    pub jitter: f32,
    /// Lightning: number of tapered forks attached to the main bolt.
    pub branches: usize,
    /// Lightning: reshuffles per second; zero freezes the pattern.
    pub flicker_hz: f32,
    /// Orbit radius, trail or disc outer radius, or ground decal half-extent.
    pub radius: f32,
    /// Orbit sprite count or number of sparks per emitter burst.
    pub count: usize,
    /// Orbit: radians per second in the local XZ plane.
    pub angular_speed: f32,
    /// Emitter: maximum initial speed in the upper hemisphere.
    pub speed: f32,
    /// Emitter: acceleration toward local -Y, in units per second squared.
    pub gravity: f32,
    /// GroundDisc: inner radius in layer-local units, zero for a solid circle.
    pub inner_radius: f32,
    /// GroundDecal and GroundDisc: lift from local XZ to avoid z-fighting.
    pub decal_offset: f32,
    /// Path: how the strip turns.
    pub facing: Facing,
    /// Path: length of one texture repeat, or zero to stretch it over the whole strip.
    /// A closed strip rounds to a whole number of repeats.
    pub tile: f32,
    /// GroundProjector: the shape and its look.
    pub ground: Ground,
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
            inner_radius: 0.,
            decal_offset: 0.005,
            facing: Facing::Camera,
            tile: 0.,
            ground: Ground::default(),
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
        for (field, value) in [
            ("jitter", self.jitter),
            ("flicker_hz", self.flicker_hz),
            ("tile", self.tile),
        ] {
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
        if style == MagicFxStyle::GroundProjector {
            self.ground.validate()?;
        }
        if style == MagicFxStyle::GroundDisc
            && (self.segments < 3 || !(0.0..self.radius).contains(&self.inner_radius))
        {
            return Err(
                "GroundDisc needs at least 3 segments and 0 <= inner_radius < radius".into(),
            );
        }
        if matches!(style, MagicFxStyle::Ribbon) && self.points.is_empty() {
            return Err("Ribbon requires at least two geometry.points".into());
        }
        if style == MagicFxStyle::Emitter
            && self
                .points
                .iter()
                .any(|point| point.try_normalize().is_none())
        {
            return Err("Emitter launch offsets must have a nonzero direction".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GeometryFrame<'a> {
    pub root: GlobalTransform,
    pub trajectory: Option<&'a MagicFxTrajectory>,
    pub lines: Option<&'a MagicFxLines>,
    pub sprites: Option<&'a MagicFxSprites>,
    pub path: Option<&'a MagicFxPath>,
    pub sweep: Option<f32>,
    pub inner_radius: Option<f32>,
    pub target: Option<Vec3>,
    pub camera: Option<Vec3>,
    pub age: f32,
    pub progress: f32,
    pub seed: u64,
}

#[derive(Component, Default)]
pub(crate) struct GeometryState {
    generated: Option<(MagicFxStyle, AssetId<Mesh>)>,
    disc: Option<(f32, u32)>,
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
        frame: GeometryFrame<'_>,
        transform: &mut Transform,
        mesh: &mut Mesh3d,
        meshes: &mut Assets<Mesh>,
    ) -> bool {
        use MagicFxStyle::*;
        if style == GroundProjector {
            if self.generated != Some((style, mesh.0.id())) || !meshes.contains(&mesh.0) {
                mesh.0 = meshes.add(Cuboid::from_length(1.));
                self.generated = Some((style, mesh.0.id()));
            }
            return true;
        }
        if style == GroundDisc {
            let inner = frame.inner_radius.unwrap_or(config.inner_radius);
            if !(0.0..config.radius).contains(&inner) {
                return false;
            }
            // Geometry is unit-sized. Moving, scaling and scrubbing a marker
            // never rebuilds its mesh; only changing the hole or resolution does.
            let hole = inner / config.radius;
            let segments = config.segments as u32;
            if self.generated != Some((style, mesh.0.id()))
                || self.disc != Some((hole, segments))
                || !meshes.contains(&mesh.0)
            {
                let shape = if hole == 0. {
                    Circle::new(1.).mesh().resolution(segments).build()
                } else {
                    Annulus::new(hole, 1.).mesh().resolution(segments).build()
                };
                mesh.0 = meshes.add(shape);
                self.generated = Some((style, mesh.0.id()));
                self.disc = Some((hole, segments));
            }
            transform.translation += transform.rotation * Vec3::Y * config.decal_offset;
            transform.rotation *= Quat::from_rotation_x(-FRAC_PI_2);
            transform.scale = Vec3::new(
                transform.scale.x * config.radius,
                transform.scale.z * config.radius,
                1.,
            );
            return true;
        }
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
                let point = |t: f32| end * t + up * (4.0 * t * (1.0 - t) * config.arc_height);
                if config.pulse {
                    let center = point(frame.progress);
                    let (_, vertical, _) = billboard_axes(center, camera);
                    let half = vertical * (0.5 * config.width);
                    self.path.extend([center - half, center + half]);
                } else {
                    self.path.reserve(config.segments + 1);
                    for i in 0..=config.segments {
                        self.path.push(point(i as f32 / config.segments as f32));
                    }
                }
            }
            Trail if let Some(angle) = frame.sweep => {
                self.clear_history();
                if !angle.is_finite() || angle.abs() < 1e-6 {
                    return false;
                }
            }
            Trail => {
                if let Some(motion) = frame.trajectory {
                    self.clear_history();
                    let span = frame.age.min(config.trail_seconds);
                    if span <= 0.0 || !world.translation().is_finite() {
                        return false;
                    }
                    // Relative to the current head, p(-t) = -v*t + a*t²/2.
                    // Transform displacements, not positions: this also avoids
                    // subtracting large world coordinates after a distant snap.
                    let drift = inverse.transform_vector3(motion.velocity) * span;
                    let bend = inverse.transform_vector3(motion.acceleration) * (0.5 * span * span);
                    let extent_squared = drift.length_squared() + bend.length_squared();
                    if !extent_squared.is_finite() || extent_squared < 1e-12 {
                        return false;
                    }
                    self.path.reserve(config.segments + 1);
                    for i in (0..=config.segments).rev() {
                        let t = i as f32 / config.segments as f32;
                        self.path.push((bend * t - drift) * t);
                    }
                } else {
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
            Lines if frame.lines.is_none_or(MagicFxLines::is_empty) => return false,
            Sprites if frame.sprites.is_none_or(MagicFxSprites::is_empty) => return false,
            Path if frame.path.is_none_or(MagicFxPath::is_empty) => return false,
            Orbit | Emitter | Ribbon | Lightning | Lines | Sprites | Path => (),
            Standard | Billboard | BillboardVertically | GroundDisc | GroundProjector => {
                return false;
            }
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
        let width = config.width;
        if style == Lines {
            let quads = frame.lines.unwrap().0.iter().map(|segment| {
                let [a, b] = segment.ends;
                let axis = (b - a).normalize_or(Vec3::Y);
                let right = strip_right(axis, a, camera);
                let delta = right * (width * 0.5);
                (
                    [a - delta, a + delta, b - delta, b + delta],
                    right.cross(axis),
                    segment.colors,
                )
            });
            Surface::quads(&mut asset, quads);
            return true;
        }
        if style == Path {
            Surface::path(&mut asset, frame.path.unwrap(), config, camera);
            return true;
        }
        if style == Sprites {
            let quads = frame.sprites.unwrap().0.iter().map(|point| {
                let p = point.center;
                let (right, up, normal) = billboard_axes(p, camera);
                let half = point.scale * (width * 0.5);
                let x = right * half.x;
                let y = up * half.y;
                (
                    [p - x - y, p + x - y, p - x + y, p + x + y],
                    normal,
                    [point.tint; 2],
                )
            });
            Surface::quads(&mut asset, quads);
            return true;
        }
        let mut surface = Surface::take(&mut asset);
        match style {
            Trail if let Some(angle) = frame.sweep => surface.sector(config, angle),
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
        ) = (
            mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.remove_attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.remove_attribute(Mesh::ATTRIBUTE_UV_0),
        )
        else {
            return Self::default();
        };
        let mut indices = match mesh.remove_indices() {
            Some(Indices::U16(indices)) => indices,
            _ => Vec::new(),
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
        if !self.indices.is_empty() {
            mesh.insert_indices(Indices::U16(self.indices));
        }
    }

    fn quads(mesh: &mut Mesh, quads: impl Iterator<Item = ([Vec3; 4], Vec3, [LinearRgba; 2])>) {
        // Unlike fixed-size recipe geometry a frame can cross the u16 limit.
        let mut indices = match mesh.remove_indices() {
            Some(Indices::U32(v)) => v,
            _ => Vec::new(),
        };
        let mut colors = match mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v,
            _ => Vec::new(),
        };
        indices.clear();
        colors.clear();
        let mut surface = Self::take(mesh);
        for (corners, normal, [from, to]) in quads {
            let k = surface.positions.len() as u32;
            surface.positions.extend(corners.map(|p| p.to_array()));
            surface.normals.extend([normal.to_array(); 4]);
            surface.uvs.extend([[0., 1.], [1., 1.], [0., 0.], [1., 0.]]);
            colors.extend([[from.red, from.green, from.blue, from.alpha]; 2]);
            colors.extend([[to.red, to.green, to.blue, to.alpha]; 2]);
            indices.extend([k, k + 1, k + 2, k + 2, k + 1, k + 3]);
        }
        surface.write(mesh);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        mesh.insert_indices(Indices::U32(indices));
    }

    fn path(mesh: &mut Mesh, path: &MagicFxPath, config: &Geometry, camera: Option<Vec3>) {
        let mut indices = match mesh.remove_indices() {
            Some(Indices::U32(v)) => v,
            _ => Vec::new(),
        };
        let mut colors = match mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v,
            _ => Vec::new(),
        };
        indices.clear();
        colors.clear();
        let mut surface = Self::take(mesh);
        for (points, closed) in path.strips() {
            // A loop that already repeats its first point must not close on itself twice.
            let repeated =
                closed && points.len() > 1 && points[0].at == points[points.len() - 1].at;
            let points = &points[..points.len() - usize::from(repeated)];
            let n = points.len();
            if n < 2 {
                continue;
            }
            let at = |i: usize| &points[i % n];
            let last = if closed { n } else { n - 1 };
            let length: f32 = (0..last).map(|i| at(i).at.distance(at(i + 1).at)).sum();
            let repeats = match config.tile {
                tile if tile <= 0. => 1.,
                tile if closed => (length / tile).round().max(1.),
                tile => length / tile,
            };
            let mut along = 0.;
            for i in 0..=last {
                let point = at(i);
                let next = if closed || i < last {
                    at(i + 1).at
                } else {
                    point.at
                };
                let prev = if i > 0 {
                    at(i - 1).at
                } else if closed {
                    at(n - 1).at
                } else {
                    point.at
                };
                // A path can fold exactly back on itself at a control point.
                let axis = (next - prev)
                    .try_normalize()
                    .unwrap_or_else(|| (next - point.at).normalize_or(Vec3::Y));
                let width = config.width * point.width;
                let (right, sides) = match config.facing {
                    Facing::Camera => {
                        let right = strip_right(axis, point.at, camera);
                        (
                            right,
                            [
                                point.at - right * (0.5 * width),
                                point.at + right * (0.5 * width),
                            ],
                        )
                    }
                    Facing::Up => (Vec3::Y, [point.at, point.at + Vec3::Y * width]),
                };
                let k = surface.positions.len() as u32;
                surface.positions.extend(sides.map(|p| p.to_array()));
                surface
                    .normals
                    .extend([right.cross(axis).normalize_or(Vec3::Y).to_array(); 2]);
                // Like Ribbon, V reaches zero at the last point.
                let v = repeats * (1. - along / length);
                surface.uvs.extend([[0., v], [1., v]]);
                colors.extend([point.tint.to_f32_array(); 2]);
                if i > 0 {
                    indices.extend([k - 2, k - 1, k, k, k - 1, k + 1]);
                }
                along += point.at.distance(next);
            }
        }
        surface.write(mesh);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        mesh.insert_indices(Indices::U32(indices));
    }

    // Unlike a camera-facing ribbon, both edges stay in the actual swing
    // plane. UV.x spans the blade, UV.y runs from the leading edge to the tail.
    fn sector(&mut self, config: &Geometry, angle: f32) {
        let outer = config.radius;
        let inner = (outer - config.width).max(0.);
        for i in 0..=config.segments {
            let t = i as f32 / config.segments as f32;
            let (s, c) = (angle * t).sin_cos();
            let k = self.positions.len() as u16;
            self.positions
                .extend([[-s * inner, 0., -c * inner], [-s * outer, 0., -c * outer]]);
            self.normals.extend([[0., 1., 0.]; 2]);
            self.uvs.extend([[0., t], [1., t]]);
            if i > 0 {
                let (a, b) = if angle > 0. { (k - 1, k) } else { (k, k - 1) };
                self.indices.extend([k - 2, a, b, b, a, k + 1]);
            }
        }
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
        frame: GeometryFrame<'_>,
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

    fn sparks(&mut self, config: &Geometry, frame: GeometryFrame<'_>, camera: Option<Vec3>) {
        let age = frame.age;
        let acceleration = -Vec3::Y * config.gravity;
        let width = config.width * (1.0 - frame.progress);
        for i in 0..config.count as u64 {
            let (origin, outward) = if config.points.is_empty() {
                let y = random(frame.seed, 3 * i);
                let radial = (1.0 - y * y).sqrt();
                let (sin, cos) = (TAU * random(frame.seed, 3 * i + 1)).sin_cos();
                (Vec3::ZERO, Vec3::new(radial * cos, y, radial * sin))
            } else {
                let point = config.points[i as usize % config.points.len()];
                (point, point.normalize())
            };
            let speed = config.speed * (0.5 + 0.5 * random(frame.seed, 3 * i + 2));
            let velocity = outward * speed;
            let head = origin + (velocity + acceleration * (0.5 * age)) * age;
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

    const FRAME: GeometryFrame<'static> = GeometryFrame {
        root: GlobalTransform::IDENTITY,
        trajectory: None,
        lines: None,
        sprites: None,
        path: None,
        sweep: None,
        inner_radius: None,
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
        fn update(
            &mut self,
            style: MagicFxStyle,
            config: &Geometry,
            frame: GeometryFrame<'_>,
        ) -> bool {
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
    fn trajectory_clips_gravity_to_layer_age_and_rebuilds_after_snaps_and_seeks() {
        let mut layer = Layer::default();
        let config = Geometry {
            trail_seconds: 1.0,
            segments: 4,
            ..default()
        };
        let motion = MagicFxTrajectory {
            velocity: Vec3::new(4.0, -2.0, 0.0),
            acceleration: -8.0 * Vec3::Y,
        };
        let frame = GeometryFrame {
            trajectory: Some(&motion),
            age: 5.0,
            ..FRAME
        };
        // First observation, already in flight. The oldest point is one second back.
        assert!(layer.update(Trail, &config, frame));
        assert_eq!(layer.center(0), Vec3::new(-4.0, -2.0, 0.0));
        assert!(layer.center(2).abs_diff_eq(-2.0 * Vec3::X, 1e-6));
        assert_eq!(layer.center(4), Vec3::ZERO);
        let vertices = layer.vertices().to_vec();

        let snapped = GeometryFrame {
            root: GlobalTransform::from_translation(Vec3::X * 1e8),
            ..frame
        };
        assert!(layer.update(Trail, &config, snapped));
        assert_eq!(layer.vertices(), vertices);
        let rewind = GeometryFrame {
            age: 0.25,
            ..snapped
        };
        assert!(layer.update(Trail, &config, rewind));
        assert_eq!(layer.center(0), Vec3::new(-1.0, 0.25, 0.0));
        assert!(layer.update(Trail, &config, frame));
        assert_eq!(layer.vertices(), vertices);
    }

    #[test]
    fn trajectory_preserves_world_motion_and_camera_facing_through_layer_rotation() {
        let mut layer = Layer::default();
        let config = Geometry {
            trail_seconds: 1.0,
            segments: 2,
            width: 0.5,
            ..default()
        };
        let root = GlobalTransform::from(
            Transform::from_xyz(3.0, 5.0, 7.0)
                .with_rotation(Quat::from_rotation_y(0.7))
                .with_scale(Vec3::splat(2.0)),
        );
        layer.pose = Transform::from_xyz(0.0, 1.0, 0.0).with_rotation(Quat::from_rotation_z(0.4));
        let world = root.mul_transform(layer.pose);
        let head = world.translation();
        let motion = MagicFxTrajectory {
            velocity: 3.0 * Vec3::X,
            acceleration: Vec3::ZERO,
        };
        let frame = GeometryFrame {
            root,
            trajectory: Some(&motion),
            camera: Some(head + 5.0 * Vec3::Y),
            age: 1.0,
            ..FRAME
        };
        assert!(layer.state.update(
            &config,
            Trail,
            frame,
            &mut layer.pose,
            &mut layer.mesh,
            &mut layer.meshes,
        ));
        for i in 0..=2 {
            let center = world.transform_point(layer.center(i));
            let expected = head - motion.velocity * (1.0 - i as f32 * 0.5);
            assert!(center.abs_diff_eq(expected, 1e-5));
            let edge = world.transform_point(layer.vertices()[2 * i + 1].into());
            assert!((edge - center).abs_diff_eq(Vec3::Z * (0.25 * i as f32), 1e-5));
        }
    }

    #[test]
    fn trajectory_hides_degenerate_motion_and_never_bridges_recorded_history() {
        let mut layer = Layer::default();
        let config = Geometry::default();
        assert!(!layer.update(Trail, &config, FRAME));
        let motion = MagicFxTrajectory {
            velocity: Vec3::X,
            acceleration: Vec3::ZERO,
        };
        let frame = GeometryFrame {
            trajectory: Some(&motion),
            ..FRAME
        };
        assert!(!layer.update(Trail, &config, frame));
        for velocity in [Vec3::ZERO, Vec3::NAN] {
            let stopped = MagicFxTrajectory { velocity, ..motion };
            let sample = GeometryFrame {
                trajectory: Some(&stopped),
                age: 0.1,
                ..FRAME
            };
            assert!(!layer.update(Trail, &config, sample));
        }
        // At the apex, velocity alone is zero but earlier positions are distinct.
        let apex = MagicFxTrajectory {
            velocity: Vec3::ZERO,
            acceleration: -Vec3::Y,
        };
        assert!(layer.update(
            Trail,
            &config,
            GeometryFrame {
                trajectory: Some(&apex),
                age: 0.1,
                ..FRAME
            }
        ));
        assert!(!layer.update(
            Trail,
            &config,
            GeometryFrame {
                root: GlobalTransform::from_translation(Vec3::X),
                age: 0.2,
                ..FRAME
            }
        ));
    }

    #[test]
    fn swept_trail_rebuilds_either_direction_from_the_current_blade() {
        let mut layer = Layer::default();
        let config = Geometry {
            radius: 3.,
            width: 1.,
            segments: 16,
            ..default()
        };
        for angle in [1.7, -0.6, 0.2] {
            let frame = GeometryFrame {
                sweep: Some(angle),
                ..FRAME
            };
            assert!(layer.update(Trail, &config, frame));
            let points = layer.vertices();
            for (i, pair) in points.chunks_exact(2).enumerate() {
                let ray = Quat::from_rotation_y(angle * i as f32 / 16.) * Vec3::NEG_Z;
                assert!(Vec3::from(pair[0]).abs_diff_eq(ray * 2., 1e-5));
                assert!(Vec3::from(pair[1]).abs_diff_eq(ray * 3., 1e-5));
            }
            assert!(
                layer
                    .center(16)
                    .abs_diff_eq(Quat::from_rotation_y(angle) * Vec3::NEG_Z * 2.5, 1e-5)
            );
        }
        for angle in [0., f32::NAN] {
            assert!(!layer.update(
                Trail,
                &config,
                GeometryFrame {
                    sweep: Some(angle),
                    ..FRAME
                }
            ));
        }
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
    fn arc_pulse_follows_the_curved_strip_after_retarget_and_rewind() {
        let mut arc = Layer::default();
        let mut pulse = Layer::default();
        let config = Geometry {
            segments: 8,
            arc_height: -0.65,
            ..default()
        };
        let traveling = Geometry {
            pulse: true,
            ..config.clone()
        };
        for (row, end) in [
            (0, Vec3::X),
            (4, Vec3::X * 3.),
            (8, Vec3::Y * 2.),
            (2, Vec3::Z),
        ] {
            let frame = GeometryFrame {
                target: Some(end),
                camera: Some(Vec3::new(-1., 4., 3.)),
                progress: row as f32 / 8.,
                ..FRAME
            };
            assert!(arc.update(Arc, &config, frame));
            assert!(pulse.update(Arc, &traveling, frame));
            let center = (pulse.center(0) + pulse.center(1)) * 0.5;
            assert!(center.abs_diff_eq(arc.center(row), 1e-6));
            assert!((pulse.center(0).distance(pulse.center(1)) - config.width).abs() < 1e-6);
        }
        assert!(!pulse.update(Arc, &traveling, FRAME));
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
    fn shell_sparks_start_on_the_surface_and_seek_back_to_it() {
        let mut layer = Layer::default();
        let mut config = Geometry {
            points: vec![Vec3::X * 2., Vec3::NEG_Y],
            count: 3,
            gravity: 0.,
            ..default()
        };
        assert!(layer.update(Emitter, &config, GeometryFrame { age: 0.3, ..FRAME }));
        assert!(layer.center(1).x > 2.);
        assert!(layer.center(3).y < -1.);
        assert!(layer.update(Emitter, &config, FRAME));
        assert!(layer.center(1).abs_diff_eq(Vec3::X * 2., 1e-6));
        assert!(layer.center(3).abs_diff_eq(Vec3::NEG_Y, 1e-6));
        assert!(layer.center(5).abs_diff_eq(Vec3::X * 2., 1e-6));
        config.points[0] = Vec3::ZERO;
        assert!(config.validate_for(Emitter).is_err());
        assert!(config.validate_for(Ribbon).is_ok());
    }

    #[test]
    fn disconnected_lines_preserve_gradient_and_drop_stale_segments() {
        let mut layer = Layer::default();
        let mut lines = MagicFxLines::default();
        let config = Geometry::default();
        let draw = |layer: &mut Layer, lines: &MagicFxLines| {
            layer.update(
                Lines,
                &config,
                GeometryFrame {
                    lines: Some(lines),
                    ..FRAME
                },
            )
        };
        lines.line(Vec3::ZERO, Vec3::ZERO, Color::WHITE);
        assert!(!draw(&mut layer, &lines));
        lines.line_gradient(Vec3::ZERO, Vec3::Y, Color::NONE, Color::WHITE);
        lines.line(Vec3::X, Vec3::Z, Color::WHITE);
        assert!(draw(&mut layer, &lines));
        let mesh = layer.meshes.get(&layer.mesh.0).unwrap();
        assert!(
            mesh.indices()
                .unwrap()
                .iter()
                .eq([0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7])
        );
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!()
        };
        assert_eq!(colors[0][3], 0.);
        assert_eq!(colors[2][3], 1.);
        lines.clear();
        assert!(!draw(&mut layer, &lines));
        lines.line(Vec3::Y, Vec3::NEG_Z, Color::WHITE);
        assert!(draw(&mut layer, &lines));
        assert_eq!(layer.vertices().len(), 4);
        assert!(layer.center(1).abs_diff_eq(Vec3::NEG_Z, 1e-6));
    }

    #[test]
    fn a_path_shares_edges_closes_loops_and_keeps_strips_apart() {
        let mut path = MagicFxPath::default();
        let square = [
            Vec3::ZERO,
            Vec3::X * 2.,
            Vec3::new(2., 0., 2.),
            Vec3::Z * 2.,
        ];
        path.begin(true);
        for p in square.into_iter().chain([Vec3::ZERO]) {
            path.point(p, 1., Color::WHITE); // the repeated first point must not add an edge
        }
        path.begin(false);
        for x in [5., 5., 7., f32::NAN] {
            path.point(Vec3::X * x, 0.5, Color::WHITE); // one duplicate and one bad point are dropped
        }
        path.begin(true); // an empty strip draws nothing
        let config = Geometry {
            width: 0.4,
            tile: 3.,
            facing: Facing::Up,
            ..default()
        };
        let mut layer = Layer::default();
        assert!(layer.update(
            Path,
            &config,
            GeometryFrame {
                path: Some(&path),
                ..FRAME
            }
        ));
        let mesh = layer.meshes.get(&layer.mesh.0).unwrap();
        // Five rows around the square, two for the open strip.
        assert_eq!(layer.vertices().len(), 2 * (5 + 2));
        assert_eq!(mesh.indices().unwrap().len(), 6 * (4 + 1));
        assert_eq!(layer.vertices()[0], layer.vertices()[8]);
        assert_eq!(layer.vertices()[1], [0., 0.4, 0.]);
        assert_eq!(layer.vertices()[11], [5., 0.2, 0.]);
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!()
        };
        // Eight metres of loop round to three whole repeats, so the texture has no seam.
        assert_eq!((uvs[0][1], uvs[8][1]), (3., 0.));

        path.clear();
        assert!(!layer.update(
            Path,
            &config,
            GeometryFrame {
                path: Some(&path),
                ..FRAME
            }
        ));
    }

    #[test]
    fn sprite_batches_face_the_camera_and_drop_culled_points() {
        let mut layer = Layer::default();
        let mut sprites = MagicFxSprites::default();
        let config = Geometry {
            width: 2.,
            ..default()
        };
        let draw = |layer: &mut Layer, points: &MagicFxSprites, camera| {
            layer.update(
                Sprites,
                &config,
                GeometryFrame {
                    sprites: Some(points),
                    camera: Some(camera),
                    ..FRAME
                },
            )
        };
        sprites.sprite(Vec3::ZERO, Vec2::ZERO, Color::WHITE);
        sprites.sprite(Vec3::NAN, Vec2::ONE, Color::WHITE);
        assert!(!draw(&mut layer, &sprites, Vec3::X));
        sprites.sprite(
            Vec3::ZERO,
            Vec2::new(0.5, 2.),
            Color::linear_rgb(3., 1., 0.),
        );
        sprites.sprite(Vec3::Z, Vec2::ONE, Color::WHITE);
        assert!(draw(&mut layer, &sprites, Vec3::X));
        assert_eq!(layer.vertices()[0], [0., -2., 0.5]);
        assert_eq!(layer.vertices()[3], [0., 2., -0.5]);
        let handle = layer.mesh.0.id();
        let mesh = layer.meshes.get(handle).unwrap();
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!()
        };
        assert_eq!(colors[3], [3., 1., 0., 1.]);
        assert_eq!(colors[4], [1.; 4]);
        sprites.clear();
        assert!(!draw(&mut layer, &sprites, Vec3::Y));
        sprites.sprite(Vec3::ZERO, Vec2::ONE, Color::WHITE);
        assert!(draw(&mut layer, &sprites, Vec3::Y));
        assert_eq!(layer.mesh.0.id(), handle);
        assert_eq!(
            layer.vertices(),
            &[[-1., 0., 1.], [1., 0., 1.], [-1., 0., -1.], [1., 0., -1.]]
        );
        assert_eq!(
            layer.meshes.get(handle).unwrap().indices().unwrap().len(),
            6
        );
    }

    #[test]
    fn ground_disc_preserves_the_safe_center_when_a_marker_is_reused() {
        let mut layer = Layer::default();
        let config = Geometry {
            radius: 4.,
            inner_radius: 1.5,
            segments: 48,
            decal_offset: 0.065,
            ..default()
        };
        assert!(layer.update(GroundDisc, &config, FRAME));
        let ring = layer.mesh.0.id();
        let pose = layer.pose;
        assert!((pose.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-5));
        let mut min = f32::INFINITY;
        let mut max = 0_f32;
        for &vertex in layer.vertices() {
            let p = pose.transform_point(vertex.into());
            assert!((p.y - 0.065).abs() < 1e-5);
            min = min.min(p.xz().length());
            max = max.max(p.xz().length());
        }
        assert!((min - 1.5).abs() < 1e-5 && (max - 4.).abs() < 1e-5);
        assert!(layer.update(GroundDisc, &config, GeometryFrame { age: 0.9, ..FRAME }));
        assert_eq!(layer.mesh.0.id(), ring);
        let draw = |layer: &mut Layer, hole| {
            layer.update(
                GroundDisc,
                &config,
                GeometryFrame {
                    inner_radius: Some(hole),
                    ..FRAME
                },
            )
        };
        assert!(draw(&mut layer, 0.));
        let disc = layer.meshes.get(&layer.mesh.0).unwrap();
        assert_eq!(disc.indices().unwrap().len(), (48 - 2) * 3);
        assert!(!draw(&mut layer, 4.));
        assert!(!draw(&mut layer, f32::NAN));
        assert!(draw(&mut layer, 2.));
        assert!(
            layer
                .vertices()
                .iter()
                .all(|p| Vec3::from(*p).length() >= 0.5 - 1e-5)
        );
        for bad in [
            Geometry {
                segments: 2,
                ..default()
            },
            Geometry {
                inner_radius: 1.,
                ..default()
            },
        ] {
            assert!(bad.validate_for(GroundDisc).is_err());
        }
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
