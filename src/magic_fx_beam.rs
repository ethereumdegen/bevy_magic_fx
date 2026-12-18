use bevy::prelude::*;

/// An optional, world-space endpoint on the effect root. Change it at runtime to
/// aim a tether without attaching the other end to an entity.
#[derive(Component, Clone, Debug, Default)]
pub struct MagicFxBeamComponent {
    pub end_point: Option<Vec3>,
}
