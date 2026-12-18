use bevy::prelude::{Color, Curve, EaseFunction, Mix, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{euler_transform::EulerTransform, magicfx_material::MagicFxMaterialUniforms};

/// One value at a layer-local time in seconds.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Keyframe<T> {
    pub time: f32,
    pub value: T,
    /// Easing from the previous key to this key. Ignored on the first key.
    #[serde(default = "linear")]
    pub ease: EaseFunction,
}

fn linear() -> EaseFunction {
    EaseFunction::Linear
}

/// Optional overrides for the layer's start/end interpolation.
/// Each nonempty track holds its first and last values outside the keyed interval.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tracks {
    pub translation: Vec<Keyframe<Vec3>>,
    /// Unwrapped yaw, pitch and roll in radians (YXZ order).
    pub rotation: Vec<Keyframe<Vec3>>,
    /// Uniform scale. Use either `scale` or `scale_xyz`, not both.
    pub scale: Vec<Keyframe<f32>>,
    pub scale_xyz: Vec<Keyframe<Vec3>>,
    /// Interpolated in linear RGBA, without clipping HDR channels.
    pub color: Vec<Keyframe<Color>>,
    /// Overrides the alpha component of `color`.
    pub opacity: Vec<Keyframe<f32>>,
    pub emissive_intensity: Vec<Keyframe<f32>>,
    pub scroll_speed: Vec<Keyframe<Vec2>>,
    pub distortion_amount: Vec<Keyframe<f32>>,
    pub dissolve: Vec<Keyframe<f32>>,
    pub displacement: Vec<Keyframe<f32>>,
    pub screen_distortion: Vec<Keyframe<f32>>,
    pub noise_strength: Vec<Keyframe<f32>>,
    pub fresnel_power: Vec<Keyframe<f32>>,
}

impl Tracks {
    pub fn is_empty(&self) -> bool {
        self.translation.is_empty()
            && self.rotation.is_empty()
            && self.scale.is_empty()
            && self.scale_xyz.is_empty()
            && self.color.is_empty()
            && self.opacity.is_empty()
            && self.emissive_intensity.is_empty()
            && self.scroll_speed.is_empty()
            && self.distortion_amount.is_empty()
            && self.dissolve.is_empty()
            && self.displacement.is_empty()
            && self.screen_distortion.is_empty()
            && self.noise_strength.is_empty()
            && self.fresnel_power.is_empty()
    }

    /// Check times, values and easing parameters before playback.
    pub fn validate(&self, duration: f32) -> Result<(), String> {
        if !duration.is_finite() || duration < 0.0 {
            return Err(format!(
                "layer duration must be finite and nonnegative, got {duration}"
            ));
        }
        self.validate_window(0., duration)
    }

    pub(crate) fn validate_window(&self, start: f32, end: f32) -> Result<(), String> {
        let window = (start, end);
        if !self.scale.is_empty() && !self.scale_xyz.is_empty() {
            return Err("tracks.scale and tracks.scale_xyz are mutually exclusive".into());
        }
        validate_keys("translation", &self.translation, window, Vec3::is_finite)?;
        validate_keys("rotation", &self.rotation, window, Vec3::is_finite)?;
        validate_keys("scale_xyz", &self.scale_xyz, window, Vec3::is_finite)?;
        validate_keys("scroll_speed", &self.scroll_speed, window, Vec2::is_finite)?;
        validate_keys("color", &self.color, window, |value| {
            let c = value.to_linear();
            c.red.is_finite()
                && c.green.is_finite()
                && c.blue.is_finite()
                && (0.0..=1.0).contains(&c.alpha)
        })?;
        for (name, keys) in [("opacity", &self.opacity), ("dissolve", &self.dissolve)] {
            validate_keys(name, keys, window, |value| (0.0..=1.0).contains(&value))?;
        }
        for (name, keys) in [
            ("scale", &self.scale),
            ("emissive_intensity", &self.emissive_intensity),
            ("distortion_amount", &self.distortion_amount),
            ("displacement", &self.displacement),
            ("screen_distortion", &self.screen_distortion),
            ("noise_strength", &self.noise_strength),
            ("fresnel_power", &self.fresnel_power),
        ] {
            validate_keys(name, keys, window, f32::is_finite)?;
        }
        Ok(())
    }

    /// Apply only keyed components to the interpolated transform and uniforms.
    pub fn sample(
        &self,
        seconds: f32,
        transform: &mut EulerTransform,
        uniforms: &mut MagicFxMaterialUniforms,
    ) {
        if let Some(value) = sample(&self.translation, seconds, Vec3::lerp) {
            transform.translation = value;
        }
        if let Some(value) = sample(&self.rotation, seconds, Vec3::lerp) {
            transform.rotation = value;
        }
        if let Some(value) = sample(&self.scale, seconds, lerp) {
            transform.scale = Vec3::splat(value);
        } else if let Some(value) = sample(&self.scale_xyz, seconds, Vec3::lerp) {
            transform.scale = value;
        }
        if let Some(value) = sample(&self.scroll_speed, seconds, Vec2::lerp) {
            uniforms.scroll_speed = value;
        }
        if let Some(value) = sample(&self.color, seconds, |a, b, t| {
            Color::LinearRgba(a.to_linear().mix(&b.to_linear(), t))
        }) {
            uniforms.tint_color = value.to_linear();
            uniforms.tint_color.alpha = uniforms.tint_color.alpha.clamp(0.0, 1.0);
        }
        if let Some(value) = sample(&self.opacity, seconds, lerp) {
            uniforms.tint_color.alpha = value.clamp(0.0, 1.0);
        }
        if let Some(value) = sample(&self.dissolve, seconds, lerp) {
            uniforms.dissolve = value.clamp(0.0, 1.0);
        }
        for (keys, target) in [
            (&self.emissive_intensity, &mut uniforms.emissive_intensity),
            (&self.distortion_amount, &mut uniforms.distortion_amount),
            (&self.displacement, &mut uniforms.displacement),
            (&self.screen_distortion, &mut uniforms.screen_distortion),
            (&self.noise_strength, &mut uniforms.noise_strength),
            (&self.fresnel_power, &mut uniforms.fresnel_power),
        ] {
            if let Some(value) = sample(keys, seconds, lerp) {
                *target = value;
            }
        }
    }
}

fn validate_keys<T: Copy + std::fmt::Debug>(
    name: &str,
    keys: &[Keyframe<T>],
    (start, end): (f32, f32),
    valid: impl Fn(T) -> bool,
) -> Result<(), String> {
    let duration = end - start;
    for (i, key) in keys.iter().enumerate() {
        // Decimal endpoints can round down on subtraction. Also accept a
        // local key that lands exactly on the authored absolute end in f32.
        if !(0.0..=duration).contains(&key.time)
            && !(key.time > duration && start + key.time == end)
        {
            return Err(format!(
                "tracks.{name}[{i}].time must be in 0..={duration} seconds, got {}",
                key.time
            ));
        }
        if i > 0 && key.time <= keys[i - 1].time {
            return Err(format!(
                "tracks.{name}[{i}].time must be strictly greater than {} seconds",
                keys[i - 1].time
            ));
        }
        if !valid(key.value) {
            return Err(format!(
                "tracks.{name}[{i}].value is non-finite or out of range: {:?}",
                key.value
            ));
        }
        match key.ease {
            EaseFunction::Elastic(omega) if !omega.is_finite() || omega == 0.0 => {
                return Err(format!(
                    "tracks.{name}[{i}].ease requires a finite nonzero Elastic frequency"
                ));
            }
            EaseFunction::Steps(count, _) if count == 0 || count >= isize::MAX as usize => {
                return Err(format!(
                    "tracks.{name}[{i}].ease has invalid step count {count}"
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

fn sample<T: Copy>(
    keys: &[Keyframe<T>],
    seconds: f32,
    mix: impl FnOnce(T, T, f32) -> T,
) -> Option<T> {
    let (before, after) = keys.split_at(keys.partition_point(|key| key.time < seconds));
    let Some(start) = before.last() else {
        return after.first().map(|key| key.value);
    };
    let Some(end) = after.first() else {
        return Some(start.value);
    };
    if seconds == end.time {
        return Some(end.value);
    }
    let t = (seconds - start.time) / (end.time - start.time);
    Some(mix(start.value, end.value, end.ease.sample_clamped(t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key<T>(time: f32, value: T) -> Keyframe<T> {
        Keyframe {
            time,
            value,
            ease: EaseFunction::Linear,
        }
    }

    #[test]
    fn ron_uses_destination_ease_and_holds_endpoints() {
        let tracks: Tracks = ron::from_str(
            "(scale: [
            (time: 0.5, value: 1.0),
            (time: 1.5, value: 9.0, ease: CubicOut),
            (time: 2.5, value: 1.0),
        ])",
        )
        .unwrap();
        tracks.validate(3.0).unwrap();
        let mut transform = EulerTransform {
            translation: Vec3::X,
            ..Default::default()
        };
        let mut uniforms = MagicFxMaterialUniforms::default();
        for (seconds, expected) in [(0.0, 1.0), (1.0, 8.0), (1.5, 9.0), (2.0, 5.0), (3.0, 1.0)] {
            tracks.sample(seconds, &mut transform, &mut uniforms);
            assert_eq!(transform.scale, Vec3::splat(expected));
            assert_eq!(transform.translation, Vec3::X);
        }
    }

    #[test]
    fn opacity_overrides_linear_hdr_color_without_clipping_rgb() {
        let tracks = Tracks {
            color: vec![
                key(0.0, Color::linear_rgba(4.0, 0.0, 0.0, 1.0)),
                key(1.0, Color::BLACK),
            ],
            opacity: vec![key(0.5, 0.25)],
            ..Default::default()
        };
        tracks.validate(1.0).unwrap();
        let mut uniforms = MagicFxMaterialUniforms::default();
        tracks.sample(0.5, &mut EulerTransform::default(), &mut uniforms);
        assert_eq!(uniforms.tint_color.red, 2.0);
        assert_eq!(uniforms.tint_color.alpha, 0.25);
    }

    #[test]
    fn delayed_layer_accepts_rounded_endpoint_but_not_a_later_key() {
        let mut layer: crate::magic_fx_variant::MagicFxInstanceManifest = ron::from_str(
            r#"(shader_variant_name: "spark", start_time_offset: 0.185, end_time_offset: 1.185,
                tracks: (opacity: [(time: 0., value: 1.), (time: 1., value: 0.)]))"#,
        )
        .unwrap();
        layer.validate().unwrap();
        layer.tracks.opacity[1].time = 1_f32.next_up();
        assert!(layer.validate().unwrap_err().contains("opacity[1].time"));
    }

    #[test]
    fn invalid_keys_report_track_index_and_field() {
        let mut tracks = Tracks {
            translation: vec![key(0.5, Vec3::ZERO), key(1.0, Vec3::X)],
            ..Default::default()
        };
        for time in [0.5, 0.25, -1.0, 1.1, f32::NAN, f32::INFINITY] {
            tracks.translation[1].time = time;
            assert!(
                tracks
                    .validate(1.0)
                    .unwrap_err()
                    .contains("translation[1].time")
            );
        }
        tracks.translation[1] = key(1.0, Vec3::new(0.0, f32::NAN, 0.0));
        assert!(
            tracks
                .validate(1.0)
                .unwrap_err()
                .contains("translation[1].value")
        );
    }
}
