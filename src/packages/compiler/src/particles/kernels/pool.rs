//! The kernels of a pool: per step, the emit kernel deciding each spawner's births, a spawning
//! kernel per spawner, and the update over the alive list, ending with the kill rules; the
//! kernel pushing the slots a pool grew by onto its dead stack; and the gather of its output
//! Table. A pool's counters hold `PoolCounter`'s, read back to grow it and to finish, then the
//! next `element_id`, then each spawner's births waiting for a slot, its last births' range and
//! whether it ended.

use super::{Entry, Kernel, Purpose, compose_kernel, local_name, stages, update_stages};
use crate::particles::{
    AttributeKey, Birth, Composition, ParticleSystemPlan, RuleInstance, SpawnSource, StageKind,
    Storage, SystemSource, Writer, attribute_wgsl_type,
};

use runtime::NodeId;
use runtime::operations::prelude::PoolCounter;
use slots::{ElementRole, Encoding};
use std::collections::BTreeMap;
use strum::EnumCount;
use utils::{OptionExt, Result};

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

/// The births of each spawner, in the order the emit kernel serves them.
pub fn spawner_births(plan: &ParticleSystemPlan) -> Vec<&Birth> {
    (plan.births.iter())
        .filter(|birth| matches!(birth.source, SpawnSource::Spawner(_)))
        .collect()
}

/// The emit kernel, one invocation: each spawner in order asks for its `emit_count` and the
/// births still waiting, given as many free slots as are left, the rest kept waiting - never
/// dropped. A spawner's end is sticky: the step its `ended` first holds still emits its count,
/// then neither stage runs again, its waiting births still born, until a restart forgets the
/// pool. Each gets its range of the dead stack and of `element_id`s, and its births, which
/// dispatch its spawning kernel; then the counters read back: the slots in use, the births
/// waiting, whether the system finished, and its capacity.
pub fn emit_kernel(source: &SystemSource, plan: &ParticleSystemPlan) -> Result<Kernel> {
    let births = spawner_births(plan);
    let called = (births.iter())
        .flat_map(|birth| {
            let id = birth.source.id();
            [(id, StageKind::EmitCount), (id, StageKind::Ended)]
        })
        .collect();
    compose_kernel(
        source,
        plan,
        Purpose::Emit {
            spawners: births.len(),
        },
        &called,
        |entry| entry.emit_wgsl(),
    )
}

/// The spawning kernel of the spawner at `index` among `spawner_births`, one invocation per
/// birth: each takes its free slot, its `element_id`, runs the spawner's `spawn` then the Init
/// rules reaching it, stores every attribute and appends its slot to the alive list.
pub fn spawn_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    index: usize,
) -> Result<Kernel> {
    let birth = birth_of_spawner(plan, index)?;
    let called = std::iter::once((birth.source.id(), StageKind::Spawn))
        .chain(stages(&birth.init_order, StageKind::Init))
        .collect();
    compose_kernel(source, plan, Purpose::Spawn, &called, |entry| {
        entry.spawn_wgsl(index)
    })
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

/// A gather kernel's WGSL, and for each attribute it gathers, the binding of the attribute's
/// slots and of the column it writes.
pub struct GatherKernel {
    pub wgsl: String,
    pub columns: Vec<(AttributeKey, String, String)>,
}

/// The kernel gathering the slots of each of `attributes` - each with its encoding - through the
/// alive list into compact columns, one invocation per living particle, so the output Table's
/// columns hold its living particles alone.
pub fn gather_kernel(
    attributes: &[(AttributeKey, Encoding)],
    rules: &[&RuleInstance],
) -> Result<GatherKernel> {
    let mut wgsl = format!(
        "@group(0) @binding(0) var<storage, read> {ALIVE_COUNT}: u32;\n@group(0) @binding(1) var<storage, read> {ALIVE}: array<u32>;\n"
    );
    let mut body = String::new();
    let mut columns = Vec::new();
    for (index, (key, encoding)) in attributes.iter().enumerate() {
        let local = local_name(key, rules)?;
        let (attribute, column) = (format!("attribute_{local}"), format!("column_{local}"));
        let ty = attribute_wgsl_type(*encoding)?;
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {attribute}: array<{ty}>;\n@group(0) @binding({}) var<storage, read_write> {column}: array<{ty}>;\n",
            2 * index + 2,
            2 * index + 3
        );
        body += &format!("    {column}[index] = {attribute}[slot];\n");
        columns.push((key.clone(), attribute, column));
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
    Ok(GatherKernel { wgsl, columns })
}

/// The pool's bindings a kernel of `purpose` declares, after its attributes': each name, access
/// and type.
pub(super) fn pool_bindings(purpose: Purpose) -> Vec<(String, &'static str, &'static str)> {
    let binding = |name: &str, access, ty| (name.to_owned(), access, ty);
    match purpose {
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
            }
            bindings
        }
        Purpose::Spawn => vec![
            binding(BIRTHS, "read", "u32"),
            binding(COUNTERS, "read", "array<u32>"),
            binding(DEAD, "read", "array<u32>"),
            binding(ALIVE, "read_write", "array<u32>"),
            binding(ALIVE_COUNT, "read_write", "atomic<u32>"),
        ],
        Purpose::Emit { spawners } => {
            let mut bindings = vec![
                binding(ALIVE_COUNT, "read", "u32"),
                binding(DEAD, "read", "array<u32>"),
                binding(DEAD_COUNT, "read_write", "u32"),
                binding(COUNTERS, "read_write", "array<u32>"),
            ];
            bindings
                .extend((0..spawners).map(|index| (births_binding(index), "read_write", "u32")));
            bindings
        }
    }
}

fn birth_of_spawner(plan: &ParticleSystemPlan, index: usize) -> Result<&Birth> {
    spawner_births(plan)
        .get(index)
        .copied()
        .with_internal_context(|| format!("no spawner {index} in the system"))
}

impl Entry<'_> {
    fn emit_wgsl(&self) -> Result<String> {
        let mut body = format!(
            "    var free = min({DEAD_COUNT} + parameters.{GROWN_BY}, arrayLength(&{DEAD}));
    var births_total = 0u;
    var waiting = 0u;
    var all_ended = true;
"
        );
        for (index, birth) in spawner_births(self.plan).iter().enumerate() {
            let id = birth.source.id();
            let counters = spawner_counters(index);
            let births = births_binding(index);
            // Called only until it ended.
            let mut running = String::new();
            let emitted = self.call(id, StageKind::EmitCount, &mut running)?;
            running += &format!("    emitted{index} = {emitted};\n");
            // Without the stage, it never ends.
            if self.rule(id)?.rule.stage(StageKind::Ended).is_some() {
                let ended = self.call(id, StageKind::Ended, &mut running)?;
                running += &format!(
                    "    if {ended} {{ {COUNTERS}[{}] = 1u; }}\n",
                    counters.ended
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
        body += &format!(
            "    {DEAD_COUNT} = free;
    {COUNTERS}[{}] = {ALIVE_COUNT} + births_total;
    {COUNTERS}[{}] = waiting;
    {COUNTERS}[{}] = select(0u, 1u, all_ended && {ALIVE_COUNT} == 0u && births_total == 0u && waiting == 0u);
    {COUNTERS}[{}] = arrayLength(&{DEAD});
",
            PoolCounter::InUse.index(),
            PoolCounter::Waiting.index(),
            PoolCounter::Finished.index(),
            PoolCounter::Capacity.index(),
        );
        Ok(format!(
            "@compute @workgroup_size(1)\nfn main() {{\n{body}}}\n"
        ))
    }

    fn spawn_wgsl(&self, index: usize) -> Result<String> {
        let birth = birth_of_spawner(self.plan, index)?;
        let spawner = birth.source.id();
        let counters = spawner_counters(index);
        let mut body = format!(
            "    let slot = {DEAD}[{COUNTERS}[{}] + index];\n",
            counters.first_slot
        );
        for attribute in &self.plan.attributes {
            let local = local_name(&attribute.key, self.rules)?;
            let value = match &attribute.key {
                AttributeKey::Role(ElementRole::Id) => {
                    format!("{COUNTERS}[{}] + index", counters.first_id)
                }
                AttributeKey::Role(_) | AttributeKey::Custom(..) => self.default_wgsl(attribute)?,
            };
            body += &format!("    var {local} = {value};\n");
        }
        if self.rule(spawner)?.rule.stage(StageKind::Spawn).is_some() {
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
        // One death, whatever killed the particle: the built-in death, or a kill rule.
        // TODO(Particles) the death-events Table (9c) appends here, every death alike.
        if self.plan.dies_of_age || !self.plan.kills.is_empty() {
            let of_age = match self.plan.dies_of_age {
                true => "age >= lifetime",
                false => "false",
            };
            body += &format!("    var dies = {of_age};\n");
            for id in &self.plan.kills {
                let killed = self.call(*id, StageKind::Kill, &mut body)?;
                body += &format!("    dies = dies || {killed};\n");
            }
            body += &format!(
                "    if dies {{
        {DEAD}[atomicAdd(&{DEAD_COUNT}, 1u)] = slot;
        return;
    }}
"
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
                Some(Writer::Rule(..) | Writer::Population(_)) | None => None,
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
