//! An image file as a scene: no input, the image as its output. From outside
//! it looks like any generator, which is the point - a scene is anything with
//! an interface (`208-Project Assets.md`).

use compiler::data_graph::DataGraph;
use compiler::image::DtnLoadImage;
use compiler::ir::DtnConstant;
use runtime::operations::is_image_file;
use scene_format::{NodeDefinition, Read, ResolvedFile, SceneFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use utils::{Error, OptionExt, Result};
use values::prelude::PathValue;

/// The name an image scene reads its one file by.
const IMAGE: &str = "image";

/// Holds nothing of its own: the file is the whole scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageFile {}

impl SceneFormat for ImageFile {
    fn is_file(path: &Path) -> bool {
        is_image_file(path)
    }

    fn read(path: &Path) -> Result<Read<Self>> {
        Ok(Read {
            content: ImageFile {},
            files: BTreeMap::from([(IMAGE.to_owned(), path.to_owned())]),
        })
    }

    fn file_names(&self) -> Vec<String> {
        vec![IMAGE.to_owned()]
    }

    fn definition(
        &self,
        name: &str,
        files: &BTreeMap<String, ResolvedFile>,
    ) -> Result<(NodeDefinition, Vec<Error>)> {
        let file = files
            .get(IMAGE)
            .with_internal_context(|| format!("the image scene '{name}' was given no file"))?;
        let mut graph = DataGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new(file.path.clone())));
        let mut load = DtnLoadImage::new();
        load.label = Some(name.to_owned());
        load.content_hash = file.content_hash;
        load.path.connect(path);
        let image = graph.add_node(load);
        graph.set_output(image);
        Ok((NodeDefinition::new(name, Box::new(graph)), Vec::new()))
    }
}
