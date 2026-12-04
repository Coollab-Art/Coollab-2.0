//! What a rule declares and what its WGSL holds: its outputs playing simulation roles
//! (`slots::SimulationRole`), each a WGSL function of its id whose parameters read the particle,
//! and whose returned members write it, by role (`slots::ValueRole`) - checked against the code in
//! the dimension of the system placing it, through `WgslComposer`, its imports resolved through its
//! holder's modules. A holder keeps a [`ParticleRule`]: what it declares, and its code reflected
//! in each dimension.

mod code;
mod output_reader;
mod reflected;
mod rule;

pub use reflected::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, ReflectedRule, Stage,
    StageMember, StageOutput, StageParameter,
};
pub use rule::{
    ParticleRule, RuleDeclaration, compile_time_toggle, drive_toggle, drive_toggle_id,
    toggle_is_off,
};
