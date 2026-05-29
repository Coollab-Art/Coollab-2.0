use runtime_desc::prelude::*;

/// A self-contained compilation unit (one ISF, one Scene, ...).
///
/// Analogous to an object file: holds its own graph with local node and
/// resource indices, declares a typed [`ModuleSignature`], and declares the
/// auxiliary inputs the linker needs to wire. Modules are combined into a
/// final runtime graph by the linker (see `crate::link`). Background in
/// `71-Compiled Module and Linker.md`.
///
/// `graph.input_pins` is flat (primary + auxiliary together) -- it's the
/// runtime-facing list that `Texture2dSourceDesc::InputPin { pin_index }`
/// references. UI code should NOT iterate it directly; use [`signature`]
/// (for the primary) and [`auxiliary_image_pin_indices`] (for the rest).
///
/// [`signature`]: CompiledModule::signature
/// [`auxiliary_image_pin_indices`]: CompiledModule::auxiliary_image_pin_indices
pub struct CompiledModule {
    /// Self-contained graph for this module. Local indices; not yet ready
    /// for the Runtime (input pins may still be unresolved -- the linker's
    /// `finalize_for_runtime` is the single place that fills them with the
    /// magenta debug signal). `graph.variables` is the authoritative list
    /// of Blackboard variables this module registers; the linker drains
    /// them into the parent graph when wrapping the module as a subgraph.
    pub graph: RuntimeGraphDesc,

    /// The module's "function signature": what it produces and what primary
    /// inputs it consumes.
    pub signature: ModuleSignature,

    /// Pin indices (into `graph.input_pins`) for *auxiliary* image inputs --
    /// i.e. configurable secondary image params the user can wire from the
    /// UI. The primary (if any) is in [`signature`] and deliberately NOT
    /// here, so UI listings never show it.
    ///
    /// [`signature`]: CompiledModule::signature
    pub auxiliary_image_pin_indices: Vec<usize>,

    /// Human-readable name for logs / errors.
    pub label: String,
}

/// The module's "function signature": what it produces and what primary
/// inputs it consumes. Primary image pins are flagged here and excluded
/// from `CompiledModule::auxiliary_image_pin_indices` -- the UI must not
/// expose them as user-configurable widgets, since they're driven by the
/// surrounding composition (layer chaining, transition instantiation, ...).
pub enum ModuleSignature {
    /// Produces an image, takes no primary input.
    Generator,
    /// Consumes one primary image input. Layer chaining wires
    /// `input_image_pin` from the previous module's output.
    Modifier { input_image_pin: usize },
    /// Consumes two primary image inputs (a "from" and a "to") plus a
    /// progress scalar. Used to fade between two upstream images. The
    /// progress scalar is registered as a regular Blackboard variable
    /// today (accessed by convention); a typed handle for it will land
    /// on this variant when a transition composer actually needs it.
    Transition {
        from_image_pin: usize,
        to_image_pin: usize,
    },
}

impl ModuleSignature {
    /// Derive a signature from the three pin candidates (input / start / end).
    /// Returns `None` for malformed combinations (a start without an end, both
    /// `input` and `start`/`end` set, etc.) so the caller can produce its own
    /// context-specific error message.
    ///
    /// - `(None, None, None)` -> `Generator`
    /// - `(Some, None, None)` -> `Modifier`
    /// - `(None, Some, Some)` -> `Transition`
    /// - anything else -> `None`
    pub fn from_pins(
        input_image_pin: Option<usize>,
        start_image_pin: Option<usize>,
        end_image_pin: Option<usize>,
    ) -> Option<Self> {
        match (input_image_pin, start_image_pin, end_image_pin) {
            (None, None, None) => Some(Self::Generator),
            (Some(input_image_pin), None, None) => Some(Self::Modifier { input_image_pin }),
            (None, Some(from_image_pin), Some(to_image_pin)) => Some(Self::Transition {
                from_image_pin,
                to_image_pin,
            }),
            _ => None,
        }
    }
}
