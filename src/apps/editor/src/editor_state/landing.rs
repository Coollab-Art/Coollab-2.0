//! What the document wants worked out of its entries off the UI thread - a copied scene's
//! interface read (an ISF's, its GLSL parsed), a particle rule reflected: each edit of such an
//! entry leaves it pending in the document, keeping its last, and a task works it out, its result
//! landing on the Main lane - dropped when the entry changed again meanwhile
//! (`319-Rule Reflection on a Task.md`, `344-ISF Interface on a Task.md`).

use super::EditorState;
use crate::document::{Landed, RuleToReflect, SceneId, SceneToDerive, ToLand};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Works out `to_land` ([`ToLand::work`]), then lands it in the document ([`ToLand::land`]). A
/// newer edit of its entry supersedes it.
#[derive(Debug)]
struct LandingTask<T> {
    to_land: T,
    family: Family,
}

impl<T: ToLand + std::fmt::Debug> Task for LandingTask<T> {
    type Output = ();

    fn name(&self) -> String {
        format!("Read the {} '{}'", T::WHAT, self.to_land.name())
    }

    /// Awaited when the preview's compile waits for it, Visible when the scene shown places its
    /// entry, directly or not, Background otherwise: picked when it starts
    /// ([`EditorState::task_family_for`]), and kept, as no handle re-declares its family - it
    /// lasts a fraction of a second.
    fn family(&self) -> Family {
        self.family
    }

    /// The body works it out, one sync chunk.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Nobody holds its handle: it lands by itself.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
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
        let key = format!("read_{}/{}", T::WHAT, self.to_land.id());
        Some((TaskKey(key), KeyPolicy::Supersede))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let to_land = self.to_land;
        let worked = to_land.work();
        task.main(move |editor: &mut EditorState| {
            let landed = to_land.land(&mut editor.document, worked);
            match landed {
                Ok(Landed::Current | Landed::Stale) => {}
                Err(error) => {
                    let what = T::WHAT;
                    let context = format!("could not show the {what} '{}' as read", to_land.name());
                    editor.errors.report(error.context(context), None);
                }
            }
        })
        .await
    }
}

impl EditorState {
    /// Starts a task working out each entry the document wants worked out.
    pub(super) fn land_wanted(&mut self) {
        self.spawn_landing::<SceneToDerive>();
        self.spawn_landing::<RuleToReflect>();
    }

    /// Starts a task working out each `T` the document wants.
    fn spawn_landing<T: ToLand + std::fmt::Debug>(&mut self) {
        for to_land in self.document.take_wanted::<T>() {
            let family = self.task_family_for(to_land.id());
            match self.tasks.spawn(LandingTask { to_land, family }) {
                Ok(handle) => handle.detach(),
                Err(error) => {
                    let context = format!("starting to read a {}", T::WHAT);
                    self.errors.report(error.context(context), None);
                }
            }
        }
    }

    /// The family of a task working out what the entry `entry` is ([`LandingTask::family`]):
    /// Awaited when the preview's compile waits for it, Visible when the scene shown places it,
    /// directly or not, Background otherwise.
    fn task_family_for(&self, entry: SceneId) -> Family {
        let placing = self.document.scenes_placing(entry);
        let places_it = |scene: SceneId| placing.contains(&scene);
        if self.previewed().scene.is_some_and(places_it) {
            Family::Awaited
        } else if (self.node_graph.shown_scene(&self.document)).is_some_and(places_it) {
            Family::Visible
        } else {
            Family::Background
        }
    }
}
