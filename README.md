# Bevy Magic FX

Author mesh effects in RON and play them in Bevy. Version **0.21.0** targets **Bevy 0.20.1** and **bevy_materialize 0.12**. The library has no editor or GUI dependency of its own.

```sh
cargo run --example basic
cargo run --example basic -- --simple-camera
```

The [example](examples/basic.rs) renders [a storm](assets/storm.magicfx.ron) with a moving endpoint, a procedural bolt, an arc, a traveling pulse and repeated [spark bursts](assets/sparks.magicfx.ron). It uses built-in geometry; no separate art download is required.

## Integration

```toml
[dependencies]
bevy = "0.20.1"
bevy_magic_fx = "0.21.0"
bevy_materialize = "0.12"
```

```rust
use bevy::prelude::*;
use bevy_magic_fx::prelude::*;
use bevy_materialize::{MaterializePlugin, prelude::TomlMaterialDeserializer};

App::new().add_plugins((
    DefaultPlugins,
    MaterializePlugin::new(TomlMaterialDeserializer),
    MagicFxPlugin,
));
```

For headless playback tests, install `playback_plugin` **instead of** `MagicFxPlugin`. Provide `Time` and `Assets` resources for `Mesh`, `GenericMaterial` and `MagicFxMaterial`. This runs the same timeline and geometry systems without registering render pipelines or loaders.

1. Register your meshes and material prototypes by name in `bevy::platform::collections::HashMap` maps of `String` to `Handle<Mesh>` and `Handle<GenericMaterial>`. Wrap a `Handle<MagicFxMaterial>` in `GenericMaterial::new` for shader animation. Other Materialize materials can follow motion but do not implement the Magic FX uniforms.
2. Load `*.magicfx.ron` as `MagicFxVariantManifest` through the asset server or deserialize it yourself. Call `MagicFxVariant::from_manifest(&manifest, &meshes, &materials)` once, or `MagicFxVariant::compose(&manifest, &recipes, &meshes, &materials)` for named sub-effects. Recipes are supplied by the caller, not fetched implicitly. Resolution returns contextual errors, including layer and key indices, before playback.
3. Cache the compiled variant. Cloning it shares immutable layer data. Each cast gets its own clock and animated material state. Add `MagicFxBillboardTarget {}` to one camera for facing behavior.

```rust
use bevy::prelude::*;
use bevy_magic_fx::prelude::*;

fn cast(commands: &mut Commands, spell: &MagicFxVariant, hand: Entity, target: Entity) {
    commands.spawn(MagicFx::new(spell.clone())
        .from_entity(hand).to_entity(target)
        .with_seed(42).with_speed(1.2).with_radius(1.5)
        .with_color(Color::srgb(0.5, 0.8, 1.0)).with_intensity(2.0));
}
```

`from_entity` parents the cast to a bone, socket or other transform; a supplied `Transform` is its local offset. For a fixed world endpoint add `MagicFxBeamComponent { end_point: Some(point) }` instead of `to_entity`. A disappearing endpoint ends the cast. Schedule control systems before `MagicFxSet` in `Update`.

## Authoring

```ron
(
    max_time: Some(1.0),
    magic_fx_instances: [(
        shader_variant_name: "glow", mesh_name: "sphere", end_time_offset: 1.0,
        tracks: (
            scale: [(time: 0., value: 0.1), (time: 0.15, value: 1.5, ease: CubicOut),
                    (time: 0.4, value: 1.), (time: 1., value: 2.5)],
            opacity: [(time: 0., value: 1.), (time: 1., value: 0.)],
        ),
        surface: Some((blend: Some(Additive), noise_strength: 0.6, displacement: 0.08)),
    )],
    events: [(time: 0.15, name: "impact")],
)
```

- Times are seconds. `max_time` must cover the last layer, including any random delay and nested bursts. `None` infers the duration. `repeating: true` or `.looping()` repeats the whole timeline, respecting each layer's visibility window.
- `start_transform` and `end_transform` default to identity. Rotation is unwrapped yaw, pitch, roll in radians (YXZ). Tracks override individual channels of the interpolated start/end state. Keys are strictly increasing in **layer-local** time; easing belongs to the destination key. Values hold outside the keyed interval.
- Tracks: `translation`, `rotation`, `scale` or `scale_xyz`, `color`, `opacity`, `emissive_intensity`, `scroll_speed`, `distortion_amount`, `dissolve`, `displacement`, `screen_distortion`, `noise_strength`, `fresnel_power`. Color interpolation is linear HDR. Opacity overrides tint alpha; the material retains the original quadratic tint fade.
- `variation` accepts `translation`, `rotation`, fractional `scale` (0–1) and positive `delay`. A fixed cast seed reproduces the same samples.
- `revolve: Some((count: 8, step: 0.785398, turns: 1.))` distributes copies around Y from +X toward +Z. Key a radial translation, or use zero `turns` with `ballistic` for a burst. `phase` and `step` are radians; `spin` controls rotation per radian of travel. `turn_spread`, `height_spread`, `bob` and `wobble` vary the paths.
- `ballistic: Some((velocity: (3., 5., 0.), spread: (0.4, 1., 0.), acceleration: (0., -9.81, 0.), floor: Some(0.), align: true))` adds analytic flight to the keyed origin. Each copy launches along its initial azimuth. `align` points local +Y along the velocity; `floor` clips descending pieces. Seeking and replay use the same seeded trajectory.
- An event may specify `name`, `spawn`, or both, with optional `count` and `interval`. A spawn embeds one cycle of the named recipe at that time. Nesting is limited to 32 levels and 16,384 expanded layers/events. Listen for `MagicFxMarker` messages for audio or gameplay cues, and `MagicFxInstanceChildAdded` for layer entities. Catch-up emits markers for at most the latest 64 cycles per frame.

### Geometry and materials

`Standard`, `Billboard` and `BillboardVertically` require a named mesh. Other styles generate their own. Configure them under `geometry`:

| Style | Controls |
| --- | --- |
| `Beam` | `width`, `pulse` for a traveling flare, target endpoint |
| `Lightning` | `segments`, `branches`, `jitter`, `flicker_hz`, target endpoint |
| `Arc` | `arc_height`, `segments`, target endpoint; set `pulse: true` to travel along the curve instead of drawing the strip |
| `Trail` | `trail_seconds`, `segments`, `width`; records world motion unless the root supplies `MagicFxTrajectory` or a sweep |
| `Ribbon` | `points` (local polyline), `width` |
| `Lines` | `width`; attach `MagicFxLines` to the root, call `clear()` then `line` or `line_gradient` before `MagicFxSet` for a batch of independent layer-local segments, e.g. terrain-following warning contours. Empty batches are hidden. |
| `Trail` with `fx.set_sweep(Some(radians))` | A flat weapon arc from local −Z around +Y back to the start of the swing. `radius` is the outer edge, `width` reaches inward, `segments` sets resolution. UVs run from inner to outer edge and from blade to tail. Use `None` to resume motion trails. |
| `Orbit` | `radius`, `angular_speed`, `count` |
| `Emitter` | `count`, `speed`, `gravity`, `width`; optional `points` (two or more nonzero local offsets) launch particles outward from a shell or ring, cycling through the offsets in order |
| `GroundDecal` | `radius`, `decal_offset`; local XZ quad, not a terrain projector |
| `GroundDisc` | `radius`, `inner_radius` (default zero), `segments` (3–256), `decal_offset`; an XZ disc or annulus. `fx.set_inner_radius(Some(r))` overrides the local hole radius; `None` restores the recipe. Values outside `0 <= r < radius` hide the layer. |
| `GroundProjector` | `ground`; paints a sharp shape onto slopes, stairs and caves. See [Ground shapes](#ground-shapes). Needs `DepthPrepass`. |
| `Path` | `width`, `facing`, `tile`; attach `MagicFxPath` to the root. Before `MagicFxSet`, call `clear()`, `begin(closed)` and `point(position, width, tint)` for each local point. Unlike `Lines`, points share edges, so a texture flows along the whole strip. `facing: Up` stands the strip on its points like a curtain. `tile` is the length of one texture repeat. |
| `Sprites` | Attach `MagicFxSprites` to the root. Before `MagicFxSet`, call `clear()` then `sprite(center, scale, tint)` for each local point. Camera-facing quads share one mesh per layer; `width` scales each sprite. |

### Ground shapes

`GroundProjector` reads the depth prepass and paints whatever ground is inside its box. It uses the same technique as Bevy's `ForwardDecal`, but a flat decal quad clips on slopes and stairs. One draw darkens the ground and adds light, so marks stay readable on snow.

```ron
(shader_variant_name: "solid", fx_style: GroundProjector, end_time_offset: 1.,
    geometry: (ground: (shape: Disc(radius: 3.), pattern: Cracks, tile: 1.05,
        edge: 0.045, hot: (red: 5.5, green: 2.1, blue: 0.25, alpha: 1.), glow: 0.55, body: 1.05, shade: 0.9)))
```

- Shapes: `Disc`, `Ring`, `Lane`, `Cone` and `Wedge`. The last three extend toward local −Z. `GroundShape::signed_distance` is the drawn boundary, for checking against a hit test.
- Patterns: `None`, `Flow`, `Cracks`, `Bubbles`, `Ripples`, `Chevrons`, `Frost` and `Texture`. All but `Texture` are procedural.
- Widths (`edge`, `glow`, `spill`, `front`, `wake`, `tile`) are world units and ignore the effect's scale. `height` is the reach above and below the origin.
- Attach `MagicFxGround` to the root to set the `shape`, a moving `front` (0–1), the pattern `clock` and a translucent `surface` height, such as water, for each cast.
- Surfaces steeper than `slope` are skipped. To keep marks off actors, refill the `MagicFxBodies` resource before `MagicFxSet` with each actor's feet and reach. A shape avoids its 12 closest bodies.
- The layer always blends premultiplied and unlit, whatever its material says.

[`examples/telegraphs.rs`](examples/telegraphs.rs) has ready-made looks: `cargo run --example telegraphs`, or add `-- --out DIR` to render PNGs offscreen.

For a custom material `M`, add `instance_material::<M>` alongside `MaterialPlugin::<M>` to give each layer a private copy. After `MagicFxSet`, query `MeshMaterial3d<M>` and `MagicFxSample` on the child for its local `age`, `progress` and `tint`. Hidden layers retain their last sample. Other generic materials share the registered prototype.

`surface` controls `blend` (`Additive`, `Alpha`, `Multiply`, `Opaque`), `radial_uv`, two scrolling noise fields, a three-stop linear RGBA `color_ramp`, `dissolve`, `edge_color`, `edge_width`, `displacement` and `emissive_intensity`. Supply `DepthPrepass` on the camera for `soft_intersection` and `ScreenSpaceTransmission` for `screen_distortion`. Use an unlit, double-sided prototype for glowing strips. Texture, mask, flipbook grid and Fresnel settings live on `MagicFxMaterialBase`.

For a replicated projectile, attach `MagicFxTrajectory { velocity, acceleration }` to the effect root. Both vectors are in world units at the current instant (per second and per second squared). The trail reconstructs the recent constant-acceleration path, clipped to layer age, so it works on a catch-up spawn or after `seek` without connecting unrelated positions. For arbitrary motion, omit the component to record the actual path instead. `MagicFx::set_color` changes the cast tint without replacing its layers.

## Playback and migration from 0.19

- Replace `MagicFxVariantComponent { magic_fx, start_time }` with `MagicFx::new(variant)` or `.at(age)` for a catch-up spawn. `duration` replaces `max_time_offset`; `from_manifest` no longer needs the unused asset resources. `MagicFxSet` replaces `MagixFxStandardUpdateSet`.
- Query `&mut MagicFx` to `pause`, `resume`, `set_speed`, `seek(Duration)` or `stop(fade_duration)`. `position()` reports the local playhead. Seeking does not replay audio markers. Trails clear their history on seek and cannot reconstruct motion that was not recorded. A zero fade stops immediately on the next update. Use a transparent material for a visible fade.
- Existing start/end RON layers are supported. A `Beam` now generates its own camera-facing strip. Use `geometry.width` to size it. External authoring tools can deserialize, validate, sample `Tracks`, and serialize the same manifests. Reload by recompiling changed assets and spawning the new variant; already-running casts retain their original recipe.

MIT license.
