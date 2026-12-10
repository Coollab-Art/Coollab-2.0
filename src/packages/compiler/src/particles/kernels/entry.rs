use super::{
    ALIVE, ROW_COUNT, SET_LIFTED_POSITION, SPREAD_ENTRY_WGSL, UpdatePart, converted_wgsl,
    local_name, population_birth,
};
use crate::particles::filter::{CONDITION, source_test};
use crate::particles::generated::{RandomSeed, random_seed_wgsl};
use crate::particles::grid::{
    GRID_CELL_AROUND, GRID_CELL_OF, GRID_CELL_SIZE, GRID_HASH, GRID_RANGES, GRID_SLOTS,
    GRID_SORTED_POSITIONS, cell_count_around,
};
use crate::particles::system_plan::{attribute_key, source_hash, stage_written_members};
use crate::particles::{
    AttributeKey, Birth, Composition, Derived, Dimension, Field, Mode, NeighborReach,
    ParticleSystemPlan, RuleInstance, SimulationRole, Stage, StageMember, StageOutput,
    StageParameter, Storage, Writer, attribute_wgsl_type, force_encoding, role_code_encoding,
};
use crate::particles::{ParticleShape, is_filtered};
use crate::wgsl_composer::{PartNames, WrittenNames};
use runtime::UiNodePath;
use slots::Compose;
use slots::{DeclaredEncoding, ElementRole, Encoding, SlotId, Whose};
use std::collections::{BTreeMap, HashMap, HashSet};
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The local holding where the integration put the particle, which the velocity is derived from
/// in an update not cut.
const PREDICTED_POSITION: &str = "predicted_position";

pub(super) struct Entry<'a> {
    pub(super) dimension: Dimension,
    /// What a stage's parameter playing `frame_delta` is passed.
    pub(super) frame_delta_wgsl: &'static str,
    /// What a stage's parameter playing `particle_shape` is passed, as its index.
    pub(super) shape: ParticleShape,
    pub(super) random_seed: &'a RandomSeed,
    pub(super) plan: &'a ParticleSystemPlan,
    pub(super) rules: &'a [&'a RuleInstance<'a>],
    pub(super) parts: &'a HashMap<UiNodePath, (usize, PartNames)>,
    /// The part of the condition of each rule whose filter has one.
    pub(super) conditions: &'a HashMap<UiNodePath, PartNames>,
    /// The part of each function lifted into an input of a rule
    /// (`add_lifted_at_particle_position`), by the rule, then by the input's slot.
    pub(super) lifts: &'a HashMap<UiNodePath, Vec<(SlotId, PartNames)>>,
    /// The particle's position, as the rules' code reads it, which a lifted function is called
    /// at; `None` in a kernel running no particle.
    pub(super) particle_position: Option<String>,
    pub(super) written: &'a WrittenNames<'a>,
    pub(super) attribute_bindings: &'a [(AttributeKey, String)],
    pub(super) neighbor_bindings: &'a [(AttributeKey, String)],
    pub(super) next_neighbor_bindings: &'a [(AttributeKey, String)],
    pub(super) column_bindings: &'a [(AttributeKey, String)],
}

impl Entry<'_> {
    /// A fixed population's update `part`, one particle per invocation.
    pub(super) fn update_wgsl(&self, part: UpdatePart) -> Result<String> {
        let (mut body, slot) = self.slot_variable(part)?;
        body += &self.loads(slot)?;
        let (stages, changed) = self.update_stages(part, slot)?;
        body += &stages;
        body += &self.stores(&changed, slot)?;
        body += &self.next_neighbor_copies()?;
        self.entry_point(&body)
    }

    /// The statements binding the slot of the particle the invocation `index` of the update's
    /// `part` updates, and the name of the variable holding it: the slot the grid sorted at
    /// `index` after the cut, else a fixed population's row `index`, or a pool's slot `index` in
    /// its alive list.
    pub(super) fn slot_variable(&self, part: UpdatePart) -> Result<(String, &'static str)> {
        if part.is_after_the_cut() {
            let slots = self.written.prelude_item(GRID_SLOTS)?;
            return Ok((format!("    let slot = {slots}[index];\n"), "slot"));
        }
        Ok(match self.plan.mode {
            Mode::Fixed => (String::new(), "index"),
            Mode::Pool => (format!("    let slot = {ALIVE}[index];\n"), "slot"),
        })
    }

    /// What the update's `part` runs on the locals of the particle whose slot the variable
    /// `slot_variable` holds, in the order `UpdatePart` says, and the attributes it changes.
    pub(super) fn update_stages(
        &self,
        part: UpdatePart,
        slot_variable: &str,
    ) -> Result<(String, Changed)> {
        // The aliases are gone from the written parts: naga resolves them.
        let mut body = String::new();
        let mut changed = HashSet::new();
        if let Some((_, grid)) = part.grid(self.plan) {
            let neighbors = NeighborReads {
                bindings: self.neighbor_bindings,
                at: "sorted",
            };
            // Where the grid sorted the particle, which a pass before may have moved it from.
            let walked_from = if part.is_after_the_cut() {
                self.grid_sorted_position()?
            } else {
                "position".to_owned()
            };
            let walk = Walk {
                slot_variable,
                walked_from: &walked_from,
            };
            body += &self.traversal(&grid.rules, SimulationRole::Interact, &neighbors, &walk)?;
        }
        if part.predicts() {
            let (start_constraints, moved) = self.start_constraints()?;
            body += &start_constraints;
            changed.extend(moved);
            let (prediction, predicted) = self.prediction()?;
            body += &prediction;
            changed.extend(predicted);
            // Cut, the grid's copy stands in for it (`velocity_derivation`).
            if self.plan.derive_velocity && part == UpdatePart::Whole {
                body += &format!("    let {PREDICTED_POSITION} = position;\n");
            }
        }
        if part.constrains() {
            let mut constraints = String::new();
            for id in &self.plan.constraints {
                let output = self.call(id, SimulationRole::Constraint, &mut constraints)?;
                let (assigned, written) =
                    self.assign_outputs(id, SimulationRole::Constraint, &output)?;
                constraints += &assigned;
                changed.extend(written);
            }
            // Cut, the update runs a kernel per iteration instead (`UpdateKernels::passes`).
            let iterations = self.plan.iterations.get();
            if part == UpdatePart::Whole && iterations > 1 && !constraints.is_empty() {
                constraints = format!(
                    "    for (var iteration = 0u; iteration < {iterations}u; iteration++) {{\n{constraints}    }}\n"
                );
            }
            body += &constraints;
        }
        if self.plan.derive_velocity && part.ends_the_update() {
            body += &self.velocity_derivation(part)?;
            changed.insert(AttributeKey::Role(ElementRole::Velocity));
        }
        if part.ends_the_update() {
            body += &self.evolve()?;
            changed.extend(self.plan.evolve_compositions.keys().cloned());
            // A derived attribute stored is the product of its parts as the step leaves them.
            changed.extend(Derived::iter().map(AttributeKey::Derived));
        }
        let changed = match part {
            UpdatePart::Whole => Changed::Every,
            UpdatePart::Prediction
            | UpdatePart::IntermediateConstraints
            | UpdatePart::LastConstraints => Changed::Only(changed),
        };
        Ok((body, changed))
    }

    /// The statement changing the velocity by how far the constraints moved the particle from
    /// where the integration predicted it, over the step, as position-based dynamics derives it.
    fn velocity_derivation(&self, part: UpdatePart) -> Result<String> {
        let predicted = if part.is_after_the_cut() {
            // The passes leave the grid's copy as the prediction wrote it.
            self.grid_sorted_position()?
        } else {
            PREDICTED_POSITION.to_owned()
        };
        // A step of no duration moves nothing it could take a speed from.
        Ok(format!(
            "    if parameters.dt > 0.0 {{ velocity += (position - {predicted}) / parameters.dt; }}\n"
        ))
    }

    /// The position the grid sorted the particle at: where the prediction put it, after the cut.
    fn grid_sorted_position(&self) -> Result<String> {
        Ok(format!(
            "{}[index]",
            self.written.prelude_item(GRID_SORTED_POSITIONS)?
        ))
    }

    /// The hard constraints reading no neighbour, on the position the step starts from, and the
    /// attributes they change: only the position (`ParticleSystemPlan::start_constraints`), their
    /// other writes applied once, after the integration.
    fn start_constraints(&self) -> Result<(String, Vec<AttributeKey>)> {
        let position = AttributeKey::Role(ElementRole::Position);
        let mut body = String::new();
        let mut changed = Vec::new();
        for id in &self.plan.start_constraints {
            let output = self.call(id, SimulationRole::Constraint, &mut body)?;
            let (assigned, written) =
                self.assign_outputs_where(id, SimulationRole::Constraint, &output, |key| {
                    *key == position
                })?;
            body += &assigned;
            changed.extend(written);
        }
        if body.is_empty() {
            return Ok((body, changed));
        }
        // In a block of its own: the constraints after the integration bind their results by the
        // same names.
        Ok((format!("    {{\n{body}    }}\n"), changed))
    }

    /// Every rule's forces summed, then the integration and the aging, and the attributes they
    /// change.
    fn prediction(&self) -> Result<(String, Vec<AttributeKey>)> {
        let vec = attribute_wgsl_type(force_encoding(self.dimension))?;
        let mut body = format!("    var force = {vec}();\n");
        let mut force_outputs = Vec::new();
        for id in &self.plan.forces {
            let output = self.call(id, SimulationRole::Force, &mut body)?;
            let member = (self.rule(id)?.declaration)
                .written_members(SimulationRole::Force)
                .iter()
                .find(|member| member.field == Field::Force)
                .with_internal_context(|| format!("{id}'s force returns no force"))?;
            let force = self.written_value(id, SimulationRole::Force, member, &output)?;
            body += &output.when_passed(format!("force += {force};"));
            force_outputs.push((id.clone(), output));
        }
        body += &self.compose_all(
            &self.plan.force_compositions,
            SimulationRole::Force,
            &force_outputs,
        )?;
        let mut changed: Vec<AttributeKey> = self.plan.force_compositions.keys().cloned().collect();
        if self.plan.integrate {
            if !self.plan.forces.is_empty() {
                body += "    velocity += force * parameters.dt;\n";
                changed.push(AttributeKey::Role(ElementRole::Velocity));
            }
            body += "    position += velocity * parameters.dt;\n";
            changed.push(AttributeKey::Role(ElementRole::Position));
        }
        if self.plan.advance_age {
            body += "    age += parameters.dt;\n";
            changed.push(AttributeKey::Role(ElementRole::Age));
        }
        Ok((body, changed))
    }

    /// Each attribute a pass of the constraints before the last changed of those neighbours read,
    /// stored into its fresh copy at the particle's index in the grid's order, for the next pass
    /// to read (`UpdatePart::IntermediateConstraints`).
    pub(super) fn next_neighbor_copies(&self) -> Result<String> {
        let mut copies = String::new();
        for (key, name) in self.next_neighbor_bindings {
            copies += &format!(
                "    {}[index] = {};\n",
                self.written.prelude_item(name)?,
                self.attribute_read_wgsl(key)?
            );
        }
        Ok(copies)
    }

    /// Each particle's first value of `seeded`: from its population's columns, the row's index as
    /// its id when the population has none, each other attribute's default, then the Init rules
    /// reaching it.
    pub(super) fn seed_wgsl(&self, birth: &Birth, seeded: &AttributeKey) -> Result<String> {
        let mut body = String::new();
        for attribute in self
            .plan
            .attributes
            .iter()
            .filter(|attribute| has_local(attribute))
        {
            let local = local_name(&attribute.key, self.rules)?;
            let column = self.column(&attribute.key)?;
            let value = match (column, &attribute.key) {
                (Some(column), _) => column,
                (None, AttributeKey::Role(ElementRole::Id)) => "index".to_owned(),
                (None, _) => self.default_wgsl(attribute)?,
            };
            body += &format!("    var {local} = {value};\n");
        }
        body +=
            &self.ordered_stage(&birth.init_order, &birth.compositions, SimulationRole::Init)?;
        body += &format!(
            "    {}[index] = {};\n",
            self.binding(seeded)?,
            self.attribute_read_wgsl(seeded)?
        );
        self.entry_point(&body)
    }

    /// The compute entry point running `body` once per particle of a fixed population, `index`
    /// being the particle's: the invocations past the last particle return at once. Bound by the
    /// population's count, which a Table counted on the GPU (`HirImagePixels`'s) knows only
    /// there: its buffers' lengths are then their capacity.
    fn entry_point(&self, body: &str) -> Result<String> {
        Ok(format!(
            "{SPREAD_ENTRY_WGSL}    if index >= {ROW_COUNT} {{ return; }}
{body}}}
"
        ))
    }

    /// Each attribute's local, loaded from its buffer at the index `at` names, or folded to its
    /// default.
    pub(super) fn loads(&self, at: &str) -> Result<String> {
        let mut loads = String::new();
        for attribute in self
            .plan
            .attributes
            .iter()
            .filter(|attribute| has_local(attribute))
        {
            let local = local_name(&attribute.key, self.rules)?;
            let value = match attribute.storage {
                Storage::Folded => self.default_wgsl(attribute)?,
                Storage::ReadOnly | Storage::ReadWrite => {
                    format!("{}[{at}]", self.binding(&attribute.key)?)
                }
            };
            loads += &format!("    var {local} = {value};\n");
        }
        Ok(loads)
    }

    /// The value of `key` a stage, a filter or a store reads: its local, or for a derived
    /// attribute, its value computed from its parts' locals as they are now.
    pub(super) fn attribute_read_wgsl(&self, key: &AttributeKey) -> Result<String> {
        match key {
            AttributeKey::Derived(derived) => {
                let [first, second] = derived.parts();
                Ok(derived.wgsl([
                    local_name(&first, self.rules)?,
                    local_name(&second, self.rules)?,
                ]))
            }
            AttributeKey::Role(_)
            | AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::SizePart(_) => local_name(key, self.rules),
        }
    }

    pub(super) fn default_wgsl(&self, attribute: &crate::particles::Attribute) -> Result<String> {
        match &attribute.key {
            AttributeKey::Role(_) | AttributeKey::SizePart(_) | AttributeKey::Derived(_) => {
                attribute.key.default_wgsl(self.dimension)
            }
            // A particle of no Table copying the column holds zero.
            AttributeKey::Custom(..) | AttributeKey::Column(_) => {
                Ok(format!("{}()", attribute_wgsl_type(attribute.encoding)?))
            }
            // Folded in a fixed population only, whose particles are all its population's: a
            // pool keeps it whenever a filter tests it.
            AttributeKey::Source => match self.plan.mode {
                Mode::Fixed => Ok(format!(
                    "{}u",
                    source_hash(population_birth(self.plan)?.source.id())
                )),
                Mode::Pool => Err(internal_error!("a pool's hidden source folded")),
            },
        }
    }

    /// Each read-write attribute of `changed`, stored into its buffer at the index `at` names.
    pub(super) fn stores(&self, changed: &Changed, at: &str) -> Result<String> {
        let mut stores = String::new();
        for attribute in &self.plan.attributes {
            let is_changed = match changed {
                Changed::Every => true,
                Changed::Only(changed) => changed.contains(&attribute.key),
            };
            if attribute.storage != Storage::ReadWrite || !is_changed {
                continue;
            }
            stores += &format!(
                "    {}[{at}] = {};\n",
                self.binding(&attribute.key)?,
                self.attribute_read_wgsl(&attribute.key)?
            );
        }
        Ok(stores)
    }

    /// Each rule of `rules`' sum of what its stage `stage` returns over the particle's neighbours,
    /// in `neighbors<index>`: one walk of the cells around the particle in the grid (`grid.rs`),
    /// each rule taking the neighbours within its own reach, read as `neighbors` says, as `walk`
    /// says.
    // TODO(Particles) a filtered neighbour rule traverses for every particle, its filter tested
    // only on the stage taking its sum.
    fn traversal(
        &self,
        rules: &[UiNodePath],
        stage: SimulationRole,
        neighbors: &NeighborReads,
        walk: &Walk,
    ) -> Result<String> {
        let mut declarations = String::new();
        let mut interactions = String::new();
        for id in rules {
            let (declaration, interaction) = self.interaction(id, stage, neighbors)?;
            declarations += &declaration;
            interactions += &interaction;
        }
        let position =
            self.neighbor_attribute_wgsl(&AttributeKey::Role(ElementRole::Position), neighbors)?;
        let per_neighbor = format!(
            "                let offset = {position} - position;
                let distance_squared = dot(offset, offset);
{interactions}"
        );
        Ok(declarations + &self.cell_walk(&per_neighbor, walk)?)
    }

    /// The rule `id`'s part of a traversal: the declarations of its sum, `neighbors<index>`, and
    /// of its reach; then the block adding what its stage `stage` returns for a neighbour within
    /// its reach.
    fn interaction(
        &self,
        id: &UiNodePath,
        stage: SimulationRole,
        neighbors: &NeighborReads,
    ) -> Result<(String, String)> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let (neighbor_rule, reflected) = (rule.reflected.neighbors.as_ref())
            .zip(rule.reflected.stage(stage))
            .with_internal_context(|| format!("{id} reads no neighbours"))?;
        let reach = match &neighbor_rule.reach {
            NeighborReach::Radius(radius) => {
                format!(
                    "max({}(), 0.0)",
                    self.written.part_item(part, radius.as_str())?
                )
            }
            // The cell size, as large as the largest extent alive (`grid.rs`): the rule tells
            // whether the shapes touch.
            NeighborReach::Touching => self.cell_size_wgsl()?,
        };
        let mut declaration = format!(
            "    var neighbors{index} = {}();\n    let reach{index} = {reach};\n",
            self.written.part_item(part, &neighbor_rule.sum.name)?,
        );
        // One stream over every neighbour, in the grid's order, which is the same each run.
        let (rng, seed) = self.random_state(id, reflected, *index)?;
        declaration.push_str(&seed);
        declaration.push_str(&self.set_lifted_positions_wgsl(id, reflected)?);
        let arguments = self.stage_arguments(rule, reflected, *index, &rng, Some(neighbors))?;
        let mut sums = String::new();
        for field in &neighbor_rule.sum.fields {
            let member = self
                .written
                .part_member(part, &neighbor_rule.sum.name, field)?;
            sums += &format!(
                "                    neighbors{index}.{member} += interacted{index}.{member};\n"
            );
        }
        let block = format!(
            "                if distance_squared < reach{index} * reach{index} {{
                    let interacted{index} = {function}({arguments});
{sums}                }}
",
            function = self.written.part_item(part, &reflected.function_name)?,
            arguments = arguments.join(", "),
        );
        Ok((declaration, block))
    }

    /// The walk `walk` over every other particle in the cells around the particle's in the grid,
    /// each cell once whatever their hashes, running `per_neighbor` for each, `other` its slot and
    /// `sorted` its index in the grid's order.
    fn cell_walk(&self, per_neighbor: &str, walk: &Walk) -> Result<String> {
        let Walk {
            slot_variable,
            walked_from,
        } = walk;
        let cells = cell_count_around(self.dimension);
        let item = |name| self.written.prelude_item(name);
        Ok(format!(
            "    {{
        let cell = {cell_of}({walked_from}, {cell_size});
        var visited: array<u32, {cells}>;
        for (var around = 0u; around < {cells}u; around++) {{
            let hash = {hash}({around_fn}(cell, around));
            var seen = false;
            for (var earlier = 0u; earlier < around; earlier++) {{
                seen = seen || visited[earlier] == hash;
            }}
            visited[around] = hash;
            if seen {{ continue; }}
            let end = {ranges}[2u * hash + 1u];
            for (var sorted = {ranges}[2u * hash]; sorted < end; sorted++) {{
                let other = {slots}[sorted];
                if other == {slot_variable} {{ continue; }}
{per_neighbor}            }}
        }}
    }}
",
            cell_of = item(GRID_CELL_OF)?,
            cell_size = self.cell_size_wgsl()?,
            hash = item(GRID_HASH)?,
            around_fn = item(GRID_CELL_AROUND)?,
            ranges = item(GRID_RANGES)?,
            slots = item(GRID_SLOTS)?,
        ))
    }

    /// The grid's cell size, which its buffer holds as the bits of an `f32` (`grid.rs`).
    fn cell_size_wgsl(&self) -> Result<String> {
        Ok(format!(
            "bitcast<f32>({}[0])",
            self.written.prelude_item(GRID_CELL_SIZE)?
        ))
    }

    /// The value of `field` at a neighbour, read as `neighbors` says, in the encoding `declared`
    /// says `rule` reads it in.
    fn neighbor_field_wgsl(
        &self,
        rule: &RuleInstance,
        field: &Field,
        declared: &DeclaredEncoding,
        neighbors: &NeighborReads,
    ) -> Result<String> {
        match field {
            Field::Derived(derived) => {
                let [first, second] = derived.parts();
                Ok(derived.wgsl([
                    self.neighbor_attribute_wgsl(&first, neighbors)?,
                    self.neighbor_attribute_wgsl(&second, neighbors)?,
                ]))
            }
            Field::Role(_) | Field::SizePart(_) | Field::Custom(_) => {
                let key = (attribute_key(&rule.id, field))
                    .internal_context("every field but `force` is an attribute")?;
                let read = self.neighbor_attribute_wgsl(&key, neighbors)?;
                self.as_code_reads(&key, declared, &read)
            }
            Field::Force => Err(internal_error!("a neighbour's `force` read")),
        }
    }

    /// `key` at a neighbour: read from the binding `neighbors` gives it, or folded to its
    /// default.
    fn neighbor_attribute_wgsl(
        &self,
        key: &AttributeKey,
        neighbors: &NeighborReads,
    ) -> Result<String> {
        let attribute = self.plan.attribute(key)?;
        match attribute.storage {
            Storage::Folded => self.default_wgsl(attribute),
            Storage::ReadOnly | Storage::ReadWrite => {
                let name = (neighbors.bindings.iter())
                    .find(|(candidate, _)| candidate == key)
                    .map(|(_, name)| name.as_str())
                    .with_internal_context(|| format!("a neighbour's {key:?}, unbound"))?;
                Ok(format!(
                    "{}[{}]",
                    self.written.prelude_item(name)?,
                    neighbors.at
                ))
            }
        }
    }

    /// `evolve` in order, each attribute composed once its last writer ran, so the rules reading
    /// it after see it composed.
    fn evolve(&self) -> Result<String> {
        self.ordered_stage(
            &self.plan.evolve_order,
            &self.plan.evolve_compositions,
            SimulationRole::Evolve,
        )
    }

    /// The rules of stage `kind` in `order`, each attribute composed once its last writer ran.
    pub(super) fn ordered_stage(
        &self,
        order: &[UiNodePath],
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: SimulationRole,
    ) -> Result<String> {
        let mut body = String::new();
        let mut outputs = Vec::new();
        let last_writer: HashMap<&AttributeKey, UiNodePath> = (compositions.iter())
            .filter_map(|(key, composition)| {
                let writers = writer_ids(composition, kind);
                let last = order.iter().rev().find(|id| writers.contains(id))?;
                Some((key, last.clone()))
            })
            .collect();
        for id in order {
            let output = self.call(id, kind, &mut body)?;
            outputs.push((id.clone(), output));
            for (key, composition) in compositions {
                if last_writer.get(key) == Some(id) {
                    body += &self.compose(key, composition, kind, &outputs)?;
                }
            }
        }
        Ok(body)
    }

    fn compose_all(
        &self,
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: SimulationRole,
        outputs: &[(UiNodePath, Called)],
    ) -> Result<String> {
        let mut body = String::new();
        for (key, composition) in compositions {
            body += &self.compose(key, composition, kind, outputs)?;
        }
        Ok(body)
    }

    /// `key`'s writes in stage `kind`: the Set, then each Multiply, then each Add.
    fn compose(
        &self,
        key: &AttributeKey,
        composition: &Composition,
        kind: SimulationRole,
        outputs: &[(UiNodePath, Called)],
    ) -> Result<String> {
        // Each write counts only for a particle its writer's filter passed.
        let write = |id: &UiNodePath, mode: Compose| -> Result<String> {
            let output = (outputs.iter())
                .find(|(writer, _)| writer == id)
                .map(|(_, output)| output)
                .with_internal_context(|| format!("no output of {id} to compose {key:?}"))?;
            let (_, member) = (stage_written_members(self.rule(id)?.declared(), kind).into_iter())
                .find(|(written, _)| written == key)
                .with_internal_context(|| format!("{id}'s {kind} writes no {key:?}"))?;
            let value = self.written_value(id, kind, &member, output)?;
            Ok(output.when_passed(self.write_statement(key, &member.encoding, mode, &value)?))
        };
        let mut body = String::new();
        if let Some(Writer::Rule(id, _)) = &composition.set {
            body += &write(id, Compose::Set)?;
        }
        for id in &composition.multiply {
            body += &write(id, Compose::Multiply)?;
        }
        for id in &composition.add {
            body += &write(id, Compose::Add)?;
        }
        Ok(body)
    }

    /// The statement composing `written`, what a rule wrote of `key` in the encoding `declared`
    /// says, onto `key`'s local as `mode` says: a local in another encoding
    /// (`Entry::stored_and_code_encodings`) is converted into it, combined, and converted back, so
    /// a rule's Multiply means what its author wrote.
    fn write_statement(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
        mode: Compose,
        written: &str,
    ) -> Result<String> {
        let local = local_name(key, self.rules)?;
        let operator = match mode {
            Compose::Set => None,
            Compose::Multiply => Some("*"),
            Compose::Add => Some("+"),
        };
        Ok(
            match (self.stored_and_code_encodings(key, declared)?, operator) {
                (None, None) => format!("{local} = {written};"),
                (None, Some(operator)) => format!("{local} {operator}= {written};"),
                (Some((stored, view)), None) => {
                    format!("{local} = {};", converted_wgsl(written, &view, &stored)?)
                }
                (Some((stored, view)), Some(operator)) => {
                    let combined = format!(
                        "{} {operator} {written}",
                        converted_wgsl(&local, &stored, &view)?
                    );
                    format!("{local} = {};", converted_wgsl(&combined, &view, &stored)?)
                }
            },
        )
    }

    /// `read`, a WGSL expression of `key` as it is stored, in the encoding `declared` says a rule
    /// reads it in.
    fn as_code_reads(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
        read: &str,
    ) -> Result<String> {
        match self.stored_and_code_encodings(key, declared)? {
            Some((stored, in_rule)) => converted_wgsl(read, &stored, &in_rule),
            None => Ok(read.to_owned()),
        }
    }

    /// The encodings `key` is stored in and a parameter or a member declaring `declared` reads or
    /// writes it in, when they differ: a role it declares another encoding of
    /// (`role_code_encoding`). `None` where they are one. Per parameter, never one hidden
    /// working encoding: see `305-Every Encoding Declared.md`.
    fn stored_and_code_encodings(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
    ) -> Result<Option<(Encoding, Encoding)>> {
        let AttributeKey::Role(role) = key else {
            return Ok(None);
        };
        let stored = role.stored_encoding(self.dimension);
        let view = role_code_encoding(*role, self.dimension, declared)?;
        Ok((stored != view).then_some((stored, view)))
    }

    /// A stage's writes, each composed in sequence onto the previous ones', and the attributes
    /// they write.
    pub(super) fn assign_outputs(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        output: &Called,
    ) -> Result<(String, Vec<AttributeKey>)> {
        self.assign_outputs_where(id, kind, output, |_| true)
    }

    /// A stage's writes of the attributes `keep` accepts, as `assign_outputs`.
    fn assign_outputs_where(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        output: &Called,
        keep: impl Fn(&AttributeKey) -> bool,
    ) -> Result<(String, Vec<AttributeKey>)> {
        let rule = self.rule(id)?;
        let mut body = String::new();
        let mut written = Vec::new();
        for (key, member) in stage_written_members(rule.declared(), kind) {
            if !keep(&key) || self.plan.attribute(&key).is_err() {
                continue;
            }
            let value = self.written_value(id, kind, &member, output)?;
            body += &output.when_passed(self.write_statement(
                &key,
                &member.encoding,
                member.compose,
                &value,
            )?);
            written.push(key);
        }
        Ok((body, written))
    }

    /// The WGSL arguments `stage` of `rule`, the `index`-th, is called with: its particle's fields
    /// read from the locals, its random state `rng`, its neighbours' sum; and inside a traversal
    /// of `neighbors`, the neighbour's fields.
    fn stage_arguments(
        &self,
        rule: &RuleInstance,
        stage: &Stage,
        index: usize,
        rng: &str,
        neighbors: Option<&NeighborReads>,
    ) -> Result<Vec<String>> {
        (stage.parameters.iter())
            .map(|parameter| match parameter {
                StageParameter::Field {
                    field,
                    of: Whose::Own,
                    encoding,
                } => self.own_field_wgsl(rule, field, encoding),
                StageParameter::Field {
                    field,
                    of: Whose::Other,
                    encoding,
                } => {
                    let neighbors = neighbors
                        .internal_context("a neighbour's field read outside a traversal")?;
                    self.neighbor_field_wgsl(rule, field, encoding, neighbors)
                }
                StageParameter::Rng => Ok(format!("&{rng}")),
                StageParameter::StepDuration => Ok(self.frame_delta_wgsl.to_owned()),
                StageParameter::ParticleShape => Ok(format!("{}u", self.shape.index())),
                // Summed by the traversal.
                StageParameter::NeighborSum => Ok(format!("neighbors{index}")),
            })
            .collect()
    }

    /// Calls `id`'s stage `kind` with its parameters read from the locals, binds its result, and
    /// for a stage its rule's filter decides, whether the particle passed it.
    pub(super) fn call(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        body: &mut String,
    ) -> Result<Called> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let stage = rule
            .reflected
            .stage(kind)
            .with_internal_context(|| format!("{id} has no stage {}", kind))?;
        let function = &stage.function_name;
        let (rng, seed) = self.random_state(id, stage, *index)?;
        let arguments = self.stage_arguments(rule, stage, *index, &rng, None)?;
        let output = format!("result{index}_{function}");
        body.push_str(&seed);
        body.push_str(&self.set_lifted_positions_wgsl(id, stage)?);
        body.push_str(&format!(
            "    let {output} = {}({});\n",
            self.written.part_item(part, function)?,
            arguments.join(", ")
        ));
        let passes = match self.filter_test(rule, kind)? {
            Some(test) => {
                let passes = format!("passes{index}_{function}");
                body.push_str(&format!("    let {passes} = {test};\n"));
                Some(passes)
            }
            None => None,
        };
        Ok(Called {
            result: output,
            passes,
        })
    }

    /// The statements evaluating the functions lifted into the inputs of the rule `id` that its
    /// `stage` reads, at the particle's position as it is now. An unsupported error in a kernel
    /// running no particle.
    fn set_lifted_positions_wgsl(&self, id: &UiNodePath, stage: &Stage) -> Result<String> {
        let parts = (self.lifts.get(id).into_iter().flatten())
            .filter(|(slot, _)| stage.reads.contains(slot))
            .map(|(_, part)| part)
            .collect::<Vec<_>>();
        if parts.is_empty() {
            return Ok(String::new());
        }
        let position = (self.particle_position.as_ref()).ok_or_else(|| {
            unsupported_error!("a function wired into an input a spawner's emission reads")
                .attach(id.clone())
        })?;
        (parts.iter())
            .map(|part| {
                Ok(format!(
                    "    {}({position});\n",
                    self.written.part_item(part, SET_LIFTED_POSITION)?
                ))
            })
            .collect()
    }

    /// Whether a particle passes `rule`'s filter for its stage `kind`, as a WGSL boolean over the
    /// locals: of one of its sources - besides on `init`, which joins only their births - and
    /// its condition holding. `None` when every particle passes.
    fn filter_test(&self, rule: &RuleInstance, kind: SimulationRole) -> Result<Option<String>> {
        if !is_filtered(kind) {
            return Ok(None);
        }
        let mut tests = Vec::new();
        if kind != SimulationRole::Init && !rule.filter.sources.is_empty() {
            let source = local_name(&AttributeKey::Source, self.rules)?;
            tests.push(source_test(&source, &rule.filter.sources));
        }
        if let Some(condition) = self.conditions.get(&rule.id) {
            let reads =
                (rule.filter).condition_reads(&self.plan.copied_columns(), self.dimension)?;
            let arguments = (reads.iter())
                .map(|(key, _)| self.attribute_read_wgsl(key))
                .collect::<Result<Vec<_>>>()?;
            tests.push(format!(
                "{}({})",
                self.written.part_item(condition, CONDITION)?,
                arguments.join(", ")
            ));
        }
        Ok((!tests.is_empty()).then(|| tests.join(" && ")))
    }

    /// The particle's `field`, read from its local, in the encoding `declared` says `rule` reads
    /// it in.
    fn own_field_wgsl(
        &self,
        rule: &RuleInstance,
        field: &Field,
        declared: &DeclaredEncoding,
    ) -> Result<String> {
        match field {
            Field::Force => Ok("force".to_owned()),
            Field::Role(_) | Field::Derived(_) | Field::SizePart(_) | Field::Custom(_) => {
                let key = (attribute_key(&rule.id, field))
                    .internal_context("every field but `force` is an attribute")?;
                let read = self.attribute_read_wgsl(&key)?;
                self.as_code_reads(&key, declared, &read)
            }
        }
    }

    /// The random state `id`'s `stage`, of the `index`-th part, is called with, and the statement
    /// declaring and seeding it, empty for a stage drawing none.
    fn random_state(
        &self,
        id: &UiNodePath,
        stage: &Stage,
        index: usize,
    ) -> Result<(String, String)> {
        let function = &stage.function_name;
        let rng = format!("rng{index}_{function}");
        let seed = if stage.takes_rng() {
            random_seed_wgsl(self.written, id, function, &rng, self.random_seed)?
        } else {
            String::new()
        };
        Ok((rng, seed))
    }

    /// What `id`'s stage `kind` writes.
    fn stage_output(&self, id: &UiNodePath, kind: SimulationRole) -> Result<&StageOutput> {
        (self.rule(id)?.reflected.stage(kind))
            .and_then(|stage| stage.output.as_ref())
            .with_internal_context(|| format!("{id}'s {kind} returns nothing"))
    }

    /// What `id`'s stage `kind`, called as `output`, wrote of its `member`, as a WGSL expression:
    /// its result, or a member of the struct it returned. What it writes is its declaration's
    /// (`RuleDeclaration::written_members`); only the struct its code returns is its reflection's.
    fn written_value(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        member: &StageMember,
        output: &Called,
    ) -> Result<String> {
        let (_, part) = self.part(id)?;
        Ok(match &self.stage_output(id, kind)?.struct_name {
            None => output.result.clone(),
            Some(struct_name) => format!(
                "{}.{}",
                output.result,
                self.written.part_member(part, struct_name, &member.name)?
            ),
        })
    }

    pub(super) fn rule(&self, id: &UiNodePath) -> Result<&RuleInstance<'_>> {
        (self.rules.iter().find(|rule| rule.id == *id).copied())
            .with_internal_context(|| format!("no rule {id} in the system"))
    }

    fn part(&self, id: &UiNodePath) -> Result<&(usize, PartNames)> {
        (self.parts.get(id)).with_internal_context(|| format!("no part composed for {id}"))
    }

    /// The written name of the buffer of `key`'s slots.
    pub(super) fn binding(&self, key: &AttributeKey) -> Result<&str> {
        let name = (self.attribute_bindings.iter())
            .find(|(candidate, _)| candidate == key)
            .map(|(_, name)| name.as_str())
            .with_internal_context(|| format!("{key:?} has no buffer"))?;
        self.written.prelude_item(name)
    }

    /// The read of the Table's column giving `key` at the row `index`, if the kernel binds one.
    pub(super) fn column(&self, key: &AttributeKey) -> Result<Option<String>> {
        let Some((_, name)) = (self.column_bindings.iter()).find(|(candidate, _)| candidate == key)
        else {
            return Ok(None);
        };
        Ok(Some(format!("{}[index]", self.written.prelude_item(name)?)))
    }
}

/// Whose neighbours a traversal walks: the particle whose slot the variable `slot_variable`
/// holds, from the cell `walked_from`, a position, falls in.
struct Walk<'a> {
    slot_variable: &'a str,
    walked_from: &'a str,
}

/// What a part of the update changes, which it stores.
pub(super) enum Changed {
    Every,
    Only(HashSet<AttributeKey>),
}

/// Where a traversal of the grid reads its neighbours' attributes: each from its binding, at the
/// index `at` names. The kernel never writes them, so every neighbour is read as the grid, or the
/// pass of the constraints before, left it.
struct NeighborReads<'a> {
    bindings: &'a [(AttributeKey, String)],
    at: &'a str,
}

/// What a kernel's entry point binds of a stage it called (`Entry::call`).
pub(super) struct Called {
    /// The binding of what it returned.
    pub(super) result: String,
    /// The binding of whether the particle passed its rule's filter; `None` when every particle
    /// does.
    passes: Option<String>,
}

impl Called {
    /// The statement `statement`, run only for a particle that passed the filter.
    pub(super) fn when_passed(&self, statement: String) -> String {
        match &self.passes {
            Some(passes) => format!("    if {passes} {{ {statement} }}\n"),
            None => format!("    {statement}\n"),
        }
    }
}

fn writer_ids(composition: &Composition, kind: SimulationRole) -> Vec<UiNodePath> {
    let set = match &composition.set {
        Some(Writer::Rule(id, stage)) if *stage == kind => Some(id),
        Some(Writer::Rule(..) | Writer::Column(_)) | None => None,
    };
    (set.into_iter())
        .chain(&composition.multiply)
        .chain(&composition.add)
        .cloned()
        .collect()
}

/// Whether a kernel holds `attribute` in a local while it runs: every attribute but a derived
/// one, read as its parts' product.
pub(super) fn has_local(attribute: &crate::particles::Attribute) -> bool {
    !matches!(attribute.key, AttributeKey::Derived(_))
}
