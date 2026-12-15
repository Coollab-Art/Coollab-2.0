//! Where the nodes menu lists an entry: worked out from its pins, its
//! metadata and, for a particle rule, what its reflection says it does -
//! never from where its file sits. Pure, so it runs once as an entry is
//! read, never per frame.

use compiler::particles::{Field, RuleDeclaration};
use coollab_formats::{StoredKind, UiNodeKind};
use scene_format::{EntryMetadata, Placed};
use slots::{
    Archetype, ArchetypePart, ElementRole, Form, GenericBound, Genericity, InputSlotContract,
    Interface, OutputSlotContract, SimulationRole, SlotType, ValueType,
};

/// What an entry works on: the menu's tabs on the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, strum::EnumIter)]
pub enum MainTab {
    Images,
    /// Shapes in 2D: functions of a `Position2D` to a SignedDistance, and what works on them.
    Shapes2D,
    /// Curves in 2D: functions of a `Percentage` to a `Position2D`, and what works on them.
    Curves2D,
    /// Shapes in 3D: functions of a `Position3D` to a SignedDistance, and what works on them.
    Shapes3D,
    Text,
    Math,
    Events,
    Tables,
    Particles,
    InputsAndOutputs,
}

/// What an entry is, inside a main tab laid out by archetype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, strum::EnumIter)]
pub enum SecondaryTab {
    Generators,
    Modifiers,
    Renderers,
    Transitions,
    Blends,
    Analyzers,
    Other,
}

/// A box of a particle scene's entries, by what they do to the particles.
/// Its order is the menu's: as declared, the custom attributes'
/// alphabetically.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParticleBox {
    /// What creates particles, initialising what it creates included.
    Spawn,
    Motion,
    Renderers,
    Color,
    Size,
    Rotation,
    Lifetime,
    /// The rules writing the custom attribute of this name.
    Custom(String),
    PartialSystems,
}

/// The categories the shipped entries are filed under, in the order the menu shows their boxes. A
/// category outside it, a user's or an imported ISF's, comes after them, alphabetically
/// (`338-Shipped Library.md`).
pub const MENU_CATEGORIES: [&str; 8] = [
    "Patterns",
    "Noise",
    "Gradients",
    "Color",
    "Transform",
    "Blur",
    "Stylize",
    "Feedback",
];

/// A group of entries inside a tab, in the menu's order: the categories, then `Other`, then the
/// particles' boxes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupBox {
    /// One of the categories its metadata names.
    Category(Category),
    /// For an entry naming no category.
    Other,
    Particles(ParticleBox),
}

/// A category an entry is filed under, ordered as [`MENU_CATEGORIES`] orders them, any other
/// after them, alphabetically.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Category(String);

/// One place an entry is listed at; an entry may be listed at several.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntrySpot {
    pub main_tab: MainTab,
    pub secondary_tab: Option<SecondaryTab>,
    /// Where in its tab's layout.
    pub place: SpotPlace,
}

/// Where an entry sits in its tab, whose layout decides which.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpotPlace {
    /// In a tab of one flat grid.
    Flat,
    GroupBox(GroupBox),
    /// A cell of the Inputs & Outputs grid: a row per what the UiNode is, a
    /// column per the type of its one pin.
    Cell {
        row: IntrinsicRow,
        column: TypeColumn,
    },
}

/// A row of the Inputs & Outputs grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, strum::EnumIter)]
pub enum IntrinsicRow {
    Inputs,
    /// Time, Date, Render Size: what a scene inherits from the one placing
    /// it.
    InheritedInputs,
    Outputs,
    Values,
}

/// A column of the Inputs & Outputs grid: a type, the columns grouped by the
/// main tab of their type.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TypeColumn {
    pub main_tab: MainTab,
    pub type_name: String,
}

impl MainTab {
    /// The main tab a value of `slot_type` belongs in: any function of a `Position3D` in 3D Shapes,
    /// images being 2D; a single distance in 2D Shapes; a curve, a function of a `Percentage` to a
    /// `Position2D`, in 2D Curves; an image - any function of a 2D position -
    /// or a single colour beside the images; a Table; a value by its ValueType.
    pub fn of(slot_type: &SlotType) -> MainTab {
        let leaf = match slot_type {
            SlotType::Bundle { .. } => return MainTab::Tables,
            SlotType::Leaf(leaf) => leaf,
        };
        if leaf.form().is_function_of_a_position_3d() {
            return MainTab::Shapes3D;
        }
        if *leaf.value_type() == ValueType::SignedDistance {
            return MainTab::Shapes2D;
        }
        if leaf.form().is_function_of(ValueType::Percentage)
            && *leaf.value_type() == ValueType::Position2D
        {
            return MainTab::Curves2D;
        }
        if leaf.is_function_of_a_position_2d() {
            return MainTab::Images;
        }
        match leaf.value_type() {
            // Returned above.
            ValueType::SignedDistance => MainTab::Shapes2D,
            ValueType::Color | ValueType::Radiance => MainTab::Images,
            ValueType::Text | ValueType::RichText | ValueType::Path | ValueType::Enum => {
                MainTab::Text
            }
            ValueType::Event => MainTab::Events,
            ValueType::Bool
            | ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Angle
            | ValueType::Length
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Frequency
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => MainTab::Math,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MainTab::Images => "Images",
            MainTab::Shapes2D => "2D Shapes",
            MainTab::Curves2D => "2D Curves",
            MainTab::Shapes3D => "3D Shapes",
            MainTab::Text => "Text",
            MainTab::Math => "Math",
            MainTab::Events => "Events",
            MainTab::Tables => "Tables",
            MainTab::Particles => "Particles",
            MainTab::InputsAndOutputs => "Inputs & Outputs",
        }
    }

    /// Whether it is laid out by archetype first ([`SecondaryTab`]), then by group box.
    pub fn has_secondary_tabs(self) -> bool {
        match self {
            MainTab::Images | MainTab::Shapes2D | MainTab::Curves2D | MainTab::Shapes3D => true,
            MainTab::Text
            | MainTab::Math
            | MainTab::Events
            | MainTab::Tables
            | MainTab::Particles
            | MainTab::InputsAndOutputs => false,
        }
    }
}

impl SecondaryTab {
    pub fn label(self) -> &'static str {
        match self {
            SecondaryTab::Generators => "Generators",
            SecondaryTab::Modifiers => "Modifiers",
            SecondaryTab::Renderers => "Renderers",
            SecondaryTab::Transitions => "Transitions",
            SecondaryTab::Blends => "Blends",
            SecondaryTab::Analyzers => "Analyzers",
            SecondaryTab::Other => "Other",
        }
    }

    /// The one listing a scene of `interface`: its archetype's, a modifier's by what it does to
    /// its subject ([`Self::of_modifier`]); `Other` for none.
    fn of(interface: &Interface) -> Self {
        match interface.archetype() {
            Some(Archetype::Generator) => SecondaryTab::Generators,
            Some(Archetype::Modifier) => Self::of_modifier(interface),
            Some(Archetype::Transition) => SecondaryTab::Transitions,
            Some(Archetype::Blend) => SecondaryTab::Blends,
            Some(Archetype::Sink) | None => SecondaryTab::Other,
        }
    }

    /// The one listing a modifier of `interface`, told by whether its subject and its result are
    /// images - functions of a position the Images tab lists, a single value lifted into one: a
    /// non-image into an image renders it (a Color Plot's colours along a number), an image into
    /// a non-image (a Table, a single colour) analyzes it, anything else - the same type in and
    /// out, a generic subject - modifies it (`358-Renderer and Analyzer Folded into Modifier.md`).
    fn of_modifier(interface: &Interface) -> Self {
        let subject = interface.input_playing(ArchetypePart::ModifierInput);
        let result = interface.output_playing(ArchetypePart::ModifierOutput);
        let (Some(subject), Some(result)) = (subject, result) else {
            return SecondaryTab::Modifiers;
        };
        if matches!(subject.contract.generic, Some(Genericity::Parameter(_))) {
            return SecondaryTab::Modifiers;
        }
        let (subject_type, result_type) =
            (subject.contract.slot_type(), result.contract.slot_type());
        // A single value is lifted onto the image wired into it, and its result with it.
        let lifted = subject_type.single_value_type().is_some();
        let is_image = |slot_type: &SlotType| {
            let slot_type = once_lifted(slot_type, lifted);
            slot_type
                .as_leaf()
                .is_some_and(|leaf| leaf.form().is_function_of_a_point())
                && MainTab::of(&slot_type) == MainTab::Images
        };
        match (is_image(&subject_type), is_image(&result_type)) {
            (false, true) => SecondaryTab::Renderers,
            (true, false) => SecondaryTab::Analyzers,
            (true, true) | (false, false) => SecondaryTab::Modifiers,
        }
    }
}

/// `slot_type`, a single value of it a function of a 2D position where `lifted`: what an image
/// lifted into a modifier's subject makes of it.
fn once_lifted(slot_type: &SlotType, lifted: bool) -> SlotType {
    match slot_type {
        SlotType::Leaf(leaf) if lifted && *leaf.form() == Form::Value => {
            SlotType::Leaf(leaf.clone().in_form(Form::FUNCTION_OF_A_POSITION_2D))
        }
        _ => slot_type.clone(),
    }
}

impl ParticleBox {
    pub fn label(&self) -> &str {
        match self {
            ParticleBox::Spawn => "Spawn",
            ParticleBox::Motion => "Motion",
            ParticleBox::Renderers => "Renderers",
            ParticleBox::Color => "Color",
            ParticleBox::Size => "Size",
            ParticleBox::Rotation => "Rotation",
            ParticleBox::Lifetime => "Lifetime",
            ParticleBox::Custom(name) => name,
            ParticleBox::PartialSystems => "Partial systems",
        }
    }
}

impl GroupBox {
    pub fn label(&self) -> &str {
        match self {
            GroupBox::Category(category) => category.name(),
            GroupBox::Other => "Other",
            GroupBox::Particles(particle_box) => particle_box.label(),
        }
    }
}

impl Category {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn name(&self) -> &str {
        &self.0
    }

    /// Whether it is one of [`MENU_CATEGORIES`].
    pub fn is_the_menu_s(&self) -> bool {
        self.rank_in_the_menu().is_some()
    }

    fn rank_in_the_menu(&self) -> Option<usize> {
        MENU_CATEGORIES.iter().position(|name| *name == self.0)
    }
}

impl Ord for Category {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        fn key(category: &Category) -> (usize, &str) {
            let rank = category.rank_in_the_menu();
            (rank.unwrap_or(MENU_CATEGORIES.len()), &category.0)
        }
        key(self).cmp(&key(other))
    }
}

impl PartialOrd for Category {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl IntrinsicRow {
    pub fn label(self) -> &'static str {
        match self {
            IntrinsicRow::Inputs => "Inputs",
            IntrinsicRow::InheritedInputs => "Inherited inputs",
            IntrinsicRow::Outputs => "Outputs",
            IntrinsicRow::Values => "Values",
        }
    }
}

impl SpotPlace {
    /// What a path through the menu names it by: "Glow", "Inputs > Number";
    /// `None` in a flat grid.
    pub fn label(&self) -> Option<String> {
        match self {
            SpotPlace::Flat => None,
            SpotPlace::GroupBox(group_box) => Some(group_box.label().to_owned()),
            SpotPlace::Cell { row, column } => {
                Some(format!("{} > {}", row.label(), column.type_name))
            }
        }
    }
}

/// Every place the menu lists an entry at: a scene by its pins and its metadata - a particle
/// scene placed as a scene among the Image Generators - and a rule (`rule`) also by what it does
/// in a particle scene.
pub fn entry_spots(
    rule: Option<&RuleDeclaration>,
    interface: &Interface,
    metadata: &EntryMetadata,
) -> Vec<EntrySpot> {
    let mut spots = scene_spots(interface, metadata);
    if let Some(rule) = rule {
        spots.extend(rule_spots(rule));
        spots.sort();
        spots.dedup();
    }
    spots
}

/// Where the menu lists a particle scene placed as a pack: with the partial
/// systems.
pub fn pack_spot() -> EntrySpot {
    EntrySpot {
        main_tab: MainTab::Particles,
        secondary_tab: None,
        place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::PartialSystems)),
    }
}

/// Every place the menu lists a particle rule at: the boxes of what it does.
pub fn rule_spots(rule: &RuleDeclaration) -> Vec<EntrySpot> {
    let boxes = particle_boxes(rule);
    // A rule touching nothing a box is for still shows in its tab.
    if boxes.is_empty() {
        return vec![EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            place: SpotPlace::Flat,
        }];
    }
    (boxes.into_iter())
        .map(|particle_box| EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            place: SpotPlace::GroupBox(GroupBox::Particles(particle_box)),
        })
        .collect()
}

/// Every place the menu lists a scene at: by its main pin and its archetype, a renderer also with
/// the renderers of the image it draws to, when it draws to one, and a renderer of a Table with
/// the particles' renderers.
pub fn scene_spots(interface: &Interface, metadata: &EntryMetadata) -> Vec<EntrySpot> {
    let archetype = interface.archetype();
    // TODO(Library): a scene with no main pin type has no spot, so browsing never lists it, and
    // only a search finds it, with nothing saying why.
    let Some(main_pin) = MainPin::of(interface, archetype) else {
        return Vec::new();
    };
    // A math operation is listed with the math whatever it is wired to, though it lifts onto
    // images as any effect on numbers does.
    let mut main_tabs: Vec<MainTab> = if main_pin.has_arithmetic_bound() {
        vec![MainTab::Math]
    } else {
        // A main pin following the dimension is listed where each of its dimension's types is.
        // TODO(Library): following the dimension does not mean its code compiles in both: Scale's
        // Size2D lists it in 3D Shapes, where placing it fails. Record the dimensions a scene was
        // verified in, and list it only there.
        // TODO(Library): a generator following the dimension, placed from 3D Shapes, is placed in
        // the dimension of the graph, not in 3D.
        (main_pin.types_by_dimension().iter())
            .flat_map(|main_type| main_tabs_of(main_type, archetype))
            .collect()
    };
    main_tabs.sort();
    main_tabs.dedup();
    let secondary_tab = SecondaryTab::of(interface);
    let mut spots: Vec<EntrySpot> = (main_tabs.iter())
        .flat_map(|main_tab| scene_spots_in_tab(*main_tab, secondary_tab, metadata))
        .collect();
    if secondary_tab == SecondaryTab::Renderers {
        // A renderer to a single value - Soft Shape's opacity - draws no image of its own.
        if let Some(output) = (interface.output_playing(ArchetypePart::ModifierOutput))
            .map(|output| output.contract.slot_type())
            && output.single_value_type().is_none()
        {
            spots.extend(scene_spots_in_tab(
                MainTab::of(&output),
                secondary_tab,
                metadata,
            ));
        }
        if main_tabs.contains(&MainTab::Tables) {
            spots.push(EntrySpot {
                main_tab: MainTab::Particles,
                secondary_tab: None,
                place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::Renderers)),
            });
        }
    }
    spots.sort();
    spots.dedup();
    spots
}

/// Where the menu lists a UiNode intrinsic to a scene, of `kind`: its
/// Inputs, inherited inputs, Outputs and Values with the Inputs & Outputs, a
/// particle scene's Tables of particles with the spawners, a Math Expression with the math;
/// `None` for one placing a scene or a rule.
pub fn intrinsic_ui_node_spot(kind: &StoredKind) -> Option<EntrySpot> {
    let row = match kind {
        StoredKind::Input(_) => IntrinsicRow::Inputs,
        StoredKind::InheritedInput(_) => IntrinsicRow::InheritedInputs,
        StoredKind::Output(_) => IntrinsicRow::Outputs,
        StoredKind::Value(_) => IntrinsicRow::Values,
        StoredKind::TableOfParticles(_) => {
            return Some(EntrySpot {
                main_tab: MainTab::Particles,
                secondary_tab: None,
                place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::Spawn)),
            });
        }
        StoredKind::Placement(Placed::Inline(_)) => {
            return Some(EntrySpot {
                main_tab: MainTab::Math,
                secondary_tab: None,
                place: SpotPlace::Flat,
            });
        }
        StoredKind::Placement(Placed::Scene(..) | Placed::Rule(_)) => return None,
    };
    let intrinsic: UiNodeKind = kind.intrinsic()?;
    let interface = intrinsic.own_interface()?.ok()?;
    // Its one pin: an Output's input, any other's output.
    let pin_type = (interface.outputs.first())
        .map(|output| output.contract.slot_type())
        .or_else(|| (interface.inputs.first()).map(|input| input.contract.slot_type()))?;
    Some(EntrySpot {
        main_tab: MainTab::InputsAndOutputs,
        secondary_tab: None,
        place: SpotPlace::Cell {
            row,
            column: TypeColumn {
                main_tab: MainTab::of(&pin_type),
                type_name: pin_type.to_string(),
            },
        },
    })
}

/// The main tabs listing a scene whose main pin is of `main_type`: its type's tab, except for an
/// effect, which is lifted onto functions of a position when they are wired into it. One on a
/// single scalar or colour is listed where a function of a 2D position to that value is (Images),
/// one on a single distance with the shapes of both dimensions, which it works on alike, and one on
/// a position where what is drawn at it is (`339-Shapes Tab and Type Colours.md`,
/// `362-2D and 3D Shapes Tabs.md`).
fn main_tabs_of(main_type: &SlotType, archetype: Option<Archetype>) -> Vec<MainTab> {
    let is_effect = archetype.is_some_and(Archetype::is_effect);
    match main_type.single_value_type() {
        Some(ValueType::SignedDistance) if is_effect => vec![MainTab::Shapes2D, MainTab::Shapes3D],
        // Images are 2D: a deformation of 3D space is listed with the 3D shapes only.
        Some(ValueType::Position3D) if is_effect => vec![MainTab::Shapes3D],
        Some(value_type) if is_effect && value_type.is_position() => {
            vec![MainTab::Images, MainTab::Shapes2D]
        }
        Some(value_type)
            if is_effect && (value_type.is_scalar_number() || value_type.is_color()) =>
        {
            vec![MainTab::of(&SlotType::function_of_a_position_2d(
                *value_type,
            ))]
        }
        _ => vec![MainTab::of(main_type)],
    }
}

/// The spots of a scene in `main_tab`, each tab laid out its own way.
fn scene_spots_in_tab(
    main_tab: MainTab,
    secondary_tab: SecondaryTab,
    metadata: &EntryMetadata,
) -> Vec<EntrySpot> {
    // One flat grid each; `MainTab::of` never names Particles nor Inputs & Outputs, whose entries
    // are rules, renderers and a scene's own UiNodes.
    if !main_tab.has_secondary_tabs() {
        return vec![EntrySpot {
            main_tab,
            secondary_tab: None,
            place: SpotPlace::Flat,
        }];
    }
    let group_boxes: Vec<GroupBox> = if metadata.categories.is_empty() {
        vec![GroupBox::Other]
    } else {
        (metadata.categories.iter())
            .map(|category| GroupBox::Category(Category::new(category.clone())))
            .collect()
    };
    (group_boxes.into_iter())
        .map(|group_box| EntrySpot {
            main_tab,
            secondary_tab: Some(secondary_tab),
            place: SpotPlace::GroupBox(group_box),
        })
        .collect()
}

/// The type of the pin a scene of `archetype` is chosen for ([`MainPin::of`]), as no placement
/// binds it.
pub(crate) fn main_pin_type(
    interface: &Interface,
    archetype: Option<Archetype>,
) -> Option<SlotType> {
    Some(match MainPin::of(interface, archetype)? {
        MainPin::Input(contract) => contract.slot_type(),
        MainPin::Output(contract) => contract.slot_type(),
    })
}

/// The pin a scene is chosen for.
enum MainPin<'a> {
    Input(&'a InputSlotContract),
    Output(&'a OutputSlotContract),
}

impl<'a> MainPin<'a> {
    /// The main pin of a scene of `archetype`: its main input, a generator's output; with no
    /// archetype, its first output, else its first input.
    fn of(interface: &'a Interface, archetype: Option<Archetype>) -> Option<Self> {
        let input =
            |part| (interface.input_playing(part)).map(|input| MainPin::Input(&input.contract));
        match archetype {
            Some(Archetype::Generator) => (interface
                .output_playing(ArchetypePart::GeneratorOutput))
            .map(|output| MainPin::Output(&output.contract)),
            Some(Archetype::Modifier) => input(ArchetypePart::ModifierInput),
            Some(Archetype::Sink) => input(ArchetypePart::SinkInput),
            Some(Archetype::Transition) => input(ArchetypePart::TransitionFrom),
            Some(Archetype::Blend) => input(ArchetypePart::BlendOver),
            None => (interface.outputs.first())
                .map(|output| MainPin::Output(&output.contract))
                .or_else(|| {
                    (interface.positional_inputs().next())
                        .map(|input| MainPin::Input(&input.contract))
                }),
        }
    }

    /// Whether it is generic over the numbers and vectors (`GenericBound::Arithmetic`).
    fn has_arithmetic_bound(&self) -> bool {
        let generic = match self {
            MainPin::Input(contract) => contract.parameter(),
            MainPin::Output(contract) => contract.generic.as_ref(),
        };
        generic.is_some_and(|generic| matches!(generic.bound, GenericBound::Arithmetic))
    }

    /// Its type in each dimension it follows, else its one type.
    fn types_by_dimension(&self) -> Vec<SlotType> {
        let leaves: Vec<SlotType> = match self {
            MainPin::Input(contract) => (contract.leaves())
                .map(|leaf| SlotType::Leaf(leaf.slot_type.clone()))
                .collect(),
            MainPin::Output(contract) => (contract.leaves())
                .map(|leaf| SlotType::Leaf(leaf.slot_type.clone()))
                .collect(),
        };
        if !leaves.is_empty() {
            return leaves;
        }
        // A Bundle, or what its inputs received.
        vec![match self {
            MainPin::Input(contract) => contract.slot_type(),
            MainPin::Output(contract) => contract.slot_type(),
        }]
    }
}

/// The boxes of what `rule` does: a spawner's only Spawn, as initialising
/// what it spawns is part of spawning; any other rule every box it touches.
fn particle_boxes(rule: &RuleDeclaration) -> Vec<ParticleBox> {
    let has_stage = |kind| rule.plays(kind);
    if has_stage(SimulationRole::EmitCount) || has_stage(SimulationRole::Spawn) {
        return vec![ParticleBox::Spawn];
    }
    let mut boxes: Vec<ParticleBox> = (rule.written_fields()).filter_map(box_of_field).collect();
    if has_stage(SimulationRole::Force) || has_stage(SimulationRole::Constraint) {
        boxes.push(ParticleBox::Motion);
    }
    if has_stage(SimulationRole::Kill) {
        boxes.push(ParticleBox::Lifetime);
    }
    boxes.sort();
    boxes.dedup();
    boxes
}

/// The box of a rule writing `field`; `None` for a field no box is for.
fn box_of_field(field: &Field) -> Option<ParticleBox> {
    match field {
        Field::Role(role) => box_of_role(*role),
        Field::SizePart(part) => box_of_role(part.driven_by()),
        Field::Force => Some(ParticleBox::Motion),
        Field::Custom(id) => Some(ParticleBox::Custom(id.to_string())),
        Field::Derived(_) => None,
    }
}

/// The box of a rule writing the role `role`.
fn box_of_role(role: ElementRole) -> Option<ParticleBox> {
    match role {
        ElementRole::Position | ElementRole::Velocity => Some(ParticleBox::Motion),
        ElementRole::Color | ElementRole::Opacity => Some(ParticleBox::Color),
        ElementRole::Size => Some(ParticleBox::Size),
        ElementRole::Rotation => Some(ParticleBox::Rotation),
        ElementRole::Lifetime => Some(ParticleBox::Lifetime),
        ElementRole::Age | ElementRole::Id => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryLocation, LibraryEntry};
    use compiler::SharedModuleResolver;
    use coollab_formats::{BrickText, built_in_scenes, intrinsic_ui_node_entry};
    use slots::{
        AcceptedEncodings, Encoding, InputSlot, InputSlotContract, LeafType, OutputSlot,
        OutputSlotContract, Package, ProducedEncoding, Role, SlotId,
    };
    use std::path::Path;

    fn particle_boxes_of(text: &str) -> Vec<ParticleBox> {
        let rule = BrickText::new(text.to_owned())
            .reflect_rule(&SharedModuleResolver::none())
            .unwrap();
        (rule_spots(&rule.declaration).into_iter())
            .map(|spot| match spot.place {
                SpotPlace::GroupBox(GroupBox::Particles(particle_box)) => particle_box,
                other => panic!("a rule in {other:?}"),
            })
            .collect()
    }

    /// A Brick of the outputs `outputs`, computed by `wgsl`.
    fn rule_of(outputs: &str, wgsl: &str) -> String {
        format!("```json5\n{{outputs: {outputs}}}\n```\n\n```wgsl\n{wgsl}\n```\n")
    }

    fn built_in(id: &str) -> LibraryEntry {
        let scene = (built_in_scenes().iter())
            .find(|scene| scene.id == id)
            .unwrap();
        LibraryEntry::built_in(scene).unwrap()
    }

    #[test]
    fn an_isf_generator_is_listed_under_each_of_its_categories_or_other() {
        let isf = r#"/*{ "CATEGORIES": ["Blur", "Glow"], "INPUTS": [] }*/
void main() { gl_FragColor = vec4(1.0); }"#;
        let location = EntryLocation::File {
            package: Package::Coollab,
            path: "soft.fs".to_owned(),
        };
        let (entry, _) = LibraryEntry::read_isf_beside(Path::new("nodes"), &location, isf).unwrap();
        let in_images = |group_box: GroupBox| EntrySpot {
            main_tab: MainTab::Images,
            secondary_tab: Some(SecondaryTab::Generators),
            place: SpotPlace::GroupBox(group_box),
        };
        assert_eq!(
            entry.spots(),
            [
                in_images(GroupBox::Category(Category::new("Blur"))),
                in_images(GroupBox::Category(Category::new("Glow"))),
            ]
        );
        let without = scene_spots(entry.interface(), &EntryMetadata::default());
        assert_eq!(without, [in_images(GroupBox::Other)]);
    }

    /// Each rule lands in the boxes of what it does, a spawner in Spawn
    /// only, whatever it initialises.
    #[test]
    fn a_rule_is_listed_by_what_it_does() {
        let spawner = rule_of(
            r#"[{role: "emit_count"}, {role: "spawn", type: {returns: {members: [{role: "position"}, {role: "color", space: "linear_srgb", alpha: "Straight"}]}}}]"#,
            "fn emit_count() -> u32 { return 1u; }\n\
             struct Spawned { position: Vector, color: vec4<f32> }\n\
             fn spawn() -> Spawned { return Spawned(Vector(0.0), vec4(1.0)); }",
        );
        assert_eq!(particle_boxes_of(&spawner), [ParticleBox::Spawn]);
        let placed = rule_of(
            r#"[{role: "init", type: {returns: {role: "position"}}}]"#,
            "fn init() -> Vector { return Vector(0.0); }",
        );
        assert_eq!(particle_boxes_of(&placed), [ParticleBox::Motion]);
        let fading = rule_of(
            r#"[{role: "evolve", type: {parameters: [{role: "opacity"}], returns: {role: "opacity"}}}]"#,
            "fn evolve(opacity: f32) -> f32 { return opacity * 0.9; }",
        );
        assert_eq!(particle_boxes_of(&fading), [ParticleBox::Color]);
        let killing = rule_of(
            r#"[{role: "kill", type: {parameters: [{role: "position"}]}}]"#,
            "fn kill(position: Vector) -> bool { return length(position) > 1.0; }",
        );
        assert_eq!(particle_boxes_of(&killing), [ParticleBox::Lifetime]);
    }

    #[test]
    fn a_rule_writing_colour_size_and_an_attribute_of_its_own_is_in_each_box() {
        let rule = r#"
```json5
{
    attributes: [{id: "heat", type: "Number"}],
    outputs: [{role: "init", type: {returns: {members: [{role: "color", space: "linear_srgb", alpha: "Straight"}, {role: "base_size"}, {attribute: "heat"}]}}}],
}
```

```wgsl
struct Born { color: vec4<f32>, base_size: Vector, heat: f32 }
fn init() -> Born { return Born(vec4(1.0), Vector(0.1), 0.0); }
```
"#;
        assert_eq!(
            particle_boxes_of(rule),
            [
                ParticleBox::Color,
                ParticleBox::Size,
                ParticleBox::Custom("heat".to_owned())
            ]
        );
    }

    /// The custom attributes' boxes come alphabetically, between the
    /// boxes the code names.
    #[test]
    fn the_custom_attributes_boxes_are_alphabetical() {
        let mut boxes = vec![
            ParticleBox::PartialSystems,
            ParticleBox::Custom("b".to_owned()),
            ParticleBox::Custom("a".to_owned()),
            ParticleBox::Lifetime,
        ];
        boxes.sort();
        assert_eq!(
            boxes,
            [
                ParticleBox::Lifetime,
                ParticleBox::Custom("a".to_owned()),
                ParticleBox::Custom("b".to_owned()),
                ParticleBox::PartialSystems,
            ]
        );
    }

    /// Sprites draws a Table as an image: listed with the image renderers and
    /// the particles' renderers.
    #[test]
    fn sprites_is_listed_with_the_renderers() {
        let entry = built_in("particles.sprites");
        assert!(entry.spots().contains(&EntrySpot {
            main_tab: MainTab::Images,
            secondary_tab: Some(SecondaryTab::Renderers),
            place: SpotPlace::GroupBox(GroupBox::Other),
        }));
        assert!(entry.spots().contains(&EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            place: SpotPlace::GroupBox(GroupBox::Particles(ParticleBox::Renderers)),
        }));
    }

    /// The Inputs & Outputs grid's row is what the UiNode is, its column the
    /// type of its pin: a Number Input and a Number Value share a column.
    #[test]
    fn an_intrinsic_ui_node_is_a_cell_of_the_inputs_and_outputs_grid() {
        let cell = |id: &str| {
            let entry = intrinsic_ui_node_entry(id).unwrap();
            match intrinsic_ui_node_spot(&entry.kind).unwrap().place {
                SpotPlace::Cell { row, column } => (row, column),
                place => panic!("{id} in {place:?}"),
            }
        };
        let (input_row, input_column) = cell("input.number");
        let (value_row, value_column) = cell("value.number");
        assert_eq!(input_row, IntrinsicRow::Inputs);
        assert_eq!(value_row, IntrinsicRow::Values);
        assert_eq!(input_column, value_column);
        assert_eq!(cell("input.current_time").0, IntrinsicRow::InheritedInputs);
        assert_ne!(cell("output.image").1, input_column);
    }

    #[test]
    fn a_table_operation_is_in_the_flat_tables_tab() {
        assert_eq!(
            built_in("table.sort").spots(),
            [EntrySpot {
                main_tab: MainTab::Tables,
                secondary_tab: None,
                place: SpotPlace::Flat,
            }]
        );
    }

    /// The spots of the Brick declaring `declaration`, with `wgsl` as its code.
    fn brick_spots(declaration: &str, wgsl: &str) -> Vec<EntrySpot> {
        let text = format!("```json5\n{declaration}\n```\n\n```wgsl\n{wgsl}\n```\n");
        let location = EntryLocation::File {
            package: Package::Coollab,
            path: "Bricks/b.clbbrick".to_owned(),
        };
        let (entry, _) =
            LibraryEntry::of_brick(&location, &text, &SharedModuleResolver::none()).unwrap();
        entry.spots().to_vec()
    }

    fn spot_in_other_box(main_tab: MainTab, secondary_tab: SecondaryTab) -> EntrySpot {
        EntrySpot {
            main_tab,
            secondary_tab: Some(secondary_tab),
            place: SpotPlace::GroupBox(GroupBox::Other),
        }
    }

    #[test]
    fn a_greyscale_pattern_is_an_image_a_distance_a_shape() {
        let generator = |returns: &str| {
            brick_spots(
                &format!(
                    r#"{{outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: "{returns}"}}, role: "generator.output"}}]}}"#
                ),
                "fn main(p: vec2f) -> f32 { return p.x; }",
            )
        };
        assert_eq!(
            generator("Percentage"),
            [spot_in_other_box(MainTab::Images, SecondaryTab::Generators)]
        );
        let sphere = brick_spots(
            r#"{outputs: [{id: "main", type: {parameters: ["Position3D"], returns: "SignedDistance"}, role: "generator.output"}]}"#,
            "fn main(p: vec3f) -> f32 { return length(p) - 1.0; }",
        );
        assert_eq!(
            sphere,
            [spot_in_other_box(
                MainTab::Shapes3D,
                SecondaryTab::Generators
            )]
        );
        assert_eq!(
            generator("SignedDistance"),
            [spot_in_other_box(
                MainTab::Shapes2D,
                SecondaryTab::Generators
            )]
        );
    }

    /// A math operation, generic over the numbers and vectors, is listed with the math, never with
    /// the images its numbers lift onto.
    #[test]
    fn a_math_operation_is_listed_with_the_math() {
        let add = brick_spots(
            r#"{generics: {T: "Arithmetic"}, inputs: [{id: "a", type: "T", role: "blend.over"}, {id: "b", type: "T", role: "blend.under"}], outputs: [{id: "main", type: "T", role: "blend.output"}]}"#,
            "fn main() -> T { return a() + b(); }",
        );
        let tabs: Vec<MainTab> = add.iter().map(|spot| spot.main_tab).collect();
        assert_eq!(tabs, [MainTab::Math]);
    }

    /// A curve, a function of a `Percentage` to a `Position2D`, and what works on one are listed in
    /// 2D Curves; drawn into a shape, in 2D Shapes too.
    #[test]
    fn a_curve_is_listed_in_the_2d_curves() {
        const CURVE: &str = r#"{parameters: ["Percentage"], returns: "Position2D"}"#;
        let circle = brick_spots(
            &format!(r#"{{outputs: [{{id: "main", type: {CURVE}, role: "generator.output"}}]}}"#),
            "fn main(t: f32) -> vec2f { return vec2f(cos(t), sin(t)); }",
        );
        assert_eq!(
            circle,
            [spot_in_other_box(
                MainTab::Curves2D,
                SecondaryTab::Generators
            )]
        );
        let portion = brick_spots(
            &format!(
                r#"{{inputs: [{{id: "curve", type: {CURVE}, role: "modifier.input"}}], outputs: [{{id: "main", type: {CURVE}, role: "modifier.output"}}]}}"#
            ),
            "fn main(t: f32) -> vec2f { return curve(t * 0.5); }",
        );
        assert_eq!(
            portion,
            [spot_in_other_box(
                MainTab::Curves2D,
                SecondaryTab::Modifiers
            )]
        );
        let to_shape = brick_spots(
            &format!(
                r#"{{inputs: [{{id: "curve", type: {CURVE}, role: "modifier.input"}}], outputs: [{{id: "main", type: {{parameters: ["Position2D"], returns: "SignedDistance"}}, role: "modifier.output"}}]}}"#
            ),
            "fn main(p: vec2f) -> f32 { return length(p - curve(0.0)); }",
        );
        assert!(
            to_shape
                .iter()
                .any(|spot| spot.main_tab == MainTab::Curves2D),
            "{to_shape:?}"
        );
    }

    /// An effect on a single value works on the images of it it is lifted onto: a ramp of a
    /// number is an image modifier, one of a 2D position deforms images and 2D shapes alike, one of
    /// a 3D position 3D shapes, and one of a distance works on the shapes of both dimensions.
    #[test]
    fn a_modifier_of_a_single_value_is_listed_where_it_is_lifted_onto() {
        let modifier = |value_type: &str, wgsl_type: &str| {
            brick_spots(
                &format!(
                    r#"{{inputs: [{{id: "x", type: "{value_type}", role: "modifier.input"}}], outputs: [{{id: "main", type: "{value_type}", role: "modifier.output"}}]}}"#
                ),
                &format!("fn main() -> {wgsl_type} {{ return x(); }}"),
            )
        };
        assert_eq!(
            modifier("Number", "f32"),
            [spot_in_other_box(MainTab::Images, SecondaryTab::Modifiers)]
        );
        assert_eq!(
            modifier("Position2D", "vec2f"),
            [
                spot_in_other_box(MainTab::Images, SecondaryTab::Modifiers),
                spot_in_other_box(MainTab::Shapes2D, SecondaryTab::Modifiers),
            ]
        );
        assert_eq!(
            modifier("Position3D", "vec3f"),
            [spot_in_other_box(
                MainTab::Shapes3D,
                SecondaryTab::Modifiers
            )]
        );
        // Following the dimension, it deforms the 3D shapes too.
        assert_eq!(
            modifier("Position", "Position"),
            [
                spot_in_other_box(MainTab::Images, SecondaryTab::Modifiers),
                spot_in_other_box(MainTab::Shapes2D, SecondaryTab::Modifiers),
                spot_in_other_box(MainTab::Shapes3D, SecondaryTab::Modifiers),
            ]
        );
        assert_eq!(
            modifier("SignedDistance", "f32"),
            [
                spot_in_other_box(MainTab::Shapes2D, SecondaryTab::Modifiers),
                spot_in_other_box(MainTab::Shapes3D, SecondaryTab::Modifiers),
            ]
        );
        assert_eq!(
            modifier("Integer", "i32"),
            [EntrySpot {
                main_tab: MainTab::Math,
                secondary_tab: None,
                place: SpotPlace::Flat,
            }]
        );
    }

    /// Rendering a shape to its coverage draws no image of its own: listed with the shapes'
    /// renderers only, of both dimensions.
    #[test]
    fn a_renderer_of_a_shape_to_a_single_value_is_with_the_shapes_only() {
        let soft_shape = brick_spots(
            r#"{inputs: [{id: "shape", type: "SignedDistance", role: "modifier.input"}], outputs: [{id: "main", type: "Opacity", role: "modifier.output"}]}"#,
            "fn main() -> f32 { return step(shape(), 0.0); }",
        );
        assert_eq!(
            soft_shape,
            [
                spot_in_other_box(MainTab::Shapes2D, SecondaryTab::Renderers),
                spot_in_other_box(MainTab::Shapes3D, SecondaryTab::Renderers),
            ]
        );
    }

    /// A modifier of a `subject` into a `result`.
    fn modifier(subject: LeafType, result: LeafType) -> Interface {
        let encoding = AcceptedEncodings::only(Encoding::Number);
        let input = InputSlotContract::new(SlotId::new("subject").unwrap(), subject, encoding)
            .with_role(Role::Archetype(ArchetypePart::ModifierInput));
        let output = OutputSlotContract::new(
            SlotId::new("main").unwrap(),
            result,
            ProducedEncoding::AtRuntime,
        )
        .with_role(Role::Archetype(ArchetypePart::ModifierOutput));
        Interface {
            inputs: vec![InputSlot::new(input)],
            outputs: vec![OutputSlot::new(output)],
        }
    }

    /// A shape's distance into its coverage renders it, as a shape into a colour does, and a Table
    /// into an image; an image into a number analyzes it; a colour into a colour, a number into a
    /// colour (a ramp) modify.
    #[test]
    fn a_modifier_renders_or_analyzes_by_its_types() {
        let single = LeafType::single;
        let image = LeafType::function_of_a_position_2d;
        let tab = |subject, result| SecondaryTab::of(&modifier(subject, result));
        let renderers = SecondaryTab::Renderers;
        assert_eq!(
            tab(
                single(ValueType::SignedDistance),
                single(ValueType::Opacity)
            ),
            renderers
        );
        assert_eq!(
            tab(image(ValueType::SignedDistance), image(ValueType::Color)),
            renderers
        );
        assert_eq!(
            tab(image(ValueType::Color), single(ValueType::Number)),
            SecondaryTab::Analyzers
        );
        let modifiers = SecondaryTab::Modifiers;
        assert_eq!(
            tab(single(ValueType::Color), single(ValueType::Color)),
            modifiers
        );
        assert_eq!(
            tab(single(ValueType::Number), single(ValueType::Color)),
            modifiers
        );
        assert_eq!(
            tab(
                single(ValueType::SignedDistance),
                single(ValueType::SignedDistance)
            ),
            modifiers
        );
        let sprites = built_in("particles.sprites");
        assert!(
            (sprites.spots().iter()).any(|spot| spot.secondary_tab == Some(renderers)),
            "{:?}",
            sprites.spots()
        );
        // A single colour is no image: an image into one analyzes it.
        assert_eq!(
            tab(image(ValueType::Color), single(ValueType::Color)),
            SecondaryTab::Analyzers
        );
    }

    /// An image into a Table analyzes it; a function of a number drawn renders it, a curve listed
    /// with the numbers too, a ramp of colours only with the images; the events' generators and
    /// modifiers alike in the Events tab, which has no secondary tabs.
    #[test]
    fn the_built_in_modifiers_and_generators_land_in_their_tabs() {
        let tabs = |id: &str| -> Vec<(MainTab, Option<SecondaryTab>)> {
            let mut tabs: Vec<_> = (built_in(id).spots().iter())
                .map(|spot| (spot.main_tab, spot.secondary_tab))
                .collect();
            tabs.dedup();
            tabs
        };
        let renderers = Some(SecondaryTab::Renderers);
        assert_eq!(
            tabs("table.image_pixels"),
            [(MainTab::Images, Some(SecondaryTab::Analyzers))]
        );
        assert_eq!(
            tabs("view.plot"),
            [(MainTab::Images, renderers), (MainTab::Math, None)]
        );
        assert_eq!(tabs("view.color_plot"), [(MainTab::Images, renderers)]);
        for id in ["events.every", "events.flip_flop", "events.on_first_frame"] {
            assert_eq!(tabs(id), [(MainTab::Events, None)], "{id}");
        }
    }

    /// A modifier's tab follows its types: the shipped Soft Shape turns a distance into an
    /// opacity, a renderer; Invert Color a colour into a colour, a modifier.
    #[test]
    fn the_shipped_soft_shape_is_a_renderer_and_invert_color_a_modifier() {
        let secondary_tabs = |text: &str| -> Vec<Option<SecondaryTab>> {
            let location = EntryLocation::File {
                package: Package::Coollab,
                path: "Bricks/b.clbbrick".to_owned(),
            };
            let (entry, _) =
                LibraryEntry::of_brick(&location, text, &SharedModuleResolver::none()).unwrap();
            let mut tabs: Vec<_> = (entry.spots().iter())
                .map(|spot| spot.secondary_tab)
                .collect();
            tabs.dedup();
            tabs
        };
        let soft_shape =
            include_str!("../../../apps/editor/res/Library/Shapes/Soft Shape.clbbrick");
        let invert_color =
            include_str!("../../../apps/editor/res/Library/Images/Invert Color.clbbrick");
        assert_eq!(secondary_tabs(soft_shape), [Some(SecondaryTab::Renderers)]);
        assert_eq!(
            secondary_tabs(invert_color),
            [Some(SecondaryTab::Modifiers)]
        );
    }

    #[test]
    fn the_categories_come_in_the_menu_s_order_then_the_others_alphabetically() {
        let category = |name: &str| GroupBox::Category(Category::new(name));
        let mut boxes = vec![
            GroupBox::Other,
            category("Zebra"),
            category("Feedback"),
            category("Apples"),
            category("Patterns"),
            category("Color"),
        ];
        boxes.sort();
        assert_eq!(
            boxes,
            [
                category("Patterns"),
                category("Color"),
                category("Feedback"),
                category("Apples"),
                category("Zebra"),
                GroupBox::Other,
            ]
        );
    }

    #[test]
    fn images_and_single_colours_go_in_images_numbers_in_math() {
        let number = LeafType::single(ValueType::Number);
        assert_eq!(
            MainTab::of(&SlotType::Leaf(LeafType::function_of_a_position_2d(
                ValueType::Number
            ))),
            MainTab::Images
        );
        assert_eq!(
            MainTab::of(&SlotType::Leaf(LeafType::single(ValueType::Color))),
            MainTab::Images
        );
        assert_eq!(MainTab::of(&SlotType::Leaf(number)), MainTab::Math);
    }
}
