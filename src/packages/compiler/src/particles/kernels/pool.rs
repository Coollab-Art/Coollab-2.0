//! The kernels of a pool: per step, the emit kernel deciding each spawner's births, a spawning
//! kernel per spawner, and the update over the alive list, ending with the kill rules and
//! appending each death to the frame's deaths; the kernel pushing the slots a pool grew by onto
//! its dead stack; and the gather of its output Table. A pool's counters hold `PoolCounter`'s,
//! read back to grow it and to finish, then the next `element_id`, then each spawner's births
//! waiting for a slot, its last births' range and whether it ended.

use super::{
    Entry, Kernel, Purpose, attribute_binding, compose_kernel, local_name, stages, update_stages,
};
use crate::particles::{
    AtBirth, AttributeKey, Birth, Composition, ParticleSystemPlan, RuleInstance, SpawnSource,
    StageKind, Storage, SystemSource, TableSpawner, Writer, attribute_wgsl_type,
};

use runtime::NodeId;
use runtime::operations::prelude::PoolCounter;
use slots::{ElementRole, Encoding, SlotId};
use std::collections::BTreeMap;
use strum::EnumCount;
use utils::{OptionExt, Result, internal_error};

/// The binding of the slots of a pool's living particles, and of their count.
pub const ALIVE: &str = "alive";
pub const ALIVE_COUNT: &str = "alive_count";
/// The binding the update appends the survivors' slots to, and of their count.
pub const NEXT_ALIVE: &str = "next_alive";
pub const NEXT_ALIVE_COUNT: &str = "next_alive_count";
/// The binding of a pool's free slots, a stack, and of their count.
pub const DEAD: &str = "dead";
pub const DEAD_COUNT: &str = "dead_count";
pub const COUNTERS: &str = "counters";
/// The binding of a spawning kernel's births, which it is dispatched by.
pub const BIRTHS: &str = "births";
/// The emit kernel's uniform field of the slots the pool grew by this step.
pub const GROWN_BY: &str = "grown_by";
/// The emit kernel's uniform field holding whether the step is its frame's first: where its
/// deaths start again, and where a Table spawner gives birth to its Table's rows.
pub const FRAME_START: &str = "frame_start";
/// The binding of the count of the deaths of the frame so far, which the update appends to.
pub const DEATHS_COUNT: &str = "deaths_count";
/// The emit kernel's uniform field of the births presized for up to this frame
/// (`OpPresizePool`), which it stamps its counters with (`PoolCounter::BirthsPresized`).
pub const BIRTHS_PRESIZED: &str = "births_presized";

/// Where the next `element_id` is among the counters: after `PoolCounter`'s.
const NEXT_ELEMENT_ID: usize = PoolCounter::COUNT;
/// Where the first spawner's counters start.
const FIRST_SPAWNER_COUNTER: usize = NEXT_ELEMENT_ID + 1;
/// Each spawner's (`spawner_counters`).
const COUNTERS_PER_SPAWNER: usize = 4;

/// How many counters a pool of `spawners` spawners has.
pub fn counters_len(spawners: usize) -> usize {
    FIRST_SPAWNER_COUNTER + COUNTERS_PER_SPAWNER * spawners
}

/// The binding of the births of the spawner at `index`, which the emit kernel writes: no digit
/// ends it, which the WGSL writer would rename.
pub fn births_binding(index: usize) -> String {
    format!("spawner{index}_births")
}

/// The binding of the rows of the Table of the spawner at `index`, a Table spawner, which the
/// emit kernel reads.
pub fn rows_binding(index: usize) -> String {
    format!("spawner{index}_rows")
}

/// The binding of the column of the deaths Table holding `role`.
pub fn deaths_binding(role: ElementRole) -> String {
    format!("deaths_{}", role.slot_id())
}

/// The births of each spawner - a rule or a Table spawner - in the order the emit kernel serves
/// them.
pub fn spawner_births(plan: &ParticleSystemPlan) -> Vec<&Birth> {
    (plan.births.iter())
        .filter(|birth| match birth.source {
            SpawnSource::SpawnerRule(_) | SpawnSource::TableSpawner(_) => true,
            SpawnSource::Population(_) => false,
        })
        .collect()
}

/// The roles a pool stores, each with the encoding it is stored in: the columns of its output
/// Table and of its deaths Table.
pub fn stored_roles(plan: &ParticleSystemPlan) -> Vec<(ElementRole, Encoding)> {
    (plan.attributes.iter())
        .filter_map(|attribute| match (&attribute.key, attribute.storage) {
            (_, Storage::Folded) => None,
            // TODO(Particles) a public custom attribute's column, `<instance label>.<id>`, once a
            // slot id can carry it.
            (AttributeKey::Custom(..), _) => None,
            // Hidden: read only through the gather's forwarding.
            (AttributeKey::SourceRow | AttributeKey::Spawner, _) => None,
            (AttributeKey::Role(role), Storage::ReadOnly | Storage::ReadWrite) => {
                Some((*role, attribute.encoding))
            }
        })
        .collect()
}

/// The emit kernel, one invocation. At a frame's first step, the deaths start again, those of
/// the frame before its deaths Table had no room for counted. Then each spawner in order asks
/// for its births, given as many free slots as are left. A spawner rule asks for its
/// `emit_count` and the births still waiting, the rest kept waiting - never dropped; its end is
/// sticky: the step its `ended` first holds still emits its count, then neither stage runs
/// again, its waiting births still born, until a restart forgets the pool. A Table spawner asks
/// for its Table's rows at a frame's first step - the Table is that frame's: the rows refused
/// are never born, but counted refused, so the pool grows - and never ends. Each gets its range
/// of the dead stack and of `element_id`s, and its births, which dispatch its spawning kernel;
/// then the counters read back: the slots in use, the births waiting, the rows refused, whether
/// the system finished, its capacity, and the births presized for up to this frame.
// TODO(Particles) a Table's appended rows spawning once, and a Table's rows spawning once,
// rather than at every frame: how a Table says which of its rows are new is still to decide.
pub fn emit_kernel(source: &SystemSource, plan: &ParticleSystemPlan) -> Result<Kernel> {
    let births = spawner_births(plan);
    let called = (births.iter())
        .filter_map(|birth| match birth.source {
            SpawnSource::SpawnerRule(id) => {
                Some([(id, StageKind::EmitCount), (id, StageKind::Ended)])
            }
            SpawnSource::Population(_) | SpawnSource::TableSpawner(_) => None,
        })
        .flatten()
        .collect();
    compose_kernel(source, plan, Purpose::Emit, &called, |entry| {
        entry.emit_wgsl()
    })
}

/// The spawning kernel of the spawner at `index` among `spawner_births`, one invocation per
/// birth: each takes its free slot, its `element_id`, its starting values - a Table spawner's
/// from its Table's row, a spawner rule's from its `spawn` - then runs the Init rules reaching
/// it, stores every attribute and appends its slot to the alive list.
pub fn spawn_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    index: usize,
) -> Result<Kernel> {
    let birth = birth_of_spawner(plan, index)?;
    let (spawn, columns) = match birth.source {
        SpawnSource::SpawnerRule(id) => (Some((id, StageKind::Spawn)), [].as_slice()),
        SpawnSource::TableSpawner(id) => (None, table_spawner(source, id)?.roles.as_slice()),
        SpawnSource::Population(_) => {
            return Err(internal_error!(
                "a population's births in a spawning kernel"
            ));
        }
    };
    let called = (spawn.into_iter())
        .chain(stages(&birth.init_order, StageKind::Init))
        .collect();
    compose_kernel(source, plan, Purpose::Spawn { columns }, &called, |entry| {
        entry.spawn_wgsl(source, index)
    })
}

fn table_spawner<'a>(source: &'a SystemSource, id: NodeId) -> Result<&'a TableSpawner> {
    (source.table_spawners.iter())
        .find(|spawner| spawner.id == id)
        .with_internal_context(|| format!("no Table spawner {id} in the system"))
}

/// The update of a pool's living particles, one invocation per slot of its alive list: the
/// update of a fixed population, then the kill rules - the dead pushed onto the dead stack, the
/// survivors stored and appended to the next alive list.
pub fn pool_update_kernel(source: &SystemSource, plan: &ParticleSystemPlan) -> Result<Kernel> {
    let called = update_stages(plan)
        .chain(stages(&plan.kills, StageKind::Kill))
        .collect();
    let purpose = Purpose::PoolUpdate {
        kills: !plan.kills.is_empty() || plan.dies_of_age,
    };
    compose_kernel(source, plan, purpose, &called, |entry| {
        entry.pool_update_wgsl()
    })
}

/// The kernel pushing the slots a pool grew by onto its dead stack, one invocation per slot:
/// the slots from `FIRST_SLOT`, `ADDED` of them, above the `dead_count` free ones.
pub const PUSH_SLOTS_WGSL: &str = r"
struct Parameters { first_slot: u32, added: u32 }
@group(0) @binding(0) var<uniform> parameters: Parameters;
@group(0) @binding(1) var<storage, read> dead_count: u32;
@group(0) @binding(2) var<storage, read_write> dead: array<u32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= parameters.added { return; }
    dead[dead_count + id.x] = parameters.first_slot + id.x;
}
";
/// `PUSH_SLOTS_WGSL`'s uniform fields: the first slot it pushes, and how many.
pub const FIRST_SLOT: &str = "first_slot";
pub const ADDED: &str = "added";

/// A gather kernel's WGSL; for each attribute it gathers, the binding of the attribute's slots
/// and of the column it writes; the binding of the source rows, when it forwards columns; and
/// for each column it forwards, the binding of the Table's column and of the column it writes.
pub struct GatherKernel {
    pub wgsl: String,
    pub columns: Vec<(AttributeKey, String, String)>,
    pub source_row: Option<String>,
    pub forwarded: Vec<(SlotId, String, String)>,
}

/// The kernel gathering the slots of each of `attributes` - each with its encoding - through the
/// alive list into compact columns, one invocation per living particle, so the output Table's
/// columns hold its living particles alone. Each of the `forwarded` columns of a Table spawner's
/// Table is read at each particle's source row, a particle of no row of it given zeros.
pub fn gather_kernel(
    attributes: &[(AttributeKey, Encoding)],
    rules: &[&RuleInstance],
    forwarded: &[(SlotId, Encoding)],
) -> Result<GatherKernel> {
    let mut wgsl = format!(
        "@group(0) @binding(0) var<storage, read> {ALIVE_COUNT}: u32;\n@group(0) @binding(1) var<storage, read> {ALIVE}: array<u32>;\n"
    );
    let mut next_binding = 2;
    let mut binding = || {
        next_binding += 1;
        next_binding - 1
    };
    let mut body = String::new();
    let mut columns = Vec::new();
    for (key, encoding) in attributes {
        let (attribute, column) = (
            attribute_binding(key, rules)?,
            format!("column_{}", local_name(key, rules)?),
        );
        let ty = attribute_wgsl_type(*encoding)?;
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {attribute}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {column}: array<{ty}>;\n",
            binding(),
            binding()
        );
        body += &format!("    {column}[index] = {attribute}[slot];\n");
        columns.push((key.clone(), attribute, column));
    }
    let source_row = match forwarded.is_empty() {
        true => None,
        false => Some(attribute_binding(&AttributeKey::SourceRow, rules)?),
    };
    let mut forwarded_columns = Vec::new();
    if let Some(source_row) = &source_row {
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {source_row}: array<u32>;\n",
            binding()
        );
        // TODO(Particles) the row is read in the current frame's Table, not the one the particle
        // was born of: wrong for a Table that changes, another system's deaths Table above all.
        // Copying the forwarded columns into the pool at birth would fix it, at the copy the
        // source row avoids.
        body += &format!("    let row = {source_row}[slot];\n");
        for (index, (id, encoding)) in forwarded.iter().enumerate() {
            // No digit ends a binding, which the WGSL writer would rename.
            let (source, column) = (
                format!("forwarded{index}_source"),
                format!("forwarded{index}_column"),
            );
            let ty = attribute_wgsl_type(*encoding)?;
            wgsl += &format!(
                "@group(0) @binding({}) var<storage, read> {source}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {column}: array<{ty}>;\n",
                binding(),
                binding()
            );
            body += &format!(
                "    {column}[index] = select({ty}(), {source}[min(row, max(arrayLength(&{source}), 1u) - 1u)], row < arrayLength(&{source}));\n"
            );
            forwarded_columns.push((id.clone(), source, column));
        }
    }
    wgsl += &format!(
        r"
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {ALIVE_COUNT} {{ return; }}
    let slot = {ALIVE}[index];
{body}}}
"
    );
    Ok(GatherKernel {
        wgsl,
        columns,
        source_row,
        forwarded: forwarded_columns,
    })
}

/// The binding of the count of rows of the deaths Table's columns.
pub const COPIED_COUNT: &str = "copied_count";

/// The binding of the column `deaths_copy_wgsl` copies the deaths' `role` into.
pub fn copied_binding(role: ElementRole) -> String {
    format!("copied_{}", role.slot_id())
}

/// Copies the frame's deaths - each of `roles`, stored in its encoding - into fresh columns, so
/// that the next frame's steps can overwrite the deaths buffers in place.
pub fn deaths_copy_wgsl(roles: &[(ElementRole, Encoding)]) -> Result<String> {
    let (first, _) = roles.first().internal_context("a pool stores no role")?;
    let mut wgsl = format!(
        "@group(0) @binding(0) var<storage, read> {DEATHS_COUNT}: u32;\n@group(0) @binding(1) var<storage, read_write> {COPIED_COUNT}: u32;\n"
    );
    let mut next_binding = 2;
    let mut binding = || {
        next_binding += 1;
        next_binding - 1
    };
    let mut body = String::new();
    for (role, encoding) in roles {
        let ty = attribute_wgsl_type(*encoding)?;
        let (deaths, copied) = (deaths_binding(*role), copied_binding(*role));
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {deaths}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {copied}: array<{ty}>;\n",
            binding(),
            binding()
        );
        body += &format!("    {copied}[index] = {deaths}[index];\n");
    }
    let first = deaths_binding(*first);
    Ok(format!(
        r"{wgsl}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    let copied = min({DEATHS_COUNT}, arrayLength(&{first}));
    if index >= copied {{ return; }}
    if index == 0u {{ {COPIED_COUNT} = copied; }}
{body}}}
"
    ))
}

/// The pool's bindings a kernel of `purpose` declares, after its attributes': each name, access
/// and type.
pub(super) fn pool_bindings(
    purpose: Purpose,
    plan: &ParticleSystemPlan,
) -> Result<Vec<(String, &'static str, String)>> {
    let binding = |name: &str, access, ty: &str| (name.to_owned(), access, ty.to_owned());
    Ok(match purpose {
        Purpose::Update | Purpose::Seed { .. } => Vec::new(),
        Purpose::PoolUpdate { kills } => {
            let mut bindings = vec![
                binding(ALIVE_COUNT, "read", "u32"),
                binding(ALIVE, "read", "array<u32>"),
                binding(NEXT_ALIVE, "read_write", "array<u32>"),
                binding(NEXT_ALIVE_COUNT, "read_write", "atomic<u32>"),
            ];
            // Unused, a binding would be compacted away.
            if kills {
                bindings.push(binding(DEAD, "read_write", "array<u32>"));
                bindings.push(binding(DEAD_COUNT, "read_write", "atomic<u32>"));
                bindings.push(binding(DEATHS_COUNT, "read_write", "atomic<u32>"));
                for (role, encoding) in stored_roles(plan) {
                    let ty = format!("array<{}>", attribute_wgsl_type(encoding)?);
                    bindings.push(binding(&deaths_binding(role), "read_write", &ty));
                }
            }
            bindings
        }
        Purpose::Spawn { .. } => vec![
            binding(BIRTHS, "read", "u32"),
            binding(COUNTERS, "read", "array<u32>"),
            binding(DEAD, "read", "array<u32>"),
            binding(ALIVE, "read_write", "array<u32>"),
            binding(ALIVE_COUNT, "read_write", "atomic<u32>"),
        ],
        Purpose::Emit => {
            let mut bindings = vec![
                binding(ALIVE_COUNT, "read", "u32"),
                binding(DEAD, "read", "array<u32>"),
                binding(DEAD_COUNT, "read_write", "u32"),
                binding(COUNTERS, "read_write", "array<u32>"),
                binding(DEATHS_COUNT, "read_write", "u32"),
            ];
            for (index, birth) in spawner_births(plan).iter().enumerate() {
                bindings.push(binding(&births_binding(index), "read_write", "u32"));
                if let SpawnSource::TableSpawner(_) = birth.source {
                    bindings.push(binding(&rows_binding(index), "read", "u32"));
                }
            }
            bindings
        }
    })
}

/// The index of `birth` among `plan`'s births: what its particles' hidden source holds
/// (`AttributeKey::Spawner`).
fn birth_index(plan: &ParticleSystemPlan, birth: &Birth) -> Result<usize> {
    (plan.births.iter())
        .position(|candidate| candidate.source == birth.source)
        .internal_context("a birth missing from its plan")
}

fn birth_of_spawner(plan: &ParticleSystemPlan, index: usize) -> Result<&Birth> {
    spawner_births(plan)
        .get(index)
        .copied()
        .with_internal_context(|| format!("no spawner {index} in the system"))
}

impl Entry<'_> {
    fn emit_wgsl(&self) -> Result<String> {
        // The deaths columns hold one per slot: their room at the frame before's last step, which
        // its deaths Table's copy had, is the capacity its counters were taken at - not their
        // length now, which this step may have grown. Deaths past it are dropped and counted
        // (`283-Spawn from Table and Deaths Table.md`).
        let mut body = format!(
            "    if parameters.{FRAME_START} != 0u {{
        {COUNTERS}[{dropped}] = {DEATHS_COUNT} - min({DEATHS_COUNT}, {COUNTERS}[{capacity}]);
        {DEATHS_COUNT} = 0u;
    }}
    var free = min({DEAD_COUNT} + parameters.{GROWN_BY}, arrayLength(&{DEAD}));
    var births_total = 0u;
    var waiting = 0u;
    var refused = 0u;
    var all_ended = true;
",
            dropped = PoolCounter::DeathsDropped.index(),
            capacity = PoolCounter::Capacity.index(),
        );
        for (index, birth) in spawner_births(self.plan).iter().enumerate() {
            let id = match birth.source {
                SpawnSource::SpawnerRule(id) => id,
                SpawnSource::TableSpawner(_) => {
                    body += &table_emit_wgsl(index);
                    continue;
                }
                SpawnSource::Population(_) => {
                    return Err(internal_error!("a population's births in the emit kernel"));
                }
            };
            let counters = spawner_counters(index);
            let births = births_binding(index);
            // Called only until it ended.
            let mut running = String::new();
            let emitted = self.call(id, StageKind::EmitCount, &mut running)?;
            running += &format!("    emitted{index} = {};\n", emitted.result);
            // Without the stage, it never ends.
            if self.rule(id)?.rule.stage(StageKind::Ended).is_some() {
                let ended = self.call(id, StageKind::Ended, &mut running)?;
                running += &format!(
                    "    if {} {{ {COUNTERS}[{}] = 1u; }}\n",
                    ended.result, counters.ended
                );
            }
            let running = running.replace("    ", "        ");
            // TODO(Particles) `element_id` wraps past `u32::MAX` births: a 64-bit id, or one
            // documented to wrap, once a pool lives that long.
            body += &format!(
                "    var emitted{index} = 0u;
    if {COUNTERS}[{ended}] == 0u {{
{running}    }}
    let waited{index} = {COUNTERS}[{waiting_counter}];
    let wanted{index} = select(emitted{index} + waited{index}, 0xffffffffu, emitted{index} > 0xffffffffu - waited{index});
    let born{index} = min(wanted{index}, free);
    free -= born{index};
    {COUNTERS}[{waiting_counter}] = wanted{index} - born{index};
    {COUNTERS}[{first_slot}] = free;
    {COUNTERS}[{first_id}] = {COUNTERS}[{NEXT_ELEMENT_ID}];
    {COUNTERS}[{NEXT_ELEMENT_ID}] += born{index};
    {births} = born{index};
    births_total += born{index};
    waiting += wanted{index} - born{index};
    all_ended = all_ended && {COUNTERS}[{ended}] != 0u;
",
                ended = counters.ended,
                waiting_counter = counters.waiting,
                first_slot = counters.first_slot,
                first_id = counters.first_id,
            );
        }
        // Rows are refused only at a frame's first step, where they are born: the count stays
        // over its next steps, for the last one's counters read back.
        body += &format!(
            "    {DEAD_COUNT} = free;
    {COUNTERS}[{in_use}] = {ALIVE_COUNT} + births_total;
    {COUNTERS}[{waiting}] = waiting;
    if parameters.{FRAME_START} != 0u {{ {COUNTERS}[{refused}] = refused; }}
    {COUNTERS}[{finished}] = select(0u, 1u, all_ended && {ALIVE_COUNT} == 0u && births_total == 0u && waiting == 0u);
    {COUNTERS}[{capacity}] = arrayLength(&{DEAD});
    {COUNTERS}[{presized}] = parameters.{BIRTHS_PRESIZED};
",
            in_use = PoolCounter::InUse.index(),
            waiting = PoolCounter::Waiting.index(),
            refused = PoolCounter::Refused.index(),
            finished = PoolCounter::Finished.index(),
            capacity = PoolCounter::Capacity.index(),
            presized = PoolCounter::BirthsPresized.index(),
        );
        Ok(format!(
            "@compute @workgroup_size(1)\nfn main() {{\n{body}}}\n"
        ))
    }

    /// Each birth's starting values, the row of a Table spawner's Table being the birth's index.
    fn spawn_wgsl(&self, system: &SystemSource, index: usize) -> Result<String> {
        let birth = birth_of_spawner(self.plan, index)?;
        let spawner = birth.source.id();
        let forwards = match birth.source {
            SpawnSource::TableSpawner(id) => table_spawner(system, id)?.forwards_columns,
            SpawnSource::SpawnerRule(_) | SpawnSource::Population(_) => false,
        };
        let counters = spawner_counters(index);
        let mut body = format!(
            "    let slot = {DEAD}[{COUNTERS}[{}] + index];\n",
            counters.first_slot
        );
        for attribute in &self.plan.attributes {
            let local = local_name(&attribute.key, self.rules)?;
            // What its pool owns, no row gives.
            let column = match (&attribute.key, attribute.key.at_birth()) {
                (AttributeKey::Role(role), AtBirth::FromItsRow) => (self.column_bindings.iter())
                    .find(|(candidate, _)| candidate == role)
                    .map(|(_, name)| format!("{name}[index]")),
                (_, AtBirth::FromItsRow | AtBirth::FromItsPool) => None,
            };
            let value = match (column, &attribute.key) {
                (Some(column), _) => column,
                (None, AttributeKey::Role(ElementRole::Id)) => {
                    format!("{COUNTERS}[{}] + index", counters.first_id)
                }
                (None, AttributeKey::SourceRow) if forwards => "index".to_owned(),
                (None, AttributeKey::Spawner) => format!("{}u", birth_index(self.plan, birth)?),
                (
                    None,
                    AttributeKey::Role(_) | AttributeKey::Custom(..) | AttributeKey::SourceRow,
                ) => self.default_wgsl(attribute)?,
            };
            body += &format!("    var {local} = {value};\n");
        }
        if let SpawnSource::SpawnerRule(_) = birth.source
            && self.rule(spawner)?.rule.stage(StageKind::Spawn).is_some()
        {
            let output = self.call(spawner, StageKind::Spawn, &mut body)?;
            body += &self.assign_outputs(spawner, StageKind::Spawn, &output)?;
        }
        body += &self.ordered_stage(
            &birth.init_order,
            &init_compositions(birth, spawner),
            StageKind::Init,
        )?;
        for attribute in &self.plan.attributes {
            if attribute.storage != Storage::Folded {
                body += &format!(
                    "    {}[slot] = {};\n",
                    self.binding(&attribute.key)?,
                    local_name(&attribute.key, self.rules)?
                );
            }
        }
        body += &format!("    {ALIVE}[atomicAdd(&{ALIVE_COUNT}, 1u)] = slot;\n");
        Ok(format!(
            "@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {BIRTHS} {{ return; }}
{body}}}
"
        ))
    }

    fn pool_update_wgsl(&self) -> Result<String> {
        let mut body = format!("    let slot = {ALIVE}[index];\n");
        body += &self.loads("slot")?;
        body += &self.update_stages()?;
        // One death, whatever killed the particle: the built-in death, or a kill rule, appended to
        // the frame's deaths as it died, past their room dropped (counted by the emit kernel).
        if self.plan.dies_of_age || !self.plan.kills.is_empty() {
            let of_age = match self.plan.dies_of_age {
                true => "age >= lifetime",
                false => "false",
            };
            body += &format!("    var dies = {of_age};\n");
            for id in &self.plan.kills {
                let killed = self.call(*id, StageKind::Kill, &mut body)?;
                body += &killed.when_passed(format!("dies = dies || {};", killed.result));
            }
            let stored = stored_roles(self.plan);
            let (first, _) = stored.first().internal_context("a pool stores no role")?;
            let mut deaths = String::new();
            for (role, _) in &stored {
                deaths += &format!(
                    "            {}[death] = {};\n",
                    deaths_binding(*role),
                    role.slot_id()
                );
            }
            body += &format!(
                "    if dies {{
        {DEAD}[atomicAdd(&{DEAD_COUNT}, 1u)] = slot;
        let death = atomicAdd(&{DEATHS_COUNT}, 1u);
        if death < arrayLength(&{first_deaths}) {{
{deaths}        }}
        return;
    }}
",
                first_deaths = deaths_binding(*first),
            );
        }
        body += &self.stores("slot")?;
        body += &format!("    {NEXT_ALIVE}[atomicAdd(&{NEXT_ALIVE_COUNT}, 1u)] = slot;\n");
        Ok(format!(
            "@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {ALIVE_COUNT} {{ return; }}
{body}}}
"
        ))
    }
}

/// The emit kernel's births of the Table spawner at `index`, at a frame's first step: its
/// Table's rows, as many as there are free slots, the others refused - never born, but counted, so
/// the pool grows for the next ones.
// Rows a full pool refuses are dropped, never kept waiting as a spawner rule's births are: the
// next frame's Table may hold others (`283-Spawn from Table and Deaths Table.md`).
fn table_emit_wgsl(index: usize) -> String {
    let counters = spawner_counters(index);
    format!(
        "    let asked{index} = select(0u, {rows}, parameters.{FRAME_START} != 0u);
    let born{index} = min(asked{index}, free);
    refused += asked{index} - born{index};
    free -= born{index};
    {COUNTERS}[{first_slot}] = free;
    {COUNTERS}[{first_id}] = {COUNTERS}[{NEXT_ELEMENT_ID}];
    {COUNTERS}[{NEXT_ELEMENT_ID}] += born{index};
    {births} = born{index};
    births_total += born{index};
    all_ended = false;
",
        rows = rows_binding(index),
        births = births_binding(index),
        first_slot = counters.first_slot,
        first_id = counters.first_id,
    )
}

/// Where the counters of a spawner are, each an index among the pool's counters.
struct SpawnerCounters {
    /// Its births waiting for a free slot.
    waiting: usize,
    /// Where its last births' slots start on the dead stack.
    first_slot: usize,
    /// Its last births' first `element_id`.
    first_id: usize,
    /// Not 0 once it ended.
    ended: usize,
}

/// Where the counters of the spawner at `index` are.
fn spawner_counters(index: usize) -> SpawnerCounters {
    let first = FIRST_SPAWNER_COUNTER + COUNTERS_PER_SPAWNER * index;
    SpawnerCounters {
        waiting: first,
        first_slot: first + 1,
        first_id: first + 2,
        ended: first + 3,
    }
}

/// What the Init rules reaching `birth` write, without what its spawner writes in `spawn`,
/// which comes first.
fn init_compositions(birth: &Birth, spawner: NodeId) -> BTreeMap<AttributeKey, Composition> {
    (birth.compositions.iter())
        .map(|(key, composition)| {
            let set = match composition.set {
                Some(Writer::Rule(_, StageKind::Init)) => composition.set,
                Some(Writer::Rule(..) | Writer::Column(_)) | None => None,
            };
            let others = |ids: &[NodeId]| -> Vec<NodeId> {
                ids.iter().copied().filter(|id| *id != spawner).collect()
            };
            let composition = Composition {
                set,
                multiply: others(&composition.multiply),
                add: others(&composition.add),
            };
            (key.clone(), composition)
        })
        .collect()
}
