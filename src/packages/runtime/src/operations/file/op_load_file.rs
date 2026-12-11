use crate::files::FileToRead;
use crate::jobs::{Job, JobLane, JobSuccession, JobWork};
use crate::prelude::*;
#[cfg(target_arch = "wasm32")]
use utils::desktop_only;

/// The file's bytes, or `None` with no file picked (an empty path), which an
/// `OpMatchOption` decides about (`228-Async Ops as Jobs.md`). Read again
/// when its content hash changes, or, without one, when the app says its
/// file changed (`KeyKind::FileVersion`, `files.rs`). See
/// `148-Load Image Split.md` and `219-Cache Store.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpLoadFile {
    pub path: InputPin<DtyPath>,
    // TODO(LoadFile) no code reads it: a file without a content hash follows
    // its changes whatever it says, and a hashed one takes them through a
    // recompile.
    pub is_hot_reloaded: bool,
    /// The hash of the file's bytes, when the compiler knows them: what keys
    /// the op, with its path, instead of its file's version.
    /// Stable across runs and machines (`utils::StableHasher`): two files with
    /// the same bytes share it, whatever their path.
    pub content_hash: Option<u64>,
}

impl ExecuteJob for OpLoadFile {
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let path = ctx.resolve(&self.path)?;
        let file = ctx.shared.files.to_read(path.raw(), self.content_hash);
        Ok(Job {
            name: format!("Read {}", path.raw().display()),
            lane: JobLane::Io,
            work: JobWork::Compute(Box::new(move || {
                // No file picked yet: nothing to read.
                let bytes = if path.is_unpicked() {
                    None
                } else {
                    let bytes = read_file(&file)?;
                    Some(Box::new(Data::Bytes(BytesData(Arc::new(bytes)))))
                };
                Ok(vec![Data::Option(bytes)])
            })),
        })
    }

    fn succession(&self) -> JobSuccession {
        JobSuccession::StartAtOnce
    }
}

impl OpTraits for OpLoadFile {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: true,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|op| match op.content_hash {
            Some(_) => KeyKind::Pure,
            None => KeyKind::FileVersion { path: op.path.from },
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The bytes of `file`.
#[cfg(not(target_arch = "wasm32"))]
fn read_file(file: &FileToRead) -> Result<Vec<u8>> {
    file.read_with(|path| {
        utils::read_file(path)?
            .with_context(|| format!("'{}' does not exist", path.display()))
            .fix("check the path")
    })
}

// TODO(Web) a file the user picked, or one fetched from the page's server: a
// different feature with its own op, since a browser has no path to read.
#[cfg(target_arch = "wasm32")]
fn read_file(_file: &FileToRead) -> Result<Vec<u8>> {
    Err(desktop_only!("Loading a file by its path"))
}
