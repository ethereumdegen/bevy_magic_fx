//! Authoring data and resolution. Compiled variants share immutable layer data across casts.
use std::{sync::Arc, time::Duration};

use bevy::{platform::collections::HashMap, prelude::*};
use bevy_materialize::prelude::GenericMaterial;
use serde::{Deserialize, Serialize};

use crate::{
    euler_transform::EulerTransform,
    geometry::{Geometry, needs_mesh},
    magicfx_material::FxSurface,
    tracks::Tracks,
};

#[derive(Debug, Clone, Default, Asset, TypePath, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MagicFxVariantManifest {
    pub magic_fx_instances: Vec<MagicFxInstanceManifest>,
    /// One cycle in seconds. If omitted, use the last layer or event.
    pub max_time: Option<f32>,
    pub repeating: bool,
    pub events: Vec<FxEvent>,
}

/// A marker, an embedded one-shot, or both. Names are keys in the caller's recipe map.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxEvent {
    pub time: f32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub spawn: String,
    #[serde(default = "one")]
    pub count: u16,
    #[serde(default)]
    pub interval: f32,
}

fn one() -> u16 {
    1
}
fn linear() -> EaseFunction {
    EaseFunction::Linear
}

/// Symmetric random offsets in local units and Euler radians, a fractional size variation,
/// and a positive delay in seconds. Sampled once per layer from the cast seed.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Variation {
    pub translation: Vec3,
    pub rotation: Vec3,
    pub scale: f32,
    pub delay: f32,
}

/// Revolve a mesh's keyed local translation around Y, from +X toward +Z.
/// Copies share tracks but have independent seeded variation. Integer turns
/// and integer spin ratios make a closed loop when the end keys match.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revolve {
    #[serde(default = "one")]
    pub count: u16,
    /// Initial azimuth and separation between copies, in radians.
    #[serde(default)]
    pub phase: f32,
    #[serde(default)]
    pub step: f32,
    /// Revolutions over this layer's lifetime, plus up to this many whole
    /// turns either way per copy (keeps repeating groups seamless).
    pub turns: f32,
    #[serde(default)]
    pub turn_spread: u16,
    /// Fractional variation of keyed height and vertical bob amplitude.
    #[serde(default)]
    pub height_spread: f32,
    #[serde(default)]
    pub bob: f32,
    /// YXZ rotation per radian of travel, and rocking amplitude in radians.
    #[serde(default)]
    pub spin: Vec3,
    #[serde(default)]
    pub wobble: Vec3,
}

/// Analytic motion relative to a mesh's keyed origin, in seconds and local units.
/// Revolve copies launch along their initial azimuth; acceleration stays in
/// root space. A floor clips descending pieces without accumulating state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ballistic {
    pub velocity: Vec3,
    /// Independent symmetric ranges around the initial velocity, per cast and copy.
    #[serde(default)]
    pub spread: Vec3,
    pub acceleration: Vec3,
    pub floor: Option<f32>,
    /// Aim local +Y along the flight, preserving authored rotation as an offset.
    #[serde(default)]
    pub align: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagicFxInstanceManifest {
    pub shader_variant_name: String,
    #[serde(default)]
    pub mesh_name: String,
    #[serde(default)]
    pub fx_style: MagicFxStyle,
    #[serde(default)]
    pub start_time_offset: f32,
    pub end_time_offset: f32,
    #[serde(default)]
    pub start_transform: EulerTransform,
    #[serde(default)]
    pub end_transform: EulerTransform,
    #[serde(default = "linear")]
    pub transform_easing_function: EaseFunction,
    pub start_tint_color: Option<Color>,
    pub end_tint_color: Option<Color>,
    #[serde(default = "linear")]
    pub color_easing_function: EaseFunction,
    #[serde(default)]
    pub tracks: Tracks,
    #[serde(default)]
    pub geometry: Geometry,
    pub surface: Option<FxSurface>,
    #[serde(default)]
    pub variation: Variation,
    pub revolve: Option<Revolve>,
    pub ballistic: Option<Ballistic>,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, Component, Eq, PartialEq, Hash)]
pub enum MagicFxStyle {
    #[default]
    Standard,
    Billboard,
    BillboardVertically,
    Beam,
    Trail,
    Ribbon,
    Lightning,
    Arc,
    Orbit,
    Emitter,
    GroundDecal,
    GroundDisc,
    Lines,
    Sprites,
    /// Paint `geometry.ground` onto the scene. Needs `DepthPrepass` on the camera.
    GroundProjector,
    /// Continuous strips through the points of a `MagicFxPath` on the root.
    Path,
}

#[derive(Debug, Clone)]
pub struct MagicFxVariant {
    pub magic_fx_instances: Arc<[MagicFxInstance]>,
    pub duration: Duration,
    pub repeating: bool,
    pub(crate) markers: Arc<[(f64, Arc<str>)]>,
}

#[derive(Debug, Clone)]
pub struct MagicFxInstance {
    pub mesh_handle: Handle<Mesh>,
    pub shader_material_handle: Handle<GenericMaterial>,
    pub layer: Arc<MagicFxInstanceManifest>,
    /// Absolute start in the root timeline before per-cast randomization.
    pub start: f32,
    // Evaluate per-copy constants once, not on every frame of every cast.
    pub(crate) phase: f32,
    pub(crate) travel: f32,
    pub(crate) height_scale: f32,
}

impl MagicFxInstanceManifest {
    pub fn validate(&self) -> Result<(), String> {
        let start = self.start_time_offset;
        let end = self.end_time_offset;
        if !start.is_finite() || start < 0. || !end.is_finite() || end <= start {
            return Err("expected finite times with 0 <= start < end".into());
        }
        for t in [&self.start_transform, &self.end_transform] {
            if !t.translation.is_finite() || !t.rotation.is_finite() || !t.scale.is_finite() {
                return Err("non-finite transform".into());
            }
        }
        for color in [self.start_tint_color, self.end_tint_color]
            .into_iter()
            .flatten()
        {
            if !color
                .to_linear()
                .to_f32_array()
                .iter()
                .all(|x| x.is_finite())
            {
                return Err("non-finite tint".into());
            }
        }
        let v = self.variation;
        if !v.translation.is_finite()
            || !v.rotation.is_finite()
            || !(0.0..=1.0).contains(&v.scale)
            || !v.delay.is_finite()
            || v.delay < 0.
        {
            return Err("invalid variation (scale must be in 0..=1 and delay nonnegative)".into());
        }
        if let Some(r) = self.revolve
            && (r.count == 0
                || !r.phase.is_finite()
                || !r.step.is_finite()
                || !r.turns.is_finite()
                || !r.bob.is_finite()
                || !(0.0..=1.).contains(&r.height_spread)
                || !r.spin.is_finite()
                || !r.wobble.is_finite())
        {
            return Err("invalid revolve (positive count, finite motion and height_spread in 0..=1 required)".into());
        }
        if let Some(b) = self.ballistic {
            if self.fx_style != MagicFxStyle::Standard {
                return Err("ballistic motion requires a Standard mesh layer".into());
            }
            if !b.velocity.is_finite()
                || !b.spread.is_finite()
                || b.spread.min_element() < 0.
                || !b.acceleration.is_finite()
                || b.floor.is_some_and(|f| !f.is_finite())
            {
                return Err(
                    "invalid ballistic motion (finite values and nonnegative spread required)"
                        .into(),
                );
            }
        }
        self.tracks.validate_window(start, end)?;
        self.geometry.validate_for(self.fx_style)?;
        if let Some(surface) = &self.surface {
            surface.validate()?;
        }
        Ok(())
    }
}

impl MagicFxVariant {
    pub fn from_manifest(
        manifest: &MagicFxVariantManifest,
        meshes: &HashMap<String, Handle<Mesh>>,
        materials: &HashMap<String, Handle<GenericMaterial>>,
    ) -> Result<Self, String> {
        Self::compose(manifest, &HashMap::default(), meshes, materials)
    }

    /// Resolve a graph once. Flattening nested timelines makes seeking and replay independent
    /// of previous frames, and keeps all children attached to a single despawnable root.
    pub fn compose(
        manifest: &MagicFxVariantManifest,
        recipes: &HashMap<String, MagicFxVariantManifest>,
        meshes: &HashMap<String, Handle<Mesh>>,
        materials: &HashMap<String, Handle<GenericMaterial>>,
    ) -> Result<Self, String> {
        let mut compiler = Compiler {
            recipes,
            meshes,
            materials,
            stack: Vec::new(),
            layers: Vec::new(),
            markers: Vec::new(),
            budget: 16384,
        };
        let length = compiler.expand(manifest, 0.)?;
        let duration = Duration::try_from_secs_f32(length).map_err(|_| "invalid duration")?;
        if duration.is_zero() {
            return Err("effect duration must be positive".into());
        }
        compiler.markers.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self {
            magic_fx_instances: compiler.layers.into(),
            duration,
            repeating: manifest.repeating,
            markers: compiler.markers.into(),
        })
    }
}

struct Compiler<'a> {
    recipes: &'a HashMap<String, MagicFxVariantManifest>,
    meshes: &'a HashMap<String, Handle<Mesh>>,
    materials: &'a HashMap<String, Handle<GenericMaterial>>,
    stack: Vec<&'a str>,
    layers: Vec<MagicFxInstance>,
    markers: Vec<(f64, Arc<str>)>,
    budget: usize,
}

impl<'a> Compiler<'a> {
    fn charge(&mut self, amount: usize) -> Result<(), String> {
        self.budget = self
            .budget
            .checked_sub(amount)
            .ok_or("expanded timeline exceeds 16384 layers/events")?;
        Ok(())
    }

    fn expand(&mut self, recipe: &'a MagicFxVariantManifest, base: f32) -> Result<f32, String> {
        let mut length = 0_f32;
        for (i, layer) in recipe.magic_fx_instances.iter().enumerate() {
            layer.validate().map_err(|e| format!("layer {i}: {e}"))?;
            let count = layer.revolve.map_or(1, |r| r.count);
            self.charge(usize::from(count))?;
            let mesh_handle = if layer.mesh_name.is_empty() && !needs_mesh(layer.fx_style) {
                Handle::default()
            } else {
                self.meshes
                    .get(&layer.mesh_name)
                    .ok_or_else(|| format!("layer {i}: unknown mesh '{}'", layer.mesh_name))?
                    .clone()
            };
            let shader_material_handle = self
                .materials
                .get(&layer.shader_variant_name)
                .ok_or_else(|| {
                    format!(
                        "layer {i}: unknown material '{}'",
                        layer.shader_variant_name
                    )
                })?
                .clone();
            length = length.max(layer.end_time_offset + layer.variation.delay);
            let mut instance = MagicFxInstance {
                mesh_handle,
                shader_material_handle,
                start: base + layer.start_time_offset,
                layer: Arc::new(layer.clone()),
                phase: 0.,
                travel: 0.,
                height_scale: 1.,
            };
            if let Some(motion) = &layer.revolve {
                self.layers.reserve(usize::from(count));
                for copy in 0..count {
                    instance.phase = motion.phase + f32::from(copy) * motion.step;
                    // Correlating speed or height with azimuth compresses the group
                    // into a single arc as it turns. Keep both channels independent.
                    let seed = self.layers.len() as u64;
                    let spread = |i| 2. * crate::magic_fx::random(seed, i) - 1.;
                    let turns = motion.turns + (spread(0) * f32::from(motion.turn_spread)).round();
                    instance.travel = std::f32::consts::TAU * turns;
                    instance.height_scale = 1. + motion.height_spread * spread(1);
                    if !instance.travel.is_finite() || !instance.phase.is_finite() {
                        return Err(format!("layer {i}: revolving motion overflow"));
                    }
                    if copy + 1 < count {
                        self.layers.push(instance.clone());
                    }
                }
            }
            self.layers.push(instance);
        }
        for (i, event) in recipe.events.iter().enumerate() {
            if event.count == 0
                || !event.time.is_finite()
                || event.time < 0.
                || !event.interval.is_finite()
                || event.interval < 0.
                || (event.name.is_empty() && event.spawn.is_empty())
            {
                return Err(format!(
                    "event {i}: expected name or spawn, positive count and finite nonnegative times"
                ));
            }
            self.charge(event.count as usize)?;
            let name = (!event.name.is_empty()).then(|| Arc::<str>::from(event.name.as_str()));
            for n in 0..event.count {
                let t = event.time + n as f32 * event.interval;
                if let Some(name) = &name {
                    let time = Duration::try_from_secs_f32(base + t)
                        .map_err(|_| format!("event {i}: invalid time"))?;
                    self.markers.push((time.as_secs_f64(), name.clone()));
                }
                let mut end = t;
                if !event.spawn.is_empty() {
                    let key = event.spawn.as_str();
                    if self.stack.contains(&key) || self.stack.len() >= 32 {
                        return Err(format!("event {i}: cycle or nesting limit at '{key}'"));
                    }
                    let child = self
                        .recipes
                        .get(key)
                        .ok_or_else(|| format!("event {i}: missing recipe '{key}'"))?;
                    self.stack.push(key);
                    // The parent's clock controls repeats. Each trigger plays one cycle.
                    end += self
                        .expand(child, base + t)
                        .map_err(|e| format!("event {i} '{key}': {e}"))?;
                    self.stack.pop();
                }
                length = length.max(end);
            }
        }
        let duration = recipe.max_time.unwrap_or(length);
        if !duration.is_finite() || duration <= 0. || duration + 1e-6 < length {
            return Err(format!(
                "expected positive finite duration covering {length}s, got {duration}s"
            ));
        }
        Ok(duration)
    }
}
