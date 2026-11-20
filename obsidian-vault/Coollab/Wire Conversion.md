[[Compiler]] [[Slot]]

What a wire between two UiNodes converts is `slots::plug`'s answer (a `slots::Conversion`); the decisions are in `254-Encodings as Contracts.md`. Friction met while building it:

- **IR image pins are kind-erased, call pins are not.** `DtyImage` is an image of colours with alpha, while a `DtnCall`'s pins keep their scene's slot types (`Image<SdrColor>`). A conversion feeding such a pin had to be given its output type by hand (`DtnConvertImage::output_type`), and before it an encoding conversion inserted before an `Image<SdrColor>` input would have been refused by `connect`. Should image DataNodes carry their slot type, or should every IR image pin be erased?
- **No value without alpha.** Every colour `Value`'s `DataType` has alpha (`value_kind_data_type!`), so a wire's alpha step into a colour value without alpha has no type to produce: `convert_as` refuses it. Only images can lose their alpha on a wire today.
- **`PlugEnd` carries the reader's alpha removal on both ends**, unread on the producing one: the reader's declaration is the default of the alpha step, but a plug end has no side. A `plug(from, to, reader: &Accepts)` or two end types?
- **Domain bounds are `f64` for every kind**, so an integer's wrap computes its own inclusive period (`FitToDomain::fitted`'s `is_integer`). Bounds as values of the slot's own type would remove the flag (the `TODO(Slots)` on `Bound`).
- **A wire into a Bundle or a column converts nothing yet**: the lowering only plugs single values and images (`TODO(Slots)` on `through_conversion`), and `plugs_into` compares a Bundle's leaves exactly, so an integer member into a number one is refused.
- **An ISF size expression still converts a bool or an enum itself** (`pass_nodes.rs`), since VVISF reads any numeric INPUT there: a subtype goes through `connect`, the rest through `convert_to`. A `Stored` conversion the pass inserts for any input reading a number would remove the special case?
- **Remap bounds are compile-time constants**, so dragging a wire's range recompiles at each change: runtime bounds wait for the value store ([[Variable]]).
