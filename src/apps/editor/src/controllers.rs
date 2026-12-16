//! The controllers the editor hears - MIDI devices and the virtual controller -
//! and what their moves do: each frame, the controls moved since the last one
//! become commands, a value set as its widget sets it, an Event triggered as
//! its button triggers it, a control learned onto the value waiting for one, or
//! how an encoder is read as its messages reveal it.
//! See `355-Controller Mappings.md`.

use crate::command::commands::controllers;
use crate::command::{Command, CommandContext};
use crate::document::{Document, Edit, HolderId, MappingId, SceneId, ValueAddress};
use crate::errors::{Errors, Location, StatusKey};
use crate::mappable_value::ValueSources;
use crate::switchers_shown::SwitchersShown;
use control::{
    Action, Devices, MappableValue, Mapping, OpenDevices, Routed, Router, TakeoverState,
};
use slots::prelude::{EventValue, Value};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::Result;
use web_time::Instant;

/// The devices, and what the session remembers of them: never saved.
pub struct Controllers {
    devices: Devices,
    /// What each mapping's control did last, for its takeover.
    router: Router<MappingId>,
    /// The mappings whose last move failed, each shown as a status until one succeeds.
    failing: BTreeSet<MappingId>,
    /// The task whose end runs a frame when the control change being learned is learned even
    /// if it sends nothing more, and when that is.
    learn_wake: Option<(Instant, TaskHandle<()>)>,
    /// The value the next control moved maps onto, if one waits for it.
    pub learning: Option<Learning>,
    /// Learn mode: a click on a value selects it for `learning` instead of
    /// editing it, for mapping many values in a row.
    pub learn_mode: bool,
    /// Whether the Controllers window is open.
    pub window_open: bool,
    /// Whether the Audio window is open.
    pub audio_window_open: bool,
    /// Whether the virtual controller's window is open.
    pub virtual_controller_open: bool,
}

impl Controllers {
    /// Hears the computer's devices - MIDI ports, audio input - when `open_devices` says so, else
    /// the virtual controller and a stand-in audio input (`Devices::new`), calling `wake` on each
    /// control moved and each change of the audio input, from the thread it arrives on.
    pub fn new(
        tasks: &Tasks,
        open_devices: OpenDevices,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            devices: Devices::new(tasks, open_devices, wake),
            router: Router::new(),
            failing: BTreeSet::new(),
            learn_wake: None,
            learning: None,
            learn_mode: false,
            window_open: false,
            audio_window_open: false,
            virtual_controller_open: false,
        }
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    pub fn devices_mut(&mut self) -> &mut Devices {
        &mut self.devices
    }

    /// Where the control of the mapping `id` was last, if it has moved this
    /// session.
    pub fn takeover(&self, id: MappingId) -> Option<&TakeoverState> {
        self.router.takeover(id)
    }

    /// Whether the next control moved maps onto the value at `target`.
    pub fn is_learning(&self, target: &ValueAddress) -> bool {
        self.learning
            .as_ref()
            .is_some_and(|learning| learning.target == *target)
    }
}

/// The value the next control moved maps onto, and what it does there.
#[derive(Clone, Debug)]
pub struct Learning {
    pub target: ValueAddress,
    /// `None` for what it does learned from the value (`control::Mapping::learned`).
    pub action: Option<Action>,
}

/// The commands the controls moved since the last frame issue, against the document as this
/// frame's other commands left it: the mapping learned, the value each target ends the frame at,
/// each Event triggered. A reading detection revised is written at once, as nothing to undo. A
/// broken mapping drives nothing; one failing to drive its value, and the MIDI ports failing,
/// are statuses. A control change being learned is learned a moment after its first message
/// even if it sends no other: a frame runs then.
pub fn commands_from_controls(ctx: &mut CommandContext) -> Vec<Box<dyn Command>> {
    let controllers = &mut *ctx.controllers;
    ctx.errors.set_status_from(
        StatusKey::MidiDevice,
        controllers.devices.midi_problem().map_or(Ok(()), Err),
    );
    let events = controllers.devices.drain_events();
    let sources = ValueSources::of(ctx.document, ctx.preview.clock());
    // Each mapping resolved once: what drives, and each target's value as the frame starts.
    let verified: HashMap<MappingId, Result<MappableValue>> = (sources.document)
        .controller_mappings()
        .map(|(id, mapping)| (id, mapping.verified_value(sources)))
        .collect();
    // A mapping onto a value the preview does not show is not listed: the router forgets its
    // takeover, which starts afresh once the value is shown again.
    let reach = PreviewReach::of(
        sources.document,
        ctx.node_graph.shown_scene(sources.document),
        ctx.preview.switchers_shown(),
    );
    let usable: Vec<(MappingId, ValueAddress, &Mapping)> = (sources.document)
        .controller_mappings()
        .filter(|(id, _)| verified.get(id).is_some_and(Result::is_ok))
        .filter(|(_, mapping)| reach.reaches(&mapping.target))
        .map(|(id, mapping)| (id, mapping.target.clone(), &mapping.mapping))
        .collect();
    let now = ctx.tasks.now();
    let routed = controllers.router.route(
        &events,
        controllers.learning.is_some(),
        now,
        &usable,
        |control| sources.document.control_reading(control),
        |target| {
            let (id, _, _) = usable.iter().find(|(_, usable, _)| usable == target)?;
            Some(verified.get(id)?.as_ref().ok()?.current.clone())
        },
    );
    wake_when_learn_decides(controllers, ctx.tasks, now, ctx.errors);
    show_failures(
        ctx.errors,
        &mut controllers.failing,
        sources.document,
        &verified,
        &routed.outcomes,
    );
    commands_of(routed, ctx)
}

/// The commands `routed` issues; the readings it revised written as nothing to undo: the app
/// learning, not the user editing.
fn commands_of(
    routed: Routed<MappingId, ValueAddress>,
    ctx: &mut CommandContext,
) -> Vec<Box<dyn Command>> {
    let mut commands: Vec<Box<dyn Command>> = Vec::new();
    if let (Some(control), Some(learning)) = (routed.learned, &ctx.controllers.learning) {
        commands.push(Box::new(controllers::Map {
            target: learning.target.clone(),
            control,
            action: learning.action.clone(),
        }));
    }
    let revisions = (routed.revisions.into_iter())
        .map(|(control, reading)| Edit::SetControlReading { control, reading })
        .collect();
    if let Err(error) = ctx.document.apply_unrecorded(revisions) {
        ctx.errors.report(
            error.context("writing how a control is read, as its messages told"),
            None,
        );
    }
    let triggers = (routed.triggers.into_iter())
        .map(|target| (target, Value::Event(EventValue::triggered_if(true))));
    for (target, value) in routed.values.into_iter().chain(triggers) {
        match target.drive_command(value) {
            Ok(command) => commands.push(command),
            Err(error) => ctx.errors.report(error, None),
        }
    }
    commands
}

/// What of the project the preview shows, for the mappings it lists: the scene it shows, and the
/// scenes placed by what it shows, transitively. A clip is shown only while its layer shows it, or
/// fades it out; a layer, its transition and its blend always are.
struct PreviewReach<'a> {
    document: &'a Document,
    switchers_shown: &'a SwitchersShown,
    scenes: BTreeSet<SceneId>,
}

impl<'a> PreviewReach<'a> {
    fn of(
        document: &'a Document,
        root: Option<SceneId>,
        switchers_shown: &'a SwitchersShown,
    ) -> Self {
        let mut reach = Self {
            document,
            switchers_shown,
            scenes: root.into_iter().collect(),
        };
        // Until no shown placement places a scene not reached yet: each pass reaches at least one
        // more scene, or ends.
        loop {
            let newly_reached: Vec<SceneId> = (document.placements_everywhere())
                .filter_map(|(id, placement)| {
                    let scene = placement.placed.scene()?;
                    (!reach.scenes.contains(&scene) && reach.reaches_id(id.into())).then_some(scene)
                })
                .collect();
            if newly_reached.is_empty() {
                return reach;
            }
            reach.scenes.extend(newly_reached);
        }
    }

    /// Whether the preview shows `target`; a value of its playback always.
    fn reaches(&self, target: &ValueAddress) -> bool {
        match target {
            ValueAddress::Input { holder, .. } => self.reaches_id(*holder),
            ValueAddress::Preview(_) | ValueAddress::PreviewEvent(_) => true,
        }
    }

    /// Whether the preview shows `holder`: a UiNode, a clip, a layer or a placement nested in one.
    fn reaches_id(&self, holder: HolderId) -> bool {
        let Some(scene) = self.document.scene_of(holder) else {
            return false;
        };
        let Some(switcher) = self.document.switcher(scene) else {
            return self.scenes.contains(&scene);
        };
        let root = (holder.node())
            .and_then(|node| switcher.nested_at(node))
            .map_or(holder, |at| at.path.root);
        let clip = (root.node()).and_then(|node| Some((node, switcher.clips().get(&node)?)));
        match clip {
            Some((clip, projected)) => {
                self.scenes.contains(&scene)
                    && (self.switchers_shown).is_clip_shown(
                        self.document,
                        scene,
                        (clip, projected.cell),
                    )
            }
            None => true,
        }
    }
}

/// Keeps a task sleeping until the control change being learned is learned even if it sends
/// nothing more: its end runs the frame learning it.
fn wake_when_learn_decides(
    controllers: &mut Controllers,
    tasks: &Tasks,
    now: Instant,
    errors: &mut Errors,
) {
    let Some(at) = controllers.router.learn_decides_at() else {
        controllers.learn_wake = None;
        return;
    };
    if (controllers.learn_wake.as_ref()).is_some_and(|(waking_at, _)| *waking_at == at) {
        return;
    }
    let wake = WakeWhenLearnDecides {
        after: at.saturating_duration_since(now),
    };
    controllers.learn_wake = match tasks.spawn(wake) {
        Ok(handle) => Some((at, handle)),
        Err(error) => {
            errors.report(
                error.context("could not wait for the control being learned"),
                None,
            );
            None
        }
    };
}

/// Each mapping whose move failed as a status, on its UiNode if it drives one's input, cleared
/// once one succeeds or the mapping no longer drives anything: `verified` says which do.
fn show_failures(
    errors: &mut Errors,
    failing: &mut BTreeSet<MappingId>,
    document: &Document,
    verified: &HashMap<MappingId, Result<MappableValue>>,
    outcomes: &[(MappingId, Result<()>)],
) {
    failing.retain(|id| {
        let drives = verified.get(id).is_some_and(Result::is_ok);
        if !drives {
            errors.clear_status(&StatusKey::ControllerMapping(*id));
        }
        drives
    });
    for (id, outcome) in outcomes {
        let key = StatusKey::ControllerMapping(*id);
        match (outcome, document.controller_mapping(*id)) {
            (Ok(()), _) => {
                if failing.remove(id) {
                    errors.clear_status(&key);
                }
            }
            (Err(error), Some(mapping)) => {
                let context = format!(
                    "driving \"{}\" with {}",
                    mapping.target.label(document),
                    mapping.mapping.control
                );
                let location = (mapping.target.node()).map(|node| Location::Nodes(vec![node]));
                errors.set_status(key, error.clone().context(context), location);
                failing.insert(*id);
            }
            (Err(_), None) => {}
        }
    }
}

/// Sleeps `after`, then ends: its end runs a frame (`Wake::TaskEnded`), the one learning the
/// control change being learned from what it sent.
#[derive(Debug)]
struct WakeWhenLearnDecides {
    after: Duration,
}

impl Task for WakeWhenLearnDecides {
    type Output = ();

    fn name(&self) -> String {
        "Wait for the control being learned".into()
    }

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

    /// Wanted by the controllers while they learn.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// Learning a control is part of playing with one.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It ends the learning of a control that sent a single message: cancelled, the control is learned at its next message".into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        task.sleep(self.after).await;
        Ok(())
    }
}
