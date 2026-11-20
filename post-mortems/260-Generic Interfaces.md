# Generic Interfaces

*2026 November 19*

A scene's interface named exact types, so a UiNode working on "any table" (Sort, Keep the first rows) could not be declared, and an output could not say it is what its input received. Now an input can be generic - its declared Bundle type an upper bound, "any Table" a Table of no column - and an output can be the same as an input (`OutputContent::SameAs`) or a merge of two (`ColumnsAdded`, for Add columns). Placing a UiNode binds its generic inputs to what is wired in (`Interface::bind`, `BoundTypes`), a Rust-defined DataNode is built for the bound types, and a compiled scene is compiled once per binding.

## Alternatives considered

**A declared upper bound plus a binding at placement, vs a type variable.** A type variable would make a contract's `slot_type()` an `Option` until bound, and every reader of it - pin colours, wiring checks, the editor - would handle the unbound case. The bound is a type already (step 11's superset matching is the subtyping check), so an unbound pin shows it, and the binding is a separate map applied where a placed type is wanted (`bound_type`, `bound_leaf_accepts`). A generic input is allowed only as a whole Bundle, and an empty Bundle only there.

**Monomorphized: a callee per bound types, vs one function generic at runtime.** Codegen needs every parameter's exact type (`verify_module_matches`) and the GPU concrete layouts, so a generic scene is compiled per binding, its `CallableScene` keeping a callee per `BoundTypes` (and per picked function, `262-Function Slots.md`), keyed into its compile key. Two placements of one scene on one table type share a compile.

**Types bound at placement, encodings resolved after expansion, by one rule.** One walk for both was the plan. Types must be bound before expansion - a call's pins need concrete types to be wired, and its callee is keyed on them - while most encodings exist only after it: a composite's output is an attachment of a pass inside it. So `slots/src/bound_types.rs` holds the one rule, "the same as an input is what that input received", applied to types when a UiNode is placed and to encodings by `resolve_produced` along the expanded wires.

**Every producer declares what it makes, vs a list of known producers in the pass.** The conversion pass knew the encoding of a few IrNodes by kind and checked every other image at runtime. Each atomic now declares its output's encoding once (`impl_ir_node!`'s `produces`: an attachment its image, a resize what it received, a conversion its target), which `SameAs` and `NamedBy` carry through composites with no declaration of their own. A reader of something known gets no conversion: an ISF chain has none. What declares nothing - a decoded file, a state read, a parameter - keeps a conversion checked at runtime.

**A merge as its own output kind, vs stretching `SameAs`.** Add columns' output is its first table's members, each replaced by the second's of the same id, then the second's others: no input is "the same". `ColumnsAdded` computes it from both bound inputs (`SlotType::with_columns_of`), each part's encoding from whichever input supplied it.
