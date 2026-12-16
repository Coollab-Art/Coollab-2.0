use crate::{InputDeclaration, OutputDeclaration, UiNodeKind};
use serde::{Deserialize, Serialize};
use slots::{Archetype, ArchetypePart, EditingSpec, Side, SlotId, SlotType, ValueType};

/// What a node graph scene is made from: the Input and Output UiNodes playing
/// its archetype's parts, locked for its whole life. Nothing stores it: the
/// parts its UiNodes play say what the scene is. See `282-Graph Templates.md`.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
#[serde(rename_all = "snake_case")]
pub enum GraphTemplate {
    ImageGenerator,
    ImageModifier,
    ImageTransition,
    ImageBlend,
}

impl GraphTemplate {
    /// What the user reads it as: "Image transition".
    pub fn label(self) -> &'static str {
        match self {
            GraphTemplate::ImageGenerator => "Image generator",
            GraphTemplate::ImageModifier => "Image modifier",
            GraphTemplate::ImageTransition => "Image transition",
            GraphTemplate::ImageBlend => "Image blend",
        }
    }

    /// The archetype a scene made from it is.
    pub fn archetype(self) -> Archetype {
        match self {
            GraphTemplate::ImageGenerator => Archetype::Generator,
            GraphTemplate::ImageModifier => Archetype::Modifier,
            GraphTemplate::ImageTransition => Archetype::Transition,
            GraphTemplate::ImageBlend => Archetype::Blend,
        }
    }

    /// The UiNodes it makes, one per part of its archetype, in the order of
    /// its parts: an Input per input part, an Output per output part.
    pub fn ui_nodes<A>(self) -> Vec<UiNodeKind<A>> {
        let parts = self.archetype().parts();
        let ids = SlotId::normalized_distinct(parts.iter().map(|part| template_label(*part)), &[]);
        (parts.iter().copied().zip(ids))
            .map(|(part, id)| {
                let label = template_label(part);
                // Every template is of images, but for a transition's progress.
                let slot_type = match part {
                    ArchetypePart::TransitionProgress => SlotType::single(ValueType::Percentage),
                    _ => SlotType::RADIANCE_IMAGE,
                };
                match part.side() {
                    Side::Input => UiNodeKind::Input(InputDeclaration {
                        id,
                        label: label.to_owned(),
                        slot_type,
                        editing_spec: EditingSpec::default(),
                        archetype_part: Some(part),
                    }),
                    Side::Output => UiNodeKind::Output(OutputDeclaration {
                        id,
                        label: label.to_owned(),
                        slot_type,
                        archetype_part: Some(part),
                    }),
                }
            })
            .collect()
    }
}

/// What a template labels the Input or Output UiNode playing `part`.
fn template_label(part: ArchetypePart) -> &'static str {
    match part {
        ArchetypePart::TransitionFrom => "From",
        ArchetypePart::TransitionTo => "To",
        ArchetypePart::TransitionProgress => "Progress",
        ArchetypePart::BlendOver => "Over",
        ArchetypePart::BlendUnder => "Under",
        ArchetypePart::BlendOpacity => "Opacity",
        ArchetypePart::GeneratorOutput
        | ArchetypePart::ModifierInput
        | ArchetypePart::ModifierOutput
        | ArchetypePart::TransitionOutput
        | ArchetypePart::BlendOutput => "Image",
        ArchetypePart::SinkInput => "Input",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph_interface;

    use crate::ui_graph::UiGraph;

    use scene_format::{SceneId, Scenes};

    use strum::IntoEnumIterator;

    /// A graph made from a template is of the template's archetype, from
    /// the parts its locked UiNodes play.
    #[test]
    fn a_template_makes_a_graph_of_its_archetype() {
        for template in GraphTemplate::iter() {
            let ui_nodes: Vec<UiNodeKind> = template.ui_nodes();
            assert!(ui_nodes.iter().all(UiNodeKind::is_locked));
            let stored = ui_nodes.iter().map(UiNodeKind::to_stored).collect();
            let ui_graph = UiGraph::of_kinds(SceneId::from_raw(1), stored);
            let interface = graph_interface(&ui_graph, &Scenes::new()).unwrap();
            let archetype = interface.signature().archetype();
            assert_eq!(
                archetype,
                Some(template.archetype()),
                "{}",
                template.label()
            );
        }
    }

    /// A locked Input plays its graph's part: it stays an Input, and a copy
    /// of it plays none.
    #[test]
    fn a_locked_input_converts_to_no_value_and_its_copy_is_unlocked() {
        let ui_nodes: Vec<UiNodeKind> = GraphTemplate::ImageTransition.ui_nodes();
        let progress = (ui_nodes.iter())
            .find(|kind| kind.archetype_part() == Some(ArchetypePart::TransitionProgress))
            .unwrap();
        assert!(progress.to_local_value().is_none());
        let mut copy = progress.clone();
        copy.clear_archetype_part();
        assert!(!copy.is_locked());
        assert!(copy.to_local_value().is_some());
    }
}
