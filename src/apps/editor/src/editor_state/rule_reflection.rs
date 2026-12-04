//! A project's particle rules reflected off the UI thread: each edit of a rule's copy leaves it
//! pending in the document, and a task reflects it, its result landing on the Main lane - dropped
//! when the rule changed again meanwhile.

use super::EditorState;
use crate::document::{ReflectionLanded, RuleToReflect};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
    Visibility, WhenUnwanted,
};
use utils::Result;

/// Reflects a rule of the project - naga validating its code once per dimension - and lands the
/// reflection in the document (`Document::apply_rule_reflection`). A newer edit of the rule
/// supersedes it.
#[derive(Debug)]
struct ReflectRule(RuleToReflect);

impl Task for ReflectRule {
    type Output = ();

    fn name(&self) -> String {
        format!("Read the rule '{}'", self.0.name())
    }

    /// Its UiNodes show their last pins, and its particle scenes wait to compile, until it lands.
    fn family(&self) -> Family {
        Family::Awaited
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
        UserCancel::Refused {
            why: "It reads a particle rule: cancelled, its nodes would wait for it until its next edit".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        let key = format!("reflect_rule/{}", self.0.id.entry());
        Some((TaskKey(key), KeyPolicy::Supersede))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let to_reflect = self.0;
        let reflection = to_reflect.reflect();
        task.main(move |editor: &mut EditorState| {
            editor.apply_rule_reflection(&to_reflect, reflection);
        })
        .await
    }
}

impl EditorState {
    /// Starts a task reflecting each rule of the document whose reflection is wanted.
    pub(super) fn reflect_wanted_rules(&mut self) {
        for to_reflect in self.document.take_rules_to_reflect() {
            match self.tasks.spawn(ReflectRule(to_reflect)) {
                Ok(handle) => handle.detach(),
                Err(error) => self
                    .errors
                    .report(error.context("starting to read a particle rule"), None),
            }
        }
    }

    /// Lands `reflection` of `reflected` in the document, unless the rule changed since; then
    /// settles what it leaves the particle scenes placing it, as an update of its copy does.
    fn apply_rule_reflection(
        &mut self,
        reflected: &RuleToReflect,
        reflection: Result<std::sync::Arc<compiler::particles::ParticleRule>>,
    ) {
        let landed = (self.document).apply_rule_reflection(
            reflected.id,
            reflected.reflected_from,
            reflection,
        );
        let changes = match landed {
            Ok(ReflectionLanded::Applied(changes)) => changes,
            Ok(ReflectionLanded::Stale) => return,
            Err(error) => {
                let context = format!("could not show the rule '{}' as read", reflected.name());
                return self.errors.report(error.context(context), None);
            }
        };
        let settled = (self.document)
            .settle_particle_changes(&changes, |document, edits| document.apply_unrecorded(edits));
        match settled {
            Ok(notices) => {
                for notice in notices {
                    self.toasts.notice(notice);
                }
            }
            Err(error) => self.errors.report(
                error.context(format!(
                    "could not adapt the particle scenes to the rule '{}'",
                    reflected.name()
                )),
                None,
            ),
        }
    }
}
