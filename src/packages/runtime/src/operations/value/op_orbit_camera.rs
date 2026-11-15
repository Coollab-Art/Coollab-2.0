use crate::prelude::*;
use glam::dcamera::rh;
use values::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpOrbitCamera {
    pub label: Option<String>,
    pub orbit: InputPin<DtyVec3>,
    pub target: InputPin<DtyVec3>,
    pub render_size: InputPin<DtyImageSize>,
}

impl Execute for OpOrbitCamera {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let orbit = ctx.resolve(&self.orbit)?.0;
        let target = ctx.resolve(&self.target)?.0;
        let render_size = ctx.resolve(&self.render_size)?;

        // Prevent radius from being exactly zero to avoid a degenerate look_at matrix
        let radius = orbit.x.max(0.00001);
        let theta_rad = orbit.y.to_radians();
        let phi_rad = orbit.z.to_radians();

        let radius_sin_phi = radius * phi_rad.sin();
        let eye = glam::DVec3::new(
            radius_sin_phi * theta_rad.sin() + target.x,
            radius * phi_rad.cos() + target.y,
            radius_sin_phi * theta_rad.cos() + target.z,
        );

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
            Data::Value(Value::Mat4(Mat4Value(view_proj))),
            Data::Value(Value::Vec3(Vec3Value(eye))),
            Data::Value(Value::Mat4(Mat4Value(inv_view_proj))),
        ]))
    }
}

impl OpTraits for OpOrbitCamera {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
