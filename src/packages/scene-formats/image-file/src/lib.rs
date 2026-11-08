//! An image file as a scene: no input, the image as its output. From outside
//! it looks like any generator, which is the point - a scene is anything with
//! an interface (`208-Project Assets.md`).

use compiler::data_graph::DataGraph;
use compiler::image::DtnLoadImage;
use compiler::ir::DtnConstant;
use compiler::pin::OutputPinSpec;
use compiler::{Signature, compile};
use runtime::operations::prelude::DataType;
use runtime::operations::{Module, is_image_file};
use scene_format::{FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use std::path::Path;
use utils::{Error, Result};
use values::prelude::PathValue;

/// The name an image's one file goes by, for a caller matching files by name
/// across two sources.
const FILE_NAME: &str = "image";

/// The file is the whole scene, located as its holder locates it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageSource<Location> {
    pub image: Location,
}

impl<Location> ImageSource<Location> {
    /// Its one file, by name.
    pub fn files_by_name(&self) -> Vec<(&str, &Location)> {
        vec![(FILE_NAME, &self.image)]
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<ImageSource<To>, E> {
        Ok(ImageSource {
            image: locate(FILE_NAME, &self.image)?,
        })
    }
}

impl SceneFormat for ImageSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        is_image_file(path)
    }

    fn read(path: &Path) -> Result<Self> {
        Ok(ImageSource {
            image: FileOnDisk::hashed(path.to_owned())?,
        })
    }

    fn signature(&self, _name: &str) -> Result<(Signature, Vec<Error>)> {
        let signature = Signature {
            inputs: Vec::new(),
            // Named as a graph names its own output: wires out of an image node
            // name it.
            output: OutputPinSpec::new("output", DataType::Image),
        };
        Ok((signature, Vec::new()))
    }

    fn compile(&self, name: &str) -> Result<Module> {
        let mut graph = DataGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new(self.image.path.clone())));
        let mut load = DtnLoadImage::new();
        load.label = Some(name.to_owned());
        load.content_hash = self.image.content_hash;
        load.path.connect(path);
        let image = graph.add_node(load);
        graph.set_output(image);
        compile(Box::new(graph))
    }
}
