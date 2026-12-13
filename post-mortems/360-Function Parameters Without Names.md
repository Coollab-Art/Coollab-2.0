# Function Parameters Without Names

*2026 December 13*

Step 1 of the library plan. A function type's parameters were named and typed, `{parameters: [{id: "p", type: "Position2D"}], returns: ...}` (`306-Function Types.md`), and the names were part of the type: `Parameter` derived `PartialEq` and `Hash` over its id, so a Brick's function of `p` and the built-in function of `position` were two types by `==`, reconciled by `Form::is_same_as` and `LeafType::is_same_type_as`. Nothing matched by the names: a reader passes its arguments by position, and a scene passed as a function has its arguments picked by role, then type (`Signature::inputs_matching_parameters_in`). A function type is now its parameters' ValueTypes, in order: `Parameters` holds `[ValueType]`, a file declares `parameters: ["Position2D"]`, and a Brick's code names its arguments as it likes. Decided with the user on 2026-12-12.

## Alternatives considered

**Types only, vs keeping the names.** Besides making equality lie, the names fed only two things: a check that a Brick's WGSL argument was named after its declared parameter, which made an author repeat a name the type already held, and error messages (`Blocked`, `Refusal::ParametersBesidesThePoint`), which now name a parameter by its type ("a Number argument"). The two equality helpers went with them: `==` is the comparison. Where a name means something it stays, in a separate shape: a simulation role's parameters are declared by role (`{role: "velocity"}`), and its code's arguments are named after them.

**One spelling, vs an arrow shorthand.** `"Position2D -> SignedDistance"` was offered beside `{parameters, returns}` and refused: two spellings of one type for authors to choose between, and the object is needed anyway for what a function returns with its encoding.

**The named form read forever, vs migrated.** A file or a document 2.0.0-alpha.2 wrote still reads, each `{id, type}` taken for its type (`WrittenParameter` for a `LeafType`, `declared_parameters` for a declared function), since a project document is a CRDT whose history keeps old shapes and an old shape is upgraded as it is read (`guidelines/GENERAL.md`). What is written is the new form, which an older build refuses, so the document format went to 6.
