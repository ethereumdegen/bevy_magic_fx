//! Ground warnings and an aim ribbon on slopes, stairs and snow.
//!
//! `cargo run --example telegraphs` opens a window. Space pauses, Left/Right change the view.
//! `cargo run --example telegraphs -- --out DIR [VIEW ...]` renders PNGs offscreen.
//! Every mark is rebuilt from a single clock each frame, so any moment can be captured.
use bevy::{
    app::ScheduleRunnerPlugin,
    asset::RenderAssetUsages,
    camera::RenderTarget,
    core_pipeline::prepass::DepthPrepass,
    diagnostic::DiagnosticsStore,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::{Indices, PrimitiveTopology},
    platform::collections::HashMap,
    post_process::bloom::Bloom,
    prelude::*,
    render::{
        RenderPlugin,
        diagnostic::RenderDiagnosticsPlugin,
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    winit::WinitPlugin,
};
use bevy_magic_fx::prelude::*;
use bevy_materialize::{MaterializePlugin, prelude::*};
use std::{
    f32::consts::{PI, TAU},
    time::Duration,
};

const SIZE: UVec2 = UVec2::new(1280, 720);

struct View {
    name: &'static str,
    eye: Vec3,
    look: Vec3,
    clock: f32,
}

const fn view(name: &'static str, eye: Vec3, look: Vec3, clock: f32) -> View {
    View {
        name,
        eye,
        look,
        clock,
    }
}

// Eye heights are a standing player's unless the view is an overview.
const VIEWS: &[View] = &[
    view("acid", vec3(0.4, 1.7, 4.1), vec3(-0.1, 0.1, -1.5), 0.95),
    view("acid_far", vec3(1.5, 1.7, 13.), vec3(0., 0.6, 0.), 0.95),
    view("fire", vec3(-7.6, 1.7, -4.4), vec3(-8., 0., -10.), 0.8),
    view("wave", vec3(3.2, 1.7, -8.), vec3(6., 0.4, -20.), 0.7),
    view("wave_over", vec3(6., 9., -5.), vec3(6., 0., -17.), 0.7),
    view("crest", vec3(3.2, 1.7, -8.), vec3(6., 0.4, -20.), 2.13),
    view("lane", vec3(-3.9, 1.7, -14.4), vec3(-3.4, 0.2, -23.), 0.9),
    view("sweep", vec3(0.9, 1.7, -3.2), vec3(0.2, 0.7, -7.4), 0.9),
    view("frost_snow", vec3(13.8, 1.7, 3.2), vec3(14., 0., -2.5), 0.6),
    view("stairs", vec3(-9.2, 1.7, 6.4), vec3(-13.4, 0.9, 0.2), 0.8),
    view("aim", vec3(7.6, 1.7, -0.6), vec3(3.4, 1.1, -1.4), 0.75),
    view("water", vec3(1.6, 1.7, 5.6), vec3(1.2, -0.3, 13.), 0.8),
    view("aim_target", vec3(5., 1.7, 3.9), vec3(5.5, 1.4, -6.), 0.9),
    view("inside", vec3(0.2, 1.7, 0.6), vec3(0., 0.2, -4.), 0.95),
    view("slam", vec3(1.8, 1.9, -28.4), vec3(1.7, 0., -34.), 0.8),
    view(
        "slam_close",
        vec3(-2.6, 1.7, -30.),
        vec3(-2., 0., -34.3),
        0.8,
    ),
    view(
        "slam_snow",
        vec3(14.3, 1.7, -6.8),
        vec3(14., 0., -11.5),
        0.8,
    ),
    view("slash", vec3(33., 1.8, -2.8), vec3(33., 0.2, -8.), 0.95),
    view("charge", vec3(43.6, 1.8, -4.), vec3(44., 0., -12.), 0.95),
    view("stack", vec3(20.5, 1.7, -11.6), vec3(20.5, 0., -14.5), 0.9),
];

#[derive(Resource)]
struct Stage {
    view: usize,
    clock: f32,
    paused: bool,
}

#[derive(Resource)]
struct Shot {
    dir: String,
    image: Handle<Image>,
    queue: Vec<usize>,
    settle: u32,
}

fn main() -> AppExit {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.iter().position(|a| a == "--out");
    let plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Magic FX | Telegraphs".into(),
            resolution: SIZE.into(),
            ..default()
        }),
        ..default()
    });
    let mut app = App::new();
    if let Some(i) = out {
        let Some(dir) = args.get(i + 1).cloned() else {
            eprintln!("--out needs a directory");
            return AppExit::error();
        };
        std::fs::create_dir_all(&dir).unwrap();
        let named = &args[i + 2..];
        let queue: Vec<usize> = (0..VIEWS.len())
            .rev()
            .filter(|&v| named.is_empty() || named.iter().any(|n| n == VIEWS[v].name))
            .collect();
        app.add_plugins(plugins.disable::<WinitPlugin>().set(RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..default()
        }))
        .add_plugins((
            ScheduleRunnerPlugin::run_loop(Duration::ZERO),
            RenderDiagnosticsPlugin,
        ))
        .insert_resource(Shot {
            dir,
            image: default(),
            queue,
            settle: 0,
        })
        .add_systems(PostStartup, target)
        .add_systems(Update, capture.before(draw));
    } else {
        app.add_plugins(plugins)
            .add_systems(Update, control.before(draw));
    }
    app.add_plugins((
        MaterializePlugin::new(TomlMaterialDeserializer),
        MagicFxPlugin,
    ))
    .insert_resource(ClearColor(Color::srgb(0.42, 0.55, 0.7)))
    .insert_resource(Stage {
        view: 0,
        clock: 0.,
        paused: false,
    })
    .add_systems(Startup, setup)
    .add_systems(Update, draw.before(MagicFxSet))
    .run()
}

fn control(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mut stage: ResMut<Stage>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
) {
    if keys.just_pressed(KeyCode::Space) {
        stage.paused ^= true;
    }
    let step = usize::from(keys.just_pressed(KeyCode::ArrowRight))
        + (VIEWS.len() - 1) * usize::from(keys.just_pressed(KeyCode::ArrowLeft));
    stage.view = (stage.view + step) % VIEWS.len();
    if !stage.paused {
        stage.clock += time.delta_secs();
    }
    let v = &VIEWS[stage.view];
    **camera = Transform::from_translation(v.eye).looking_at(v.look, Vec3::Y);
}

fn target(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    camera: Single<Entity, With<Camera3d>>,
    mut shot: ResMut<Shot>,
) {
    let mut image = Image::new_target_texture(SIZE.x, SIZE.y, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    shot.image = images.add(image);
    commands
        .entity(*camera)
        .insert(RenderTarget::Image(shot.image.clone().into()));
}

fn capture(
    mut commands: Commands,
    mut shot: ResMut<Shot>,
    mut stage: ResMut<Stage>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(&view) = shot.queue.last() else {
        exit.write(AppExit::Success);
        return;
    };
    let v = &VIEWS[view];
    stage.clock = v.clock;
    **camera = Transform::from_translation(v.eye).looking_at(v.look, Vec3::Y);
    shot.settle += 1;
    if shot.settle == 90 {
        let path = format!("{}/{}.png", shot.dir, v.name);
        commands
            .spawn(Screenshot::image(shot.image.clone()))
            .observe(
                move |event: On<ScreenshotCaptured>,
                      mut shot: ResMut<Shot>,
                      timings: Res<DiagnosticsStore>| {
                    let image = event.image.clone().try_into_dynamic().unwrap().into_rgb8();
                    image.save(&path).unwrap();
                    let pass = |name: &str| {
                        timings
                            .iter()
                            .filter(|d| {
                                d.path().as_str().contains(name)
                                    && d.path().as_str().ends_with("elapsed_gpu")
                            })
                            .filter_map(|d| d.smoothed())
                            .sum::<f64>()
                    };
                    println!("{path}  transparent pass {:.2} ms", pass("transparent"));
                    shot.queue.pop();
                    shot.settle = 0;
                },
            );
    }
}

fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263);
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    ((n ^ (n >> 16)) & 0xffffff) as f32 / 16777215.
}

// Value noise that repeats every `period` cells.
fn noise(x: f32, y: f32, period: i32) -> f32 {
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let s = |t: f32| t * t * (3. - 2. * t);
    let (u, v) = (s(x - x.floor()), s(y - y.floor()));
    let at = |a: i32, b: i32| hash(a.rem_euclid(period), b.rem_euclid(period));
    let row = |b| at(i, b) + (at(i + 1, b) - at(i, b)) * u;
    row(j) + (row(j + 1) - row(j)) * v
}

fn fbm(x: f32, y: f32, period: i32) -> f32 {
    (0..5)
        .map(|o| {
            noise(x * (1 << o) as f32, y * (1 << o) as f32, period << o) * 0.5 / (1 << o) as f32
        })
        .sum()
}

// A rolling hill on the left, flat elsewhere.
fn terrain(p: Vec2) -> f32 {
    let ease = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let hill = 1.6 * ease(-6., -14., p.x) * ease(-4., -9., p.y);
    let pond = -1.3 * ease(6., 3., p.distance(POND));
    hill + pond + 0.07 * (p.x * 0.9).sin() * (p.y * 0.7 + 1.).cos()
}

// Four broad steps stand on the terrain.
fn ground(p: Vec2) -> f32 {
    let step = STAIRS
        .iter()
        .filter(|s| (p - s.0).abs().cmple(s.1).all())
        .map(|s| s.2)
        .fold(f32::MIN, f32::max);
    terrain(p).max(step)
}

const ACTORS: [(Vec3, f32); 7] = [
    (vec3(-1.4, 0., -0.9), 1.),
    (vec3(0.2, 0., -7.6), 1.1),
    (vec3(-9.3, 0., -9.3), 1.),
    (vec3(6., 0., -17.), 1.1),
    (vec3(15.2, 0., -3.4), 1.),
    (vec3(5.6, 0., -6.6), 1.),
    (vec3(-13.6, 0., 1.5), 1.),
];

const POND: Vec2 = vec2(2., 15.);
const WATER: f32 = -0.22;

// What a mark lies on: the water where there is some.
fn surface(p: Vec2) -> f32 {
    let y = ground(p);
    if p.distance(POND) < 7. {
        y.max(WATER)
    } else {
        y
    }
}

const STAIRS: [(Vec2, Vec2, f32); 4] = [
    (vec2(-12., 0.), vec2(0.4, 3.), 0.3),
    (vec2(-12.8, 0.), vec2(0.4, 3.), 0.6),
    (vec2(-13.6, 0.), vec2(0.4, 3.), 0.9),
    (vec2(-16., 0.), vec2(2., 3.), 1.2),
];

fn image(side: u32, format: TextureFormat, mips: bool, sample: impl Fn(f32, f32) -> Vec4) -> Image {
    let mut level: Vec<Vec4> = (0..side * side)
        .map(|i| {
            sample(
                ((i % side) as f32 + 0.5) / side as f32,
                ((i / side) as f32 + 0.5) / side as f32,
            )
        })
        .collect();
    let mut data = Vec::new();
    let mut n = side as usize;
    let mut levels = 0;
    loop {
        data.extend(level.iter().flat_map(|c| {
            (*c * 255.)
                .clamp(Vec4::ZERO, Vec4::splat(255.))
                .to_array()
                .map(|v| v as u8)
        }));
        levels += 1;
        if n == 1 || !mips {
            break;
        }
        n /= 2;
        level = (0..n * n)
            .map(|i| {
                let (x, y, w) = (i % n * 2, i / n * 2, n * 2);
                (level[y * w + x]
                    + level[y * w + x + 1]
                    + level[(y + 1) * w + x]
                    + level[(y + 1) * w + x + 1])
                    / 4.
            })
            .collect();
    }
    let size = Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new_uninit(
        size,
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = levels;
    image.data = Some(data);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        anisotropy_clamp: if mips { 8 } else { 1 },
        ..ImageSamplerDescriptor::linear()
    });
    image
}

fn band(x: f32, center: f32, width: f32) -> f32 {
    (-((x - center) / width).powi(2)).exp()
}

// Masks for strips: U crosses the strip, V runs along it and repeats.
fn mask(name: &str, u: f32, v: f32) -> f32 {
    match name {
        "solid" => 1.,
        "curtain" => {
            // Overlapping tongues of different heights.
            let tongue = |cells: i32, seed: f32, power: f32| {
                let h = 0.12 + 0.88 * noise(seed, v * cells as f32, cells).powf(power);
                (1. - u / h).max(0.).powf(1.3)
            };
            (u * 60.).min(1.)
                * (0.75 * tongue(9, 3., 1.6)
                    + 0.5 * tongue(23, 8., 1.8)
                    + 0.25 * tongue(47, 13., 2.))
        }
        // Low billows, soft on top.
        "dust" => {
            let puff = |cells: i32, seed: f32| {
                let h = 0.3 + 0.7 * noise(seed, v * cells as f32, cells);
                (1. - (u / h).powi(2)).max(0.).powf(1.5)
            };
            (u * 60.).min(1.) * (0.5 * puff(8, 4.) + 0.4 * puff(19, 9.))
        }
        // A standing wave: a full body with a torn lip.
        "surge" => {
            let h = 0.5 + 0.34 * noise(3., v * 7., 7) + 0.16 * noise(8., v * 21., 21);
            let body = 1. - (u / h).min(1.).powi(3);
            (u * 60.).min(1.)
                * body
                * (0.42 + 0.9 * band(u, h * 0.86, 0.13) + 0.3 * noise(5., v * 40., 40))
        }
        "haze" => band(u, 0.5, 0.19) * (v * 12.).min(1.),
        "thread" => band(u, 0.5, 0.16) * (v * 30.).min(1.),
        "strands" => [0., 0.5]
            .map(|start| {
                let phase = TAU * (v + start);
                band(u, 0.5 + 0.3 * phase.sin(), 0.07) * (0.55 + 0.45 * (phase * 2. + 1.).cos())
            })
            .iter()
            .sum(),
        // A swept head pointing at V = 0: a sharp leading edge that burns away behind.
        "dart" => {
            let x = (2. * u - 1.).abs();
            let behind = v - 0.1 - 0.5 * x;
            let edge = if behind < 0. {
                band(behind, 0., 0.03)
            } else {
                (-behind / 0.11).exp()
            };
            edge * (0.75 + 0.45 * noise(u * 14., 2., 14))
                * ((1. - x) * 4.).clamp(0., 1.)
                * ((1. - v) * 5.).min(1.)
        }
        "mote" => {
            band((vec2(u, v) - 0.5).length(), 0., 0.13)
                + 0.3 * band((vec2(u, v) - 0.5).length(), 0., 0.26)
        }
        "glint" => {
            let p = (vec2(u, v) - 0.5).abs() * 2.;
            let ray =
                |a: f32, b: f32| band(b, 0., 0.03 + 0.05 * (1. - a)) * (1. - a).max(0.).powi(2);
            ray(p.x, p.y) + ray(p.y, p.x) + band(p.length(), 0., 0.2)
        }
        _ => unreachable!(),
    }
}

/// One effect root, posed each frame from the stage clock.
#[derive(Component)]
struct Slot(usize);

#[derive(Resource)]
struct Looks(HashMap<String, MagicFxVariant>);

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut solids: ResMut<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<MagicFxMaterial>>,
    mut generic: ResMut<Assets<GenericMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Projection::from(PerspectiveProjection {
            fov: 1.15,
            ..default()
        }),
        MagicFxBillboardTarget {},
        DepthPrepass,
        Msaa::Off,
        Bloom {
            intensity: 0.11,
            ..Bloom::NATURAL
        },
        DistanceFog {
            color: Color::srgb(0.42, 0.55, 0.7),
            falloff: FogFalloff::Linear {
                start: 30.,
                end: 160.,
            },
            ..default()
        },
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 7500.,
            shadow_maps_enabled: true,
            color: Color::srgb(1., 0.93, 0.82),
            ..default()
        },
        Transform::from_xyz(-20., 30., 14.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.insert_resource(GlobalAmbientLight {
        brightness: 420.,
        color: Color::srgb(0.75, 0.85, 1.),
        ..default()
    });

    let paint = |kind: usize| {
        move |u: f32, v: f32| {
            let n = fbm(u * 6., v * 6., 6);
            let fine = fbm(u * 40., v * 40., 40);
            let color = match kind {
                0 => {
                    Vec3::new(0.27, 0.31, 0.15)
                        .lerp(Vec3::new(0.42, 0.35, 0.24), ((n - 0.42) * 6.).clamp(0., 1.))
                        * (0.72 + 0.6 * fine)
                }
                1 => Vec3::new(0.86, 0.9, 0.96) * (0.88 + 0.2 * n),
                _ => {
                    let brick = (v * 6.).floor() * 0.5;
                    let edge = ((u * 3. + brick).fract() - 0.5)
                        .abs()
                        .max(((v * 6.).fract() - 0.5).abs());
                    Vec3::new(0.44, 0.42, 0.4)
                        * (0.75 + 0.5 * fine)
                        * if edge > 0.47 { 0.55 } else { 1. }
                }
            };
            color.extend(1.)
        }
    };
    let mut solid = |kind| {
        let texture = images.add(image(512, TextureFormat::Rgba8UnormSrgb, true, paint(kind)));
        solids.add(StandardMaterial {
            base_color_texture: Some(texture),
            perceptual_roughness: 0.95,
            reflectance: 0.2,
            ..default()
        })
    };
    let [soil, snow, stone] = [solid(0), solid(1), solid(2)];

    const N: usize = 240;
    for (x0, x1, material) in [
        (-30., 10., soil),
        (10., 18., snow),
        (18., 50., stone.clone()),
    ] {
        let mut positions = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        for j in 0..=N {
            for i in 0..=N {
                let p = vec2(
                    x0 + (x1 - x0) * i as f32 / N as f32,
                    25. - 70. * j as f32 / N as f32,
                );
                positions.push([p.x, terrain(p), p.y]);
                uvs.push([p.x / 5., p.y / 5.]);
                if i < N && j < N {
                    let k = (j * (N + 1) + i) as u32;
                    let up = k + N as u32 + 1;
                    indices.extend([k, k + 1, up, up, k + 1, up + 1]);
                }
            }
        }
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
        .with_computed_smooth_normals();
        commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material)));
    }
    for (center, half, height) in STAIRS {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(half.x * 2., height, half.y * 2.))),
            MeshMaterial3d(stone.clone()),
            Transform::from_xyz(center.x, height * 0.5, center.y),
        ));
    }
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(14., 14.))),
        MeshMaterial3d(solids.add(StandardMaterial {
            base_color: Color::srgba(0.1, 0.27, 0.33, 0.72),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.15,
            ..default()
        })),
        Transform::from_xyz(POND.x, WATER, POND.y),
    ));
    // Stand-ins for actors: marks must not paint their backs and shoulders.
    let cloth = solids.add(StandardMaterial {
        base_color: Color::srgb(0.36, 0.2, 0.16),
        perceptual_roughness: 0.9,
        ..default()
    });
    let skin = solids.add(StandardMaterial {
        base_color: Color::srgb(0.38, 0.55, 0.28),
        perceptual_roughness: 0.8,
        ..default()
    });
    let [torso, limb, head] = [
        Capsule3d::new(0.27, 0.62),
        Capsule3d::new(0.1, 0.62),
        Capsule3d::new(0.17, 0.08),
    ]
    .map(|c| meshes.add(c));
    for (at, scale) in ACTORS {
        let foot = vec3(at.x, ground(at.xz()), at.z);
        commands
            .spawn((
                Transform::from_translation(foot).with_scale(Vec3::splat(scale)),
                Visibility::default(),
            ))
            .with_children(|body| {
                let mut part = |mesh: &Handle<Mesh>,
                                material: &Handle<StandardMaterial>,
                                x: f32,
                                y: f32,
                                tilt: f32| {
                    body.spawn((
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::from_xyz(x, y, 0.).with_rotation(Quat::from_rotation_z(tilt)),
                    ));
                };
                part(&torso, &cloth, 0., 1.12, 0.);
                part(&head, &skin, 0., 1.72, 0.);
                for s in [-1., 1.] {
                    part(&limb, &cloth, 0.13 * s, 0.4, 0.);
                    part(&limb, &skin, 0.37 * s, 1.1, 0.2 * s);
                }
            });
    }

    let names = [
        "solid", "curtain", "dust", "surge", "haze", "thread", "strands", "dart", "mote", "glint",
    ];
    let presets: HashMap<String, Handle<GenericMaterial>> = names
        .into_iter()
        .map(|name| {
            let texture = images.add(image(256, TextureFormat::Rgba8Unorm, false, |u, v| {
                Vec4::new(1., 1., 1., mask(name, u, v))
            }));
            let material = materials.add(MagicFxMaterial {
                base: StandardMaterial {
                    unlit: true,
                    alpha_mode: AlphaMode::Add,
                    cull_mode: None,
                    double_sided: true,
                    ..default()
                },
                extension: MagicFxMaterialBase {
                    custom_uniforms: MagicFxMaterialUniforms {
                        scroll_speed: Vec2::ZERO,
                        scroll_repeats: Vec2::ONE,
                        distortion_amount: 0.,
                        ..default()
                    },
                    base_color_texture: Some(texture),
                    ..default()
                },
            });
            (name.into(), generic.add(GenericMaterial::new(material)))
        })
        .collect();
    let recipes: HashMap<String, MagicFxVariantManifest> =
        ron::from_str(include_str!("../assets/telegraphs.ron")).unwrap();
    let looks = recipes
        .iter()
        .map(|(name, recipe)| {
            let look = MagicFxVariant::from_manifest(recipe, &default(), &presets)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            (name.clone(), look)
        })
        .collect();
    commands.insert_resource(Looks(looks));
}

struct Mark {
    look: &'static str,
    at: Vec2,
    yaw: f32,
    shape: GroundShape,
    front: Option<f32>,
    tint: LinearRgba,
    curtain: f32,
    motes: usize,
}

// Warnings last 1.5 s and repeat every 3 s.
fn marks(clock: f32) -> Vec<Mark> {
    let beat = clock % 3.;
    let t = (beat / 1.5).min(1.);
    let hot = |r, g, b| LinearRgba::rgb(r, g, b);
    let mark = |look, at, yaw, shape, front, tint| Mark {
        look,
        at,
        yaw,
        shape,
        front,
        tint,
        curtain: 1.,
        motes: 0,
    };
    let mut list = vec![
        Mark {
            motes: 26,
            ..mark(
                "Acid",
                vec2(0., 0.),
                0.,
                GroundShape::Disc { radius: 2.9 },
                None,
                hot(0.55, 1.7, 0.2),
            )
        },
        Mark {
            motes: 34,
            ..mark(
                "Fire",
                vec2(-8., -10.),
                0.,
                GroundShape::Disc { radius: 3.6 },
                None,
                hot(2.5, 0.52, 0.09),
            )
        },
        mark(
            "Lane",
            vec2(-3.6, -16.),
            0.06,
            GroundShape::Lane {
                length: 13.,
                half_width: 1.1,
            },
            Some(t),
            hot(2.5, 0.6, 0.1),
        ),
        mark(
            "Sweep",
            vec2(0.2, -7.6),
            PI,
            GroundShape::Cone {
                radius: 2.6,
                half_angle: 0.9,
            },
            Some(t),
            hot(1.7, 0.2, 0.07),
        ),
        Mark {
            motes: 22,
            ..mark(
                "Frost",
                vec2(14., -1.8),
                0.,
                GroundShape::Disc { radius: 3. },
                Some(1. - t * t),
                hot(0.3, 1.4, 2.6),
            )
        },
        Mark {
            motes: 20,
            ..mark(
                "Fire",
                vec2(-13.2, 0.3),
                0.,
                GroundShape::Disc { radius: 2.6 },
                Some(1. - t),
                hot(2.5, 0.52, 0.09),
            )
        },
    ];
    list.push(Mark {
        motes: 20,
        ..mark(
            "Fire",
            POND + vec2(-1., -3.),
            0.,
            GroundShape::Disc { radius: 3. },
            None,
            hot(2.5, 0.52, 0.09),
        )
    });
    // Physical hits: steel white, blood red and amber.
    let [steel, blood, amber] = [
        hot(1.1, 1.05, 1.),
        hot(2.1, 0.09, 0.07),
        hot(1.9, 0.8, 0.16),
    ];
    let cone = |radius| GroundShape::Cone {
        radius,
        half_angle: 0.95,
    };
    for (look, at, shape, front, tint) in [
        (
            "Slam",
            vec2(-2., -34.),
            GroundShape::Disc { radius: 3.2 },
            None,
            steel,
        ),
        (
            "Slam",
            vec2(5.5, -34.),
            GroundShape::Disc { radius: 3.2 },
            None,
            blood,
        ),
        (
            "Slam",
            vec2(14., -11.),
            GroundShape::Disc { radius: 2.4 },
            None,
            steel,
        ),
        ("Slash", vec2(30., -9.), cone(3.), Some(t), steel),
        ("Slash", vec2(36., -9.), cone(3.), Some(t), blood),
        (
            "Charge",
            vec2(42., -6.),
            GroundShape::Lane {
                length: 11.,
                half_width: 1.1,
            },
            Some(t),
            steel,
        ),
        (
            "Charge",
            vec2(46., -6.),
            GroundShape::Lane {
                length: 11.,
                half_width: 1.1,
            },
            Some(t),
            amber,
        ),
    ] {
        let motes = if look == "Slam" { 16 } else { 0 };
        list.push(Mark {
            motes,
            ..mark(
                look,
                at,
                if look == "Slash" { PI } else { 0. },
                shape,
                front,
                tint,
            )
        });
    }
    if beat < 1.5 {
        list.push(Mark {
            motes: 30,
            ..mark(
                "Wave",
                vec2(6., -17.),
                0.,
                GroundShape::Disc { radius: 8.5 },
                None,
                hot(1.05, 0.38, 2.3),
            )
        });
    } else if beat < 2.4 {
        let outer = 8.5 * (beat - 1.5) / 0.9;
        let shape = GroundShape::Ring {
            inner: (outer - 0.85).max(0.),
            outer,
        };
        list.push(Mark {
            motes: 40,
            ..mark("Crest", vec2(6., -17.), 0., shape, None, hot(1.5, 0.5, 3.2))
        });
    }
    // Eight overlapping boss marks, for the frame cost.
    for i in 0..8 {
        let at = vec2(20.5, -14.) + Vec2::from_angle(TAU * i as f32 / 8.) * 1.4;
        let look = ["Fire", "Acid", "Wave", "Frost"][i % 4];
        let tint = [
            hot(2.5, 0.52, 0.09),
            hot(0.55, 1.7, 0.2),
            hot(1.05, 0.38, 2.3),
            hot(0.3, 1.4, 2.6),
        ][i % 4];
        list.push(mark(
            look,
            at,
            0.,
            GroundShape::Disc { radius: 4. },
            Some(t),
            tint,
        ));
    }
    list
}

// Counterclockwise from above, in the shape's own frame.
fn outline(shape: GroundShape, mut point: impl FnMut(Vec2)) {
    let arc = |radius: f32, from: f32, to: f32, point: &mut dyn FnMut(Vec2)| {
        let n = ((to - from).abs() * radius / 0.25).ceil().clamp(12., 160.) as usize;
        for i in 0..=n {
            let (s, c) = (from + (to - from) * i as f32 / n as f32).sin_cos();
            point(vec2(s, -c) * radius);
        }
    };
    let line = |a: Vec2, b: Vec2, point: &mut dyn FnMut(Vec2)| {
        let n = (a.distance(b) / 0.25).ceil().max(1.) as usize;
        (0..=n).for_each(|i| point(a.lerp(b, i as f32 / n as f32)));
    };
    match shape {
        GroundShape::Disc { radius } | GroundShape::Ring { outer: radius, .. } => {
            arc(radius, 0., TAU, &mut point)
        }
        GroundShape::Cone { radius, half_angle } => {
            line(
                Vec2::ZERO,
                Vec2::from((-half_angle).sin_cos()) * vec2(radius, -radius),
                &mut point,
            );
            arc(radius, -half_angle, half_angle, &mut point);
            line(
                Vec2::from(half_angle.sin_cos()) * vec2(radius, -radius),
                Vec2::ZERO,
                &mut point,
            );
        }
        GroundShape::Lane {
            length,
            half_width: w,
        } => {
            let corners = [
                vec2(-w, 0.),
                vec2(-w, -length),
                vec2(w, -length),
                vec2(w, 0.),
                vec2(-w, 0.),
            ];
            corners
                .windows(2)
                .for_each(|c| line(c[0], c[1], &mut point));
        }
        GroundShape::Wedge {
            length,
            half_width: w,
        } => {
            let corners = [Vec2::ZERO, vec2(-w, -length), vec2(w, -length), Vec2::ZERO];
            corners
                .windows(2)
                .for_each(|c| line(c[0], c[1], &mut point));
        }
    }
}

fn draw(
    mut commands: Commands,
    mut bodies: ResMut<MagicFxBodies>,
    looks: Res<Looks>,
    stage: Res<Stage>,
    mut slots: Query<(
        Entity,
        &Slot,
        &mut MagicFx,
        &mut Transform,
        &mut MagicFxGround,
        &mut MagicFxPath,
        &mut MagicFxSprites,
    )>,
    mut shown: Local<HashMap<usize, &'static str>>,
) {
    bodies.clear();
    for (at, scale) in ACTORS {
        bodies.body(at.with_y(ground(at.xz())), 0.8 * scale);
    }
    let clock = stage.clock;
    let marks = marks(clock);
    // The aim ribbon and its arrowheads take the last slots.
    let extra = ["Aim", "Darts"];
    let wanted = |slot: usize| {
        marks
            .get(slot)
            .map(|m| m.look)
            .or(extra.get(slot.wrapping_sub(marks.len())).copied())
    };
    for (entity, slot, mut fx, mut pose, mut ground_fx, mut path, mut motes) in &mut slots {
        path.clear();
        motes.clear();
        if wanted(slot.0) != shown.get(&slot.0).copied() {
            commands.entity(entity).despawn();
            shown.remove(&slot.0);
            continue;
        }
        fx.seek(Duration::from_secs_f32(clock.fract()));
        let Some(mark) = marks.get(slot.0) else {
            if slot.0 == marks.len() {
                aim(clock, &mut path, &mut motes);
            } else {
                darts(clock, &mut path);
            }
            continue;
        };
        *pose = Transform::from_xyz(mark.at.x, surface(mark.at), mark.at.y)
            .with_rotation(Quat::from_rotation_y(mark.yaw));
        fx.set_color(mark.tint.into());
        *ground_fx = MagicFxGround {
            shape: Some(mark.shape),
            front: mark.front,
            clock: Some(clock),
            surface: (mark.at.distance(POND) < 7.).then_some(WATER),
        };
        // Points are local to the mark but follow the ground beneath it.
        let base = pose.translation.y;
        let local = |p: Vec2| {
            let world = pose.transform_point(vec3(p.x, 0., p.y));
            vec3(p.x, surface(world.xz()) - base, p.y)
        };
        path.begin(true);
        outline(mark.shape, |p| {
            path.point(local(p), mark.curtain, Color::WHITE)
        });
        let reach = match mark.shape {
            GroundShape::Disc { radius } | GroundShape::Ring { outer: radius, .. } => radius,
            _ => continue,
        };
        for i in 0..mark.motes {
            let [a, b, c] = [1, 2, 3].map(|k| hash(i as i32, k + 17 * slot.0 as i32));
            let age = (clock * (0.35 + 0.4 * b) + c).fract();
            let p = Vec2::from_angle(TAU * a + 0.4 * age) * (reach * (1. - 0.35 * b * c));
            let sway = 0.08 * (clock * 3. + 9. * a).sin();
            let at = local(p) + vec3(sway, 0.05 + age * (0.5 + 0.9 * c), 0.);
            let fade = (age * 8.).min(1.) * (1. - age);
            motes.sprite(
                at,
                Vec2::splat(0.05 + 0.07 * b),
                (LinearRgba::WHITE * (2.6 * fade)).into(),
            );
        }
    }
    for slot in 0..marks.len() + extra.len() {
        let look = wanted(slot).unwrap();
        if let bevy::platform::collections::hash_map::Entry::Vacant(entry) = shown.entry(slot) {
            entry.insert(look);
            let mut fx = MagicFx::new(looks.0[look].clone()).with_seed(slot as u64);
            fx.pause();
            commands.spawn((
                Slot(slot),
                fx,
                MagicFxGround::default(),
                MagicFxPath::default(),
                MagicFxSprites::default(),
            ));
        }
    }
}

// A ranged windup: the ribbon runs to the first obstruction, a pair of arrowheads
// reaches the end as the shot is released, and the glint tightens to match.
const BOW: Vec3 = vec3(5.55, 1.5, -6.2);
const HIT: Vec3 = vec3(5., 1.35, 4.2);

fn aim(clock: f32, path: &mut MagicFxPath, glints: &mut MagicFxSprites) {
    let t = (clock % 3. / 1.5).min(1.);
    path.begin(false);
    const N: usize = 80;
    for i in 0..=N {
        let s = i as f32 / N as f32;
        let light = 0.4 + 0.6 * f32::from(s < t) + 1.2 * band(s, t, 0.05);
        path.point(
            BOW.lerp(HIT, s),
            (s * 14.).min(1.),
            Color::linear_rgba(light, light, light, 1.),
        );
    }
    let size = 0.95 - 0.45 * t;
    glints.sprite(
        BOW,
        Vec2::splat(size),
        Color::linear_rgba(0.5 + t, 0.5 + t, 0.5 + t, 1.),
    );
    glints.sprite(
        HIT,
        Vec2::splat(0.3),
        Color::linear_rgba(0.35, 0.35, 0.35, 1.),
    );
}

fn darts(clock: f32, path: &mut MagicFxPath) {
    let t = (clock % 3. / 1.5).min(1.);
    let along = (HIT - BOW).normalize();
    for (at, light) in [(t, 1.), (t - 0.07, 0.6)] {
        let tip = BOW.lerp(HIT, at.max(0.));
        path.begin(false);
        for i in 0..=4 {
            let tail = tip - along * (0.6 * (1. - i as f32 / 4.));
            path.point(tail, 1., Color::linear_rgba(light, light, light, 1.));
        }
    }
}
