//! The intermediate graph (`ir::IrnGraph`) and its lowering to the flat,
//! executable `RtFunctionDesc` the `runtime` crate runs - the app-agnostic
//! compilation backend, shareable across apps. A frontend (e.g.
//! `compiler-frontend`) produces an `IrnGraph` from app-specific sources; the
//! irgraph tests build one by hand. Entry point: `ir::lower`. See
//! `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`, and
//! `93-Compiler Frontend Backend Split.md`.

pub mod ir;
