/// The structural state a node needs the user to author, beyond wiring its
/// pins. It is the authored state in the document, the discriminator the editor
/// places a node by, and what `ui_graph::instantiate` matches on.
///
// TODO(Editor) one enum doing all three jobs is fine at two variants and will
// not scale: every node type that gains structural state adds a variant to
// three parallel enums at once - this one, the editor's `AuthoredNode`, and its
// per-kind payload. The third job is also the weakest: `AddNode` reads this
// *default value* as a type tag, so two builtins that both default to `Plain`
// while needing different payloads would dispatch wrongly with no compile
// error. See [[Node Identity]].
/// `K` names a scene in the project the node is instantiated with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeConfig<K> {
    /// The scene at `K`, with nothing authored on it but its pins.
    Plain(K),
    /// Which scenes a switcher offers, and what it crossfades with. Not *which*
    /// scene is live: that is a blackboard variable, so that a card, the
    /// inspector and OSC all drive the same thing.
    Switcher {
        scenes: Vec<K>,
        transition: Option<K>,
    },
}

impl<K> NodeConfig<K> {
    /// The same config, naming each scene through `key_of`.
    pub fn map_keys<L>(&self, mut key_of: impl FnMut(&K) -> L) -> NodeConfig<L> {
        match self {
            NodeConfig::Plain(key) => NodeConfig::Plain(key_of(key)),
            NodeConfig::Switcher { scenes, transition } => NodeConfig::Switcher {
                scenes: scenes.iter().map(&mut key_of).collect(),
                transition: transition.as_ref().map(key_of),
            },
        }
    }
}
