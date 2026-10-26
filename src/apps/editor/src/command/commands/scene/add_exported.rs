use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneFile, SceneId};
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;
use utils::Result;

/// Add a scene from its exported form - what `scene.import` reads from a
/// `.coollab-scene` file - and show it. Every node and scene gets a fresh id,
/// so one scene can be added twice; a library copy the project already holds
/// is shared. Answers with the new scene's id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddExported {
    #[schemars(with = "serde_json::Value")]
    pub scene: SceneFile,
}

impl Command for AddExported {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let file = self.scene;
        let roots: Vec<_> = ctx
            .library
            .roots()
            .map(|(library, root)| (library, root.to_owned()))
            .collect();
        let mut copies = BTreeMap::new();
        for (id, copy) in file.copies {
            let copied = match ctx.document.copy_of(&copy.origin) {
                Some(existing) => existing,
                None => {
                    let definition = copy.parse(&roots)?;
                    let copied = SceneId::new()?;
                    ctx.apply(Edit::AddCopy {
                        id: copied,
                        copy,
                        definition,
                    })?;
                    copied
                }
            };
            copies.insert(id, copied);
        }

        let scene = SceneId::new()?;
        ctx.apply(Edit::AddScene {
            id: scene,
            name: file.name,
        })?;
        let mut nodes = BTreeMap::new();
        for node in file.nodes {
            let id = ctx.node_ids.mint();
            nodes.insert(node.id, id);
            let authored = node
                .authored
                .with_scenes_renamed(|old| copies.get(&old).copied().unwrap_or(old));
            ctx.apply(Edit::AddNode {
                id,
                scene,
                authored,
                pos: node.pos,
            })?;
            for (input, value) in node.pin_values {
                ctx.apply(Edit::SetPinValue {
                    id,
                    input,
                    value: Some(value),
                })?;
            }
        }
        for wire in file.wires {
            let (Some(from), Some(to)) = (nodes.get(&wire.from.node), nodes.get(&wire.to.node))
            else {
                continue;
            };
            ctx.apply(Edit::AddWire(Wire {
                from: OutPin {
                    node: *from,
                    output: wire.from.output,
                },
                to: InPin {
                    node: *to,
                    input: wire.to.input,
                },
            }))?;
        }
        ctx.node_graph.show_scene(scene);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": scene })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Add the scene {}", self.scene.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddExported {
    const RISK: Risk = Risk::Undoable;
}
