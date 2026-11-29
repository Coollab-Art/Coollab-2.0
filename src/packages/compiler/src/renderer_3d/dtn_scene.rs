use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnOrbitCamera, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::renderer_3d::model_parsing::parse_model;
use crate::renderer_3d::pbr_deferred::DtnPbrDeferredRenderer;
use runtime::operations::prelude::{
    DataType, DtyAngle, DtyBool, DtyImageSize, DtyNumber, DtyPath, DtyPosition3D,
};
use slots::prelude::{BoolValue, NumberValue, PathValue, Value};
use slots::{InheritedRole, SimpleType, SlotType, TypeKind};
use std::path::PathBuf;
use utils::Result;

/// A model file rendered by `DtnPbrDeferredRenderer` through an orbit camera.
/// Outputs the lit image, `Radiance`. The camera pins are left for the caller to feed - see
/// `156-Scene Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnScene {
    pub label: Option<String>,
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    /// How far the camera sits from `target` (`DtnOrbitCamera`).
    // TODO(Slots) a `Length`, once the length units are designed (`LengthUnit`).
    pub distance: InputPin<DtyNumber>,
    /// The camera turned around the up axis, from +Z towards +X.
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Angle))]
    pub azimuth: InputPin<DtyAngle>,
    /// The camera raised above the horizon.
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Angle))]
    pub elevation: InputPin<DtyAngle>,
    /// The world-space point the camera looks at.
    // TODO(Slots) a world `Position3D` in its length unit, once the length units are designed (`LengthUnit`): until then a position value holds no encoding to declare.
    #[data_node(accepts = ::slots::Accepts::Any)]
    pub target: InputPin<DtyPosition3D>,
    /// Path to the HDR environment map used for image-based lighting.
    pub lighting: InputPin<DtyPath>,
    /// Whether the background skybox is rendered.
    pub render_skybox: InputPin<DtyBool>,
    pub ao_radius: InputPin<DtyNumber>,
    pub ao_intensity: InputPin<DtyNumber>,
    pub ao_bias: InputPin<DtyNumber>,
    path: PathBuf,
}

impl Default for DtnScene {
    fn default() -> Self {
        let mut scene = dtn_scene_with_pins!({
            label: None,
            path: PathBuf::new(),
        });
        // Looking at the model from the side, one unit away. Load-bearing: this
        // is what a read of the value store plugged into the pin starts at, and
        // the type's own default is a zero distance sitting on the target. See
        // `156-Scene Node.md`.
        scene.distance.default = Some(Value::Number(NumberValue(1.0)));
        scene.lighting.default = Some(Value::Path(PathValue::new(PathBuf::from(
            "src/model_tests/lightroom_14b.hdr",
        ))));
        scene.render_skybox.default = Some(Value::Bool(BoolValue(false)));
        let number = |default: f64| Some(Value::Number(NumberValue(default)));
        scene.ao_radius.default = number(0.1);
        scene.ao_intensity.default = number(1.0);
        scene.ao_bias.default = number(0.0);
        scene
    }
}

impl DtnScene {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            ..Self::default()
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", self.data_type())]
    }
}

/// What its renderer outputs (`DtnPbrDeferredRenderer`): `Radiance`.
impl DynOutputNode for DtnScene {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(
            SimpleType::image(TypeKind::Radiance).with_alpha(),
        ))
    }
}

impl TypedDataNode for DtnScene {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let render_size = self.render_size.require_producer()?;
        let distance = self.distance.require_producer()?;
        let azimuth = self.azimuth.require_producer()?;
        let elevation = self.elevation.require_producer()?;
        let target = self.target.require_producer()?;
        let lighting = self.lighting.require_producer()?;
        let render_skybox = self.render_skybox.require_producer()?;
        let ao_radius = self.ao_radius.require_producer()?;
        let ao_intensity = self.ao_intensity.require_producer()?;
        let ao_bias = self.ao_bias.require_producer()?;

        let camera = {
            let mut camera = DtnOrbitCamera::new();
            camera.distance.connect(distance);
            camera.azimuth.connect(azimuth);
            camera.elevation.connect(elevation);
            camera.target.connect(target);
            camera.render_size.connect(render_size);
            graph.add_node(camera)
        };

        let mut renderer = DtnPbrDeferredRenderer::new(parse_model(&self.path)?);
        renderer.render_size.connect(render_size);
        renderer.view_proj.connect(camera.view_proj);
        renderer.eye_pos.connect(camera.eye_pos);
        renderer.inv_view_proj.connect(camera.inv_view_proj);
        renderer.lighting.connect(lighting);
        renderer.render_skybox.connect(render_skybox);
        renderer.ao_radius.connect(ao_radius);
        renderer.ao_intensity.connect(ao_intensity);
        renderer.ao_bias.connect(ao_bias);
        graph.add_node(renderer)
    }
}
