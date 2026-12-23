//! Runtime controls, timeline messages and layer sampling.
#[cfg(test)]
mod tests;
use std::{any::TypeId, sync::Arc, time::Duration};

use bevy::{light::NotShadowCaster, platform::collections::HashSet, prelude::*};
use bevy_materialize::{generic_material::GenericMaterial3d, prelude::GenericMaterial};

use crate::{
    geometry::{
        GeometryFrame, GeometryState, MagicFxLines, MagicFxPath, MagicFxSprites, MagicFxTrajectory,
    },
    ground::{MagicFxBodies, MagicFxGround},
    magic_fx_beam::MagicFxBeamComponent,
    magic_fx_variant::{MagicFxInstance, MagicFxStyle, MagicFxVariant, Variation},
    magicfx_material::{MagicFxMaterial, MagicFxMaterialUniforms, project},
    util::{lerp_colors, lerp_euler_transforms},
};

/// Spawn on an effect root. Use `ChildOf` or `from_entity` for a bone or socket.
/// Casts share compiled recipes; each has its own clock, seed and material animation.
#[derive(Component)]
#[require(Transform, Visibility)]
pub struct MagicFx {
    variant: MagicFxVariant,
    elapsed: f64,
    started: bool,
    seeked: bool,
    discontinuity: bool,
    paused: bool,
    speed: f32,
    color: LinearRgba,
    intensity: f32,
    radius: f32,
    sweep: Option<f32>,
    inner_radius: Option<f32>,
    seed: u64,
    source: Option<Entity>,
    target: Option<Entity>,
    fade: Option<(f64, f64)>,
}

impl MagicFx {
    pub fn new(variant: MagicFxVariant) -> Self {
        Self {
            variant,
            elapsed: 0.,
            started: false,
            seeked: false,
            discontinuity: false,
            paused: false,
            speed: 1.,
            color: LinearRgba::WHITE,
            intensity: 1.,
            radius: 1.,
            sweep: None,
            inner_radius: None,
            seed: 0,
            source: None,
            target: None,
            fade: None,
        }
    }
    pub fn with_color(mut self, color: Color) -> Self {
        self.set_color(color);
        self
    }
    pub fn with_intensity(mut self, intensity: f32) -> Self {
        assert!(intensity.is_finite() && intensity >= 0.);
        self.intensity = intensity;
        self
    }
    pub fn with_radius(mut self, radius: f32) -> Self {
        assert!(radius.is_finite() && radius >= 0.);
        self.radius = radius;
        self
    }
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
    pub fn with_speed(mut self, speed: f32) -> Self {
        self.set_speed(speed);
        self
    }
    pub fn looping(mut self) -> Self {
        self.variant.repeating = true;
        self
    }
    pub fn from_entity(mut self, entity: Entity) -> Self {
        self.source = Some(entity);
        self
    }
    pub fn to_entity(mut self, entity: Entity) -> Self {
        self.target = Some(entity);
        self
    }
    pub fn at(mut self, age: Duration) -> Self {
        self.seek(age);
        self
    }
    /// Replace the root tint without restarting the effect.
    pub fn set_color(&mut self, color: Color) {
        self.color = color.to_linear();
    }
    /// Sample Trail layers as a sector from local -Z around +Y, measured in
    /// signed radians back from the blade. `None` restores linear motion.
    /// A sweep takes precedence over trajectory and recorded position history.
    pub fn set_sweep(&mut self, radians: Option<f32>) {
        self.sweep = radians;
    }
    /// Override the local hole radius of GroundDisc layers, for example on
    /// a reused warning marker. Zero fills the disc; None uses the recipe.
    /// Non-finite, negative or oversized holes hide the affected layer.
    pub fn set_inner_radius(&mut self, radius: Option<f32>) {
        self.inner_radius = radius;
    }
    pub fn set_speed(&mut self, speed: f32) {
        assert!(speed.is_finite() && speed >= 0.);
        self.speed = speed;
    }
    pub fn pause(&mut self) {
        self.paused = true;
    }
    pub fn resume(&mut self) {
        self.paused = false;
    }
    pub fn is_paused(&self) -> bool {
        self.paused
    }
    pub fn duration(&self) -> Duration {
        self.variant.duration
    }
    pub fn position(&self) -> Duration {
        Duration::from_secs_f64(self.elapsed)
    }
    /// Seek without replaying intervening markers. A paused one-shot can inspect its last frame.
    pub fn seek(&mut self, age: Duration) {
        self.elapsed = self.wrap(age.as_secs_f64());
        self.seeked = true;
    }
    /// Fade in virtual seconds independently of playback speed, even while paused.
    pub fn stop(&mut self, fade: Duration) {
        let seconds = fade.as_secs_f64();
        self.fade = Some((seconds, seconds));
    }
    fn wrap(&self, time: f64) -> f64 {
        let duration = self.duration().as_secs_f64();
        if self.variant.repeating {
            time % duration
        } else {
            time.min(duration)
        }
    }
    fn advance(&mut self, delta: f64, mut emit: impl FnMut(Arc<str>)) -> bool {
        if let Some((remaining, _)) = &mut self.fade {
            *remaining -= delta;
            if *remaining <= 0. {
                return false;
            }
        }
        let first = !self.started;
        self.started = true;
        self.discontinuity = std::mem::take(&mut self.seeked);
        if self.discontinuity {
            return true;
        }
        let step = if first || self.paused {
            0.
        } else {
            delta * self.speed as f64
        };
        let end = self.elapsed + step;
        let length = self.duration().as_secs_f64();
        if !self.variant.markers.is_empty() && (first || step > 0.) {
            // Catch up across loop boundaries, but limit a pathological clock jump or
            // nanosecond loop to the most recent 64 cycles rather than starving the app.
            let cycles = if self.variant.repeating {
                (end / length) as u64
            } else {
                0
            };
            for cycle in cycles.saturating_sub(63)..=cycles {
                for (time, name) in self.variant.markers.iter() {
                    let at = cycle as f64 * length + time;
                    if (first || at > self.elapsed) && at <= end {
                        emit(name.clone());
                    }
                }
            }
        }
        self.discontinuity = self.variant.repeating && end >= length;
        self.elapsed = self.wrap(end);
        self.variant.repeating || self.paused || end <= length
    }
}

#[derive(Component)]
pub struct MagicFxBillboardTarget {}

/// Put this on a layer to take over its transform while retaining timing and materials.
#[derive(Component)]
pub struct MagicFxNoAutoTransform;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MagicFxSet;

#[derive(Message, Debug, Clone)]
pub struct MagicFxInstanceChildAdded {
    pub parent: Entity,
    pub child: Entity,
    pub index: usize,
}

#[derive(Message, Debug, Clone)]
pub struct MagicFxMarker {
    pub root: Entity,
    pub name: Arc<str>,
}

#[derive(Component)]
struct Layer {
    index: usize,
    seed: u64,
    variation: Variation,
    launch: Vec3,
}

impl Layer {
    fn new(index: usize, seed: u64, instance: &MagicFxInstance) -> Self {
        let launch = instance.layer.ballistic.map_or(Vec3::ZERO, |motion| {
            let signed = |i| 2. * random(seed, i) - 1.;
            let velocity =
                motion.velocity + motion.spread * Vec3::new(signed(8), signed(9), signed(10));
            Quat::from_rotation_y(-instance.phase) * velocity
        });
        Self {
            index,
            seed,
            variation: vary(seed, instance.layer.variation),
            launch,
        }
    }
}

/// Playback without renderer or loader registration, e.g. for headless tests.
/// Supply `Time` and `Assets` for `Mesh`, `GenericMaterial` and `MagicFxMaterial`.
/// Already installed by [`crate::MagicFxPlugin`].
pub fn playback_plugin(app: &mut App) {
    app.init_resource::<MagicFxBodies>()
        .add_message::<MagicFxInstanceChildAdded>()
        .add_message::<MagicFxMarker>()
        .add_systems(
            Update,
            (spawn_layers, bind_materials, advance_clocks, sample_layers)
                .chain()
                .in_set(MagicFxSet),
        );
}

// SplitMix64 counter sampling. Independent channels stay reproducible across frame rates.
pub(crate) fn random(seed: u64, index: u64) -> f32 {
    let mut z = seed.wrapping_add(index.wrapping_add(1).wrapping_mul(0x9e3779b97f4a7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((z ^ (z >> 31)) >> 40) as f32 / 16777216.
}

fn vary(seed: u64, v: Variation) -> Variation {
    let signed = |i| 2. * random(seed, i) - 1.;
    Variation {
        translation: v.translation * Vec3::new(signed(0), signed(1), signed(2)),
        rotation: v.rotation * Vec3::new(signed(3), signed(4), signed(5)),
        scale: 1. + v.scale * signed(6),
        delay: v.delay * random(seed, 7),
    }
}

fn spawn_layers(
    mut commands: Commands,
    roots: Query<(Entity, &MagicFx), Added<MagicFx>>,
    mut added: MessageWriter<MagicFxInstanceChildAdded>,
) {
    for (parent, fx) in &roots {
        if let Some(source) = fx.source {
            if commands.get_entity(source).is_err() {
                commands.entity(parent).despawn();
                continue;
            }
            commands.entity(parent).insert(ChildOf(source));
        }
        for (index, instance) in fx.variant.magic_fx_instances.iter().enumerate() {
            let seed = fx.seed ^ (index as u64).wrapping_mul(0xd6e8feb86659fd93);
            let style = instance.layer.fx_style;
            let mut entity = commands.spawn((
                ChildOf(parent),
                Mesh3d(instance.mesh_handle.clone()),
                Visibility::Hidden,
                NotShadowCaster,
                style,
                Layer::new(index, seed, instance),
                PendingMaterial,
            ));
            if !matches!(
                style,
                MagicFxStyle::Standard
                    | MagicFxStyle::Billboard
                    | MagicFxStyle::BillboardVertically
            ) {
                entity.insert((
                    GeometryState::default(),
                    bevy::camera::visibility::NoFrustumCulling,
                ));
            }
            added.write(MagicFxInstanceChildAdded {
                parent,
                child: entity.id(),
                index,
            });
        }
    }
}

#[derive(Component)]
struct PendingMaterial;

/// Current layer-local sample on a custom material child. Read after `MagicFxSet`
/// alongside `MeshMaterial3d<M>` and `ChildOf` for per-cast shader inputs.
/// Inactive layers retain the last sample and have `Visibility::Hidden`.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct MagicFxSample {
    pub age: f32,
    pub progress: f32,
    pub tint: LinearRgba,
}

#[derive(Resource, Default)]
struct InstancedMaterials(HashSet<TypeId>);

/// Opt a custom Bevy material into private per-layer copies and timeline sampling.
/// Add `instance_material::<M>` as a plugin alongside `MaterialPlugin::<M>`.
/// Other generic materials continue to share their prototypes.
pub fn instance_material<M: Material + Clone>(app: &mut App) {
    assert_ne!(
        TypeId::of::<M>(),
        TypeId::of::<MagicFxMaterial>(),
        "MagicFxMaterial is already instanced"
    );
    app.init_resource::<InstancedMaterials>();
    if app
        .world_mut()
        .resource_mut::<InstancedMaterials>()
        .0
        .insert(TypeId::of::<M>())
    {
        app.add_systems(
            Update,
            bind_instances::<M>
                .after(spawn_layers)
                .before(bind_materials)
                .in_set(MagicFxSet),
        );
    }
}

fn bind_instances<M: Material + Clone>(
    mut commands: Commands,
    pending: Query<(Entity, &Layer, &ChildOf), With<PendingMaterial>>,
    roots: Query<&MagicFx>,
    generic: Res<Assets<GenericMaterial>>,
    mut materials: ResMut<Assets<M>>,
) {
    for (entity, layer, parent) in &pending {
        let Ok(fx) = roots.get(parent.parent()) else {
            continue;
        };
        let handle = &fx.variant.magic_fx_instances[layer.index].shader_material_handle;
        let Some(source) = generic.get(handle) else {
            continue;
        };
        let Ok(id) = source.handle.id().try_typed::<M>() else {
            continue;
        };
        let Some(material) = materials.get(id).cloned() else {
            continue;
        };
        commands
            .entity(entity)
            .insert((
                MeshMaterial3d(materials.add(material)),
                MagicFxSample::default(),
            ))
            .remove::<PendingMaterial>();
    }
}

/// Resolve handles only when ready. Never animate a shared prototype, including when
/// the material finishes loading several frames after the effect spawned.
fn bind_materials(
    mut commands: Commands,
    pending: Query<(Entity, &Layer, &ChildOf), With<PendingMaterial>>,
    roots: Query<&MagicFx>,
    generic: Res<Assets<GenericMaterial>>,
    instanced: Option<Res<InstancedMaterials>>,
    mut materials: ResMut<Assets<MagicFxMaterial>>,
) {
    for (entity, layer, parent) in &pending {
        let Ok(fx) = roots.get(parent.parent()) else {
            continue;
        };
        let instance = &fx.variant.magic_fx_instances[layer.index];
        let handle = &instance.shader_material_handle;
        let Some(source) = generic.get(handle) else {
            continue;
        };
        let mut child = commands.entity(entity);
        if let Ok(id) = source.handle.id().try_typed::<MagicFxMaterial>() {
            let Some(prototype) = materials.get(id) else {
                continue;
            };
            let mut material = prototype.clone();
            if let Some(surface) = &instance.layer.surface {
                surface.apply(&mut material);
            }
            if !instance.layer.tracks.screen_distortion.is_empty() {
                material.base.specular_transmission = 1.;
            }
            if instance.layer.fx_style == MagicFxStyle::GroundProjector {
                project(&mut material);
            }
            child.insert((
                Baseline(material.extension.custom_uniforms),
                MeshMaterial3d(materials.add(material)),
            ));
        } else if instanced
            .as_ref()
            .is_some_and(|types| types.0.contains(&source.handle.id().type_id()))
        {
            // A registered prototype may not be loaded yet. Never briefly render
            // the shared material or lose the retry on the next frame.
            continue;
        } else {
            child.insert(GenericMaterial3d(handle.clone()));
        }
        child.remove::<PendingMaterial>();
    }
}

fn advance_clocks(
    mut commands: Commands,
    time: Res<Time>,
    mut roots: Query<(Entity, &mut MagicFx)>,
    mut events: MessageWriter<MagicFxMarker>,
    transforms: Query<&GlobalTransform>,
) {
    for (root, mut fx) in &mut roots {
        if fx.target.is_some_and(|target| !transforms.contains(target))
            || !fx.advance(time.delta_secs_f64(), |name| {
                events.write(MagicFxMarker { root, name });
            })
        {
            commands.entity(root).despawn();
        }
    }
}

fn frame_index(dim: Vec2, progress: f32) -> u32 {
    let frames = (dim.x as u32).saturating_mul(dim.y as u32).max(1);
    ((progress * frames as f32) as u32).min(frames - 1)
}

fn sample_layer(
    fx: &MagicFx,
    instance: &MagicFxInstance,
    state: &Layer,
    mut uniforms: MagicFxMaterialUniforms,
) -> Option<(Transform, MagicFxMaterialUniforms, f32, f32)> {
    let layer = &instance.layer;
    let variation = &state.variation;
    let age = fx.elapsed as f32 - (instance.start + variation.delay);
    let length = layer.end_time_offset - layer.start_time_offset;
    if age < 0. || age > length {
        return None;
    }
    let progress = (age / length).min(1.);
    let mut pose = lerp_euler_transforms(
        &layer.start_transform,
        &layer.end_transform,
        progress,
        layer.transform_easing_function,
    );
    if let Some(start) = layer.start_tint_color.or(layer.end_tint_color) {
        let end = layer.end_tint_color.unwrap_or(start);
        uniforms.tint_color =
            lerp_colors(&start, &end, progress, layer.color_easing_function).to_linear();
    }
    // Hold the final keys even when subtracting a delayed start rounded
    // the local duration just below the last authored key.
    let sample_time = if age == length { f32::INFINITY } else { age };
    layer.tracks.sample(sample_time, &mut pose, &mut uniforms);
    pose.translation += variation.translation;
    pose.rotation += variation.rotation;
    if let Some(motion) = &layer.revolve {
        let angle = instance.phase + progress * instance.travel;
        let (sin, cos) = angle.sin_cos();
        let p = pose.translation;
        pose.translation = Vec3::new(
            p.x * cos - p.z * sin,
            p.y * instance.height_scale + motion.bob * (2. * angle + instance.phase).cos(),
            p.x * sin + p.z * cos,
        );
        pose.rotation += motion.spin * angle + motion.wobble * cos;
    }
    let mut pose = pose.to_transform();
    if let Some(motion) = &layer.ballistic {
        let delta = motion.acceleration * age;
        pose.translation += (state.launch + 0.5 * delta) * age;
        let velocity = state.launch + delta;
        if velocity.y <= 0. && motion.floor.is_some_and(|floor| pose.translation.y < floor) {
            return None;
        }
        if motion.align {
            pose.rotation =
                Quat::from_rotation_arc(Vec3::Y, velocity.normalize_or(Vec3::Y)) * pose.rotation;
        }
    }
    pose.translation *= fx.radius;
    pose.scale *= variation.scale * fx.radius;
    let tint = &mut uniforms.tint_color;
    tint.red *= fx.color.red * fx.intensity;
    tint.green *= fx.color.green * fx.intensity;
    tint.blue *= fx.color.blue * fx.intensity;
    tint.alpha *= fx.color.alpha * fx.fade.map_or(1., |(left, total)| (left / total) as f32);
    uniforms.local_time = age;
    uniforms.current_animation_frame_index =
        frame_index(uniforms.animation_frame_dimension, progress);
    Some((pose, uniforms, age, progress))
}

#[derive(Component)]
struct Baseline(MagicFxMaterialUniforms);

fn sample_layers(
    roots: Query<
        (
            &MagicFx,
            &Transform,
            Option<&ChildOf>,
            Option<&MagicFxBeamComponent>,
            Option<&MagicFxTrajectory>,
            Option<&MagicFxLines>,
            Option<&MagicFxSprites>,
            Option<&MagicFxPath>,
            Option<&MagicFxGround>,
        ),
        Without<Layer>,
    >,
    globals: Query<&GlobalTransform>,
    cameras: Query<&GlobalTransform, With<MagicFxBillboardTarget>>,
    bodies: Res<MagicFxBodies>,
    mut layers: Query<
        (
            &Layer,
            &ChildOf,
            &mut Visibility,
            &mut Transform,
            &mut Mesh3d,
            Option<&MeshMaterial3d<MagicFxMaterial>>,
            Option<&Baseline>,
            Option<&mut MagicFxSample>,
            Option<&mut GeometryState>,
            Has<MagicFxNoAutoTransform>,
        ),
        Without<PendingMaterial>,
    >,
    mut materials: ResMut<Assets<MagicFxMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let camera = cameras.single().ok();
    for (
        layer,
        parent,
        mut visibility,
        mut transform,
        mut mesh,
        material,
        baseline,
        sample,
        state,
        manual,
    ) in &mut layers
    {
        let Ok((fx, root_pose, owner, beam, trajectory, lines, sprites, path, ground)) =
            roots.get(parent.parent())
        else {
            continue;
        };
        let instance = &fx.variant.magic_fx_instances[layer.index];
        let style = instance.layer.fx_style;
        let mut state = state;
        if fx.discontinuity
            && let Some(state) = &mut state
        {
            state.clear_history();
        }
        let initial = baseline.map_or_else(MagicFxMaterialUniforms::default, |base| base.0);
        let Some((mut pose, uniforms, age, progress)) = sample_layer(fx, instance, layer, initial)
        else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        let mut visible = true;
        let mut projection = None;
        if !manual {
            if style != MagicFxStyle::Standard {
                let root = owner
                    .and_then(|o| globals.get(o.parent()).ok())
                    .map_or_else(
                        || GlobalTransform::from(*root_pose),
                        |global| global.mul_transform(*root_pose),
                    );
                if let Some(mut state) = state {
                    if style == MagicFxStyle::GroundProjector {
                        let look = &instance.layer.geometry.ground;
                        projection = look.project(ground, root.scale(), &mut pose, age);
                        if let Some(projection) = &mut projection {
                            let center = root.transform_point(pose.translation);
                            let extent = 0.5 * (root.scale() * pose.scale).xz().length();
                            projection.avoid(&bodies, center, extent);
                        }
                    }
                    let frame = GeometryFrame {
                        root,
                        trajectory,
                        sweep: fx.sweep,
                        inner_radius: fx.inner_radius,
                        lines,
                        sprites,
                        path,
                        target: fx
                            .target
                            .and_then(|id| globals.get(id).ok())
                            .map(GlobalTransform::translation)
                            .or_else(|| beam.and_then(|b| b.end_point)),
                        camera: camera.map(GlobalTransform::translation),
                        age,
                        progress,
                        seed: layer.seed,
                    };
                    visible = state.update(
                        &instance.layer.geometry,
                        style,
                        frame,
                        &mut pose,
                        &mut mesh,
                        &mut meshes,
                    ) && (style != MagicFxStyle::GroundProjector || projection.is_some());
                } else if let Some(camera) = camera {
                    let local = root.rotation().inverse();
                    let mut direction =
                        local * (camera.translation() - root.transform_point(pose.translation));
                    let up = if style == MagicFxStyle::BillboardVertically {
                        direction.y = 0.;
                        Vec3::Y
                    } else {
                        local * *camera.up()
                    };
                    if direction.length_squared() > f32::EPSILON {
                        pose.look_to(direction, up);
                    }
                }
            }
            transform.set_if_neq(pose);
        }
        visibility.set_if_neq(if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if visible && let Some(mut sample) = sample {
            sample.set_if_neq(MagicFxSample {
                age,
                progress,
                tint: uniforms.tint_color,
            });
        }
        if visible
            && let Some(handle) = material
            && let Some(current) = materials.get(handle)
        {
            let mut ground = projection.unwrap_or(current.extension.ground);
            if projection.is_some() {
                let light = uniforms.tint_color * uniforms.emissive_intensity;
                ground.tint = light.with_alpha(uniforms.tint_color.alpha);
            }
            if current.extension.custom_uniforms != uniforms || current.extension.ground != ground {
                let mut material = materials.get_mut(handle).unwrap();
                material.extension.custom_uniforms = uniforms;
                material.extension.ground = ground;
            }
        }
    }
}
