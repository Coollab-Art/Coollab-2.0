//! The intermediate graph (`ir::IrGraph`) and its lowering to the flat,
//! executable `OpSequenceDesc` the `runtime` crate runs - the app-agnostic
//! compilation backend, shareable across apps. A frontend (e.g.
//! `compiler-frontend`) produces an `IrGraph` from app-specific sources; the
//! irgraph tests build one by hand. Entry point: `ir::lower`. See
//! `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`, and
//! `93-Compiler Frontend Backend Split.md`.

pub mod ir;
pub mod system_variables;
