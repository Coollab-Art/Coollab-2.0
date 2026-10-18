use crate::prelude::*;
use glam::dcamera::rh;
use values::prelude::*;

#[derive(Debug, Clone)]
pub struct OpOrbitCameraDesc {
    pub label: Option<String>,
    pub orbit: InputPin<DtyVec3>,
    pub target: InputPin<DtyVec3>,
    pub render_size: InputPin<DtyImageSize>,
}

impl OpOrbitCameraDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.orbit.from, self.target.from, self.render_size.from]
    }
}

pub type OpOrbitCamera = OpOrbitCameraDesc;

impl Operation for OpOrbitCameraDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Orbit Camera")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let orbit = ctx.resolve_value(self.orbit.from)?;
        let target = ctx.resolve_value(self.target.from)?;
        let render_size = ctx.resolve_value(self.render_size.from)?;

        let Value::Vec3(orbit) = orbit else {
            return Err(user_error!("OrbitCamera expects a Vec3 for orbit"));
        };
        let Value::Vec3(target) = target else {
            return Err(user_error!("OrbitCamera expects a Vec3 for target"));
        };
        let Value::ImageSize(render_size) = render_size else {
            return Err(user_error!(
                "OrbitCamera expects an ImageSize for render_size"
            ));
        };

        let orbit = orbit.0;
        let target = target.0;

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
        Ok(vec![
            Data::Value(Value::Mat4(Mat4Value(view_proj))),
            Data::Value(Value::Vec3(Vec3Value(eye))),
            Data::Value(Value::Mat4(Mat4Value(inv_view_proj))),
        ])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
