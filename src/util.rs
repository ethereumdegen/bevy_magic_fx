use bevy::prelude::*;

use crate::euler_transform::EulerTransform;

pub(crate) fn lerp_euler_transforms(
    start: &EulerTransform,
    end: &EulerTransform,
    t: f32,
    ease: EaseFunction,
) -> EulerTransform {
    let t = ease.sample_clamped(t);
    EulerTransform {
        translation: start.translation.lerp(end.translation, t),
        rotation: start.rotation.lerp(end.rotation, t),
        scale: start.scale.lerp(end.scale, t),
    }
}

pub(crate) fn lerp_colors(start: &Color, end: &Color, t: f32, ease: EaseFunction) -> Color {
    let t = ease.sample_clamped(t);
    Color::LinearRgba(start.to_linear().mix(&end.to_linear(), t))
}
