//! Shapes projected onto whatever ground lies inside a box. Same technique as Bevy's
//! `ForwardDecal`, but the box covers slopes and stairs that a flat quad would clip.
use bevy::{
    asset::{RenderAssetUsages, uuid_handle},
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    prelude::{
        ColorToComponents, Component, Handle, Image, LinearRgba, Reflect, ReflectDefault, Resource,
        Transform, Vec2, Vec3, Vec3Swizzles, Vec4, Vec4Swizzles,
    },
    render::render_resource::{Extent3d, ShaderType, TextureDimension, TextureFormat},
};
use serde::{Deserialize, Serialize};

/// A footprint on local XZ, in layer units. Directed shapes start at the origin and
/// extend toward local -Z.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GroundShape {
    Disc {
        radius: f32,
    },
    Ring {
        inner: f32,
        outer: f32,
    },
    Lane {
        length: f32,
        half_width: f32,
    },
    /// A circular sector. `half_angle` is in radians, up to a half turn.
    Cone {
        radius: f32,
        half_angle: f32,
    },
    /// A triangle from the origin to a flat far edge.
    Wedge {
        length: f32,
        half_width: f32,
    },
}

impl GroundShape {
    fn valid(self) -> bool {
        let positive = |v: f32| v.is_finite() && v > 0.;
        match self {
            Self::Disc { radius } => positive(radius),
            Self::Ring { inner, outer } => positive(outer) && (0.0..outer).contains(&inner),
            Self::Lane { length, half_width } | Self::Wedge { length, half_width } => {
                positive(length) && positive(half_width)
            }
            Self::Cone { radius, half_angle } => {
                positive(radius) && positive(half_angle) && half_angle <= std::f32::consts::PI
            }
        }
    }

    fn scaled(self, s: f32) -> Self {
        match self {
            Self::Disc { radius } => Self::Disc { radius: radius * s },
            Self::Ring { inner, outer } => Self::Ring {
                inner: inner * s,
                outer: outer * s,
            },
            Self::Lane { length, half_width } => Self::Lane {
                length: length * s,
                half_width: half_width * s,
            },
            Self::Cone { radius, half_angle } => Self::Cone {
                radius: radius * s,
                half_angle,
            },
            Self::Wedge { length, half_width } => Self::Wedge {
                length: length * s,
                half_width: half_width * s,
            },
        }
    }

    /// Distance from a local XZ point to the drawn boundary, negative inside.
    /// Matches the shader, so a game can check its hit test against the picture.
    pub fn signed_distance(self, p: Vec2) -> f32 {
        let p = Vec2::new(p.x.abs(), -p.y);
        match self {
            Self::Disc { radius } => p.length() - radius,
            Self::Ring { inner, outer } => (p.length() - outer).max(inner - p.length()),
            Self::Lane { length, half_width } => {
                let half = Vec2::new(half_width, length * 0.5);
                let q = Vec2::new(p.x, p.y - half.y).abs() - half;
                q.max(Vec2::ZERO).length() + q.max_element().min(0.)
            }
            Self::Cone { radius, half_angle } => {
                let c = Vec2::from(half_angle.sin_cos());
                let side = p.distance(c * p.dot(c).clamp(0., radius));
                let sign = if c.y * p.x - c.x * p.y > 0. { 1. } else { -1. };
                let arc = p.length() - radius;
                // A full circle has no straight sides.
                if half_angle >= std::f32::consts::PI {
                    arc
                } else {
                    arc.max(side * sign)
                }
            }
            Self::Wedge { length, half_width } => {
                let q = Vec2::new(half_width, length);
                let a = p - q * (p.dot(q) / q.dot(q)).clamp(0., 1.);
                let b = p - Vec2::new(p.x.clamp(0., half_width), length);
                let outside = (p.x * q.y - p.y * q.x).max(p.y - length);
                a.length().min(b.length()) * if outside > 0. { 1. } else { -1. }
            }
        }
    }

    // Half extents on XZ and the distance from the origin to the box center along -Z.
    fn bounds(self) -> (Vec2, f32) {
        match self {
            Self::Disc { radius: r }
            | Self::Ring { outer: r, .. }
            | Self::Cone { radius: r, .. } => (Vec2::splat(r), 0.),
            Self::Lane { length, half_width } | Self::Wedge { length, half_width } => {
                (Vec2::new(half_width, length * 0.5), length * 0.5)
            }
        }
    }
}

/// Procedural detail inside a projected shape, sharp at any size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroundPattern {
    #[default]
    None,
    /// Drifting filaments of energy.
    Flow,
    /// A glowing crackle between shifting plates.
    Cracks,
    /// Rising, popping bubbles.
    Bubbles,
    /// Broken crests traveling away from the origin.
    Ripples,
    /// Arrowheads pointing away from the origin.
    Chevrons,
    /// The layer material's texture, tiled across the ground.
    Texture,
    /// Ice facets with feathered needles.
    Frost,
    /// Ground split into plates by a blow at the origin.
    Shatter,
    /// Brushed streaks: around the origin, or along a lane or wedge.
    Streaks,
    /// A knotted rope net.
    Weave,
}

/// Look of a `GroundProjector` layer. Widths are in world units: they stay the same
/// when an effect is scaled, so one recipe serves every size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ground {
    pub shape: GroundShape,
    /// Reach above and below the origin.
    pub height: f32,
    /// Width of the bright line just inside the boundary.
    pub edge: f32,
    /// Color of the line. The rest uses the layer tint.
    pub hot: LinearRgba,
    /// Falloff inward from the boundary, broken up by the noise.
    pub glow: f32,
    /// Falloff outward.
    pub spill: f32,
    /// Brightness of the pattern inside.
    pub body: f32,
    /// How much the shape darkens the ground beneath it, which keeps it readable on snow.
    pub shade: f32,
    pub pattern: GroundPattern,
    /// Size of one pattern cell.
    pub tile: f32,
    pub speed: f32,
    /// Thickness of the moving front, when the cast supplies one.
    pub front: f32,
    /// Falloff behind the front: positive toward the origin, negative away from it.
    pub wake: f32,
    /// Surfaces steeper than this normal height are left alone (0 paints walls).
    pub slope: f32,
}

impl Default for Ground {
    fn default() -> Self {
        Self {
            shape: GroundShape::Disc { radius: 1. },
            height: 2.5,
            edge: 0.07,
            hot: LinearRgba::WHITE,
            glow: 0.4,
            spill: 0.1,
            body: 0.3,
            shade: 0.35,
            pattern: GroundPattern::None,
            tile: 0.8,
            speed: 1.,
            front: 0.08,
            wake: 0.5,
            slope: 0.45,
        }
    }
}

impl Ground {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !self.shape.valid() {
            return Err("geometry.ground.shape needs finite positive sizes, inner < outer and half_angle <= PI".into());
        }
        for (field, value) in [
            ("height", self.height),
            ("tile", self.tile),
            ("front", self.front),
        ] {
            if !value.is_finite() || value <= 0. {
                return Err(format!(
                    "geometry.ground.{field} must be finite and positive"
                ));
            }
        }
        for (field, value) in [
            ("edge", self.edge),
            ("glow", self.glow),
            ("spill", self.spill),
            ("body", self.body),
        ] {
            if !value.is_finite() || value < 0. {
                return Err(format!(
                    "geometry.ground.{field} must be finite and nonnegative"
                ));
            }
        }
        for (field, value) in [("shade", self.shade), ("slope", self.slope)] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("geometry.ground.{field} must be in 0..=1"));
            }
        }
        if !self.speed.is_finite() || !self.wake.is_finite() || !self.hot.to_vec4().is_finite() {
            return Err("geometry.ground speed, wake and hot must be finite".into());
        }
        Ok(())
    }

    /// Stretch a unit cube over the shape and return the matching shader inputs.
    /// `pose` is relative to a root with world scale `parent`.
    pub(crate) fn project(
        &self,
        cast: Option<&MagicFxGround>,
        parent: Vec3,
        pose: &mut Transform,
        age: f32,
    ) -> Option<GroundUniforms> {
        let world = parent * pose.scale;
        let shape = cast
            .and_then(|c| c.shape)
            .unwrap_or(self.shape)
            .scaled(world.x.abs());
        if !shape.valid() || !world.is_finite() || world.y == 0. || parent.min_element() <= 0. {
            return None;
        }
        let (half, center) = shape.bounds();
        // The falloff is under half a percent by here.
        let margin = self.spill * 5. + 0.1;
        let height = self.height * world.y.abs();
        let size = 2. * Vec3::new(half.x + margin, height, half.y + margin);
        pose.translation += pose.rotation * Vec3::new(0., 0., -center) / parent;
        pose.scale = size / parent;
        let (kind, a, b, turn) = match shape {
            GroundShape::Disc { radius } => (0, radius, 0., 0.),
            GroundShape::Ring { inner, outer } => (1, outer, inner, 0.),
            GroundShape::Lane { length, half_width } => (2, length, half_width, 0.),
            GroundShape::Cone { radius, half_angle } => (3, radius, 0., half_angle),
            GroundShape::Wedge { length, half_width } => (4, length, half_width, 0.),
        };
        let front = cast.and_then(|c| c.front).filter(|f| f.is_finite());
        let surface = cast.and_then(|c| c.surface).filter(|y| y.is_finite());
        Some(GroundUniforms {
            size: Vec4::new(a, b, turn.sin(), turn.cos()),
            tint: LinearRgba::WHITE,
            hot: self.hot,
            kind,
            pattern: self.pattern as u32,
            half_height: height,
            center,
            edge: self.edge,
            glow: self.glow,
            spill: self.spill,
            body: self.body,
            shade: self.shade,
            tile: self.tile,
            clock: cast.and_then(|c| c.clock).unwrap_or(age) * self.speed,
            has_front: front.is_some().into(),
            front: front.unwrap_or(0.),
            front_width: self.front,
            wake: self.wake,
            slope: self.slope,
            has_surface: surface.is_some().into(),
            surface: surface.unwrap_or(0.),
            body_count: 0,
            bodies: [Vec4::ZERO; BODIES],
        })
    }
}

/// Attach to an effect root to size its `GroundProjector` layers per cast.
/// `None` keeps the recipe's value.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct MagicFxGround {
    pub shape: Option<GroundShape>,
    /// Position of a bright moving front, from the origin (0) to the far boundary (1).
    /// Hidden when `None`.
    pub front: Option<f32>,
    /// Seconds for the pattern, usually a shared game clock. Defaults to the layer's age,
    /// which restarts whenever a repeating effect loops.
    pub clock: Option<f32>,
    /// World height of a translucent surface to paint, such as water. The depth prepass
    /// only sees the bed underneath. Ground above this height is painted as usual.
    pub surface: Option<f32>,
}

/// GPU layout shared with `shaders/ground.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
#[reflect(Default)]
pub struct GroundUniforms {
    size: Vec4,
    pub(crate) tint: LinearRgba,
    hot: LinearRgba,
    kind: u32,
    pattern: u32,
    half_height: f32,
    center: f32,
    edge: f32,
    glow: f32,
    spill: f32,
    body: f32,
    shade: f32,
    tile: f32,
    clock: f32,
    has_front: u32,
    front: f32,
    front_width: f32,
    wake: f32,
    slope: f32,
    has_surface: u32,
    surface: f32,
    body_count: u32,
    bodies: [Vec4; BODIES],
}

const BODIES: usize = 12;

/// Actors that ground shapes should not paint. Refill before `MagicFxSet` each frame.
/// The depth prepass can't tell a shoulder from the floor.
#[derive(Resource, Default)]
pub struct MagicFxBodies(Vec<Vec4>);

impl MagicFxBodies {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// World position of the feet, and how far limbs and weapons reach around them.
    pub fn body(&mut self, feet: Vec3, reach: f32) {
        if feet.is_finite() && reach > 0. {
            self.0.push(feet.extend(reach));
        }
    }
}

impl GroundUniforms {
    /// Keep the closest bodies that can overlap a box around `center`.
    pub(crate) fn avoid(&mut self, bodies: &MagicFxBodies, center: Vec3, extent: f32) {
        let mut near = [(f32::INFINITY, Vec4::ZERO); BODIES];
        for &body in &bodies.0 {
            let away = center.xz().distance(body.xz()) - body.w;
            if away < extent && away < near[BODIES - 1].0 {
                let at = near.partition_point(|n| n.0 <= away);
                near[at..].rotate_right(1);
                near[at] = (away, body);
            }
        }
        self.body_count = near.iter().filter(|n| n.0.is_finite()).count() as u32;
        self.bodies = near.map(|n| n.1);
    }
}

/// Shared by every projected layer. See `field`.
pub(crate) const FIELD_HANDLE: Handle<Image> = uuid_handle!("0b7de5a4-6c1f-4f7e-9d2a-3a86c0f41e75");

/// A seamless tile of the noise the ground shader is built from. Sampling it costs far
/// less than evaluating it, and its mips keep distant patterns from shimmering.
pub(crate) fn field() -> Image {
    const SIDE: usize = 512;
    let hash = |x: i32, y: i32, period: i32, seed: u32| {
        let cell = (y.rem_euclid(period) * period + x.rem_euclid(period)) as u32;
        let mut n = (cell ^ seed.wrapping_mul(0x9e3779b9)).wrapping_mul(0x85ebca6b);
        n = (n ^ (n >> 13)).wrapping_mul(0xc2b2ae35);
        ((n ^ (n >> 16)) & 0xffffff) as f32 / 16777215.
    };
    let noise = |p: Vec2, period: i32, seed: u32| {
        let cell = p.floor();
        let t = p - cell;
        let t = t * t * t * (t * (t * 6. - 15.) + 10.);
        let at = |x, y| hash(cell.x as i32 + x, cell.y as i32 + y, period, seed);
        let row = |y| at(0, y) + (at(1, y) - at(0, y)) * t.x;
        row(0) + (row(1) - row(0)) * t.y
    };
    // Distance to the nearest border between plates, and the plate's random value.
    let plate = |p: Vec2| {
        let cell = p.floor();
        let seat = |g: Vec2| {
            let c = cell + g;
            let at = |seed| hash(c.x as i32, c.y as i32, 8, seed);
            (
                g + 0.1 + 0.8 * Vec2::new(at(11), at(12)) - (p - cell),
                at(13),
            )
        };
        let around = |reach: i32| {
            (-reach..=reach)
                .flat_map(move |y| (-reach..=reach).map(move |x| Vec2::new(x as f32, y as f32)))
        };
        let home = around(1)
            .min_by(|a, b| {
                seat(*a)
                    .0
                    .length_squared()
                    .total_cmp(&seat(*b).0.length_squared())
            })
            .unwrap();
        let (near, id) = seat(home);
        let border = around(2)
            .map(|g| seat(home + g).0)
            .filter(|r| r.distance_squared(near) > 1e-5)
            .map(|r| (0.5 * (near + r)).dot((r - near).normalize()))
            .fold(8., f32::min);
        Vec2::new(border, id)
    };
    let mut level: Vec<Vec4> = (0..SIDE * SIDE)
        .map(|i| {
            let uv = (Vec2::new((i % SIDE) as f32, (i / SIDE) as f32) + 0.5) / SIDE as f32;
            let octaves = 0.53 * noise(uv * 8., 8, 2)
                + 0.265 * noise(uv * 16., 16, 3)
                + 0.1325 * noise(uv * 32., 32, 4);
            let plate = plate(uv * 8.);
            Vec4::new(noise(uv * 32., 32, 1), octaves, plate.x, plate.y)
        })
        .collect();
    let mut data = Vec::with_capacity(SIDE * SIDE * 8 * 4 / 3);
    let mut side = SIDE;
    let mut mips = 0;
    loop {
        data.extend(
            level
                .iter()
                .flat_map(|v| v.to_array())
                .flat_map(|v| half(v).to_le_bytes()),
        );
        mips += 1;
        if side == 1 {
            break;
        }
        let from = |x: usize, y: usize| level[y * side + x];
        level = (0..side * side / 4)
            .map(|i| {
                let (x, y) = (i % (side / 2) * 2, i / (side / 2) * 2);
                (from(x, y) + from(x + 1, y) + from(x, y + 1) + from(x + 1, y + 1)) / 4.
            })
            .collect();
        side /= 2;
    }
    let size = Extent3d {
        width: SIDE as u32,
        height: SIDE as u32,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_uninit(
        size,
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = mips;
    image.data = Some(data);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

// Every value here is in 0..2, so there are no infinities to handle and tiny ones round to zero.
fn half(v: f32) -> u16 {
    let bits = v.max(0.).to_bits();
    let exponent = (bits >> 23) as i32 - 112;
    if exponent <= 0 {
        0
    } else {
        ((exponent as u32) << 10 | (bits >> 13 & 0x3ff)) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    const SHAPES: [GroundShape; 7] = [
        GroundShape::Disc { radius: 2.9 },
        GroundShape::Ring {
            inner: 5.1,
            outer: 6.,
        },
        GroundShape::Lane {
            length: 13.,
            half_width: 1.1,
        },
        GroundShape::Cone {
            radius: 2.6,
            half_angle: 0.6,
        },
        GroundShape::Cone {
            radius: 2.6,
            half_angle: 2.4,
        },
        GroundShape::Cone {
            radius: 2.6,
            half_angle: PI,
        },
        GroundShape::Wedge {
            length: 8.,
            half_width: 2.5,
        },
    ];

    // Written the way a hit test is, not as a distance.
    fn contains(shape: GroundShape, p: Vec2) -> bool {
        let (r, forward) = (p.length(), -p.y);
        match shape {
            GroundShape::Disc { radius } => r <= radius,
            GroundShape::Ring { inner, outer } => (inner..=outer).contains(&r),
            GroundShape::Lane { length, half_width } => {
                (0.0..=length).contains(&forward) && p.x.abs() <= half_width
            }
            GroundShape::Cone { radius, half_angle } => {
                r <= radius && forward >= r * half_angle.cos()
            }
            GroundShape::Wedge { length, half_width } => {
                (0.0..=length).contains(&forward) && p.x.abs() <= half_width * forward / length
            }
        }
    }

    #[test]
    fn the_drawn_boundary_agrees_with_a_hit_test_everywhere() {
        for shape in SHAPES {
            for i in 0..160 {
                for j in 0..320 {
                    let p = Vec2::new(i as f32 * 0.1 - 8.03, j as f32 * 0.1 - 16.07);
                    let d = shape.signed_distance(p);
                    if d.abs() > 1e-4 {
                        assert_eq!(d < 0., contains(shape, p), "{shape:?} at {p}: {d}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_scaled_and_turned_box_covers_its_shape_and_keeps_line_widths() {
        let parent = Vec3::new(2., 1., 2.);
        for shape in SHAPES {
            let look = Ground {
                shape,
                ..Ground::default()
            };
            let mut pose = Transform::from_xyz(3., 0.5, -1.)
                .with_rotation(bevy::prelude::Quat::from_rotation_y(FRAC_PI_2));
            let start = pose;
            let uniforms = look.project(None, parent, &mut pose, 0.).unwrap();
            assert_eq!(
                (uniforms.edge, uniforms.size.x),
                (
                    look.edge,
                    shape.scaled(2.).bounds().0.y * if uniforms.center > 0. { 2. } else { 1. }
                )
            );
            for i in 0..80 {
                for j in 0..160 {
                    let p = Vec2::new(i as f32 * 0.2 - 8., j as f32 * 0.2 - 16.);
                    if contains(shape, p) {
                        let world = parent * start.transform_point(Vec3::new(p.x, 0., p.y));
                        // Undo the pose the way the GPU's unit cube is stretched.
                        let local = pose.rotation.inverse() * (world - parent * pose.translation)
                            / (parent * pose.scale);
                        assert!(
                            local.abs().max_element() <= 0.5,
                            "{shape:?} at {p}: {local}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_cast_overrides_the_recipe_and_bad_values_hide_the_layer() {
        let look = Ground::default();
        let at = |cast: MagicFxGround| {
            look.project(Some(&cast), Vec3::ONE, &mut Transform::default(), 0.25)
        };
        let lane = GroundShape::Lane {
            length: 6.,
            half_width: 1.,
        };
        let cast = MagicFxGround {
            shape: Some(lane),
            front: Some(0.4),
            clock: Some(9.),
            surface: Some(-2.),
        };
        let uniforms = at(cast).unwrap();
        assert_eq!(
            (
                uniforms.size.x,
                uniforms.size.y,
                uniforms.front,
                uniforms.clock,
                uniforms.surface
            ),
            (6., 1., 0.4, 9., -2.)
        );
        let plain = at(MagicFxGround::default()).unwrap();
        assert_eq!(
            (plain.has_front, plain.has_surface, plain.clock),
            (0, 0, 0.25)
        );
        for shape in [
            GroundShape::Disc { radius: 0. },
            GroundShape::Disc { radius: f32::NAN },
            GroundShape::Ring {
                inner: 2.,
                outer: 2.,
            },
            GroundShape::Cone {
                radius: 1.,
                half_angle: 4.,
            },
        ] {
            assert!(
                at(MagicFxGround {
                    shape: Some(shape),
                    ..cast
                })
                .is_none(),
                "{shape:?}"
            );
            assert!(Ground { shape, ..look }.validate().is_err(), "{shape:?}");
        }
        assert!(
            look.project(None, Vec3::ZERO, &mut Transform::default(), 0.)
                .is_none()
        );
    }

    #[test]
    fn a_crowded_mark_avoids_its_closest_bodies_and_ignores_distant_ones() {
        let mut bodies = MagicFxBodies::default();
        bodies.body(Vec3::X * 40., 1.);
        bodies.body(Vec3::NAN, 1.);
        for i in (0..20).rev() {
            bodies.body(Vec3::new(0., 1., 0.2 * i as f32), 1.);
        }
        let mut uniforms = GroundUniforms::default();
        uniforms.avoid(&bodies, Vec3::ZERO, 5.);
        assert_eq!(uniforms.body_count, 12);
        for (i, body) in uniforms.bodies.iter().enumerate() {
            assert_eq!(*body, Vec4::new(0., 1., 0.2 * i as f32, 1.));
        }
        uniforms.avoid(&MagicFxBodies::default(), Vec3::ZERO, 5.);
        assert_eq!(uniforms.body_count, 0);
    }

    #[test]
    fn the_noise_tile_wraps_without_a_seam() {
        let image = field();
        let data = image.data.as_ref().unwrap();
        let texel = |x: usize, y: usize, channel: usize| {
            let i = (y * 512 + x) * 8 + channel * 2;
            let bits = u16::from_le_bytes([data[i], data[i + 1]]);
            if bits == 0 {
                0.
            } else {
                (1. + f32::from(bits & 0x3ff) / 1024.) * 2f32.powi(i32::from(bits >> 10) - 15)
            }
        };
        // Plate values jump at borders by design; the other channels are continuous.
        for channel in 0..3 {
            let step = |a: (usize, usize), b: (usize, usize)| {
                (texel(a.0, a.1, channel) - texel(b.0, b.1, channel)).abs()
            };
            let inside = (0..512)
                .map(|i| step((255, i), (256, i)))
                .fold(0., f32::max);
            let seam = (0..512)
                .map(|i| step((511, i), (0, i)).max(step((i, 511), (i, 0))))
                .fold(0., f32::max);
            assert!(
                seam < inside * 2.,
                "channel {channel}: seam {seam}, inside {inside}"
            );
        }
    }
}
