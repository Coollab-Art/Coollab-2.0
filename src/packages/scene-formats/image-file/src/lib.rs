//! An image file as a scene: no input, the image as its output. From outside
//! it looks like any generator, which is the point - a scene is anything with
//! an interface (`208-Project Assets.md`).

use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::image::DtnLoadImage;
use compiler::ir::DtnConstant;
use runtime::operations::is_image_file;
use scene_format::{FileFormat, FileOnDisk, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::prelude::PathValue;
use slots::{Interface, Produces, SimpleType};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, Result};

/// The name an image's one file goes by, for a caller matching files by name
/// across two sources.
const IMAGE_FILE_KEY: &str = "image";

/// The file is the whole scene, located as its holder locates it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageSource<Location> {
    pub image: Location,
}

impl<Location> ImageSource<Location> {
    /// Its one file, by name.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        std::iter::once((IMAGE_FILE_KEY, &self.image))
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<ImageSource<To>, E> {
        Ok(ImageSource {
            image: locate(IMAGE_FILE_KEY, &self.image)?,
        })
    }
}

impl FileFormat for ImageSource<FileOnDisk> {
    fn recognizes(path: &Path) -> bool {
        is_image_file(path)
    }

    fn read(path: &Path) -> Result<Self> {
        Ok(ImageSource {
            image: FileOnDisk::hashed(path.to_owned())?,
        })
    }
}

impl SceneFormat for ImageSource<FileOnDisk> {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        // A file's encoding is known only once it is read.
        Ok((
            Interface::image_generator(SimpleType::IMAGE, Produces::AtRuntime)?,
            Vec::new(),
        ))
    }

    /// `scene_name` labels the load: an image declares no ids. Quick: the
    /// image is read when the module runs.
    async fn build_graph(
        &self,
        scene_name: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(DataGraph, Vec<Error>)> {
        let mut graph = DataGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new(self.image.path.clone())));
        let mut load = DtnLoadImage::new();
        load.label = Some(scene_name.to_owned());
        load.content_hash = self.image.content_hash;
        load.path.connect(path);
        let image = graph.add_node(load);
        graph.set_output(image);
        Ok((graph, Vec::new()))
    }
}
