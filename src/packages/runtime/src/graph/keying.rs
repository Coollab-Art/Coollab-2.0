//! The key of every op output and every source, computed as a pull decides
//! each op: an op is a pure function of its inputs, so its key is its
//! configuration chained with its inputs' keys. A few kinds fold in more,
//! and an op making calls is keyed by its plan (`graph/plan.rs`).

use crate::audio::AudioCapture;
use crate::files::Files;
use crate::prelude::*;
use crate::tables::{AuthoredTables, TableId};
use crate::value_store::ValueKey;
use std::hash::Hash;

/// What keying an op reads. Its inputs hold the keys decided so far: every
/// operand's, since operands come first.
pub(crate) struct KeyContext<'a> {
    pub inputs: PinResolver<'a>,
    pub kind_and_configuration_keys: &'a [Key],
    /// What feeds each op's input pins, in order (`Operation::inputs`).
    pub input_pins: &'a [Vec<Operand>],
    /// How many steps the call ran (`SimulationState::steps_of`).
    pub steps_of_call: u64,
    pub audio_capture: Option<&'a AudioCapture>,
    pub files: &'a Files,
    pub tables: &'a AuthoredTables,
}

/// How an op's key is made. Every op but a handful is `Pure`; the others
/// read something keying has to fold in itself, or are keyed by what they
/// give. See
/// `218-Keys and Pull Execution.md`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum KeyKind {
    /// Its configuration chained with its inputs' keys.
    Pure,
    /// The audio capture's version: whether new samples arrived.
    // TODO(Audio) Audio becomes a value a step advances, read by a render.
    AudioCapture,
    /// A file read with no content hash: `Pure`, plus its file's version and
    /// where it resolves to, the `path` pin giving it
    /// (`246-File Versions.md`). A hashed file is `Pure`: the hash is in its
    /// configuration.
    FileVersion { path: Operand },
    /// An authored table read from the tables store: `Pure`, plus the
    /// version the store holds it at (`tables.rs`).
    TableVersion { table: TableId },
    /// What it gives, for an op whose outputs are small values: it runs while
    /// it is decided, its inputs computed first, and its outputs are keyed by
    /// its configuration and their values (`output_key`). A reader then
    /// follows the value, not what made it: an encoding joined from images
    /// moving every frame keeps its key while it stays the same
    /// (`294-Declared Image Kinds and the Encoding Join.md`).
    Output,
    /// Its configuration, the op's index in its function and the steps its
    /// call ran - never its inputs, which only lend it their shape: a fresh
    /// allocation every step, whatever it is made like, that no other op
    /// shares and the store never keeps (`publishing_ops`), so the reader
    /// writing it holds it alone (`OpUninitializedBuffer`).
    Fresh,
}

impl KeyKind {
    /// What the key reads beyond the op's inputs that changes from outside
    /// the function; `None` when nothing does.
    pub(crate) fn external_leaf(self) -> Option<ExternalLeaf> {
        match self {
            KeyKind::Pure | KeyKind::Output => None,
            KeyKind::Fresh => Some(ExternalLeaf::State),
            KeyKind::AudioCapture => Some(ExternalLeaf::AudioCapture),
            KeyKind::FileVersion { .. } => Some(ExternalLeaf::FileVersions),
            KeyKind::TableVersion { .. } => Some(ExternalLeaf::AuthoredTables),
        }
    }
}

/// What a key depends on that changes from outside the op: one of the
/// function's parameters, or what changes from outside the function.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Leaf {
    Parameter(usize),
    External(ExternalLeaf),
}

/// What a key depends on that changes from outside the function: a value
/// a pin reads from outside, or what an exceptional `KeyKind` folds in. Ordered, so a
/// function's set of them hashes the same on every load.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ExternalLeaf {
    /// An entry of the simulation's value store.
    Stored(ValueKey),
    /// The call's state, which each of its steps moves.
    State,
    AudioCapture,
    /// The files read with no content hash, which the app says changed: a
    /// call reading one is decided again after any change, its own read
    /// keyed by its file's version.
    FileVersions,
    /// The authored tables, which the app updates: a call reading one is
    /// decided again after any change, its own read keyed by its table's
    /// version.
    AuthoredTables,
}

impl ExternalLeaf {
    /// Whether only a frame provides it: an executable's warm-up, which has no
    /// stored values, state, audio or tables, cannot.
    pub(crate) fn is_provided_by_a_frame(&self) -> bool {
        match self {
            ExternalLeaf::Stored(_)
            | ExternalLeaf::State
            | ExternalLeaf::AudioCapture
            | ExternalLeaf::AuthoredTables => true,
            ExternalLeaf::FileVersions => false,
        }
    }
}

impl KeyContext<'_> {
    /// What `leaf` adds to the key of what reads it, this pull: the one
    /// place it is said, so what keys an op and what tells a pull that a
    /// call is still never disagree (`244-Keys Kept Across Pulls.md`).
    pub(crate) fn leaf_key(&self, leaf: &ExternalLeaf) -> Result<Key> {
        match leaf {
            ExternalLeaf::Stored(key) => Ok(self.inputs.values.read(key)?.1),
            ExternalLeaf::State => Ok(Key::of(&self.steps_of_call)),
            ExternalLeaf::AudioCapture => {
                Ok(Key::of(&self.audio_capture.map(AudioCapture::version)))
            }
            ExternalLeaf::FileVersions => {
                Ok(Key::of(&(self.files.generation(), self.files.root())))
            }
            ExternalLeaf::AuthoredTables => Ok(Key::of(&self.tables.generation())),
        }
    }
}

/// The key of `op`'s outputs this pull, for an op making no call, as its
/// `KeyKind` says.
pub(crate) fn op_key(op: OpIndex, operation: &Operation, ctx: &KeyContext<'_>) -> Result<Key> {
    let kind = operation
        .key_kind()
        .internal_context("an op making calls was keyed as one making none")?;
    let configuration = kind_and_configuration_key(op, ctx)?;
    let pure = || pure_key(configuration, op, ctx);
    Ok(match kind {
        // What it runs under while it is decided, its outputs keyed by
        // `output_key` once it ran.
        KeyKind::Pure | KeyKind::Output => pure()?,
        KeyKind::Fresh => Key::of(&(configuration, op.0, ctx.leaf_key(&ExternalLeaf::State)?)),
        KeyKind::AudioCapture => Key::of(&(pure()?, ctx.leaf_key(&ExternalLeaf::AudioCapture)?)),
        // Its own file's version: a change to another file moves nothing.
        KeyKind::FileVersion { path } => {
            let path = ctx.inputs.resolve(&InputPin::<DtyPath>::new(path))?;
            if path.raw().as_os_str().is_empty() {
                // No file picked: nothing to read.
                pure()?
            } else {
                let resolved = ctx.files.resolve(path.raw());
                let version = ctx.files.version(&resolved);
                Key::of(&(pure()?, resolved, version))
            }
        }
        KeyKind::TableVersion { table } => {
            Key::of(&(pure()?, ctx.tables.get(table).map(|(version, _)| version)))
        }
    })
}

/// The key of `op`'s outputs this pull, for an op making calls: its
/// configuration, what its plan chose and its callees' output keys. Not its
/// pins: what its plan read of its plan inputs is what it chose, and what
/// it passes to its calls their output keys say, when they read it (`243-Planned Calls.md`).
pub(crate) fn planned_key(
    op: OpIndex,
    ctx: &KeyContext<'_>,
    choice: Key,
    callee_output_keys: &[Key],
) -> Result<Key> {
    Ok(Key::of(&(
        kind_and_configuration_key(op, ctx)?,
        choice,
        callee_output_keys,
    )))
}

/// The key of `outputs`, which `op` gave, for an op keyed by what it gives
/// (`KeyKind::Output`). Errs on an output that is no value nor region.
pub(crate) fn output_key(op: OpIndex, ctx: &KeyContext<'_>, outputs: &[Data]) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    kind_and_configuration_key(op, ctx)?.hash(&mut hasher);
    for output in outputs {
        match output {
            Data::Value(value) => value.hash(&mut hasher),
            Data::Region2D(region) => {
                for corner in [region.min, region.max] {
                    corner.to_array().map(f64::to_bits).hash(&mut hasher);
                }
            }
            output => {
                return Err(internal_error!(
                    "{op:?} is keyed by what it gives, but gave {}, not a value",
                    <&'static str>::from(output)
                ));
            }
        }
    }
    Ok(hasher.finish_key())
}

fn kind_and_configuration_key(op: OpIndex, ctx: &KeyContext<'_>) -> Result<Key> {
    ctx.kind_and_configuration_keys
        .get(op.0)
        .copied()
        .with_internal_context(|| format!("{op:?} has no configuration key"))
}

/// An op that is a function of its inputs alone: its configuration chained
/// with its inputs' keys.
fn pure_key(config: Key, op: OpIndex, ctx: &KeyContext<'_>) -> Result<Key> {
    let mut hasher = KeyHasher::new();
    config.hash(&mut hasher);
    let input_pins = ctx
        .input_pins
        .get(op.0)
        .with_internal_context(|| format!("{op:?} has no input pins listed"))?;
    for &from in input_pins {
        ctx.inputs.input_key(from)?.hash(&mut hasher);
    }
    Ok(hasher.finish_key())
}
