//! What each layer of the project's Switchers shows, as the preview's simulation published it after
//! its last step (`Simulation::switchers_shown`): the clip shown and the one fading out during a
//! crossfade. The grid highlights them, and the controller mappings onto a clip's values follow
//! them (`controllers.rs`).

use crate::document::{Document, GridCell, NodeId, SceneId};
use coollab_formats::{GridColumnId, LayerId};
use runtime::operations::prelude::ShownColumns;
use runtime::{AuthoredId, Simulation};
use std::collections::BTreeMap;

/// What each layer shows, by the call site the runtime names it by, its layer's id
/// (`LayerId::as_authored`): once per call of its Switcher the preview runs, in an order that means
/// nothing. Empty while nothing is compiled, or the preview reaches no Switcher.
#[derive(Default, Debug, Clone)]
pub struct SwitchersShown {
    by_layer: BTreeMap<AuthoredId, Vec<ShownColumns>>,
}

/// The clips a layer shows, by id.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownClips {
    pub current: Option<NodeId>,
    /// Fading out while a crossfade runs.
    pub outgoing: Option<NodeId>,
}

impl SwitchersShown {
    /// What `simulation` shows after its last step; nothing without one. A layer's switcher is
    /// called from the UiNode its layer's id names (`coollab_formats::Switcher`'s placement).
    pub fn of(simulation: Option<&Simulation>) -> Self {
        let mut by_layer: BTreeMap<AuthoredId, Vec<ShownColumns>> = BTreeMap::new();
        for (site, shown) in simulation.into_iter().flat_map(Simulation::switchers_shown) {
            by_layer.entry(site.own()).or_default().push(shown);
        }
        Self { by_layer }
    }

    /// What `layer` of the Switcher `scene` shows in one of the calls of it the preview runs;
    /// nothing where it runs none.
    pub fn shown_clips_of(
        &self,
        document: &Document,
        scene: SceneId,
        layer: LayerId,
    ) -> ShownClips {
        let Some(shown) = self
            .by_layer
            .get(&layer.as_authored())
            .and_then(|calls| calls.first())
        else {
            return ShownClips::default();
        };
        let clip_at = |column: Option<AuthoredId>| clip_at_column(document, scene, layer, column?);
        ShownClips {
            current: clip_at(shown.current),
            outgoing: clip_at(shown.outgoing),
        }
    }

    /// Whether the clip `clip`, in `cell` of the Switcher `scene`, is shown, or fading out, in any
    /// call of its Switcher the preview runs.
    pub fn is_clip_shown(
        &self,
        document: &Document,
        scene: SceneId,
        (clip, cell): (NodeId, GridCell),
    ) -> bool {
        let Some(calls) = self.by_layer.get(&cell.layer.as_authored()) else {
            return false;
        };
        calls.iter().any(|shown| {
            [shown.current, shown.outgoing].into_iter().any(|column| {
                column.and_then(|column| clip_at_column(document, scene, cell.layer, column))
                    == Some(clip)
            })
        })
    }
}

/// The clip `layer` of the Switcher `scene` shows at the column `column`, as the runtime names
/// it (`SwitcherSource::clip_shown_in`).
fn clip_at_column(
    document: &Document,
    scene: SceneId,
    layer: LayerId,
    column: AuthoredId,
) -> Option<NodeId> {
    let column = GridColumnId::from_authored(column);
    document
        .switcher(scene)?
        .clip_shown_in(GridCell { layer, column })
}
