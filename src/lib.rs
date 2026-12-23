//! Mesh-based visual effects with deterministic local timelines. See `examples/basic.rs`.
use bevy::{asset::load_internal_asset, prelude::*};
use bevy_common_assets::ron::RonAssetPlugin;
use bevy_materialize::prelude::*;
use magic_fx_variant::MagicFxVariantManifest;
use magicfx_material::MagicFxMaterial;

pub mod camera;
pub mod euler_transform;
pub mod geometry;
pub mod ground;
pub mod magic_fx;
pub mod magic_fx_beam;
pub mod magic_fx_variant;
pub mod magicfx_material;
pub mod rotate_to;
pub mod tracks;
mod util;

pub mod prelude {
    pub use crate::{
        MagicFxPlugin,
        euler_transform::EulerTransform,
        geometry::{
            Facing, Geometry, MagicFxLines, MagicFxPath, MagicFxSprites, MagicFxTrajectory,
        },
        ground::{Ground, GroundPattern, GroundShape, MagicFxBodies, MagicFxGround},
        magic_fx::{
            MagicFx, MagicFxBillboardTarget, MagicFxInstanceChildAdded, MagicFxMarker,
            MagicFxNoAutoTransform, MagicFxSample, MagicFxSet, instance_material, playback_plugin,
        },
        magic_fx_beam::MagicFxBeamComponent,
        magic_fx_variant::{
            Ballistic, FxEvent, MagicFxInstanceManifest, MagicFxStyle, MagicFxVariant,
            MagicFxVariantManifest, Revolve, Variation,
        },
        magicfx_material::{
            FxBlend, FxSurface, MagicFxMaterial, MagicFxMaterialBase, MagicFxMaterialUniforms,
        },
        tracks::{Keyframe, Tracks},
    };
}

/// Install after `MaterializePlugin` and Bevy's default plugins.
pub struct MagicFxPlugin;

impl Plugin for MagicFxPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            MAGIC_FX_SHADER_HANDLE,
            "shaders/magic_fx.wesl",
            Shader::from_wesl
        );
        load_internal_asset!(
            app,
            GROUND_SHADER_HANDLE,
            "shaders/ground.wesl",
            Shader::from_wesl
        );
        // Replaces nothing: the handle is private to this crate.
        let _ = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .insert(ground::FIELD_HANDLE.id(), ground::field());
        app.add_plugins(RonAssetPlugin::<MagicFxVariantManifest>::new(&[
            "magicfx.ron",
        ]))
        .add_plugins(MaterialPlugin::<MagicFxMaterial>::default())
        .register_generic_material::<MagicFxMaterial>()
        .register_generic_material_shorthand::<MagicFxMaterial>("MagicFxMaterial")
        .add_plugins(magic_fx::playback_plugin);
    }
}

pub(crate) const MAGIC_FX_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("1327c9b7-c26a-48e7-b7b8-023a354b7bac");
pub(crate) const GROUND_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("5e0c7a52-93d1-4b0e-8f6a-c1d2b7e4906f");
