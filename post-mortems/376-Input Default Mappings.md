# Input Default Mappings

*2026 December 19*

Report 2026-12-17-13b0eb41: a user had mapped a virtual button onto the Event Input of a graph while previewing it, then put the graph in a Switcher cell. Every press answered "the preview does not read input own_value". Placing a graph copies its Input UiNodes' defaults onto the placement, and the graph placed reads the placement's value, never its own default: the mapping pointed at a value nothing read. A slider mapped the same way said "done" and changed nothing. A control can now no longer be mapped onto an Input's default (`Document::is_input_default`, refused by `ValueAddress::resolve`): the refusal says to map the input of the node or the clip placing the scene, or to use a Value UiNode, which keys its value by the graph and is read wherever the graph is placed. A mapping made earlier fails the same check and shows as broken.

## Alternatives considered

**Driving the placements the preview shows, vs refusing the mapping.** Built first (bb28d78f5, reverted by 4e998013e): a resolver, `PreviewReach::driven_inputs`, turned an Input's default the preview did not read into the input of each placement of its graph the preview showed, used by `TriggerEvent`, `DriveValue` and the value a control's takeover picks up. The user had asked that a mapping made while the graph was shown keep working once it is placed, scoped to what the preview shows. The review showed what it costs: a slider wrote the clip's own stored value while the Inspector, editing the same default by hand, changed no placement, so the control and the hand disagreed on what the field is; the takeover badge read one placement's value when several were driven; and one mapping fanned out over every placement shown. The user then settled what a default is: a scene's internal values (a disk's radius) change everywhere it is placed, only its Inputs don't once placed, so a default is not a value the scene runs with, and nothing drives it.

**Allowing a mapping onto a default while the scene is shown on its own.** It would keep MIDI working while developing a graph, the one case where the default is read. Rejected: the moment the graph is placed, the knob does nothing again, the very confusion of the report. The friction is accepted for now: while developing a graph, a control is mapped onto a Value UiNode, and "Convert to input" on a mapped Value breaks its mapping.

**Learn storing the mapping on the placement.** Learning a control onto an Input's default could have stored it on the clip shown instead. Rejected with the redirect: which placement it lands on depends on what the preview happens to show at that moment, invisible in the Inspector the user is looking at.

**The Inspector's Trigger button on an Input's default, kept.** It fires the default while the scene is shown on its own, an authoring tool to test the graph; while the scene is placed it is unavailable, saying to trigger the input of the node or the clip placing it.

Whether Input UiNodes should be offered at all, rather than Value UiNodes exposed as inputs later, is left open (`Variable.md`).
