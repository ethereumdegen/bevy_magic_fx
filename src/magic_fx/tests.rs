use super::*;
use crate::magic_fx_variant::MagicFxVariantManifest;
use bevy::platform::collections::HashMap;

fn recipe(ron: &str) -> MagicFxVariantManifest {
    ron::from_str(ron).unwrap()
}

#[test]
fn nested_bursts_seek_and_loop_without_losing_time_or_replaying_audio() {
    let child = recipe(
        r#"(magic_fx_instances: [(
        shader_variant_name: "flash", mesh_name: "quad", end_time_offset: 0.25,
    )], events: [(time: 0.125, name: "hit")])"#,
    );
    let root = recipe(
        r#"(max_time: Some(1.), repeating: true, events: [
        (time: 0., name: "cast"), (time: 0.125, spawn: "child", count: 2, interval: 0.5)
    ])"#,
    );
    let v = MagicFxVariant::compose(
        &root,
        &HashMap::from_iter([("child".into(), child)]),
        &HashMap::from_iter([("quad".into(), Handle::default())]),
        &HashMap::from_iter([("flash".into(), Handle::default())]),
    )
    .unwrap();
    assert_eq!(v.magic_fx_instances[1].start, 0.625);
    let mut fx = MagicFx::new(v).with_speed(2.);
    let mut log = Vec::new();
    for dt in [0., 0.625] {
        fx.advance(dt, |m| log.push(m.to_string()));
    }
    assert_eq!(log, ["cast", "hit", "hit", "cast", "hit"]);
    assert_eq!(fx.position(), Duration::from_millis(250));
    fx.pause();
    fx.seek(Duration::from_millis(1700));
    for _ in 0..2 {
        fx.advance(1., |_| panic!("marker during seek or pause"));
    }
    assert_eq!(fx.position(), Duration::from_millis(700));
    fx.resume();
    fx.advance(0.05, |m| log.push(m.to_string()));
    assert_eq!(log.len(), 6);
    fx.stop(Duration::from_millis(100));
    assert!(fx.advance(0.05, |_| {}));
    assert!(!fx.advance(0.05, |_| {}));
}

#[test]
fn revolving_meshes_follow_local_keys_on_scrub_and_share_the_expansion_limit() {
    let mut group = recipe(
        r#"(magic_fx_instances: [(
        shader_variant_name: "rock", mesh_name: "chip", start_time_offset: 1., end_time_offset: 5.,
        tracks: (translation: [(time: 0., value: (2., 0., 0.)), (time: 4., value: (2., 4., 0.))]),
        revolve: Some((count: 2, step: 3.1415927, turns: 1., spin: (1., 0., 0.))),
    )])"#,
    );
    let compile = |recipe: &MagicFxVariantManifest| {
        MagicFxVariant::from_manifest(
            recipe,
            &HashMap::from_iter([("chip".into(), Handle::default())]),
            &HashMap::from_iter([("rock".into(), Handle::default())]),
        )
    };
    let mut fx = MagicFx::new(compile(&group).unwrap());
    for t in [2, 4, 2] {
        fx.seek(Duration::from_secs(t));
        let [a, b] = &*fx.variant.magic_fx_instances else {
            panic!()
        };
        let sample = |instance| {
            sample_layer(&fx, instance, &Layer::new(0, 1, instance), default())
                .unwrap()
                .0
        };
        let z = if t == 2 { 2. } else { -2. };
        assert!(
            sample(a)
                .translation
                .abs_diff_eq(Vec3::new(0., t as f32 - 1., z), 1e-5)
        );
        assert!(
            sample(b)
                .translation
                .abs_diff_eq(Vec3::new(0., t as f32 - 1., -z), 1e-5)
        );
        assert!((sample(a).rotation * Vec3::Z).abs_diff_eq(Vec3::X * z.signum(), 1e-5));
    }
    for count in [0, 16385] {
        group.magic_fx_instances[0].revolve.as_mut().unwrap().count = count;
        assert!(compile(&group).is_err());
    }
}

#[test]
fn ballistic_copies_rewind_after_landing_and_align_with_their_velocity() {
    let mut source = recipe(
        r#"(magic_fx_instances: [(
        shader_variant_name: "stone", mesh_name: "chip", start_time_offset: 0.5, end_time_offset: 3.,
        revolve: Some((count: 2, step: 1.5707963, turns: 0.)),
        ballistic: Some((velocity: (2., 4., 0.), acceleration: (0., -8., 0.), floor: Some(0.), align: true)),
    )])"#,
    );
    let compiled = MagicFxVariant::from_manifest(
        &source,
        &HashMap::from_iter([("chip".into(), Handle::default())]),
        &HashMap::from_iter([("stone".into(), Handle::default())]),
    )
    .unwrap();
    let mut fx = MagicFx::new(compiled);
    for millis in [1600, 1000, 1250, 1600, 1000] {
        fx.seek(Duration::from_millis(millis));
        for (index, instance) in fx.variant.magic_fx_instances.iter().enumerate() {
            let pose = sample_layer(&fx, instance, &Layer::new(index, 8, instance), default());
            if millis == 1600 {
                assert!(pose.is_none());
                continue;
            }
            let pose = pose.unwrap().0;
            let forward = [Vec3::X, Vec3::Z][index];
            let (distance, height, vertical) = if millis == 1000 {
                (1., 1., 0.)
            } else {
                (1.5, 0.75, -1.)
            };
            assert!(
                pose.translation
                    .abs_diff_eq(forward * distance + Vec3::Y * height, 1e-5)
            );
            assert!(
                (pose.rotation * Vec3::Y)
                    .abs_diff_eq((forward + Vec3::Y * vertical).normalize(), 1e-5)
            );
        }
    }
    let layer = &mut source.magic_fx_instances[0];
    layer.ballistic.as_mut().unwrap().spread.x = -1.;
    assert!(layer.validate().is_err());
}

#[test]
fn cycle_and_invalid_times_are_authoring_errors() {
    let cycle = recipe(r#"(events: [(time: 0., spawn: "loop")])"#);
    let err = MagicFxVariant::compose(
        &cycle,
        &HashMap::from_iter([("loop".into(), cycle.clone())]),
        &HashMap::default(),
        &HashMap::default(),
    )
    .unwrap_err();
    assert!(err.contains("cycle"));
    let mut source = recipe(include_str!("../../assets/sparks.magicfx.ron"));
    for end in [0., -1., f32::INFINITY, f32::NAN] {
        source.magic_fx_instances[0].end_time_offset = end;
        let err = MagicFxVariant::from_manifest(&source, &HashMap::default(), &HashMap::default())
            .unwrap_err();
        assert!(err.contains("layer 0") && err.contains("start < end"));
    }
}

#[test]
fn seeded_variation_is_stable_and_independent_of_layer_order_of_evaluation() {
    let v = Variation {
        translation: Vec3::ONE,
        delay: 1.,
        rotation: Vec3::ONE,
        scale: 0.3,
    };
    let a = vary(123, v);
    let b = vary(124, v);
    assert_ne!(a.translation, b.translation);
    assert_eq!(a.rotation, vary(123, v).rotation);
    assert!((0.7..=1.3).contains(&a.scale));
    assert!((0.0..1.).contains(&a.delay));
}

#[test]
fn delayed_submillisecond_flipbook_and_two_casts_keep_independent_uniforms() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<MagicFxMaterial>>()
        .init_resource::<Assets<GenericMaterial>>()
        .add_plugins(playback_plugin);
    let mut mat = MagicFxMaterial::default();
    mat.extension.custom_uniforms.animation_frame_dimension = Vec2::splat(4.);
    mat.extension.custom_uniforms.scroll_repeats = Vec2::splat(2.);
    let original = app
        .world_mut()
        .resource_mut::<Assets<MagicFxMaterial>>()
        .add(mat);
    let material = app
        .world_mut()
        .resource_mut::<Assets<GenericMaterial>>()
        .add(GenericMaterial::new(original.clone()));
    let source = recipe(
        r#"(magic_fx_instances: [(
        shader_variant_name: "atlas", mesh_name: "test", start_time_offset: 0.25, end_time_offset: 0.2509765625,
    )], max_time: Some(0.5), repeating: true)"#,
    );
    let variant = MagicFxVariant::from_manifest(
        &source,
        &HashMap::from_iter([("test".into(), Handle::default())]),
        &HashMap::from_iter([("atlas".into(), material)]),
    )
    .unwrap();
    let a = app
        .world_mut()
        .spawn(MagicFx::new(variant.clone()).with_intensity(3.))
        .id();
    let b = app
        .world_mut()
        .spawn(MagicFx::new(variant).at(Duration::from_secs_f64(0.25048828125)))
        .id();
    app.update();
    let first = app.world().get::<Children>(a).unwrap()[0];
    let second = app.world().get::<Children>(b).unwrap()[0];
    assert_eq!(
        *app.world().get::<Visibility>(first).unwrap(),
        Visibility::Hidden
    );
    app.world_mut()
        .get_mut::<MagicFx>(a)
        .unwrap()
        .seek(Duration::from_secs_f64(0.2509765625));
    app.update();
    let assets = app.world().resource::<Assets<MagicFxMaterial>>();
    let uniforms = |entity| {
        assets
            .get(
                app.world()
                    .get::<MeshMaterial3d<MagicFxMaterial>>(entity)
                    .unwrap(),
            )
            .unwrap()
            .extension
            .custom_uniforms
    };
    assert_eq!(uniforms(first).current_animation_frame_index, 15);
    assert_eq!(uniforms(second).current_animation_frame_index, 8);
    assert_eq!(uniforms(first).tint_color.red, 3.);
    assert_eq!(uniforms(second).tint_color.red, 1.);
    assert_eq!(uniforms(second).scroll_repeats, Vec2::splat(2.));
    assert_eq!(
        assets
            .get(&original)
            .unwrap()
            .extension
            .custom_uniforms
            .current_animation_frame_index,
        0
    );
    assert_eq!(frame_index(Vec2::ZERO, 1.), 0);
}

#[test]
fn late_custom_materials_keep_casts_isolated_and_follow_seeks() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<MagicFxMaterial>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<GenericMaterial>>()
        .add_plugins((playback_plugin, instance_material::<StandardMaterial>));
    let world = app.world_mut();
    let prototype = world
        .resource::<Assets<StandardMaterial>>()
        .reserve_handle();
    let handle = world
        .resource_mut::<Assets<GenericMaterial>>()
        .add(GenericMaterial::new(prototype.clone()));
    let variant = MagicFxVariant::from_manifest(
        &recipe(
            r#"(magic_fx_instances:[(shader_variant_name:"custom",mesh_name:"sphere",
            start_time_offset:0.25,end_time_offset:1.25,
            tracks:(opacity:[(time:0.,value:0.),(time:1.,value:1.)]))])"#,
        ),
        &HashMap::from_iter([("sphere".into(), Handle::default())]),
        &HashMap::from_iter([("custom".into(), handle)]),
    )
    .unwrap();
    let [a, b] = [500, 1000].map(|ms| {
        world
            .spawn(MagicFx::new(variant.clone()).at(Duration::from_millis(ms)))
            .id()
    });
    app.update();
    let world = app.world_mut();
    let [left, right] = [a, b].map(|root| world.get::<Children>(root).unwrap()[0]);
    assert!(world.get::<GenericMaterial3d>(left).is_none());
    assert_eq!(*world.get::<Visibility>(left).unwrap(), Visibility::Hidden);
    world
        .resource_mut::<Assets<StandardMaterial>>()
        .insert(prototype.id(), StandardMaterial::default())
        .unwrap();
    app.update();
    let world = app.world_mut();
    let [first, second] = [left, right].map(|id| {
        world
            .get::<MeshMaterial3d<StandardMaterial>>(id)
            .unwrap()
            .0
            .id()
    });
    let mut assets = world.resource_mut::<Assets<StandardMaterial>>();
    assets.get_mut(first).unwrap().metallic = 1.;
    assert_eq!(assets.get(second).unwrap().metallic, 0.);
    assert_eq!(assets.get(&prototype).unwrap().metallic, 0.);
    assert_eq!(world.get::<MagicFxSample>(left).unwrap().tint.alpha, 0.25);
    assert_eq!(world.get::<MagicFxSample>(right).unwrap().progress, 0.75);
    world
        .get_mut::<MagicFx>(b)
        .unwrap()
        .seek(Duration::from_millis(375));
    app.update();
    assert_eq!(app.world().get::<MagicFxSample>(right).unwrap().age, 0.125);
    assert_eq!(
        app.world().get::<MagicFxSample>(right).unwrap().tint.alpha,
        0.125
    );
}
