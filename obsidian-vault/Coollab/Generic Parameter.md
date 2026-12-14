[[Brick]] [[Wire Conversion]] [[Conversion Graph]]

A Brick's `generics: {T: "Arithmetic"}`; how wires bind it is `260-Generic Interfaces.md`.

- Two wires of ValueTypes the bound both admits, but different, still refuse the UiNode: `Number + Length` into Add, though a Number converts into a Length. Bind to the one wired type every other wire converts into, where exactly one does, so the binding never depends on which input is wired first?
	- The user's suggestion (2026-12-14): Math nodes take only the basic types (Number, Vector2, Vector3, Vector4), a Length converted into a Number first. Reservations raised, not settled:
		- A `Length`, an `Angle` or a `SignedDistance` has no conversion into a `Number` today (`ValueTypeStep::between`), so they would stop plugging into the Math nodes, where they plug now.
		- The output loses what it means: Add of two positions gives a `Vector2`, which plugs back into no `Position2D` input (a Position2D is a Vector2, not the reverse); Multiply an Angle by 2 gives a Number no Angle input takes.
		- An Angle keeps its unit through a generic node (its encoding is the parameter's), which a Number would forget.
- Is `Duration` arithmetic? `Duration + Duration` and `Duration * 2` mean something, and would stay a Duration; today a Duration into Add is read as seconds and gives a Number. A `TimePoint` stays out: adding two time points means nothing.
