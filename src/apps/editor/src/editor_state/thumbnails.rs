//! The thumbnails of the scenes a Switcher's cells place: the image a generator shows when placed
//! fresh - its default values, a fresh simulation stepped to 1 s at the preview's nominal rate and
//! rendered once, at the thumbnail's size. Not at time 0: a scene fading in, or drawing nothing
//! before time passes, would show blank. Each is rendered by a task, off the UI thread, the first
//! time a cell showing it is drawn, and again once an edit of its scene settles for a second; its
//! texture stays on the GPU, bound for egui, until no cell asked for it for a while, and its
//! simulation is dropped. Only generators have one: an effect needs an image to apply to
//! (`Thumbnail.md`).
//!
//! Keyed by the scene's id and version (`Document::scene_version`), within a session: the nodes
//! menu and the pick dropdowns will extend it, with a disk cache keyed by an entry's version.

use super::EditorState;
use super::driven_simulation::{
    PlotView, bind_texture, fill_authored_tables, first_image, role_values, write_authored_values,
};
use crate::document::{Document, SceneId};
use crate::preview::BoundTexture;
use crate::preview_png::PNG_STORAGE;
use compiler::CompileDebugOptions;
use coollab_formats::ui_graph::build_scene_preview_graph;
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

/// The size a cell shows its thumbnail at, in points.
pub const THUMBNAIL_SIZE: egui::Vec2 = egui::vec2(128.0, 72.0);

/// The pixels a thumbnail is rendered with per point of [`THUMBNAIL_SIZE`], rendered once
/// whatever the screen: a little sharper than one pixel per point, at a fraction of the cost of
/// two.
const PIXELS_PER_POINT: f32 = 1.25;

/// The size a thumbnail is rendered at.
fn rendered_size() -> ImageSize {
    ImageSize::new_clamped(
        (THUMBNAIL_SIZE.x * PIXELS_PER_POINT) as u32,
        (THUMBNAIL_SIZE.y * PIXELS_PER_POINT) as u32,
    )
}

/// The time a thumbnail shows its scene at.
const SHOWN_AT: Duration = Duration::from_secs(1);

/// The rate its simulation steps at up to [`SHOWN_AT`]: the preview's nominal one.
const STEPS_PER_SECOND: u32 = 60;

/// The steps one GPU slice takes at most, so that a render never holds the lane long.
const STEPS_PER_SLICE: u32 = 8;

/// How long a scene's edits must settle before its thumbnail is rendered again.
const SETTLE_FOR: Duration = Duration::from_secs(1);

/// How long a thumbnail no cell asks for keeps its texture: scrolling a cell out of view, or
/// showing another scene for a moment, renders nothing again.
const KEEP_UNASKED_FOR: Duration = Duration::from_secs(30);

/// What a cell shows of its scene.
pub enum ThumbnailImage {
    /// Its scene is no generator: it shows the placeholder swatch.
    NotAGenerator,
    /// Nothing rendered yet: its first render is under way.
    Waiting,
    Shown(BoundTexture),
    /// Its scene fails to compile or to render: the swatch, with an error mark.
    Failed(Error),
}

/// The thumbnails of the scenes the cells drew lately, by scene. The cells ask while the UI is
/// drawn; the next frame renders those asked for, and drops those no cell asked for in
/// [`KEEP_UNASKED_FOR`].
#[derive(Default)]
pub struct Thumbnails {
    requested: BTreeSet<SceneId>,
    thumbnails: BTreeMap<SceneId, Thumbnail>,
    /// How many times a thumbnail read its scene's version from the document.
    #[cfg(any(test, feature = "test-support"))]
    scene_reads: u64,
}

struct Thumbnail {
    image: ThumbnailImage,
    /// The document's revision its scene was last read at: read again only once it moved.
    read_at: Option<u64>,
    /// The version of its scene read last, while it is a generator, and when it was first read:
    /// rendered once it settled for [`SETTLE_FOR`].
    latest: Option<(u64, Instant)>,
    /// The version of its scene its image is of: `None` before its first render ends.
    shown_version: Option<u64>,
    /// The render under way, and the version it renders.
    rendering: Option<(u64, TaskHandle<Rendered>)>,
    /// What ends by the time its scene settled, to run the frame that renders it, or that arms
    /// it again when an edit came since.
    wake: Option<TaskHandle<()>>,
    /// When a cell last asked for it.
    requested_at: Instant,
    /// The time its image shows its scene at.
    #[cfg(any(test, feature = "test-support"))]
    rendered_at: Option<Clock>,
}

impl Thumbnail {
    fn new(requested_at: Instant) -> Self {
        Self {
            image: ThumbnailImage::Waiting,
            read_at: None,
            latest: None,
            shown_version: None,
            rendering: None,
            wake: None,
            requested_at,
            #[cfg(any(test, feature = "test-support"))]
            rendered_at: None,
        }
    }

    /// Shows `image`, freeing the texture it replaces.
    fn show(&mut self, image: ThumbnailImage, egui_renderer: &mut egui_wgpu::Renderer) {
        let replaced = std::mem::replace(&mut self.image, image);
        free_texture(replaced, egui_renderer);
    }

    /// Forgets what it rendered or was about to, until its scene is read again.
    fn stop(&mut self) {
        self.latest = None;
        self.shown_version = None;
        self.rendering = None;
        self.wake = None;
    }
}

/// Frees the texture `image` shows, if any.
fn free_texture(image: ThumbnailImage, egui_renderer: &mut egui_wgpu::Renderer) {
    if let ThumbnailImage::Shown(texture) = image {
        egui_renderer.free_texture(&texture.texture_id);
    }
}

impl Thumbnails {
    /// Asks for the thumbnail of `scene` for the next frame; returns what the last one gave, or
    /// `None` before the first frame that asked for it.
    pub fn request(&mut self, scene: SceneId) -> Option<&ThumbnailImage> {
        self.requested.insert(scene);
        Some(&self.thumbnails.get(&scene)?.image)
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

    /// Whether the thumbnail of `scene` is still kept.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_kept(&self, scene: SceneId) -> bool {
        self.thumbnails.contains_key(&scene)
    }

    /// How many times a thumbnail read its scene's version from the document.
    #[cfg(any(test, feature = "test-support"))]
    pub fn scene_reads(&self) -> u64 {
        self.scene_reads
    }
}

impl EditorState {
    /// Renders the thumbnails asked for while the last frame's UI was drawn, once their scene
    /// changed and settled, and drops those no longer asked for, or whose scene is gone.
    pub(super) fn update_thumbnails(&mut self) {
        let now = self.tasks.now();
        let requested = std::mem::take(&mut self.thumbnails.requested);
        for &scene in &requested {
            let thumbnail =
                (self.thumbnails.thumbnails.entry(scene)).or_insert_with(|| Thumbnail::new(now));
            thumbnail.requested_at = now;
        }
        let dropped: Vec<SceneId> = (self.thumbnails.thumbnails.iter())
            .filter(|(scene, thumbnail)| {
                !self.document.contains_scene(**scene)
                    || now.saturating_duration_since(thumbnail.requested_at) > KEEP_UNASKED_FOR
            })
            .map(|(scene, _)| *scene)
            .collect();
        for scene in dropped {
            if let Some(thumbnail) = self.thumbnails.thumbnails.remove(&scene) {
                free_texture(thumbnail.image, &mut self.egui_renderer);
            }
        }
        let kept: Vec<SceneId> = self.thumbnails.thumbnails.keys().copied().collect();
        for scene in kept {
            self.apply_finished_thumbnail(scene);
        }
        for scene in requested {
            self.refresh_thumbnail(scene, now);
        }
    }

    /// Reads `scene` again once the document moved, and starts rendering its thumbnail once its
    /// scene changed and settled.
    fn refresh_thumbnail(&mut self, scene: SceneId, now: Instant) {
        let Some(thumbnail) = self.thumbnails.thumbnails.get_mut(&scene) else {
            return;
        };
        let revision = self.document.revision();
        if thumbnail.read_at != Some(revision) {
            thumbnail.read_at = Some(revision);
            #[cfg(any(test, feature = "test-support"))]
            {
                self.thumbnails.scene_reads += 1;
            }
            match generator_version(&self.document, scene) {
                None => {
                    thumbnail.stop();
                    thumbnail.show(ThumbnailImage::NotAGenerator, &mut self.egui_renderer);
                }
                Some(Err(error)) => {
                    thumbnail.stop();
                    thumbnail.show(ThumbnailImage::Failed(error), &mut self.egui_renderer);
                }
                Some(Ok(version)) => {
                    if thumbnail.latest.is_none_or(|(latest, _)| latest != version) {
                        thumbnail.latest = Some((version, now));
                    }
                    // Nothing it shows is of a version it could still show.
                    if thumbnail.shown_version.is_none()
                        && let ThumbnailImage::NotAGenerator | ThumbnailImage::Failed(_) =
                            thumbnail.image
                    {
                        thumbnail.image = ThumbnailImage::Waiting;
                    }
                }
            }
        }
        let Some((version, changed_at)) = thumbnail.latest else {
            return;
        };
        let rendering = thumbnail.rendering.as_ref().map(|(version, _)| *version);
        if thumbnail.shown_version == Some(version) || rendering == Some(version) {
            thumbnail.wake = None;
            return;
        }
        // The first render starts at once; a later one once the edits settled.
        let is_first = thumbnail.shown_version.is_none() && rendering.is_none();
        let settled_at = changed_at + SETTLE_FOR;
        if !is_first && settled_at > now {
            // A wake armed for an earlier edit ended, or is about to: it arms another then.
            if (thumbnail.wake.as_ref()).is_none_or(TaskHandle::is_finished) {
                let wake = WakeAfter {
                    after: settled_at - now,
                };
                match self.tasks.spawn(wake) {
                    Ok(handle) => thumbnail.wake = Some(handle),
                    Err(error) => {
                        let error = error.context("could not wait for its scene's edits to settle");
                        thumbnail.show(ThumbnailImage::Failed(error), &mut self.egui_renderer);
                    }
                }
            }
            return;
        }
        thumbnail.wake = None;
        let render = RenderThumbnail {
            scene,
            compilable_scenes: self.document.compilable_scenes().clone(),
            runtime: self.gpu_lane.runtime.handle(),
            debug_options: CompileDebugOptions::current(),
        };
        match self.tasks.spawn(render) {
            Ok(handle) => thumbnail.rendering = Some((version, handle)),
            Err(error) => thumbnail.show(ThumbnailImage::Failed(error), &mut self.egui_renderer),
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
            Some(TaskEnd::Done(rendered)) => {
                #[cfg(any(test, feature = "test-support"))]
                {
                    thumbnail.rendered_at = Some(rendered.at);
                }
                // The texture it shows, if any, is rebound to the new image.
                let mut texture =
                    match std::mem::replace(&mut thumbnail.image, ThumbnailImage::Waiting) {
                        ThumbnailImage::Shown(texture) => Some(texture),
                        replaced => {
                            thumbnail.image = replaced;
                            None
                        }
                    };
                let bound = bind_texture(
                    &mut self.egui_renderer,
                    &self.device,
                    &mut self.gpu_lane.runtime,
                    rendered.image,
                    &mut texture,
                );
                let image = match (bound, texture) {
                    (Ok(()), Some(texture)) => ThumbnailImage::Shown(texture),
                    (Ok(()), None) => ThumbnailImage::Failed(internal_error!(
                        "a thumbnail's image was bound to no texture"
                    )),
                    (Err(error), texture) => {
                        if let Some(texture) = texture {
                            self.egui_renderer.free_texture(&texture.texture_id);
                        }
                        ThumbnailImage::Failed(error)
                    }
                };
                thumbnail.show(image, &mut self.egui_renderer);
            }
            Some(TaskEnd::Failed(error)) => {
                thumbnail.show(ThumbnailImage::Failed(error), &mut self.egui_renderer);
            }
            // Superseded by a newer version, or dropped: rendered again at the next frame.
            Some(TaskEnd::Cancelled) | None => thumbnail.shown_version = None,
        }
    }
}

/// The version of `scene` its thumbnail shows, `None` when it is no generator.
fn generator_version(document: &Document, scene: SceneId) -> Option<Result<u64>> {
    let is_generator = (document.compilable_scenes().get(scene))
        .ok()
        .and_then(|scene| scene.interface().ready())
        .is_some_and(|interface| is_image_generator(interface));
    is_generator.then(|| document.scene_version(scene))
}

/// Whether a scene of `interface` is an image generator, which has a thumbnail: no image input,
/// and an image it shows (`Interface::shown_image_output`), as a Switcher's clip shows it.
fn is_image_generator(interface: &Interface) -> bool {
    interface.archetype() == Some(Archetype::Generator) && interface.shown_image_output().is_some()
}

/// What a thumbnail's render gives: its image, and the clock it shows its scene at.
#[derive(Clone)]
struct Rendered {
    image: ImageData,
    #[cfg(any(test, feature = "test-support"))]
    at: Clock,
}

/// Renders a scene's thumbnail: compiles it shown whole, writes in the values the document sets
/// inside it, steps it to [`SHOWN_AT`] and renders it at [`rendered_size`], awaiting the files
/// it loads.
struct RenderThumbnail {
    scene: SceneId,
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
        let (graph, _) = build_scene_preview_graph(self.scene, &self.compilable_scenes)?;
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
        // Stepped frame after frame, a few steps a slice, awaiting the files a step loads.
        loop {
            let (returned, stepped) = task
                .gpu(move |lane: &mut super::GpuLane| {
                    let mut simulation = simulation;
                    let stepped =
                        step_to_shown_time(lane, &mut simulation, &mut clock, &mut steps_left);
                    (
                        simulation,
                        stepped.map(|stepped| (stepped, clock, steps_left)),
                    )
                })
                .await?;
            simulation = returned;
            let (stepped, at, left) = stepped?;
            (clock, steps_left) = (at, left);
            match stepped {
                Stepped::Awaiting(mut jobs) => (&mut jobs).await,
                Stepped::Partway => {}
                Stepped::AtShownTime => break,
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
            image.ok_or_else(|| internal_error!("a generator shown whole shows no image"))?;
        Ok(Rendered {
            image,
            #[cfg(any(test, feature = "test-support"))]
            at: clock,
        })
    }
}

/// Where [`step_to_shown_time`] stopped.
enum Stepped {
    /// A step awaits these jobs: stepped again on the same clock once they end.
    Awaiting(PendingJobs),
    /// [`STEPS_PER_SLICE`] steps taken: the next slice goes on.
    Partway,
    /// Stepped on the clock it is shown at.
    AtShownTime,
}

/// Steps `simulation` on `clock`, then on each frame after, until `steps_left` is 0 - `clock`
/// then the one it stepped on last -, a step awaits a job, or it took [`STEPS_PER_SLICE`] steps.
fn step_to_shown_time(
    lane: &mut super::GpuLane,
    simulation: &mut Simulation,
    clock: &mut Clock,
    steps_left: &mut u32,
) -> Result<Stepped> {
    let frame_delta = SHOWN_AT / STEPS_PER_SECOND;
    for _ in 0..STEPS_PER_SLICE {
        let stepped = lane
            .runtime
            .step::<runtime::Await>(simulation, &roles(*clock), None)?;
        if let AwaitedEvaluation::Pending(jobs) = stepped {
            return Ok(Stepped::Awaiting(jobs));
        }
        if *steps_left == 0 {
            return Ok(Stepped::AtShownTime);
        }
        *steps_left -= 1;
        *clock = clock.next(frame_delta);
    }
    Ok(Stepped::Partway)
}

/// What a thumbnail's root is given for each role, at `clock`: silence for the audio.
fn roles(clock: Clock) -> impl Fn(runtime::EntryParameter<'_>) -> Result<Vec<runtime::Data>> {
    role_values(
        rendered_size(),
        PNG_STORAGE,
        runtime::wall_clock_date(),
        clock,
        PlotView::default(),
        silent_audio_argument(),
    )
}

/// Sleeps `after`, then ends: its end runs a frame (`Wake::TaskEnded`), the one rendering the
/// thumbnail of a scene whose edits settled, or arming another for an edit since. Not shared with
/// the controllers' `WakeWhenLearnDecides`: its policies differ (a performance holds it, a user may
/// cancel it).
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
