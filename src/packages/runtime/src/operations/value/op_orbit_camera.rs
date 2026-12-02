use crate::prelude::*;
use glam::dcamera::rh;
use slots::prelude::*;

/// A camera orbiting `target`: `distance` away, turned `azimuth` around the
/// up axis from +Z towards +X, and raised `elevation` above the horizon.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpOrbitCamera {
    // TODO(Slots) a `Length`, once the length units are designed (`LengthUnit`).
    pub distance: InputPin<DtyNumber>,
    pub azimuth: InputPin<DtyAngle>,
    pub elevation: InputPin<DtyAngle>,
    pub target: InputPin<DtyPosition3D>,
    pub render_size: InputPin<DtyImageSize>,
}

impl Execute for OpOrbitCamera {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let distance = ctx.resolve(&self.distance)?.0;
        let azimuth = ctx.resolve(&self.azimuth)?.0;
        let elevation = ctx.resolve(&self.elevation)?.0;
        let target = ctx.resolve(&self.target)?.0;
        let render_size = ctx.resolve(&self.render_size)?;

        let eye = orbit_eye(distance, azimuth, elevation, target);

        let aspect = render_size.0.width() as f64 / render_size.0.height() as f64;
        let fov_y = 45.0_f64.to_radians();
        let view = rh::view::look_at_mat4(eye, target, glam::DVec3::Y);
        // wgpu's NDC convention is DirectX's: Z in [0, 1], Y up.
        let proj = rh::proj::directx::perspective(fov_y, aspect, 0.001, 10000.0);
        let view_proj = proj * view;

        let inv_view_proj = view_proj.inverse();

        // Order must match the compiler's `OrbitCameraOutputs` field order - the
        // one link the `StaticOutputs` derive cannot make, since `runtime` can't
        // see that struct.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::Matrix4(Matrix4Value(view_proj))),
            Data::Value(Value::Position3D(Position3DValue(eye))),
            Data::Value(Value::Matrix4(Matrix4Value(inv_view_proj))),
        ]))
    }
}

/// Where the camera sits, its angles in radians, as an `AngleValue` holds them.
fn orbit_eye(distance: f64, azimuth: f64, elevation: f64, target: glam::DVec3) -> glam::DVec3 {
    // Prevent radius from being exactly zero to avoid a degenerate look_at matrix
    let radius = distance.max(0.00001);
    let horizontal = radius * elevation.cos();
    target
        + glam::DVec3::new(
            horizontal * azimuth.sin(),
            radius * elevation.sin(),
            horizontal * azimuth.cos(),
        )
}

impl OpTraits for OpOrbitCamera {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || {
            Some(vec![
                DtyMatrix4::data_type(),
                DtyPosition3D::data_type(),
                DtyMatrix4::data_type(),
            ])
        },
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An azimuth of 90 degrees turns the camera from +Z to +X; an elevation
    /// of 90 degrees puts it straight above its target.
    #[test]
    fn the_angles_turn_the_camera_as_degrees_do() {
        let target = glam::DVec3::new(1., 2., 3.);
        let front = orbit_eye(2., 0., 0., target);
        assert!(front.abs_diff_eq(target + glam::DVec3::new(0., 0., 2.), 1e-9));
        let side = orbit_eye(2., 90f64.to_radians(), 0., target);
        assert!(side.abs_diff_eq(target + glam::DVec3::new(2., 0., 0.), 1e-9));
        let above = orbit_eye(2., 30f64.to_radians(), 90f64.to_radians(), target);
        assert!(above.abs_diff_eq(target + glam::DVec3::new(0., 2., 0.), 1e-9));
    }
}
