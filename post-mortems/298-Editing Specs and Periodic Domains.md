# Editing Specs and Periodic Domains

*2026 November 25*

A number's widget guessed its drag speed from a made-up fallback range (0..1, -1..1, 0..10 by kind), a soft range had both ends or none, nothing let an input say it wraps around, and a value set outside a pin's domain reached the shader unchecked. The user wanted each input to declare its drag speed ("some effects have huge range but need precision, and vice versa"), the domain respected and standing in for a missing soft-range end, and wrapping available beyond the Phase kind (772d03d7, 7d79098d, 3cfcb210, fb0a3016). The widget that reads all this is `299-Number Widget.md`.

## Alternatives considered

**A soft range always present, each end optional and `null` when infinite, vs. `Option<finite range>`.** The first proposal was a soft range of two finite ends or none, since only the fill reads it and a fill needs both. The user refused: it cannot say `[0, infinity)`, and other widgets later should get the full information, so `display_range` answers per end (the soft range's, else the domain's, else `None`) and each widget decides what it needs. JSON cannot store infinity (`serde_json` writes `null`), so an infinite end is written `null`. A gain from this shape: an ISF giving only a MIN or a MAX keeps it as one end, where `270-Editing Specs and Authored Defaults.md` had to drop it.

**Drag speed per CSS cm, vs. per physical cm, per point, or as the distance to cross the range.** Physical distance cannot be measured: neither the mouse's resolution nor the monitor's size is known. A point is exact but gives authors numbers like 0.0026; a distance to cross the range means nothing for an unbounded input. A CSS cm (96 / 2.54 points) is exact, portable, and close to a real cm on most screens.

**Two keys, `drag_speed` on a linear scale and `drag_log_speed` on a logarithmic one, vs. one `drag_speed` whose unit follows the scale.** A key whose meaning flips with another field misleads whoever reads or edits it. Each `Scale` variant carries its own speed, so the wrong one cannot be built, and reading refuses the other scale's key.

**A logarithmic speed in decades per cm, vs. doublings.** Decades read most naturally to a user editing the property, and the ruler's ticks fall on powers of ten anyway.

**A speed declared optionally and decided in one place, vs. required on every slot.** The user first wanted it required; ISF and Shadertoy declare none, and they agreed the decision belongs in one place, so even our own formats declare one only where the default proves wrong. `EditingSpec::drag_speed` decides: the declared speed, else the display range crossed in 5 cm, else by kind. Never from the step: a step either makes a value move by whole multiples or caps its precision, and neither says how fast a drag should go (the user's objection to deriving 5 steps per cm).

**`step_origin` beside `step`.** Snapping to `k * step` cannot express "any odd number", which `EditingSpec::step`'s doc already promised for a kernel size; counting from the range's low end cannot either on a range open at that end. The grid is `origin + k * size`, 0 when absent, an origin without a step refused.

**Periodic as a flag of the `Domain`, vs. an editing-spec option.** The user proposed an editing-spec option, true for Phase, settable on a Number. An editing-spec option is presentation only: the wire's conversion and a future interpolation could not see it, though a Number plugged into a cycle should wrap by default and an animation should go the short way round. The domain is the contract the compiled code relies on, so periodicity is part of it (`[min, max)`, both ends finite), read by `DomainFit::default_for` for a new wire and by `Domain::default_fit` for a value no wire brings. A wire's own choice stays free: Wrap into a non-periodic domain (a sawtooth) and Clamp into a cycle are both legitimate.

**The Phase kind removed, vs. kept beside the periodic flag.** Phase was a Number narrowed to `[0, 1)` that nothing read as periodic, and nothing declared one. With the flag, a phase is a Number with a periodic `[0, 1)` domain; the kind would only have kept a name and a colour.

**`Domain::default_fit` built on `ResolvedDomainFit`, vs. fitting code of its own; the `Bound*` family renamed `Resolved*`.** The fit a wire applies already handled exclusive ends (one `f32` step inside) and integers; a second fitting would have drifted from it. `BoundFit` read as "the fit of one end" next to `domain::Bound`, so `BoundConversion`, `BoundReading` and `BoundFit` became `ResolvedConversion`, `ResolvedReading` and `ResolvedDomainFit`, keeping the family consistent. The domain's own fit is `Domain::default_fit(value, kind)` (the user's pick over returning the resolved fit).

**A stored value outside its pin's domain read fitted with a warning on its UiNode, vs. the widget fitting it on display, vs. an internal error.** The case is legitimate: a scene update narrows a domain under values already copied onto placing UiNodes, a project is edited by hand or merged. A widget writing on display turns selecting a UiNode into an edit - an undo entry nobody made, an unsaved change, a write synced to every peer. An internal error would show bug reports for a scene update. `UiNode::pin_value_or_default`, which already read the default with a user error for a value of the wrong type, reads it fitted with a warning; the Inspector shows the value as set, outlined.

**`graph.set_pin_value` clamping a value outside the domain and saying so, vs. refusing it.** The user: clamp, and tell the agent so it learns. The answer carries what was asked, what was set and the domain.
