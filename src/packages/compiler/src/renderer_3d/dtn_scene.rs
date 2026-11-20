use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnOrbitCamera, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::renderer_3d::model_parsing::parse_model;
use crate::renderer_3d::pbr_deferred::{DtnPbrDeferredRenderer, SDR_IMAGE};
use runtime::operations::prelude::{
    DataType, DtyBool, DtyImageSize, DtyNumber, DtyPath, DtyVector3,
};
use slots::prelude::{BoolMetadata, NumberMetadata, PathMetadata, ValueMetadata, Vector3Metadata};
use slots::{InheritedRole, SlotType};
use std::path::PathBuf;
use utils::Result;

/// A model file rendered by `DtnPbrDeferredRenderer` through an orbit camera.
/// Outputs the lit image, tonemapped. The camera pins are left for the caller to feed - see
/// `156-Scene Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnScene {
    pub label: Option<String>,
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    /// Distance, azimuth, elevation - where the camera sits around `target`.
    pub orbit: InputPin<DtyVector3>,
    /// The world-space point the camera looks at.
    pub target: InputPin<DtyVector3>,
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
        // is what a variable plugged into the pin starts at, and the type's own
        // default is a zero orbit sitting on the target. See `156-Scene Node.md`.
        scene.orbit.metadata = Some(ValueMetadata::Vector3(Vector3Metadata {
            default: glam::DVec3::new(1.0, 0.0, 90.0),
            ..Default::default()
        }));
        scene.lighting.metadata = Some(ValueMetadata::Path(PathMetadata {
            default: PathBuf::from("src/model_tests/lightroom_14b.hdr"),
        }));
        scene.render_skybox.metadata = Some(ValueMetadata::Bool(BoolMetadata {
            default: false,
            identity: None,
        }));
        scene.ao_radius.metadata = Some(ValueMetadata::Number(NumberMetadata {
            default: 0.1,
            ..Default::default()
        }));
        scene.ao_intensity.metadata = Some(ValueMetadata::Number(NumberMetadata {
            default: 1.0,
            ..Default::default()
        }));
        scene.ao_bias.metadata = Some(ValueMetadata::Number(NumberMetadata {
            default: 0.0,
            ..Default::default()
        }));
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

impl DynOutputNode for DtnScene {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(SDR_IMAGE))
    }
}

impl TypedDataNode for DtnScene {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let render_size = self.render_size.require_producer()?;
        let orbit = self.orbit.require_producer()?;
        let target = self.target.require_producer()?;
        let lighting = self.lighting.require_producer()?;
        let render_skybox = self.render_skybox.require_producer()?;
        let ao_radius = self.ao_radius.require_producer()?;
        let ao_intensity = self.ao_intensity.require_producer()?;
        let ao_bias = self.ao_bias.require_producer()?;

        let camera = {
            let mut camera = DtnOrbitCamera::new();
            camera.orbit.connect(orbit);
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
