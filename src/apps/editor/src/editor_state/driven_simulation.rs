//! Driving a simulation from the document - the preview's, a widget render's: writing in what the
//! document says of what it reads, stepping and rendering it with the editor's role values, and
//! handing egui its image.

use crate::debug_options::{self, FAULT_OUT_OF_GPU_MEMORY};
use crate::document::{Document, HolderId, TableAt};
use crate::preview::BoundTexture;
use runtime::{
    Clock, Data, DeviceLost, EntryParameter, ImageData, Key, Live, LiveEvaluation, OpProfiler,
    OutOfGpuMemory, Runtime, SetOutcome, Simulation, TableId, ValueKey, WriteOrigin, roles_only,
};
use slots::prelude::{
    DateValue, ImageSizeValue, ImageStorageValue, IntegerValue, NumberValue, Value, Vector2Value,
    glam::DVec2,
};
use slots::{ColorLosses, InheritedRole, Stored};
use std::collections::BTreeMap;
use utils::{Error, ImageSize, Result, user_error};

/// Writes into `simulation`, for each value its graph reads, what `document` says it holds: the
/// value the user set on an input left unwired, or its default, and each Value's value. The store
/// drops a write that changes nothing. Returns, by what holds it, a value that no longer fits its input -
/// its shader changed the input's type since - which keeps its default.
pub(super) fn write_authored_values(
    document: &Document,
    simulation: &mut Simulation,
) -> BTreeMap<HolderId, Error> {
    let mut misfits = BTreeMap::new();
    let keys: Vec<ValueKey> = simulation.values().keys().cloned().collect();
    for key in keys {
        let ValueKey::AuthoredValue { scene, of, slot } = &key else {
            continue; // None yet.
        };
        let Some(holder) = document.holder_named(*of) else {
            continue; // Gone from the document since it compiled.
        };
        let Some((value, misfit)) = (document.scene_of(holder) == Some(*scene))
            .then(|| document.input_values(holder))
            .flatten()
            .and_then(|values| values.unwired_value(slot))
        else {
            continue; // Gone from the document since it compiled.
        };
        if let Some(misfit) = misfit {
            misfits.insert(holder, misfit);
        }
        match simulation
            .values_mut()
            .set(key, value.into_owned(), WriteOrigin::Document)
        {
            Ok(SetOutcome::Queued | SetOutcome::Ignored) => {}
            // A key names the input, not its type: one compiled before
            // the input changed type waits for the compile already under
            // way, which declares it anew.
            Ok(SetOutcome::TypeChanged) => {}
            Err(error) => {
                misfits.insert(holder, error);
            }
        }
    }
    misfits
}

/// A simulation the editor drives - the preview's, a widget render's - and what of the document it
/// holds. The document is the only source of its values and tables, so an undo and a redo reach it
/// the same way as an edit; each is written in when the document's revision moved or a simulation
/// landed (`242-Projection from Change Events.md`).
#[derive(Default)]
pub struct DrivenSimulation {
    /// `None` until a compile lands.
    simulation: Option<Simulation>,
    /// The document revision whose values and tables were last written in: `None` until they
    /// are, after a simulation lands.
    projected_at: Option<u64>,
    tables_filled_at: TablesFilledAt,
    /// The out-of-memory error its render stopped at, given again instead of stepping until the
    /// document changes, a new simulation is installed or it restarts
    /// (`352-Pool Capped by the GPU Budget.md`).
    halted_by: Option<Error>,
}

impl DrivenSimulation {
    /// Installs `simulation`, which takes the state of the one it replaces - a feedback trail goes
    /// on across an edit - its tables included; when that fails, which is returned, it starts
    /// over. A simulation built for a device lost since is installed too: the next render refuses
    /// it, and the graph compiles again. Its values and the tables it reads are written in at the
    /// next frame.
    pub(super) fn install(&mut self, mut simulation: Simulation) -> Result<()> {
        let taken = match self.simulation.take() {
            Some(previous) => simulation.take_state_from(previous),
            None => {
                self.tables_filled_at.clear();
                Ok(())
            }
        };
        self.simulation = Some(simulation);
        self.projected_at = None;
        self.halted_by = None;
        taken
    }

    pub fn simulation(&self) -> Option<&Simulation> {
        self.simulation.as_ref()
    }

    pub fn simulation_mut(&mut self) -> Option<&mut Simulation> {
        self.simulation.as_mut()
    }

    /// Forgets the simulation and all it held of it, until the next one is installed.
    pub(super) fn drop_simulation(&mut self) {
        *self = Self::default();
    }

    /// Starts the simulation over on the executable it runs, its values kept, and renders it
    /// again if an out-of-memory error had halted it. Whether there was a simulation to restart.
    pub(super) fn restart(&mut self) -> bool {
        self.halted_by = None;
        let Some(simulation) = &mut self.simulation else {
            return false;
        };
        simulation.restart();
        true
    }

    /// Writes into the simulation what `document` says of what it reads: each value
    /// (`write_authored_values`) and each authored table whose cells or columns changed since it
    /// was last filled in, and none its executable no longer reads (`fill_authored_tables`). `None`
    /// when there was nothing to write - nothing compiled, or written at this revision already.
    /// Writing lifts an out-of-memory halt: the edit may have fixed it.
    pub(super) fn project(&mut self, document: &Document) -> Option<Projected> {
        let simulation = self.simulation.as_mut()?;
        let revision = document.revision();
        if self.projected_at == Some(revision) {
            return None;
        }
        self.projected_at = Some(revision);
        self.halted_by = None;
        Some(Projected {
            misfits: write_authored_values(document, simulation),
            table_failures: fill_authored_tables(document, simulation, &mut self.tables_filled_at),
        })
    }

    /// [`Self::advance_and_render`], its first image.
    pub(super) fn advance_and_render_image<R: Fn(EntryParameter<'_>) -> Result<Vec<Data>>>(
        &mut self,
        runtime: &mut Runtime,
        clock: Clock,
        roles: impl Fn(Clock) -> R,
        profiler: Option<&mut OpProfiler>,
    ) -> Option<Result<LiveEvaluation<Option<ImageData>>>> {
        let rendered = self.advance_and_render(runtime, clock, roles, profiler)?;
        Some(rendered.map(|rendered| rendered.map(first_image)))
    }

    /// Steps the simulation on `clock` unless it stepped on it already, a paused frame
    /// (`Runtime::advance_to`), and renders it, `roles` answering the roles for the clock it
    /// renders on; `None` when nothing is compiled. On a lost device the simulation is dropped,
    /// built for the device gone: its owner compiles again. Out of GPU memory, it halts
    /// ([`Self::halted_by`]).
    pub(super) fn advance_and_render<R: Fn(EntryParameter<'_>) -> Result<Vec<Data>>>(
        &mut self,
        runtime: &mut Runtime,
        clock: Clock,
        roles: impl Fn(Clock) -> R,
        mut profiler: Option<&mut OpProfiler>,
    ) -> Option<Result<LiveEvaluation<Vec<Data>>>> {
        let simulation = self.simulation.as_mut()?;
        if let Some(halted_by) = &self.halted_by {
            return Some(Err(halted_by.clone()));
        }
        let advanced =
            runtime.advance_to(simulation, clock, &roles(clock), profiler.as_deref_mut());
        // Halts it as a real one does: turning the option off leaves it halted.
        let advanced = debug_options::or_pretend(&FAULT_OUT_OF_GPU_MEMORY, advanced, || {
            user_error!("out of GPU memory (pretend, from the Debug menu)")
                .attach(OutOfGpuMemory)
                .fix("turn off Fault: Out of GPU memory in the Debug menu")
        });
        let rendered = advanced.and_then(|rendered_on| {
            runtime.render::<Live>(simulation, &roles(rendered_on), profiler)
        });
        let rendered = match rendered {
            Err(error) if error.find::<DeviceLost>().is_some() => {
                self.drop_simulation();
                Err(error)
            }
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                let halted_by = error.fix("change the graph to render it again");
                self.halted_by = Some(halted_by.clone());
                Err(halted_by)
            }
            rendered => rendered,
        };
        Some(rendered)
    }
}

/// What [`DrivenSimulation::project`] wrote that did not fit.
pub(super) struct Projected {
    /// The values that no longer fit their inputs, by what holds them.
    pub misfits: BTreeMap<HolderId, Error>,
    /// The tables whose cells could not be read.
    pub table_failures: Vec<Error>,
}

/// The authored tables a simulation's store holds: each one's id there, and the revision its cells
/// or columns last changed at when it was filled in (`Document::table_changed_at`). The id is kept
/// for a UiNode's table, which its UiNode gone no longer gives.
pub(super) type TablesFilledAt = BTreeMap<TableAt, (TableId, Option<u64>)>;

/// Fills the tables store of `simulation` from `document`: each authored table its executable
/// reads whose cells or columns changed since `tables_filled_at` says it was filled in, and none
/// the executable no longer reads. One the document no longer holds - its UiNode or its scene
/// removed - stays as it was while the executable reads it: one compiled before reads it until
/// the recompile lands, the store lacking none it reads. Returns the tables whose cells could not
/// be read.
pub(super) fn fill_authored_tables(
    document: &Document,
    simulation: &mut Simulation,
    tables_filled_at: &mut TablesFilledAt,
) -> Vec<Error> {
    let read = simulation.executable().tables_read();
    let store = simulation.tables_mut();
    let mut failures = Vec::new();
    // TODO(Tables) a table's cells are copied whole at each change, a
    // drag in a number cell included: fine for hand-sized tables, a
    // per-cell update of the store beyond.
    for (id, table, at) in document.tables() {
        if !read.contains(&id) {
            continue;
        }
        let at = at.into_owned();
        let changed_at = document.table_changed_at(&at);
        if tables_filled_at.get(&at) != Some(&(id, changed_at)) {
            match table.cells() {
                Ok(cells) => store.set(id, cells),
                Err(error) => failures.push(error.context("filling in the table's cells")),
            }
            tables_filled_at.insert(at, (id, changed_at));
        }
    }
    tables_filled_at.retain(|_, (id, _)| {
        let is_read = read.contains(id);
        if !is_read {
            store.remove(*id);
        }
        is_read
    });
    failures
}

/// What the editor shows and exports of a render's `outputs`: the first
/// image - the preview's graph gives one output, the scene's output the
/// user picked (`NodeGraphState::previewed_output`) -
/// `None` when it is no image.
pub(crate) fn first_image(outputs: Vec<Data>) -> Option<ImageData> {
    outputs.into_iter().find_map(|output| match output {
        Data::Image(image) => Some(image),
        _ => None,
    })
}

/// What the editor gives a scene for each role it reads (`249-Role Parameters.md`). `date` is
/// taken from the wall clock once per frame, `view` is what a root plotting a function of one
/// number shows. The root it builds has no inputs of its own.
pub(crate) fn role_values(
    render_size: ImageSize,
    output_storage: Stored,
    date: DateValue,
    clock: Clock,
    view: PlotView,
    audio_argument: Vec<Data>,
) -> impl Fn(EntryParameter<'_>) -> Result<Vec<Data>> {
    roles_only(move |role: &InheritedRole| {
        let value = match role {
            InheritedRole::OutputStorage => Value::ImageStorage(ImageStorageValue(output_storage)),
            InheritedRole::Clock(role) => clock.value_of(*role),
            InheritedRole::RenderSize { .. } => Value::ImageSize(ImageSizeValue(render_size)),
            InheritedRole::RenderAspectRatio => {
                Value::Number(NumberValue(render_size.aspect_ratio_f64()))
            }
            InheritedRole::CurrentDate => Value::Date(date.clone()),
            InheritedRole::TickProgress => Value::Percentage(Clock::FULLY_ADVANCED_TICK_PROGRESS),
            InheritedRole::Placement => Value::Integer(IntegerValue(runtime::ENTRY_PLACEMENT)),
            InheritedRole::ViewedArguments => Value::Vector2(Vector2Value(view.arguments)),
            InheritedRole::ViewedValues => Value::Vector2(Vector2Value(view.values)),
            InheritedRole::Audio { .. } => return Ok(audio_argument.clone()),
        };
        Ok(vec![Data::Value(value)])
    })
}

/// What the editor shows a root computing a function of one number over: the arguments from its
/// image's left edge to its right (`InheritedRole::ViewedArguments`), and the values from its
/// bottom to its top (`InheritedRole::ViewedValues`), each `(start, end)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotView {
    pub arguments: DVec2,
    pub values: DVec2,
}

impl Default for PlotView {
    /// The arguments from 0 to 1, and room for the values a wave of amplitude 1 and an easing
    /// from 0 to 1 take.
    fn default() -> Self {
        Self {
            arguments: DVec2::new(0.0, 1.0),
            values: DVec2::new(-1.2, 1.2),
        }
    }
}

/// Hands egui `image`, re-pointing the texture id `bound` holds - ids would pile up one per frame
/// otherwise - or registering one.
pub(super) fn bind_texture(
    egui_renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    runtime: &mut Runtime,
    image: ImageData,
    bound: &mut Option<BoundTexture>,
) -> Result<()> {
    // Two images of one key hold the same pixels: the one bound already
    // shows this frame.
    if (bound.as_ref()).is_some_and(|bound| bound.image.key() == image.key()) {
        return Ok(());
    }
    // Straight alpha premultiplied in its own space, as egui blends it,
    // is the same as blending it straight.
    let shown = runtime
        .with_frame(|ctx| {
            image.converted_to(
                &Stored::SRGB_U8_PREMULTIPLIED,
                ColorLosses::default(),
                Key::of(&(image.key(), "premultiplied for egui")),
                ctx,
            )
        })?
        .image;
    // The root renders at the panel's size; the frame just after a resize
    // may alias.
    let texture = runtime.to_gpu_texture(&shown)?;
    let view = texture.whole_view().clone();

    match bound {
        Some(bound) => {
            egui_renderer.update_egui_texture_from_wgpu_texture(
                device,
                &view,
                wgpu::FilterMode::Linear,
                bound.texture_id,
            );
            bound.image = image;
            bound.shown = shown;
        }
        None => {
            let texture_id =
                egui_renderer.register_native_texture(device, &view, wgpu::FilterMode::Linear);
            *bound = Some(BoundTexture {
                image,
                shown,
                texture_id,
            });
        }
    }
    Ok(())
}
