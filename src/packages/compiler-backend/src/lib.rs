//! The intermediate graph (`ir::IrGraph`) and its codegen to the flat,
//! executable `RtFunctionDesc` the `runtime` crate runs - the app-agnostic
//! compilation backend, shareable across apps. A frontend (e.g.
//! `compiler-frontend`) produces an `IrGraph` from app-specific sources; the
//! graph tests build one by hand. Entry points: `ir::compile` (a node all
//! the way to its executable desc) and `ir::codegen` (one built graph). See
//! `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`, and
//! `93-Compiler Frontend Backend Split.md`.

// So the absolute `::compiler_backend::ir::*` paths the `InputPins` derive emits
// resolve here too, not only in the crates that depend on us.
extern crate self as compiler_backend;

pub mod ir;
