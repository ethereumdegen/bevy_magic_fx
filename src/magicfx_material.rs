use crate::{
    GROUND_SHADER_HANDLE, MAGIC_FX_SHADER_HANDLE,
    ground::{FIELD_HANDLE, GroundUniforms},
};
use bevy::{
    material::{AlphaMode, OpaqueRendererMethod},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::{
        Asset, Handle, Image, LinearRgba, Reflect, ReflectDefault, StandardMaterial, UVec2, Vec2,
    },
    render::render_resource::{
        AsBindGroup, CompareFunction, Face, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError,
    },
    shader::{ShaderDefVal, ShaderRef},
};
use serde::{Deserialize, Serialize};

pub type MagicFxMaterial = ExtendedMaterial<StandardMaterial, MagicFxMaterialBase>;

/// The blend equation for a layer. Omitting the override keeps the source material's mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FxBlend {
    Additive,
    Alpha,
    Multiply,
    Opaque,
}

/// Procedural settings applied to an instance, not its shared source material.
/// Colors are linear and may be brighter than white for HDR effects.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FxSurface {
    pub blend: Option<FxBlend>,
    /// Use angle and distance from the center instead of Cartesian texture coordinates.
    pub radial_uv: bool,
    /// How strongly the two scrolling noise fields modulate the texture (0..=1).
    pub noise_strength: f32,
    /// Noise cells per UV unit and their drift in cells per second.
    pub noise_scale: Vec2,
    pub noise_speed: Vec2,
    pub detail_scale: Vec2,
    pub detail_speed: Vec2,
    /// Linear RGBA at the low, middle and high points of the combined noise field.
    pub color_ramp: Option<[LinearRgba; 3]>,
    /// Fraction of the noise range to remove, from intact (0) to gone (1).
    pub dissolve: f32,
    pub edge_width: f32,
    pub edge_color: LinearRgba,
    /// Displace along local normals in mesh units.
    pub displacement: f32,
    /// Multiplies emission, or the entire color for unlit materials.
    pub emissive_intensity: f32,
    /// Fade distance in world units at opaque intersections. Requires `DepthPrepass`.
    pub soft_intersection: f32,
    /// Refraction offset in viewport heights. Requires `ScreenSpaceTransmission`.
    pub screen_distortion: f32,
}

impl Default for FxSurface {
    fn default() -> Self {
        Self {
            blend: None,
            radial_uv: false,
            noise_strength: 0.0,
            noise_scale: Vec2::splat(4.0),
            noise_speed: Vec2::new(0.2, -0.6),
            detail_scale: Vec2::splat(11.0),
            detail_speed: Vec2::new(-0.8, -1.3),
            color_ramp: None,
            dissolve: 0.0,
            edge_width: 0.05,
            edge_color: LinearRgba::new(4.0, 1.0, 0.2, 1.0),
            displacement: 0.0,
            emissive_intensity: 1.0,
            soft_intersection: 0.0,
            screen_distortion: 0.0,
        }
    }
}

impl FxSurface {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("noise_strength", self.noise_strength),
            ("dissolve", self.dissolve),
            ("edge_width", self.edge_width),
        ] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} must be between 0 and 1"));
            }
        }
        for (name, value) in [
            ("emissive_intensity", self.emissive_intensity),
            ("soft_intersection", self.soft_intersection),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("{name} must be finite and nonnegative"));
            }
        }
        for (name, scale) in [
            ("noise_scale", self.noise_scale),
            ("detail_scale", self.detail_scale),
        ] {
            if !scale.is_finite() || scale.min_element() <= 0.0 {
                return Err(format!("{name} must have finite positive components"));
            }
        }
        if !self.noise_speed.is_finite() || !self.detail_speed.is_finite() {
            return Err("noise_speed and detail_speed must be finite".into());
        }
        if !self.displacement.is_finite() || !self.screen_distortion.is_finite() {
            return Err("displacement and screen_distortion must be finite".into());
        }
        for color in self.color_ramp.iter().flatten().chain([&self.edge_color]) {
            if !color.red.is_finite()
                || !color.green.is_finite()
                || !color.blue.is_finite()
                || !(0.0..=1.0).contains(&color.alpha)
            {
                return Err(
                    "color_ramp and edge_color require finite RGB and alpha in 0..=1".into(),
                );
            }
        }
        Ok(())
    }

    /// Apply once to the layer's material before sampling animation tracks.
    pub fn apply(&self, material: &mut MagicFxMaterial) {
        if let Some(blend) = self.blend {
            material.base.alpha_mode = match blend {
                FxBlend::Additive => AlphaMode::Add,
                FxBlend::Alpha => AlphaMode::Blend,
                FxBlend::Multiply => AlphaMode::Multiply,
                FxBlend::Opaque => AlphaMode::Opaque,
            };
        }
        material.base.opaque_render_method = OpaqueRendererMethod::Forward;
        if self.screen_distortion != 0.0 {
            // Bevy copies the scene only when a visible material requests transmission.
            material.base.specular_transmission = 1.0;
        }
        let uniforms = &mut material.extension.custom_uniforms;
        uniforms.radial_uv = self.radial_uv.into();
        uniforms.noise_strength = self.noise_strength;
        uniforms.noise_scale = self.noise_scale;
        uniforms.noise_speed = self.noise_speed;
        uniforms.detail_scale = self.detail_scale;
        uniforms.detail_speed = self.detail_speed;
        uniforms.use_color_ramp = self.color_ramp.is_some().into();
        uniforms.color_ramp = self.color_ramp.unwrap_or([LinearRgba::WHITE; 3]);
        uniforms.dissolve = self.dissolve;
        uniforms.edge_width = self.edge_width;
        uniforms.edge_color = self.edge_color;
        uniforms.displacement = self.displacement;
        uniforms.emissive_intensity = self.emissive_intensity;
        uniforms.depth_cutoff_offset = self.soft_intersection;
        uniforms.screen_distortion = self.screen_distortion;
    }
}

/// GPU layout shared with `shaders/magic_fx.wesl`. Flags are 32-bit shader booleans.
#[derive(Clone, Copy, PartialEq, ShaderType, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
#[serde(default)]
pub struct MagicFxMaterialUniforms {
    pub distortion_speed: Vec2,
    pub scroll_repeats: Vec2,
    pub scroll_speed: Vec2,
    pub distortion_amount: f32,
    pub distortion_cutoff: f32,
    pub depth_cutoff_offset: f32,
    pub animation_frame_dimension: Vec2,
    pub current_animation_frame_index: u32,
    pub uv_scale_factor: Vec2,
    pub tint_color: LinearRgba,
    pub fresnel_power: f32,
    pub use_masking_texture: u32,
    pub animate_masking_texture: u32,
    pub local_time: f32,
    pub dissolve: f32,
    pub displacement: f32,
    pub emissive_intensity: f32,
    pub screen_distortion: f32,
    pub noise_strength: f32,
    pub edge_width: f32,
    pub radial_uv: u32,
    pub use_color_ramp: u32,
    pub noise_scale: Vec2,
    pub noise_speed: Vec2,
    pub detail_scale: Vec2,
    pub detail_speed: Vec2,
    pub edge_color: LinearRgba,
    pub color_ramp: [LinearRgba; 3],
}

impl Default for MagicFxMaterialUniforms {
    fn default() -> Self {
        let surface = FxSurface::default();
        Self {
            scroll_speed: Vec2::new(0.1, 1.0),
            distortion_speed: Vec2::new(3.0, 1.0),
            scroll_repeats: Vec2::new(12.0, 3.0),
            distortion_amount: 0.03,
            distortion_cutoff: 1.0,
            uv_scale_factor: Vec2::ONE,
            depth_cutoff_offset: surface.soft_intersection,
            animation_frame_dimension: Vec2::ONE,
            current_animation_frame_index: 0,
            tint_color: LinearRgba::WHITE,
            fresnel_power: 0.0,
            use_masking_texture: 0,
            animate_masking_texture: 0,
            local_time: 0.0,
            dissolve: surface.dissolve,
            displacement: surface.displacement,
            emissive_intensity: surface.emissive_intensity,
            screen_distortion: surface.screen_distortion,
            noise_strength: surface.noise_strength,
            edge_width: surface.edge_width,
            radial_uv: 0,
            use_color_ramp: 0,
            noise_scale: surface.noise_scale,
            noise_speed: surface.noise_speed,
            detail_scale: surface.detail_scale,
            detail_speed: surface.detail_speed,
            edge_color: surface.edge_color,
            color_ramp: [LinearRgba::WHITE; 3],
        }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[reflect(Default)]
#[bind_group_data(MagicFxMaterialKey)]
pub struct MagicFxMaterialBase {
    #[uniform(100)]
    pub custom_uniforms: MagicFxMaterialUniforms,
    #[texture(101)]
    #[sampler(102)]
    pub base_color_texture: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub masking_texture: Option<Handle<Image>>,
    /// Set during playback for `GroundProjector` layers. Leave these at their defaults.
    #[uniform(105)]
    pub ground: GroundUniforms,
    #[texture(107)]
    #[sampler(108)]
    pub ground_field: Option<Handle<Image>>,
    pub projected: bool,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MagicFxMaterialKey {
    projected: bool,
}

impl From<&MagicFxMaterialBase> for MagicFxMaterialKey {
    fn from(material: &MagicFxMaterialBase) -> Self {
        Self {
            projected: material.projected,
        }
    }
}

/// Switch a layer's private material to the ground shader.
pub(crate) fn project(material: &mut MagicFxMaterial) {
    material.extension.projected = true;
    material.extension.ground_field = Some(FIELD_HANDLE);
    // Darken and brighten the ground in a single draw.
    material.base.alpha_mode = AlphaMode::Premultiplied;
    material.base.unlit = true;
}

impl MagicFxMaterialBase {
    /// Seek a standalone material, using `scroll_speed.x` as flipbook frames per second.
    pub fn update_animation(&mut self, time_secs: f32) {
        let uniforms = &mut self.custom_uniforms;
        uniforms.local_time = time_secs.max(0.0);
        let grid = uniforms
            .animation_frame_dimension
            .as_uvec2()
            .max(UVec2::ONE);
        let count = grid.x.saturating_mul(grid.y);
        let frame = (uniforms.local_time * uniforms.scroll_speed.x).floor();
        uniforms.current_animation_frame_index = frame.rem_euclid(count as f32) as u32;
    }
}

impl MaterialExtension for MagicFxMaterialBase {
    fn vertex_shader() -> ShaderRef {
        MAGIC_FX_SHADER_HANDLE.into()
    }

    fn fragment_shader() -> ShaderRef {
        MAGIC_FX_SHADER_HANDLE.into()
    }

    // Read the scene depth without first writing the effect itself into it.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn enable_oit() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.projected {
            // Draw the far side of the box, whatever stands in front of it: the box
            // still covers its pixels when the camera is inside.
            descriptor.primitive.cull_mode = Some(Face::Front);
            if let Some(depth) = &mut descriptor.depth_stencil {
                depth.depth_compare = Some(CompareFunction::Always);
            }
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader = GROUND_SHADER_HANDLE;
            }
        }
        // The prepass normals belong to the background. Also skip Bevy's refraction
        // sample: we need its scene copy, but calculate our own distorted UVs.
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.retain(|def| {
                !matches!(def, ShaderDefVal::Bool(name, _) if matches!(
                    name.as_ref(), "LOAD_PREPASS_NORMALS" | "STANDARD_MATERIAL_SPECULAR_TRANSMISSION"
                ))
            });
        }
        Ok(())
    }
}
