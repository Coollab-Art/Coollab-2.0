//! The thumbnails of the scenes a Switcher's cells place: the image a generator shows when placed
//! fresh - its default values, a fresh simulation stepped to 1 s at the preview's nominal rate and
//! rendered once, at the thumbnail's size. Not at time 0: a scene fading in, or drawing nothing
//! before time passes, would show blank. Each is rendered by a task, off the UI thread, the first
//! time a cell showing it is drawn, and again once an edit of its scene settles for a second; its
//! texture stays on the GPU, bound for egui, and its simulation is dropped. Only generators have
//! one: an effect needs an image to apply to (`Thumbnail.md`).
//!
//! Keyed by the scene's id and version (`Document::scene_version`), within a session: the nodes
//! menu and the pick dropdowns will extend it, with a disk cache keyed by an entry's version.

use super::EditorState;
use super::driven_simulation::{
    PlotView, bind_texture, fill_authored_tables, first_image, role_values, write_authored_values,
};
use crate::document::{SceneId, scene_placed_alone};
use crate::preview::BoundTexture;
use crate::preview_png::PNG_STORAGE;
use compiler::CompileDebugOptions;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex, build_preview_graph};
use runtime::{
    AwaitedEvaluation, Clock, ImageData, PendingJobs, RuntimeHandle, Simulation,
    silent_audio_argument,
};
use scene_format::Scenes;
use slots::{Archetype, Interface};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, ImageSize, Result, internal_error};
use web_time::Instant;

/// The size a thumbnail is rendered at, a cell's.
fn thumbnail_size() -> ImageSize {
    ImageSize::new_clamped(160, 90)
}

/// The time a thumbnail shows its scene at.
const SHOWN_AT: Duration = Duration::from_secs(1);

/// The rate its simulation steps at up to [`SHOWN_AT`]: the preview's nominal one.
const STEPS_PER_SECOND: u32 = 60;

/// How long a scene's edits must settle before its thumbnail is rendered again.
const SETTLE_FOR: Duration = Duration::from_secs(1);

/// What a cell shows of its scene.
pub enum ThumbnailImage<'a> {
    Shown(egui::TextureId),
    /// Nothing rendered yet: its first render is under way.
    Waiting,
    /// Its scene is no generator: it shows the placeholder swatch.
    None,
    /// Its scene fails to compile or to render: the swatch, with an error mark.
    Failed(&'a Error),
}

/// The thumbnails of the scenes the cells drawn this frame asked for, by scene. The cells ask
/// while the UI is drawn; the next frame renders those asked for, and drops the others.
#[derive(Default)]
pub struct Thumbnails {
    requested: BTreeSet<SceneId>,
    thumbnails: BTreeMap<SceneId, Thumbnail>,
}

#[derive(Default)]
struct Thumbnail {
    /// The version of its scene its texture or its failure is of: `None` before its first render
    /// ends.
    shown_version: Option<u64>,
    /// The version of its scene last seen, and when it was first: rendered once it settled.
    seen: Option<(u64, Instant)>,
    /// The render under way, and the version it renders.
    rendering: Option<(u64, TaskHandle<Rendered>)>,
    /// What ends once its scene settled, to run the frame that renders it.
    wake: Option<TaskHandle<()>>,
    texture: Option<BoundTexture>,
    failure: Option<Error>,
    is_generator: bool,
    /// The time its texture shows its scene at.
    rendered_at: Option<Clock>,
}

impl Thumbnails {
    /// Asks for the thumbnail of `scene` for the next frame; returns what the last one gave.
    pub fn show(&mut self, scene: SceneId) -> ThumbnailImage<'_> {
        self.requested.insert(scene);
        let Some(thumbnail) = self.thumbnails.get(&scene) else {
            return ThumbnailImage::Waiting;
        };
        match (&thumbnail.failure, &thumbnail.texture) {
            _ if !thumbnail.is_generator => ThumbnailImage::None,
            (Some(error), _) => ThumbnailImage::Failed(error),
            (None, Some(texture)) => ThumbnailImage::Shown(texture.texture_id),
            (None, None) => ThumbnailImage::Waiting,
        }
    }

    /// The time the thumbnail of `scene` shows it at, once rendered.
    #[cfg(any(test, feature = "test-support"))]
    pub fn rendered_at(&self, scene: SceneId) -> Option<Clock> {
        self.thumbnails.get(&scene)?.rendered_at
    }

    /// The version of its scene the thumbnail of `scene` shows, for a test to see a new one.
    #[cfg(any(test, feature = "test-support"))]
    pub fn shown_version(&self, scene: SceneId) -> Option<u64> {
        self.thumbnails.get(&scene)?.shown_version
    }
}

impl EditorState {
    /// Renders the thumbnails asked for while the last frame's UI was drawn, once their scene
    /// changed and settled, and drops the others.
    pub(super) fn update_thumbnails(&mut self) {
        let requested = std::mem::take(&mut self.thumbnails.requested);
        let hidden: Vec<SceneId> = (self.thumbnails.thumbnails.keys())
            .filter(|scene| !requested.contains(*scene))
            .copied()
            .collect();
        for scene in hidden {
            if let Some(Thumbnail {
                texture: Some(texture),
                ..
            }) = self.thumbnails.thumbnails.remove(&scene)
            {
                self.egui_renderer.free_texture(&texture.texture_id);
            }
        }
        for scene in requested {
            if self.document.contains_scene(scene) {
                self.refresh_thumbnail(scene);
            }
        }
    }

    /// Installs the render of `scene`'s thumbnail once ended, and starts another once its scene
    /// changed and settled.
    fn refresh_thumbnail(&mut self, scene: SceneId) {
        self.apply_finished_thumbnail(scene);
        let is_generator = (self.document.compilable_scenes().get(scene))
            .ok()
            .and_then(|scene| scene.interface().ready())
            .is_some_and(|interface| is_image_generator(interface));
        let version = self.document.scene_version(scene);
        let now = self.tasks.now();
        let thumbnail = self.thumbnails.thumbnails.entry(scene).or_default();
        thumbnail.is_generator = is_generator;
        if !is_generator {
            return;
        }
        let version = match version {
            Ok(version) => version,
            Err(error) => {
                thumbnail.failure = Some(error);
                return;
            }
        };
        let rendering = thumbnail.rendering.as_ref().map(|(version, _)| *version);
        if thumbnail.shown_version == Some(version) || rendering == Some(version) {
            thumbnail.seen = None;
            thumbnail.wake = None;
            return;
        }
        // The first render starts at once; a later one once the edits settled.
        let settled_at = match thumbnail.seen {
            Some((seen, at)) if seen == version => at + SETTLE_FOR,
            _ if thumbnail.shown_version.is_none() && rendering.is_none() => now,
            _ => {
                thumbnail.seen = Some((version, now));
                thumbnail.wake = self.tasks.spawn(WakeAfter { after: SETTLE_FOR }).ok();
                return;
            }
        };
        if settled_at > now {
            return;
        }
        thumbnail.seen = None;
        thumbnail.wake = None;
        let render = RenderThumbnail {
            scene,
            ui_graph: scene_placed_alone(scene, ""),
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options: CompileDebugOptions::current(),
        };
        match self.tasks.spawn(render) {
            Ok(handle) => thumbnail.rendering = Some((version, handle)),
            Err(error) => thumbnail.failure = Some(error),
        }
    }

    /// Binds the image of the render of `scene`'s thumbnail for egui, once ended.
    fn apply_finished_thumbnail(&mut self, scene: SceneId) {
        let Some(thumbnail) = self.thumbnails.thumbnails.get_mut(&scene) else {
            return;
        };
        let Some((version, handle)) = thumbnail
            .rendering
            .take_if(|(_, handle)| handle.is_finished())
        else {
            return;
        };
        thumbnail.shown_version = Some(version);
        match handle.try_take_end() {
            Some(TaskEnd::Done(Rendered { image, at })) => {
                let bound = bind_texture(
                    &mut self.egui_renderer,
                    &self.device,
                    &mut self.gpu_lane.runtime,
                    image,
                    &mut thumbnail.texture,
                );
                thumbnail.failure = bound.err();
                thumbnail.rendered_at = Some(at);
            }
            Some(TaskEnd::Failed(error)) => thumbnail.failure = Some(error),
            // Superseded by a newer version, or dropped: rendered again at the next frame.
            Some(TaskEnd::Cancelled) | None => thumbnail.shown_version = None,
        }
    }
}

/// Whether a scene of `interface` is an image generator, which has a thumbnail: no image input,
/// and an image out (`Interface::image_generator`).
fn is_image_generator(interface: &Interface) -> bool {
    interface.archetype() == Some(Archetype::Generator)
        && (interface.main_outputs().iter())
            .any(|output| output.contract.slot_type().is_function_of_a_position_2d())
}

/// What a thumbnail's render gives: its image, and the clock it shows its scene at.
#[derive(Clone)]
struct Rendered {
    image: ImageData,
    at: Clock,
}

/// Renders a scene's thumbnail: compiles it placed alone, writes in the values the document sets
/// inside it, steps it to [`SHOWN_AT`] and renders it at [`thumbnail_size`], awaiting the files
/// it loads.
struct RenderThumbnail {
    scene: SceneId,
    ui_graph: UiGraph,
    /// A clone of the document's: each scene's compile is shared with it.
    compilable_scenes: Scenes,
    runtime: RuntimeHandle,
    debug_options: CompileDebugOptions,
}

impl std::fmt::Debug for RenderThumbnail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderThumbnail")
            .field("scene", &self.scene)
            .finish()
    }
}

impl Task for RenderThumbnail {
    type Output = Rendered;

    fn name(&self) -> String {
        "Render a thumbnail".to_owned()
    }

    /// A cell shows a placeholder until it lands.
    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Dropping the handle - the cell no longer shown, a newer version - drops the render.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Hold
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        let key = TaskKey(format!("thumbnail {}", self.scene));
        Some((key, KeyPolicy::Supersede))
    }

    async fn run(self, task: TaskContext) -> Result<Rendered> {
        let (graph, _) =
            build_preview_graph(&self.ui_graph, UiNodeIndex(0), &self.compilable_scenes)?;
        task.checkpoint()?;
        let compiled = compiler::compile_root(Box::new(graph), self.debug_options, &task).await?;
        task.checkpoint()?;
        let simulation = self.runtime.instantiate(compiled.executable)?;
        // What the document sets inside the scene: its placement's own inputs keep their defaults.
        let mut simulation = task
            .main(move |editor: &mut EditorState| {
                let mut simulation = simulation;
                write_authored_values(&editor.document, &mut simulation);
                fill_authored_tables(&editor.document, &mut simulation, &mut BTreeMap::new());
                simulation
            })
            .await?;
        let mut clock = Clock::starting_at(0, f64::from(STEPS_PER_SECOND));
        let mut steps_left = STEPS_PER_SECOND;
        // Stepped frame after frame in one slice, until a step awaits a file.
        loop {
            let (returned, stepped) = task
                .gpu(move |lane: &mut super::GpuLane| {
                    let mut simulation = simulation;
                    let stepped = step_until(lane, &mut simulation, &mut clock, &mut steps_left);
                    (
                        simulation,
                        stepped.map(|pending| (pending, clock, steps_left)),
                    )
                })
                .await?;
            simulation = returned;
            let (pending, at, left) = stepped?;
            (clock, steps_left) = (at, left);
            match pending {
                Some(mut jobs) => (&mut jobs).await,
                None => break,
            }
        }
        // Held until the render after them, which finds their results.
        let mut held_jobs = None;
        let image = loop {
            let (returned, rendered) = task
                .gpu(move |lane: &mut super::GpuLane| {
                    let rendered =
                        lane.runtime
                            .render::<runtime::Await>(&simulation, &roles(clock), None);
                    (simulation, rendered)
                })
                .await?;
            simulation = returned;
            match rendered? {
                AwaitedEvaluation::Done(outputs) => break first_image(outputs),
                AwaitedEvaluation::Pending(mut jobs) => {
                    (&mut jobs).await;
                    held_jobs = Some(jobs);
                }
            }
        };
        drop((simulation, held_jobs));
        let image =
            image.ok_or_else(|| internal_error!("a generator placed alone shows no image"))?;
        Ok(Rendered { image, at: clock })
    }
}

/// Steps `simulation` on `clock`, then on each frame after, until `steps_left` is 0 - `clock`
/// then the one it stepped on last - or a step awaits a job, given back.
fn step_until(
    lane: &mut super::GpuLane,
    simulation: &mut Simulation,
    clock: &mut Clock,
    steps_left: &mut u32,
) -> Result<Option<PendingJobs>> {
    let frame_delta = SHOWN_AT / STEPS_PER_SECOND;
    loop {
        let stepped = lane
            .runtime
            .step::<runtime::Await>(simulation, &roles(*clock), None)?;
        if let AwaitedEvaluation::Pending(jobs) = stepped {
            return Ok(Some(jobs));
        }
        if *steps_left == 0 {
            return Ok(None);
        }
        *steps_left -= 1;
        *clock = clock.next(frame_delta);
    }
}

/// What a thumbnail's root is given for each role, at `clock`: silence for the audio.
fn roles(clock: Clock) -> impl Fn(runtime::EntryParameter<'_>) -> Result<Vec<runtime::Data>> {
    role_values(
        thumbnail_size(),
        PNG_STORAGE,
        runtime::wall_clock_date(),
        clock,
        PlotView::default(),
        silent_audio_argument(),
    )
}

/// Sleeps `after`, then ends: its end runs a frame (`Wake::TaskEnded`), the one rendering the
/// thumbnail of a scene whose edits settled.
#[derive(Debug)]
struct WakeAfter {
    after: Duration,
}

impl Task for WakeAfter {
    type Output = ();

    fn name(&self) -> String {
        "Wait for a scene's edits to settle".into()
    }

    /// Nothing waits for it: the thumbnail shows its last render meanwhile.
    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only sleeps.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Wanted by the thumbnail while its scene settles.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Hold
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

    async fn run(self, task: TaskContext) -> Result<()> {
        task.sleep(self.after).await;
        Ok(())
    }
}
