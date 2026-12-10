//! A project's copied scenes whose interface is slow to read (an ISF's, its GLSL parsed) derived
//! off the UI thread: each edit of such a copy leaves its scene pending in the document, keeping
//! its last interface, and a task derives it, its result landing on the Main lane - dropped when
//! the copy changed again meanwhile.

use super::EditorState;
use crate::document::{Landed, SceneToDerive};
use scene_format::Scene;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Derives a copied scene of the project, reading its interface (`SceneToDerive::derive`), then
/// lands it in the document (`Document::land_scene`). A newer edit of the copy supersedes it.
#[derive(Debug)]
struct DeriveScene {
    to_derive: SceneToDerive,
    family: Family,
}

impl Task for DeriveScene {
    type Output = ();

    fn name(&self) -> String {
        format!("Read the scene '{}'", self.to_derive.name())
    }

    /// As a rule's reflection (`EditorState::family_of_work_on`): picked when it starts, and
    /// kept, as no handle re-declares its family - it lasts a fraction of a second.
    fn family(&self) -> Family {
        self.family
    }

    /// The body reads the interface, one sync chunk.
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
        let key = format!("derive_scene/{}", self.to_derive.id);
        Some((TaskKey(key), KeyPolicy::Supersede))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let to_derive = self.to_derive;
        let scene = to_derive.derive();
        task.main(move |editor: &mut EditorState| {
            editor.land_scene(&to_derive, scene);
        })
        .await
    }
}

impl EditorState {
    /// Starts a task deriving each copied scene of the document whose interface is wanted.
    pub(super) fn derive_wanted_scenes(&mut self) {
        for to_derive in self.document.take_scenes_to_derive() {
            let family = self.family_of_work_on(to_derive.id);
            match self.tasks.spawn(DeriveScene { to_derive, family }) {
                Ok(handle) => handle.detach(),
                Err(error) => self
                    .errors
                    .report(error.context("starting to read a scene"), None),
            }
        }
    }

    /// Lands `scene`, derived from `derived`, in the document, unless the copy changed since.
    fn land_scene(&mut self, derived: &SceneToDerive, scene: Scene) {
        match self.document.land_scene(derived.source_hash, scene) {
            Ok(Landed::Current | Landed::Stale) => {}
            Err(error) => {
                let context = format!("could not show the scene '{}' as read", derived.name());
                self.errors.report(error.context(context), None);
            }
        }
    }
}
