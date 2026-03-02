use crate::prelude::*;

#[derive(Debug)]
pub struct RtnLoadImage {
    path: PathBuf, // TODO should be a Variable, so that we can change it with OSC at runtime
    // TODO if no one needs the CPU version of the image, we should release it's memory right after creating the GPU texture. It would be ideal if we knew at compile time for each node in which format.s it needs to produce its output
    is_hot_reloaded: bool,
}

impl RtnLoadImage {
    pub fn new(desc: &RtnLoadImageDesc) -> Self {
        Self {
            path: desc.path.clone(),
            is_hot_reloaded: desc.is_hot_reloaded,
        }
    }
    // fn on_file_change() {
    //     current_image = load(path);
    //     version_number += 1;
    // }
}

impl RuntimeNode for RtnLoadImage {
    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut ExecutionContext) -> RuntimeData {
        let image = ctx
            .image_library
            .get(&self.path)
            .expect("Failed to load image"); // TODO propagate error once execute() returns Result. The runtime graph should probably handle the error by substituting some dummy data (e.g. magenta image), and then reporting the error directly to the user
        RuntimeData::Image(ImageData::from_cpu(image, DataOwnership::WontChange))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(
            ctx.image_library_version(&self.path)?,
        ))
    }

    // fn setup() {
    //     create_file_watcher();
    // }

    // fn shut_down() {
    //     destroy_file_watcher();
    // }

    // fn has_changed() {}

    // fn version_number() {
    //     self.version_number
    // }
}
