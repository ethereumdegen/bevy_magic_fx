# Bevy Magic FX

Author mesh effects in RON and play them in Bevy. Version **0.20.0** targets **Bevy 0.20.1** and **bevy_materialize 0.12**. The library has no editor or GUI dependency of its own.

```sh
cargo run --example basic
cargo run --example basic -- --simple-camera
```

The [example](examples/basic.rs) renders [a storm](assets/storm.magicfx.ron) with a moving endpoint, a procedural bolt, an arc, a traveling pulse and repeated [spark bursts](assets/sparks.magicfx.ron). It uses built-in geometry; no separate art download is required.

## Integration

```toml
[dependencies]
bevy = "0.20.1"
bevy_magic_fx = "0.20"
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
- An event may specify `name`, `spawn`, or both, with optional `count` and `interval`. A spawn embeds one cycle of the named recipe at that time. Nesting is limited to 32 levels and 16,384 expanded layers/events. Listen for `MagicFxMarker` messages for audio or gameplay cues, and `MagicFxInstanceChildAdded` for layer entities. Catch-up emits markers for at most the latest 64 cycles per frame.

### Geometry and materials

`Standard`, `Billboard` and `BillboardVertically` require a named mesh. Other styles generate their own. Configure them under `geometry`:

| Style | Controls |
| --- | --- |
| `Beam` | `width`, `pulse` for a traveling flare, target endpoint |
| `Lightning` | `segments`, `branches`, `jitter`, `flicker_hz`, target endpoint |
| `Arc` | `arc_height`, `segments`, target endpoint |
| `Trail` | `trail_seconds`, `segments`, `width`; records world motion |
| `Ribbon` | `points` (local polyline), `width` |
| `Orbit` | `radius`, `angular_speed`, `count` |
| `Emitter` | `count`, `speed`, `gravity`, `width` |
| `GroundDecal` | `radius`, `decal_offset`; local XZ quad, not a terrain projector |

`surface` controls `blend` (`Additive`, `Alpha`, `Multiply`, `Opaque`), `radial_uv`, two scrolling noise fields, a three-stop linear RGBA `color_ramp`, `dissolve`, `edge_color`, `edge_width`, `displacement` and `emissive_intensity`. Supply `DepthPrepass` on the camera for `soft_intersection` and `ScreenSpaceTransmission` for `screen_distortion`. Use an unlit, double-sided prototype for glowing strips. Texture, mask, flipbook grid and Fresnel settings live on `MagicFxMaterialBase`.

## Playback and migration from 0.19

- Replace `MagicFxVariantComponent { magic_fx, start_time }` with `MagicFx::new(variant)` or `.at(age)` for a catch-up spawn. `duration` replaces `max_time_offset`; `from_manifest` no longer needs the unused asset resources. `MagicFxSet` replaces `MagixFxStandardUpdateSet`.
- Query `&mut MagicFx` to `pause`, `resume`, `set_speed`, `seek(Duration)` or `stop(fade_duration)`. `position()` reports the local playhead. Seeking does not replay audio markers. Trails clear their history on seek and cannot reconstruct motion that was not recorded. A zero fade stops immediately on the next update. Use a transparent material for a visible fade.
- Existing start/end RON layers are supported. A `Beam` now generates its own camera-facing strip. Use `geometry.width` to size it. External authoring tools can deserialize, validate, sample `Tracks`, and serialize the same manifests. Reload by recompiling changed assets and spawning the new variant; already-running casts retain their original recipe.

MIT license.
