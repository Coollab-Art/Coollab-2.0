//! A project's particle rules reflected off the UI thread: each edit of a rule's copy leaves it
//! pending in the document, and a task reflects it, its result landing on the Main lane - dropped
//! when the rule changed again meanwhile.

use super::EditorState;
use crate::document::{Landed, RuleToReflect, SceneId};
use compiler::particles::ParticleRule;
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Reflects a rule of the project (`RuleToReflect::reflect`: naga validating its code once per
/// dimension), then lands the reflection in the document (`Document::land_rule_reflection`). A
/// newer edit of the rule supersedes it (`319-Rule Reflection on a Task.md`).
#[derive(Debug)]
struct ReflectRule {
    to_reflect: RuleToReflect,
    family: Family,
}

impl Task for ReflectRule {
    type Output = ();

    fn name(&self) -> String {
        format!("Read the rule '{}'", self.to_reflect.name())
    }

    /// Awaited when the preview's compile waits for it, Visible when the scene shown places its
    /// rule, directly or not, Background otherwise: picked when it starts
    /// (`EditorState::family_of_work_on`),
    /// and kept, as no handle re-declares its family - it lasts a fraction of a second.
    fn family(&self) -> Family {
        self.family
    }

    /// The body runs the reflection, one sync chunk.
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
        let key = format!("reflect_rule/{}", self.to_reflect.id.entry());
        Some((TaskKey(key), KeyPolicy::Supersede))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let to_reflect = self.to_reflect;
        let reflection = to_reflect.reflect();
        task.main(move |editor: &mut EditorState| {
            editor.land_rule_reflection(&to_reflect, reflection);
        })
        .await
    }
}

impl EditorState {
    /// Starts a task reflecting each rule of the document whose reflection is wanted.
    pub(super) fn reflect_wanted_rules(&mut self) {
        for to_reflect in self.document.take_rules_to_reflect() {
            let family = self.family_of_work_on(to_reflect.id.entry());
            match self.tasks.spawn(ReflectRule { to_reflect, family }) {
                Ok(handle) => handle.detach(),
                Err(error) => self
                    .errors
                    .report(error.context("starting to read a particle rule"), None),
            }
        }
    }

    /// The family of a task working out what the entry `entry` is - its rule reflected
    /// ([`ReflectRule::family`]), its scene derived: Awaited when the preview's compile waits
    /// for it, Visible when the scene shown places it, directly or not, Background otherwise.
    pub(super) fn family_of_work_on(&self, entry: SceneId) -> Family {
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

    /// Lands `reflection` of `reflected` in the document, unless the rule changed since.
    fn land_rule_reflection(
        &mut self,
        reflected: &RuleToReflect,
        reflection: Result<Arc<ParticleRule>>,
    ) {
        let landed =
            (self.document).land_rule_reflection(reflected.id, reflected.source_hash, reflection);
        match landed {
            Ok(Landed::Current | Landed::Stale) => {}
            Err(error) => {
                let context = format!("could not show the rule '{}' as read", reflected.name());
                self.errors.report(error.context(context), None);
            }
        }
    }
}
