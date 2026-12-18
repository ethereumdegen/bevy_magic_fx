use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Transform with unwrapped Euler angles, allowing tracks to span multiple turns.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct EulerTransform {
    pub translation: Vec3,
    /// Angles in radians in YXZ order: yaw, pitch, roll.
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Default for EulerTransform {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

impl EulerTransform {
    pub fn to_transform(self) -> Transform {
        Transform {
            translation: self.translation,
            rotation: Quat::from_euler(
                EulerRot::YXZ,
                self.rotation.x,
                self.rotation.y,
                self.rotation.z,
            ),
            scale: self.scale,
        }
    }
}
