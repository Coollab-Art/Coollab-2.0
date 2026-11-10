use crate::jobs::{Job, JobLane};
use crate::prelude::*;
use std::path::Path;
#[cfg(target_arch = "wasm32")]
use utils::desktop_only;
use values::prelude::PathValue;

/// The file's bytes, or `None` with no file picked (an empty path), which an
/// `OpMatchOption` decides about (`228-Async Ops as Jobs.md`). Read again
/// when its content hash changes, or, without one, by every new function
/// instance (`KeyKind::UnhashedFile`). See `148-Load Image Split.md` and
/// `219-Cache Store.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpLoadFile {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
    // TODO(LoadFile) wire up file watcher and reload when this is true. That
    // watcher is also where a file nobody hashed (a linked asset, a path from
    // a variable) gets a version for its key: a table the app's watcher
    // feeds, since stat-ing it in the key pass is I/O on the UI thread.
    pub is_hot_reloaded: bool,
    /// The hash of the file's bytes, when the compiler knows them: what keys
    /// the op, with its path, instead of its instance and the files root.
    /// Stable across runs and machines (`utils::StableHasher`): two files with
    /// the same bytes share it, whatever their path.
    pub content_hash: Option<u64>,
}

impl ExecuteJob for OpLoadFile {
    #[instrument(level = "trace", skip_all)]
    fn job(&self, ctx: &mut GpuContext) -> Result<Job> {
        let path = ctx.resolve(&self.path)?;
        let root = ctx.shared.files_root.map(Path::to_owned);
        Ok(Job {
            name: format!("Read {}", path.raw().display()),
            lane: JobLane::Io,
            run: Box::new(move || {
                // No file picked yet: nothing to read.
                let bytes = if path.raw().as_os_str().is_empty() {
                    None
                } else {
                    let bytes = read_file(root.as_deref(), &path)?;
                    Some(Box::new(Data::Bytes(BytesData(Arc::new(bytes)))))
                };
                Ok(vec![Data::Option(bytes)])
            }),
        })
    }
}

impl OpTraits for OpLoadFile {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: true,
        placeholder_while_pending: |_| None,
        key_kind: |op| match op.content_hash {
            Some(_) => KeyKind::Pure,
            None => KeyKind::UnhashedFile,
        },
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// A relative `path` is relative to `root`.
#[cfg(not(target_arch = "wasm32"))]
fn read_file(root: Option<&Path>, path: &PathValue) -> Result<Vec<u8>> {
    // Joining an absolute path gives it back as it is.
    let path = root.map_or_else(|| path.raw().to_owned(), |root| root.join(path.raw()));
    std::fs::read(&path)
        .with_context(|| format!("Failed to read '{}'", path.display()))
        .fix("check the path exists and is readable")
}

// TODO(Web) a file the user picked, or one fetched from the page's server: a
// different feature with its own node, since a browser has no path to read.
#[cfg(target_arch = "wasm32")]
fn read_file(_root: Option<&Path>, _path: &PathValue) -> Result<Vec<u8>> {
    Err(desktop_only!("Loading a file by its path"))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_reads_from_the_root_and_an_absolute_one_ignores_it() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.txt"), b"a").unwrap();
        let read = read_file(Some(root.path()), &PathValue::new("a.txt")).unwrap();
        assert_eq!(read, b"a");

        let elsewhere = tempfile::tempdir().unwrap();
        let absolute = root.path().join("a.txt");
        let read = read_file(Some(elsewhere.path()), &PathValue::new(absolute)).unwrap();
        assert_eq!(read, b"a");
    }
}
