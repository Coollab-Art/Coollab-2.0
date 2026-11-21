//! Frames of the graph's output, or of the whole window, as PNGs - read
//! back from the GPU and encoded off the UI thread: what `render.*`,
//! `preview.screenshot` and `window.screenshot` start. A task per use,
//! since each has its own policy; the steps are shared
//! (`192-Task System.md`).

use crate::command::CommandOutput;
use crate::editor_state::{GpuLane, first_image, role_values};
use crate::files;
use crate::preview::encode_png;
use runtime::{
    Await, AwaitedEvaluation, Clock, PendingImageReadback, Simulation, ValueKey, WriteOrigin,
};
use slots::Encoding;
use slots::prelude::{DateValue, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use tokio::sync::oneshot;
use utils::{AlreadyExists, internal_error, user_error};
use utils::{ImageSize, Result};

/// Renders the preview's simulation as its last step left it, with the
/// values it was stepped with, at `size`, on the Gpu lane, then
/// [`png_from_readback`]: what `render.image` answers, to look at the
/// preview. A render changes nothing of the simulation, so the
/// preview goes on as if nothing rendered (`223-Step and Render.md`). It
/// shows only what is current: while a file it reads is loading, it awaits
/// it outside the Gpu lane, then renders again.
async fn render_preview_png(task: &TaskContext, size: ImageSize) -> Result<Vec<u8>> {
    task.progress().set_status("rendering");
    // Once: a render again after a load must find what the last one asked.
    let date = runtime::wall_clock_date();
    // Held until the render after them, which finds their results.
    let mut held_jobs = None;
    let readback = loop {
        let date = date.clone();
        let rendered = task
            .gpu(
                move |lane: &mut GpuLane| -> Result<AwaitedEvaluation<PendingImageReadback>> {
                    let clock = lane.clock.last;
                    let GpuLane {
                        runtime,
                        simulation,
                        ..
                    } = lane;
                    let simulation = simulation.as_ref().ok_or_else(|| {
                        user_error!("nothing is compiled yet")
                            .fix("wait for the preview to compile")
                    })?;
                    runtime
                        .render::<Await>(
                            simulation,
                            // What a PNG holds.
                            &role_values(size, Encoding::SRGB_U8_STRAIGHT, date, clock),
                            None,
                        )?
                        .try_map(|outputs| {
                            let image = first_image(outputs).ok_or_else(|| {
                                user_error!(
                                    "the graph outputs no image, so there is none to export"
                                )
                                .fix("connect a node making an image to the output")
                            })?;
                            runtime.submit_image_readback(&image)
                        })
                },
            )
            .await??;
        match rendered {
            AwaitedEvaluation::Done(readback) => break readback,
            AwaitedEvaluation::Pending(mut jobs) => {
                task.progress().set_status("loading files");
                (&mut jobs).await;
                held_jobs = Some(jobs);
                task.progress().set_status("rendering");
            }
        }
    };
    drop(held_jobs);
    task.progress().advance(1);
    png_from_readback(task, readback).await
}

/// A frame of the preview as a PNG file holds it, at `size`: a simulation of its own,
/// instantiated from the preview's module with the values and tables the
/// preview's holds, stepped from frame 0 to the preview's time, then
/// rendered, all awaited, then [`png_from_readback`]. Not the preview's own
/// simulation, which it steps live: what stands in for a job there (a
/// readback downstream of a state, keyed anew each step) is never this
/// step's, so an awaited render of it would wait forever. Replaying makes
/// the frame the same on every export, as a test's, whatever the preview's
/// frames were; the preview goes on as if no export happened.
// TODO(Time) the replay steps every frame since 0: an export after a long
// preview takes as many steps, shown as its progress.
async fn export_preview_png(task: &TaskContext, size: ImageSize) -> Result<Vec<u8>> {
    task.progress().set_status("preparing");
    let (mut simulation, last) = own_simulation(task).await?;
    // Once: every step and the render read the same date.
    let date = runtime::wall_clock_date();
    let clocks = replay_clocks(last);
    let frames = clocks.len();
    for (index, clock) in clocks.into_iter().enumerate() {
        task.checkpoint()?;
        task.progress()
            .set_status(format!("stepping frame {} of {frames}", index + 1));
        simulation = step_awaited(task, simulation, size, date.clone(), clock).await?;
    }
    task.progress().set_status("rendering");
    // Held until the render after them, which finds their results.
    let mut held_jobs = None;
    let readback = loop {
        let date = date.clone();
        let (returned, rendered) = task
            .gpu(move |lane: &mut GpuLane| {
                let rendered = lane
                    .runtime
                    .render::<Await>(
                        &simulation,
                        // What a PNG holds.
                        &role_values(size, Encoding::SRGB_U8_STRAIGHT, date, last),
                        None,
                    )
                    .and_then(|rendered| {
                        rendered.try_map(|outputs| {
                            let image = first_image(outputs).ok_or_else(|| {
                                user_error!(
                                    "the graph outputs no image, so there is none to export"
                                )
                                .fix("connect a node making an image to the output")
                            })?;
                            lane.runtime.submit_image_readback(&image)
                        })
                    });
                (simulation, rendered)
            })
            .await?;
        simulation = returned;
        match rendered? {
            AwaitedEvaluation::Done(readback) => break readback,
            AwaitedEvaluation::Pending(mut jobs) => {
                task.progress().set_status("loading files");
                (&mut jobs).await;
                held_jobs = Some(jobs);
                task.progress().set_status("rendering");
            }
        }
    };
    drop(held_jobs);
    task.progress().advance(1);
    png_from_readback(task, readback).await
}

/// A simulation of the preview's module, holding the values and tables the
/// preview's holds, instantiated on the Cpu lane; and the preview's last
/// clock.
async fn own_simulation(task: &TaskContext) -> Result<(Simulation, Clock)> {
    let (module, values, tables, last, handle) = task
        .gpu(|lane: &mut GpuLane| -> Result<_> {
            let simulation = lane.simulation.as_ref().ok_or_else(|| {
                user_error!("nothing is compiled yet").fix("wait for the preview to compile")
            })?;
            let stored = simulation.values();
            let values: Vec<(ValueKey, Value)> = (stored.keys())
                .filter_map(|key| Some((key.clone(), stored.pending_or_current(key)?.clone())))
                .collect();
            Ok((
                Arc::clone(simulation.module()),
                values,
                simulation.tables().clone(),
                lane.clock.last,
                lane.runtime.handle(),
            ))
        })
        .await??;
    task.progress().set_status("instantiating");
    let simulation = task
        .cpu(move || -> Result<Simulation> {
            let mut simulation = handle.instantiate(module)?;
            for (key, value) in values {
                // The same module declares every entry the same way: none
                // changed type.
                let _outcome = simulation
                    .values_mut()
                    .set(key, value, WriteOrigin::Document)?;
            }
            *simulation.tables_mut() = tables;
            Ok(simulation)
        })
        .await??;
    Ok((simulation, last))
}

/// The clocks a replay up to `last` steps through: frame 0 at time 0, a
/// frame each period of `last`'s rate, and `last`'s time as the final frame.
fn replay_clocks(last: Clock) -> Vec<Clock> {
    let period = Duration::from_secs_f64(1.0 / last.frame_rate_in_hertz);
    let mut clock = Clock::starting_at(0, last.frame_rate_in_hertz);
    let mut clocks = vec![clock];
    while clock.current_time_in_nanoseconds < last.current_time_in_nanoseconds {
        let left = Duration::from_nanos(
            (last.current_time_in_nanoseconds - clock.current_time_in_nanoseconds).unsigned_abs(),
        );
        clock = clock.next(period.min(left));
        clocks.push(clock);
    }
    clocks
}

/// `simulation` stepped once at `clock`, awaiting what it waits on, on the
/// Gpu lane.
async fn step_awaited(
    task: &TaskContext,
    mut simulation: Simulation,
    size: ImageSize,
    date: DateValue,
    clock: Clock,
) -> Result<Simulation> {
    // Held until the step after them, which finds their results.
    let mut held_jobs = None;
    loop {
        let date = date.clone();
        let (returned, stepped) = task
            .gpu(move |lane: &mut GpuLane| {
                let stepped = lane.runtime.step::<Await>(
                    &mut simulation,
                    &role_values(size, Encoding::SRGB_U8_STRAIGHT, date, clock),
                    None,
                );
                (simulation, stepped)
            })
            .await?;
        simulation = returned;
        match stepped? {
            AwaitedEvaluation::Done(()) => {
                drop(held_jobs);
                return Ok(simulation);
            }
            AwaitedEvaluation::Pending(mut jobs) => {
                (&mut jobs).await;
                held_jobs = Some(jobs);
            }
        }
    }
}

/// Awaits a readback already submitted, then encodes it on the Cpu lane.
async fn png_from_readback(task: &TaskContext, readback: PendingImageReadback) -> Result<Vec<u8>> {
    task.progress().set_status("reading back");
    let pixels = readback.await?;
    task.progress().advance(1);
    task.progress().set_status("encoding");
    let png = task
        .cpu(move || encode_png(&pixels.into_rgba_image()?))
        .await??;
    task.progress().advance(1);
    Ok(png)
}

/// Whether an export may replace a file - two commands rather than a flag,
/// since the risk belongs to the command's type (`190-Command Risk.md`).
#[derive(Clone, Copy, Debug)]
pub enum WriteMode {
    /// Refuses an existing file, pointing at the command that replaces it.
    CreateNew {
        replace_command_id: &'static str,
    },
    Replace,
}

impl WriteMode {
    /// A user error when this mode refuses the file at `path`, there
    /// already. Blocking: run it on the Blocking lane.
    pub fn verify_writable(self, path: &Path) -> Result<()> {
        let WriteMode::CreateNew { replace_command_id } = self else {
            return Ok(());
        };
        if !files::exists(path) {
            return Ok(());
        }
        Err(user_error!("'{}' already exists", path.display())
            .fix(format!(
                "use `{replace_command_id}` to replace it, or choose another path"
            ))
            .attach(AlreadyExists {
                path: path.to_owned(),
            }))
    }

    /// Writes `bytes` at `path` as this mode does: a new file is checked for
    /// again as it is opened, so a file created since `verify_writable` is
    /// not replaced. Blocking: run it on the Blocking lane.
    pub fn write(self, path: &Path, bytes: &[u8]) -> Result<()> {
        match self {
            WriteMode::CreateNew { .. } => files::create_new_file(path, bytes),
            WriteMode::Replace => files::write_file(path, bytes),
        }
    }
}

/// Exports one frame of the preview as a PNG file: replayed and rendered on
/// the Gpu lane ([`export_preview_png`]), read back as a future, encoded on
/// the Cpu lane, written on the Blocking lane. A cancel loses nothing on disk: the file is written in one atomic
/// step from a finished PNG.
pub struct ExportPng {
    path: PathBuf,
    size: ImageSize,
    mode: WriteMode,
}

impl ExportPng {
    pub fn new(path: PathBuf, size: ImageSize, mode: WriteMode) -> Self {
        Self { path, size, mode }
    }
}

impl std::fmt::Debug for ExportPng {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExportPng")
            .field("path", &self.path)
            .field("size", &self.size)
            .field("mode", &self.mode)
            .finish()
    }
}

impl Task for ExportPng {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Export {}", utils::display_filename(&self.path))
    }

    /// The user or an agent asked for it.
    fn family(&self) -> Family {
        Family::Requested
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// A job: it goes on when the client that asked for it hangs up.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    /// Its render would compete with the live output.
    fn in_perform(&self) -> InPerform {
        InPerform::Refuse
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Ask {
            what_is_lost: format!("the image being exported to '{}'", self.path.display()),
        }
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        task.progress().set_total(4);
        let Self { path, size, mode } = self;
        // Before rendering, which a refusal would waste.
        let checked = path.clone();
        task.blocking(move || mode.verify_writable(&checked))
            .await??;
        let png = export_preview_png(&task, size).await?;
        task.progress().set_status("writing");
        task.blocking(move || mode.write(&path, &png)).await??;
        task.progress().advance(1);
        task.progress().set_status("done");
        Ok(CommandOutput::Nothing)
    }
}

/// The previewed UiNode's output as a PNG: the last frame, whose readback was
/// submitted when `preview.screenshot` ran, or one `render.image` renders at
/// a size. Time is not stepped: a rendered frame shows the frame of the
/// preview's clock it shows.
pub enum GraphPng {
    LastFrame(PendingImageReadback),
    Render { size: ImageSize },
}

impl std::fmt::Debug for GraphPng {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GraphPng::LastFrame(_) => formatter.write_str("GraphPng::LastFrame"),
            GraphPng::Render { size, .. } => formatter
                .debug_struct("GraphPng::Render")
                .field("size", size)
                .finish(),
        }
    }
}

impl Task for GraphPng {
    type Output = CommandOutput;

    fn name(&self) -> String {
        match self {
            GraphPng::LastFrame(_) => "Screenshot the preview".to_owned(),
            GraphPng::Render { size, .. } => {
                format!("Render a {}x{} image", size.width(), size.height())
            }
        }
    }

    /// A client is waiting on it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// An answer nobody waits for is not worth the work.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// One frame, which a driver asks for to look at the result.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let png = match self {
            GraphPng::LastFrame(readback) => {
                task.progress().set_total(2);
                png_from_readback(&task, readback).await?
            }
            GraphPng::Render { size } => {
                task.progress().set_total(3);
                render_preview_png(&task, size).await?
            }
        };
        Ok(CommandOutput::Image(png))
    }
}

/// `window.screenshot`'s answer: the window as the next paint draws it,
/// whose readback the paint submits through the [`WindowCaptureSender`].
#[derive(Debug)]
pub struct WindowCapture {
    readback: oneshot::Receiver<Result<PendingImageReadback>>,
}

/// What the paint answers a [`WindowCapture`] through.
#[derive(Debug)]
pub struct WindowCaptureSender(oneshot::Sender<Result<PendingImageReadback>>);

impl WindowCapture {
    pub fn new() -> (Self, WindowCaptureSender) {
        let (sender, readback) = oneshot::channel();
        (Self { readback }, WindowCaptureSender(sender))
    }
}

impl WindowCaptureSender {
    /// The task was cancelled: its client hung up. Checked before drawing.
    pub fn is_abandoned(&self) -> bool {
        self.0.is_closed()
    }

    pub fn send(self, readback: Result<PendingImageReadback>) {
        // An abandoned capture has nobody to reach, which is fine.
        let _ = self.0.send(readback);
    }
}

impl Task for WindowCapture {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Screenshot the window".to_owned()
    }

    /// A client is waiting on it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    /// The body only awaits the paint and its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// A capture nobody waits for is not worth drawing.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        task.progress().set_total(2);
        task.progress().set_status("waiting for the paint");
        let readback = self.readback.await.unwrap_or_else(|_| {
            Err(internal_error!(
                "a window capture was dropped without a readback"
            ))
        })?;
        Ok(CommandOutput::Image(
            png_from_readback(&task, readback).await?,
        ))
    }
}
