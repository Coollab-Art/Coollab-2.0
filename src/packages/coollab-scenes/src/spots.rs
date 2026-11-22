//! Where the nodes menu lists an entry: worked out from its pins, its
//! metadata and, for a particle rule, what its reflection says it does -
//! never from where its file sits. Pure, so it runs once as an entry is
//! read, never per frame.

use compiler::particles::{Field, ReflectedRule, StageKind};
use scene_format::EntryMetadata;
use slots::{
    Archetype, ArchetypePart, ElementRole, Interface, Role, Shape, SlotId, SlotType, TypeKind,
};

/// What an entry works on: the menu's tabs on the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, strum::EnumIter)]
pub enum MainTab {
    Images,
    Text,
    Math,
    Bool,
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

/// A group of entries inside a tab.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupBox {
    /// One of the categories its metadata names.
    Category(String),
    /// For an entry naming no category.
    Other,
    Particles(ParticleBox),
    Inputs,
    Outputs,
    Values,
}

/// One place an entry is listed at; an entry may be listed at several.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntrySpot {
    pub main_tab: MainTab,
    pub secondary_tab: Option<SecondaryTab>,
    /// `None` in a tab of one flat grid.
    pub group_box: Option<GroupBox>,
}

impl MainTab {
    pub fn label(self) -> &'static str {
        match self {
            MainTab::Images => "Images",
            MainTab::Text => "Text",
            MainTab::Math => "Math",
            MainTab::Bool => "Bool",
            MainTab::Tables => "Tables",
            MainTab::Particles => "Particles",
            MainTab::InputsAndOutputs => "Inputs & Outputs",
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

    /// The one listing a scene of `archetype`; `Other` for none.
    fn of(archetype: Option<Archetype>) -> Self {
        match archetype {
            Some(Archetype::Generator) => SecondaryTab::Generators,
            Some(Archetype::Modifier) => SecondaryTab::Modifiers,
            Some(Archetype::Renderer) => SecondaryTab::Renderers,
            Some(Archetype::Transition) => SecondaryTab::Transitions,
            Some(Archetype::Blend) => SecondaryTab::Blends,
            Some(Archetype::Analyzer) => SecondaryTab::Analyzers,
            Some(Archetype::Sink) | None => SecondaryTab::Other,
        }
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
            GroupBox::Category(name) => name,
            GroupBox::Other => "Other",
            GroupBox::Particles(particle_box) => particle_box.label(),
            GroupBox::Inputs => "Inputs",
            GroupBox::Outputs => "Outputs",
            GroupBox::Values => "Values",
        }
    }
}

/// The roles meaning how big a particle is.
// TODO(Particles) one `size` role whose type gives the shape, once the
// particle plan merges Radius, Size and Scale into it.
const SIZE_ROLES: [ElementRole; 3] = [ElementRole::Radius, ElementRole::Size, ElementRole::Scale];

/// The main tab a value of `slot_type` belongs in: an image, or a single
/// colour beside the images; a Table; a value by its kind.
pub fn main_tab_of(slot_type: &SlotType) -> MainTab {
    let simple = match slot_type {
        SlotType::Bundle { .. } => return MainTab::Tables,
        SlotType::Simple(simple) => simple,
    };
    let kind = simple.kind();
    if simple.shape() == Shape::Image || kind.is_color() {
        return MainTab::Images;
    }
    match kind {
        TypeKind::Text | TypeKind::RichText | TypeKind::Path | TypeKind::Enum => MainTab::Text,
        TypeKind::Bool | TypeKind::Event => MainTab::Bool,
        _ => MainTab::Math,
    }
}

/// Every place the menu lists an entry at: a particle rule (`rule`) by what
/// it does, a scene by its main pin and its archetype.
pub fn entry_spots(
    interface: &Interface,
    metadata: &EntryMetadata,
    rule: Option<&ReflectedRule>,
) -> Vec<EntrySpot> {
    if let Some(rule) = rule {
        return particle_boxes(rule)
            .into_iter()
            .map(|particle_box| EntrySpot {
                main_tab: MainTab::Particles,
                secondary_tab: None,
                group_box: Some(GroupBox::Particles(particle_box)),
            })
            .collect();
    }
    let archetype = interface.archetype();
    let Some(main_type) = main_pin_type(interface, archetype) else {
        return Vec::new();
    };
    let mut spots = spots_in(main_tab_of(&main_type), archetype, metadata);
    if archetype == Some(Archetype::Renderer) {
        if let Some(output) = output_playing(interface, ArchetypePart::RendererOutput) {
            spots.extend(spots_in(main_tab_of(&output), archetype, metadata));
        }
        if main_tab_of(&main_type) == MainTab::Tables {
            spots.push(EntrySpot {
                main_tab: MainTab::Particles,
                secondary_tab: None,
                group_box: Some(GroupBox::Particles(ParticleBox::Renderers)),
            });
        }
    }
    spots.sort();
    spots.dedup();
    spots
}

/// The spots of a scene in `main_tab`, each tab laid out its own way.
fn spots_in(
    main_tab: MainTab,
    archetype: Option<Archetype>,
    metadata: &EntryMetadata,
) -> Vec<EntrySpot> {
    let flat = || {
        vec![EntrySpot {
            main_tab,
            secondary_tab: None,
            group_box: None,
        }]
    };
    match main_tab {
        MainTab::Images => {
            let secondary_tab = Some(SecondaryTab::of(archetype));
            let group_boxes: Vec<GroupBox> = match metadata.categories.is_empty() {
                true => vec![GroupBox::Other],
                false => (metadata.categories.iter())
                    .map(|category| GroupBox::Category(category.clone()))
                    .collect(),
            };
            group_boxes
                .into_iter()
                .map(|group_box| EntrySpot {
                    main_tab,
                    secondary_tab,
                    group_box: Some(group_box),
                })
                .collect()
        }
        MainTab::Text | MainTab::Math | MainTab::Bool | MainTab::Tables => flat(),
        // Only rules and renderers are particles' (`entry_spots`), and the
        // inputs and outputs are the editor's own UiNodes.
        MainTab::Particles | MainTab::InputsAndOutputs => flat(),
    }
}

/// The type of the pin a scene of `archetype` is chosen for: its main input,
/// a generator's output; with no archetype, its first output, else its
/// first input.
fn main_pin_type(interface: &Interface, archetype: Option<Archetype>) -> Option<SlotType> {
    let input = |part| (interface.input_playing(part)).map(|input| input.contract.slot_type());
    match archetype {
        Some(Archetype::Generator) => output_playing(interface, ArchetypePart::GeneratorOutput),
        Some(Archetype::Modifier) => input(ArchetypePart::ModifierInput),
        Some(Archetype::Renderer) => input(ArchetypePart::RendererInput),
        Some(Archetype::Analyzer) => input(ArchetypePart::AnalyzerInput),
        Some(Archetype::Sink) => input(ArchetypePart::SinkInput),
        Some(Archetype::Transition) => input(ArchetypePart::TransitionFrom),
        Some(Archetype::Blend) => input(ArchetypePart::BlendOver),
        None => (interface.outputs.first())
            .map(|output| output.contract.slot_type())
            .or_else(|| {
                (interface.positional_inputs().next()).map(|input| input.contract.slot_type())
            }),
    }
}

fn output_playing(interface: &Interface, part: ArchetypePart) -> Option<SlotType> {
    (interface.outputs.iter())
        .find(|output| output.contract.role == Some(Role::Archetype(part)))
        .map(|output| output.contract.slot_type())
}

/// The boxes of what `rule` does: a spawner's only Spawn, as initialising
/// what it spawns is part of spawning; any other rule every box it touches.
fn particle_boxes(rule: &ReflectedRule) -> Vec<ParticleBox> {
    let has_stage = |kind| rule.stage(kind).is_some();
    if has_stage(StageKind::EmitCount) || has_stage(StageKind::Spawn) {
        return vec![ParticleBox::Spawn];
    }
    let written: Vec<&Field> = (rule.stages.iter())
        .filter_map(|stage| stage.output.as_ref())
        .flat_map(|output| output.fields.iter())
        .collect();
    let writes = |role: ElementRole| written.contains(&&Field::Role(role));
    let mut boxes = Vec::new();
    if has_stage(StageKind::Force)
        || has_stage(StageKind::Constrain)
        || writes(ElementRole::Position)
        || writes(ElementRole::Velocity)
    {
        boxes.push(ParticleBox::Motion);
    }
    if writes(ElementRole::Color) || writes(ElementRole::Opacity) {
        boxes.push(ParticleBox::Color);
    }
    if SIZE_ROLES.into_iter().any(writes) {
        boxes.push(ParticleBox::Size);
    }
    if writes(ElementRole::Rotation) {
        boxes.push(ParticleBox::Rotation);
    }
    if has_stage(StageKind::Kill) || writes(ElementRole::Lifetime) {
        boxes.push(ParticleBox::Lifetime);
    }
    let custom: Vec<&SlotId> = (written.iter())
        .filter_map(|field| match field {
            Field::Custom(id) => Some(id),
            Field::Role(_) | Field::Force | Field::NormalizedAge => None,
        })
        .collect();
    boxes.extend(
        custom
            .into_iter()
            .map(|id| ParticleBox::Custom(id.to_string())),
    );
    boxes.sort();
    boxes.dedup();
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Library, LibraryEntry, LibraryEntryId};
    use coollab_formats::{ParticleRuleText, built_in_scenes};
    use slots::SimpleType;

    fn particle_boxes_of(text: &str) -> Vec<ParticleBox> {
        let (rule, interface) = ParticleRuleText {
            text: text.to_owned(),
        }
        .reflect_with_interface()
        .unwrap();
        (entry_spots(&interface, &EntryMetadata::default(), Some(&rule)).into_iter())
            .map(|spot| match spot.group_box {
                Some(GroupBox::Particles(particle_box)) => particle_box,
                other => panic!("a rule in {other:?}"),
            })
            .collect()
    }

    macro_rules! shipped {
        ($name:literal) => {
            include_str!(concat!(
                "../../../apps/editor/res/Library/",
                $name,
                ".clbparticlerule"
            ))
        };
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
        let id = LibraryEntryId::File {
            library: Library::Shipped,
            path: "soft.fs".to_owned(),
        };
        let (entry, _) =
            LibraryEntry::read_isf_beside(std::path::Path::new("nodes"), &id, isf).unwrap();
        let in_images = |group_box: GroupBox| EntrySpot {
            main_tab: MainTab::Images,
            secondary_tab: Some(SecondaryTab::Generators),
            group_box: Some(group_box),
        };
        assert_eq!(
            entry.spots(),
            [
                in_images(GroupBox::Category("Blur".to_owned())),
                in_images(GroupBox::Category("Glow".to_owned())),
            ]
        );
        let without = entry_spots(entry.interface(), &EntryMetadata::default(), None);
        assert_eq!(without, [in_images(GroupBox::Other)]);
    }

    /// Each rule lands in the boxes of what it does, a spawner in Spawn
    /// only.
    #[test]
    fn a_rule_is_listed_by_what_it_does() {
        assert_eq!(particle_boxes_of(shipped!("Spray")), [ParticleBox::Spawn]);
        assert_eq!(
            particle_boxes_of(shipped!("Init Position at Point")),
            [ParticleBox::Motion]
        );
        assert_eq!(
            particle_boxes_of(shipped!("Opacity over Life")),
            [ParticleBox::Color]
        );
        assert_eq!(
            particle_boxes_of(shipped!("Kill outside Bounds")),
            [ParticleBox::Lifetime]
        );
    }

    #[test]
    fn a_rule_writing_colour_radius_and_an_attribute_of_its_own_is_in_each_box() {
        let rule = r#"
```json5
{ attributes: [{id: "heat"}] }
```

```wgsl
struct InitOut { color: vec4<f32>, radius: f32, heat: f32 }
fn init() -> InitOut { return InitOut(vec4(1.0), 0.1, 0.0); }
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

    #[test]
    fn the_particle_boxes_are_in_the_menu_s_order() {
        let mut boxes = vec![
            ParticleBox::PartialSystems,
            ParticleBox::Custom("b".to_owned()),
            ParticleBox::Renderers,
            ParticleBox::Custom("a".to_owned()),
            ParticleBox::Motion,
        ];
        boxes.sort();
        assert_eq!(
            boxes,
            [
                ParticleBox::Motion,
                ParticleBox::Renderers,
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
            group_box: Some(GroupBox::Other),
        }));
        assert!(entry.spots().contains(&EntrySpot {
            main_tab: MainTab::Particles,
            secondary_tab: None,
            group_box: Some(GroupBox::Particles(ParticleBox::Renderers)),
        }));
    }

    #[test]
    fn a_table_operation_is_in_the_flat_tables_tab() {
        assert_eq!(
            built_in("table.sort").spots(),
            [EntrySpot {
                main_tab: MainTab::Tables,
                secondary_tab: None,
                group_box: None,
            }]
        );
    }

    #[test]
    fn images_and_single_colours_go_in_images_numbers_in_math() {
        let number = SimpleType::single(TypeKind::Number);
        assert_eq!(
            main_tab_of(&SlotType::Simple(number.clone().in_shape(Shape::Image))),
            MainTab::Images
        );
        assert_eq!(
            main_tab_of(&SlotType::Simple(SimpleType::single(TypeKind::Color))),
            MainTab::Images
        );
        assert_eq!(main_tab_of(&SlotType::Simple(number)), MainTab::Math);
    }
}
