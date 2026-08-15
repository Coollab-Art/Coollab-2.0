use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{DtnOrbitCamera, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use crate::renderer_3d::model_parsing::parse_model;
use crate::renderer_3d::pbr_deferred::DtnPbrDeferredRenderer;
use runtime::operations::prelude::{DataType, DtyImage, DtyImageSize, DtyVec3};
use std::path::PathBuf;
use utils::Result;
use values::prelude::{ValueMetadata, Vec3Metadata};

/// A model file rendered by `DtnPbrDeferredRenderer` through an orbit camera.
/// Outputs the lit image. The camera pins are left for the caller to feed - see
/// `156-Scene Node.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnScene {
    pub label: Option<String>,
    pub render_size: InputPin<DtyImageSize>,
    /// Distance, azimuth, elevation - where the camera sits around `target`.
    pub orbit: InputPin<DtyVec3>,
    /// The world-space point the camera looks at.
    pub target: InputPin<DtyVec3>,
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
        scene.orbit.metadata = Some(ValueMetadata::Vec3(Vec3Metadata {
            default: glam::Vec3::new(1.0, 0.0, 90.0),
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

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

impl TypedDataNode for DtnScene {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let render_size = self
            .render_size
            .producer()
            .ok_or("the 'render_size' pin is unplugged")?;
        let orbit = self
            .orbit
            .producer()
            .ok_or("the 'orbit' pin is unplugged")?;
        let target = self
            .target
            .producer()
            .ok_or("the 'target' pin is unplugged")?;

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
        graph.add_node(renderer)
    }
}
