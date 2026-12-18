//! A complete effect using only built-in geometry. Run with `cargo run --example basic`.
use bevy::{
    camera::Hdr, core_pipeline::prepass::DepthPrepass, pbr::ScreenSpaceTransmission,
    platform::collections::HashMap, post_process::bloom::Bloom, prelude::*,
};
use bevy_magic_fx::prelude::*;
use bevy_materialize::{
    MaterializePlugin,
    prelude::{GenericMaterial, TomlMaterialDeserializer},
};

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins,
            MaterializePlugin::new(TomlMaterialDeserializer),
            MagicFxPlugin,
        ))
        .insert_resource(ClearColor(Color::srgb(0.018, 0.025, 0.065)))
        .add_systems(Startup, setup)
        .add_systems(Update, move_target.before(MagicFxSet))
        .run();
}

#[derive(Component)]
struct Target;

fn move_target(time: Res<Time>, mut target: Single<&mut Transform, With<Target>>) {
    target.translation.y = 0.35 + 0.45 * time.elapsed_secs().sin();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<MagicFxMaterial>>,
    mut generic: ResMut<Assets<GenericMaterial>>,
    mut opaque: ResMut<Assets<StandardMaterial>>,
) {
    let mut camera = commands.spawn((
        Camera3d::default(),
        Hdr,
        Msaa::Off,
        Bloom::NATURAL,
        MagicFxBillboardTarget {},
        Transform::from_xyz(0., 2., 6.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let transmission = !std::env::args().any(|s| s == "--simple-camera");
    if transmission {
        camera.insert((DepthPrepass, ScreenSpaceTransmission::default()));
    }
    let target = commands
        .spawn((Target, Transform::from_xyz(1.65, 0.35, 0.)))
        .id();
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(12., 12.))),
        MeshMaterial3d(opaque.add(StandardMaterial {
            base_color: Color::srgb(0.065, 0.09, 0.16),
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0., -0.8, 0.),
    ));
    let plasma = materials.add(MagicFxMaterial {
        base: StandardMaterial {
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        },
        ..default()
    });
    let mut storm: MagicFxVariantManifest =
        ron::from_str(include_str!("../assets/storm.magicfx.ron")).unwrap();
    if transmission {
        storm.magic_fx_instances[0]
            .surface
            .as_mut()
            .unwrap()
            .screen_distortion = 0.012;
    }
    let sparks = ron::from_str(include_str!("../assets/sparks.magicfx.ron")).unwrap();
    let recipe = MagicFxVariant::compose(
        &storm,
        &HashMap::from_iter([("sparks".into(), sparks)]),
        &HashMap::from_iter([("orb".into(), meshes.add(Sphere::new(1.).mesh().uv(48, 32)))]),
        &HashMap::from_iter([("plasma".into(), generic.add(GenericMaterial::new(plasma)))]),
    )
    .unwrap();
    commands.spawn((
        MagicFx::new(recipe)
            .with_seed(42)
            .with_color(Color::linear_rgb(0.15, 0.85, 3.0))
            .to_entity(target),
        Transform::from_xyz(-1.45, 0., 0.),
    ));
}
