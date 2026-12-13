//! Every entry a UiNode can be placed from, wherever it comes from - the
//! library, the project, the scene's own Inputs, Outputs and Values - as
//! one list. A library entry is offered at its current version only:
//! placing it reuses the project's copy of that version, and a copy of an
//! older one only serves the UiNodes already placing it.

mod fitting;

pub use fitting::{FittingScene, implementations};

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, NodeId, Placements, SceneId};
use coollab_formats::{
    AuthoredSceneKind, EntryToPlace, PlacementTarget, UiNodeKind, intrinsic_ui_node_entries,
};
use coollab_scenes::{EntryLocation, EntrySpot, SceneLibrary, intrinsic_ui_node_spot, pack_spot};
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use scene_format::EntryMetadata;
use slots::{Arriving, Dimension, Interface, SlotId};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, user_error};

/// The metadata of an entry no file describes: a scene's own Inputs,
/// Outputs and Values.
static NO_METADATA: EntryMetadata = EntryMetadata {
    categories: BTreeSet::new(),
    keywords: BTreeSet::new(),
    description: None,
};

/// An entry as the menus offer it, borrowed from the library or the
/// document it comes from.
pub struct PlaceableEntry<'a> {
    pub placing: Placing,
    pub name: &'a str,
    /// Its pins, when they load.
    pub interface: Option<Arc<Interface>>,
    /// The dimension its UiNode's placement binds its pins following the dimension to
    /// (`EntryToPlace::placed_in_dimension`).
    pub placed_in_dimension: Option<Dimension>,
    pub metadata: &'a EntryMetadata,
    /// Where the menus list it.
    pub spots: Cow<'a, [EntrySpot]>,
    /// Why the scene it is offered for can't hold it, if it can't.
    pub placeable_here: Result<()>,
    /// Why its library file no longer loads: it places the last version that did.
    pub newer_file_error: Option<&'a Error>,
}

impl PlaceableEntry<'_> {
    /// Whether the project holds it as its own: a scene the user made or a
    /// file they brought in, never a library copy.
    pub fn belongs_to_project(&self) -> bool {
        matches!(
            self.placing,
            Placing::Scene(SceneToRun::Scene(_)) | Placing::Pack(_)
        )
    }

    /// Whether it may be placed - wired to `wire`, when there is one - and
    /// the pins of it that would be wired ([`fit`]); why not otherwise, its
    /// scene refusing it first.
    pub fn fit(&self, document: &Document, wire: Option<WireToFit>) -> Result<Fits> {
        self.placeable_here.clone()?;
        // TODO(Editor): an entry whose pins do not load here fits when no wire is dragged, so the
        // menu offers an entry that fails only once placed. `interface: None` folds a load
        // failure, its error dropped, with pins still loading: carrying the failure would let
        // this refuse it with its error.
        let Some(wire) = wire else {
            return Ok(Fits::default());
        };
        let interface = self
            .interface
            .as_deref()
            .with_context(|| format!("the pins of {} do not load", self.name))?;
        fit(document, interface, self.placed_in_dimension, wire)
    }
}

/// Where a new UiNode goes, and the wire it is wired to.
#[derive(
    Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PlaceAt {
    /// Unwired, in `scene`.
    Free {
        scene: SceneId,
        /// Graph space.
        #[schemars(with = "crate::command::schema::Xy")]
        top_left: Pos2,
    },
    /// On the loose end of `dangling`, wired to it.
    CompletingWire {
        dangling: DanglingWire,
        /// Graph space.
        #[schemars(with = "crate::command::schema::Xy")]
        top_left: Pos2,
    },
    /// In the middle of `wire`, the UiNodes on either side sliding apart.
    IntoWire {
        #[schemars(with = "crate::command::schema::Wire")]
        wire: Wire<NodeId>,
        /// Graph space: the `+` clicked on the wire.
        #[schemars(with = "crate::command::schema::Xy")]
        center: Pos2,
    },
}

impl PlaceAt {
    /// At `at`, wired to `wire` when there is one, else free in `scene`.
    pub fn new(scene: SceneId, at: Pos2, wire: Option<WireToFit>) -> Self {
        match wire {
            None => PlaceAt::Free {
                scene,
                top_left: at,
            },
            Some(WireToFit::Dangling(dangling)) => PlaceAt::CompletingWire {
                dangling,
                top_left: at,
            },
            Some(WireToFit::Between(wire)) => PlaceAt::IntoWire { wire, center: at },
        }
    }

    /// The wire the UiNode is wired to; `None` placed free.
    pub fn wire(&self) -> Option<WireToFit> {
        match self {
            PlaceAt::Free { .. } => None,
            PlaceAt::CompletingWire { dangling, .. } => Some(WireToFit::Dangling(*dangling)),
            PlaceAt::IntoWire { wire, .. } => Some(WireToFit::Between(*wire)),
        }
    }

    /// The scene the UiNode goes in; `None` when what it names is gone.
    pub fn scene(&self, document: &Document) -> Option<SceneId> {
        match self {
            PlaceAt::Free { scene, .. } => document.contains_scene(*scene).then_some(*scene),
            PlaceAt::CompletingWire { dangling, .. } => document.scene_of(dangling.node()),
            PlaceAt::IntoWire { wire, .. } => document.scene_of(wire.to.node),
        }
    }
}

/// A wire an entry not placed yet is offered for.
#[derive(
    Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum WireToFit {
    /// Dropped in empty space: the entry lands on its loose end.
    Dangling(DanglingWire),
    /// The entry goes between its two ends, centred on the `+` clicked.
    Between(#[schemars(with = "crate::command::schema::Wire")] Wire<NodeId>),
}

/// A wire dropped in empty space, waiting for a UiNode to land on its loose end.
#[derive(
    Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum DanglingWire {
    /// Dragged from an output pin: it feeds one of the new UiNode's main
    /// inputs.
    FromOutput(#[schemars(with = "crate::command::schema::OutPin")] OutPin<NodeId>),
    /// Dragged from an input pin: the new UiNode's main output feeds it.
    ToInput(#[schemars(with = "crate::command::schema::InPin")] InPin<NodeId>),
}

impl DanglingWire {
    /// The UiNode it hangs from.
    pub fn node(&self) -> NodeId {
        match self {
            DanglingWire::FromOutput(pin) => pin.node,
            DanglingWire::ToInput(pin) => pin.node,
        }
    }
}

/// The pins of an entry a wire goes through ([`fit`]).
#[derive(Clone, Debug, Default)]
pub struct Fits {
    /// The main inputs accepting the dragged output, in order: a
    /// transition's From and To both.
    pub inputs: Vec<SlotId>,
    /// How it takes the dragged output.
    pub taken: Taken,
    /// The main output plugging into the dragged input.
    pub output: Option<SlotId>,
}

/// How an entry takes a dragged output, which a search ranks the entries fitting it by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Taken {
    /// Into its main inputs: its archetype's, else its first. Also for no dragged output.
    #[default]
    IntoItsMainInput,
    /// Into a later input of an entry of no archetype, the earlier ones refusing it: a colour
    /// into the generic Mix's `t`, read as its lightness, never what dragging a colour looks for.
    IntoALaterInput,
}

impl Fits {
    /// The input to wire: `chosen` when it accepts the wire, else the first.
    pub fn input(&self, chosen: Option<&SlotId>) -> Result<SlotId> {
        match chosen {
            Some(chosen) => (self.inputs.contains(chosen))
                .then(|| chosen.clone())
                .ok_or_else(|| user_error!("its input '{chosen}' does not accept the wire")),
            None => (self.inputs.first().cloned())
                .internal_context("an entry fitting a wire into none of its inputs"),
        }
    }

    pub fn output(&self) -> Result<SlotId> {
        (self.output.clone()).internal_context("an entry fitting a wire out of none of its outputs")
    }
}

/// Which pins of a UiNode of `interface`, not placed yet, `wire` goes
/// through: what plugs, or what is not known yet
/// ([`crate::document::WirePlug::verify_plugs_or_unknown`]) - a dragged output into its main inputs
/// (each of an archetype's, the first accepting it with none), one of its main outputs
/// into a dragged input, both when inserted into a wire. Why not otherwise. Its placement binds
/// its pins following the dimension to `placed_in`, when given.
pub fn fit(
    document: &Document,
    interface: &Interface,
    placed_in: Option<Dimension>,
    wire: WireToFit,
) -> Result<Fits> {
    match wire {
        WireToFit::Dangling(DanglingWire::FromOutput(from)) => {
            let (inputs, taken) = inputs_accepting(document, interface, placed_in, from)?;
            Ok(Fits {
                inputs,
                taken,
                output: None,
            })
        }
        WireToFit::Dangling(DanglingWire::ToInput(to)) => Ok(Fits {
            inputs: Vec::new(),
            taken: Taken::IntoItsMainInput,
            output: Some(output_plugging(document, interface, placed_in, None, to)?),
        }),
        WireToFit::Between(wire) => {
            let (inputs, taken) = inputs_accepting(document, interface, placed_in, wire.from)?;
            let fed = inputs.first().map(|input| (input, wire.from));
            let output = output_plugging(document, interface, placed_in, fed, wire.to)?;
            Ok(Fits {
                inputs,
                taken,
                output: Some(output),
            })
        }
    }
}

/// The main inputs of `interface` accepting `from`: every one of an
/// archetype's, the first accepting it with none, and how that takes it; why none does
/// otherwise.
fn inputs_accepting(
    document: &Document,
    interface: &Interface,
    placed_in: Option<Dimension>,
    from: OutPin<NodeId>,
) -> Result<(Vec<SlotId>, Taken)> {
    let mut first_refusal = None;
    let mut accepting = Vec::new();
    let mut taken = Taken::IntoItsMainInput;
    for (position, input) in interface.main_inputs().into_iter().enumerate() {
        match (document.plug_output_into_entry(from, interface, placed_in, input))
            .verify_plugs_or_unknown()
        {
            Ok(()) => {
                accepting.push(input.contract.id.clone());
                if interface.archetype().is_none() {
                    if position > 0 {
                        taken = Taken::IntoALaterInput;
                    }
                    break;
                }
            }
            Err(error) => {
                first_refusal.get_or_insert(error);
            }
        }
    }
    if accepting.is_empty() {
        Err(first_refusal
            .unwrap_or_else(|| user_error!("it takes no wire").fix("place it on its own")))
    } else {
        Ok((accepting, taken))
    }
}

/// The first main output of `interface` plugging into `to`, at its type once
/// placed with `fed` - its input fed by an output, when it is - why none does
/// otherwise.
fn output_plugging(
    document: &Document,
    interface: &Interface,
    placed_in: Option<Dimension>,
    fed: Option<(&SlotId, OutPin<NodeId>)>,
    to: InPin<NodeId>,
) -> Result<SlotId> {
    let fed = fed.and_then(|(input, from)| Some((input, document.output_arriving(from)?)));
    let placement = interface.placement(placed_in, |slot| match fed.as_ref() {
        Some((input, arriving)) if *input == slot => Some(arriving.clone()),
        _ => {
            let contract = &interface.input(slot.as_str())?.contract;
            (contract.is_generic()).then(|| Arriving::encoding_unknown(contract.slot_type()))
        }
    })?;
    let mut first_refusal = None;
    for output in interface.main_outputs() {
        let position = (interface.outputs.iter())
            .position(|declared| declared.contract.id == output.contract.id);
        let Some(slot_type) = position.map(|position| &placement.output_types[position]) else {
            continue;
        };
        match (document.plug_entry_output_into(slot_type, &output.contract, to))
            .verify_plugs_or_unknown()
        {
            Ok(()) => return Ok(output.contract.id.clone()),
            Err(error) => {
                first_refusal.get_or_insert(error);
            }
        }
    }
    Err(first_refusal.unwrap_or_else(|| user_error!("it gives nothing that wire takes")))
}

/// Every entry a UiNode of the authored scene `into` could be placed from,
/// sorted by name: the library's, the project's own, and the scene's own
/// Inputs, Outputs and Values - each saying whether `into` may hold it.
pub fn entries<'a>(
    document: &'a Document,
    library: &'a SceneLibrary,
    into: SceneId,
) -> Vec<PlaceableEntry<'a>> {
    let target = document.placement_target(into);
    // A module is imported, never placed.
    let mut entries: Vec<PlaceableEntry> = (library.listed_entries())
        .filter(|entry| entry.source().scene().is_some())
        .map(|entry| {
            let placed = (entry.to_place()).and_then(|to_place| Ok((to_place, target.clone()?)));
            PlaceableEntry {
                placing: Placing::from(entry.id().clone()),
                name: entry.display_name(),
                interface: (placed.as_ref().ok()).and_then(|(to_place, target)| {
                    to_place.interface_in(*target).ok()?.ready().cloned()
                }),
                placed_in_dimension: (placed.as_ref().ok()).and_then(|(to_place, target)| {
                    to_place.placed_in_dimension(*target).ok().flatten()
                }),
                metadata: entry.metadata(),
                spots: Cow::Borrowed(entry.spots()),
                placeable_here: placed
                    .and_then(|(to_place, target)| library_entry_placeable(&to_place, target)),
                newer_file_error: library.load_error(entry.location()),
            }
        })
        .collect();
    entries.extend(project_entries(document, into, &target));
    entries.extend(
        (intrinsic_ui_node_entries().iter())
            .filter(|entry| entry.listed)
            .map(|entry| PlaceableEntry {
                placing: Placing::Intrinsic(entry.id.clone()),
                name: &entry.name,
                interface: (entry.kind.own_interface())
                    .and_then(|interface| interface.ok())
                    .map(Arc::new),
                placed_in_dimension: None,
                metadata: &NO_METADATA,
                spots: Cow::Owned(intrinsic_ui_node_spot(&entry.kind).into_iter().collect()),
                placeable_here: document.verify_may_hold(into, &entry.kind),
                newer_file_error: None,
            }),
    );
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    entries
}

/// Why a UiNode placing `scene` can't be placed into the authored scene `into`, if it can't: what
/// [`entries`] says of it ([`PlaceableEntry::placeable_here`]).
pub fn verify_placeable(
    document: &Document,
    library: &SceneLibrary,
    into: SceneId,
    scene: &SceneToRun,
) -> Result<()> {
    let target = document.placement_target(into)?;
    match scene {
        SceneToRun::Library(id) => {
            let entry =
                (library.find(id)).with_context(|| format!("the library holds no entry '{id}'"))?;
            library_entry_placeable(&entry.to_place()?, target)
        }
        SceneToRun::Scene(id) => {
            let to_place = document.entry_to_place(*id)?;
            let placements = document.placements();
            project_scene_placeable(document, (*id, &to_place), (into, target), &placements)
        }
    }
}

/// Why the library entry `to_place` can't be placed at `target`, if it can't.
fn library_entry_placeable(to_place: &EntryToPlace, target: PlacementTarget) -> Result<()> {
    to_place.is_placed_as_rule_in(target.kind).map(|_| ())
}

/// Why the project's entry `id`, `to_place`, can't be placed into `into` at `target`, if it
/// can't, a cycle of placements found in `placements`.
fn project_scene_placeable(
    document: &Document,
    (id, to_place): (SceneId, &EntryToPlace),
    (into, target): (SceneId, PlacementTarget),
    placements: &Placements,
) -> Result<()> {
    let kind = to_place.ui_node_placing(id, target.kind)?;
    document.verify_may_place(into, &kind, placements)
}

/// The project's own entries: the scenes the user made and what they brought
/// in, never a copy of a library entry, which the library's entry stands for.
fn project_entries<'a>(
    document: &'a Document,
    into: SceneId,
    target: &Result<PlacementTarget>,
) -> Vec<PlaceableEntry<'a>> {
    let placements = document.placements();
    let authored = document.authored_scenes().map(|(id, scene, _)| (id, scene));
    let brought_in =
        (document.copies_and_tables()).filter(|(_, scene)| scene.is_listed_in_project());
    let mut entries = Vec::new();
    for (id, scene) in authored.chain(brought_in) {
        let verify_placeable_here =
            |kind: UiNodeKind| document.verify_may_place(into, &kind, &placements);
        let placed =
            (document.entry_to_place(id)).and_then(|to_place| Ok((to_place, target.clone()?)));
        entries.push(PlaceableEntry {
            placing: Placing::Scene(SceneToRun::Scene(id)),
            name: scene.name(),
            interface: (placed.as_ref().ok()).and_then(|(to_place, target)| {
                to_place.interface_in(*target).ok()?.ready().cloned()
            }),
            placed_in_dimension: (placed.as_ref().ok()).and_then(|(to_place, target)| {
                to_place.placed_in_dimension(*target).ok().flatten()
            }),
            metadata: scene.metadata(),
            spots: (document.entries().spots.get(&id))
                .map_or(Cow::Owned(Vec::new()), |spots| Cow::Borrowed(spots)),
            placeable_here: placed.and_then(|(to_place, target)| {
                project_scene_placeable(document, (id, &to_place), (into, target), &placements)
            }),
            newer_file_error: None,
        });
        // A particle scene runs as a scene of its own, or joins a particle
        // scene's system as a pack: one entry each, in their own places.
        if scene.authored_kind() == Some(AuthoredSceneKind::Particles) {
            entries.push(PlaceableEntry {
                placing: Placing::Pack(id),
                name: scene.name(),
                interface: document.pack_pins(id).cloned(),
                placed_in_dimension: None,
                metadata: scene.metadata(),
                spots: Cow::Owned(vec![pack_spot()]),
                placeable_here: verify_placeable_here(UiNodeKind::pack(id)),
                newer_file_error: None,
            });
        }
    }
    entries
}

/// The file the entry `placing` places was read from: a library file, or the
/// user's file a project's copy came from; `None` for one read from no file.
pub fn file_of(document: &Document, library: &SceneLibrary, placing: &Placing) -> Option<PathBuf> {
    match placing {
        Placing::Scene(SceneToRun::Library(id)) => {
            let entry = library.find(id)?;
            let EntryLocation::File { package, path } = entry.location() else {
                return None;
            };
            Some(library.root(*package)?.join(path))
        }
        Placing::Scene(SceneToRun::Scene(id)) | Placing::Pack(id) => {
            Some(document.scene(*id)?.origin()?.file()?.to_owned())
        }
        Placing::Intrinsic(_) => None,
    }
}
