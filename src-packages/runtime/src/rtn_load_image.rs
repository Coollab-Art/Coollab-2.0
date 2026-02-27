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
    #[instrument(skip(_ctx))]
    fn execute(&self, _ctx: &mut ExecutionContext) -> RuntimeData {
        // TODO make a texture library to avoid importing the same image twice
        let img = image::open(&self.path).unwrap().flipv();
        RuntimeData::Image(ImageData::from_cpu(img, DataOwnership::WontChange))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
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
