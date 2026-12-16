//! How what a unit calls - a call's callee, a gated container's bodies - gets every inherited role
//! its compile reads, the roles that compile adds included (the render size of a bake
//! `insert_bakes` places). See `336-Bakes Worth Their Cost.md`.

use super::*;

/// An IrNode calling what reads inherited roles, which it passes from pins of its own.
pub(crate) trait PassesRoles {
    /// Its pins passing what it calls the roles it reads.
    fn role_pins(&self) -> &[pin::InputPin<TypedAtConstruction>];
    /// The roles what it calls, compiled, reads past its positional parameters, as it reads them.
    fn roles_read(&self) -> Result<Vec<InheritedRole>>;
    /// Makes it pass `role`, which `producer` gives.
    fn pass_role(
        &mut self,
        role: &InheritedRole,
        producer: pin::OutputPin<TypedAtConstruction>,
    ) -> Result<()>;
}

/// A gated container, passing its bodies the roles they read from one list of pins of its own.
pub(crate) trait ForwardsRoles {
    fn role_inputs(&self) -> &[pin::InputPin<TypedAtConstruction>];
    fn role_inputs_mut(&mut self) -> &mut Vec<pin::InputPin<TypedAtConstruction>>;
    /// Its bodies, in the order of its op's (`CallIndex::body`).
    fn bodies(&self) -> Vec<&Callee>;
}

impl<T: ForwardsRoles> PassesRoles for T {
    fn role_pins(&self) -> &[pin::InputPin<TypedAtConstruction>] {
        self.role_inputs()
    }

    fn roles_read(&self) -> Result<Vec<InheritedRole>> {
        let mut roles = Vec::new();
        for body in self.bodies() {
            for role in body_roles_read(body)? {
                add_inherited_role(&mut roles, role);
            }
        }
        Ok(roles)
    }

    fn pass_role(
        &mut self,
        role: &InheritedRole,
        producer: pin::OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        pass_role_through_pins(self.role_inputs_mut(), role, producer)
    }
}

impl IrNode {
    /// It as what passes roles to what it calls, `None` when it calls nothing. Lists every
    /// variant: a new one must say whether it passes roles.
    fn role_passer(&mut self) -> Option<&mut dyn PassesRoles> {
        match self {
            IrNode::Call(call) => Some(&mut **call),
            IrNode::ForEachRow(for_each_row) => Some(&mut **for_each_row),
            IrNode::Switcher(switcher) => Some(&mut **switcher),
            IrNode::MatchOption(match_option) => Some(&mut **match_option),
            IrNode::StateRead(read) => Some(read),
            IrNode::RenderPass(_)
            | IrNode::ComputePass(_)
            | IrNode::StateWrite(_)
            | IrNode::ShaderModule(_)
            | IrNode::BindGroupLayout(_)
            | IrNode::Sampler(_)
            | IrNode::RenderPipeline(_)
            | IrNode::ComputePipeline(_)
            | IrNode::FlatColorImage(_)
            | IrNode::FlatImage(_)
            | IrNode::UninitializedDepth(_)
            | IrNode::UninitializedImage(_)
            | IrNode::ZeroedBuffer(_)
            | IrNode::GrowBuffer(_)
            | IrNode::UninitializedBuffer(_)
            | IrNode::ColorAttachment(_)
            | IrNode::DepthStencilAttachment(_)
            | IrNode::LoadFile(_)
            | IrNode::EmbeddedFile(_)
            | IrNode::DecodeImage(_)
            | IrNode::VertexBuffer(_)
            | IrNode::IndexBuffer(_)
            | IrNode::UniformBuffer(_)
            | IrNode::MathExpression(_)
            | IrNode::CompareNumbers(_)
            | IrNode::EventWhen(_)
            | IrNode::FloatToText(_)
            | IrNode::TextTemplate(_)
            | IrNode::ParseFont(_)
            | IrNode::DefaultFont(_)
            | IrNode::ParseString(_)
            | IrNode::ParseCsv(_)
            | IrNode::ReadTable(_)
            | IrNode::KeepFirstElements(_)
            | IrNode::PackRows(_)
            | IrNode::ElementCount(_)
            | IrNode::EmptyBuffer(_)
            | IrNode::PoolSnapshot(_)
            | IrNode::PresizePool(_)
            | IrNode::ReadBack(_)
            | IrNode::GatherElements(_)
            | IrNode::SortByKeys(_)
            | IrNode::SortOrder(_)
            | IrNode::IndicesOfTrue(_)
            | IrNode::PairRows(_)
            | IrNode::PlainTextToRichText(_)
            | IrNode::MarkdownToRichText(_)
            | IrNode::AnimateTextFall(_)
            | IrNode::AnimateTextRotate(_)
            | IrNode::AnimateTextScale(_)
            | IrNode::ShapeText(_)
            | IrNode::GenerateGlyphAtlas(_)
            | IrNode::TextMesher(_)
            | IrNode::ResizeImage(_)
            | IrNode::ConvertImage(_)
            | IrNode::Mipmapped(_)
            | IrNode::JoinImageStorage(_)
            | IrNode::ImageSize(_)
            | IrNode::Stored(_)
            | IrNode::SetImageSpan(_)
            | IrNode::ReadImageSpan(_)
            | IrNode::ConversionFlags(_)
            | IrNode::StoredInSpace(_)
            | IrNode::RegionCorners(_)
            | IrNode::BakeRegion(_)
            | IrNode::SplitImageSize(_)
            | IrNode::ImageSizeFromComponents(_)
            | IrNode::ColumnsToImage(_)
            | IrNode::Convert(_)
            | IrNode::CountFromInteger(_)
            | IrNode::OrbitCamera(_)
            | IrNode::LastSamples(_)
            | IrNode::Downsample(_)
            | IrNode::Fft(_)
            | IrNode::AudioVolume(_)
            | IrNode::DownmixColumns(_)
            | IrNode::Spectrum(_)
            | IrNode::BandAmplitude(_)
            | IrNode::SmoothedLevel(_)
            | IrNode::SmoothedLevels(_)
            | IrNode::Bundle(_)
            | IrNode::BundleMember(_)
            | IrNode::ValueFunction(_)
            | IrNode::CapturedFunction(_)
            | IrNode::VideoPlayer(_)
            | IrNode::Constant(_)
            | IrNode::StoredRead(_)
            | IrNode::Parameter(_) => None,
        }
    }
}

/// Makes each IrNode pass what it calls the roles its compile reads that it does not pass yet,
/// from this unit's own parameter of that role, so this unit's caller in turn passes it.
pub(super) fn pass_roles_callees_read(graph: &mut IrGraph) -> Result<()> {
    for index in 0..graph.nodes.len() {
        let roles = match graph.nodes.get_mut(index).and_then(IrNode::role_passer) {
            Some(passer) => unpassed_roles_read(passer)?,
            None => continue,
        };
        for role in roles {
            let producer = graph.role_parameter(role.clone());
            (graph.nodes.get_mut(index).and_then(IrNode::role_passer))
                .with_internal_context(|| format!("the IrNode {index} passes no roles anymore"))?
                .pass_role(&role, producer)?;
        }
    }
    Ok(())
}

/// The roles what `passer` calls reads that none of its pins plays, or plays shorter (an audio
/// window), as read.
fn unpassed_roles_read(passer: &dyn PassesRoles) -> Result<Vec<InheritedRole>> {
    let mut roles = Vec::new();
    for role in passer.roles_read()? {
        let played = (passer.role_pins().iter())
            .find(|pin| pin.plays(&role))
            .and_then(|pin| pin.role.as_ref().and_then(Role::inherited));
        match played {
            None => add_inherited_role(&mut roles, role),
            Some(played) => {
                let wanted = played.merged_with(&role);
                if wanted != *played {
                    add_inherited_role(&mut roles, wanted);
                }
            }
        }
    }
    Ok(roles)
}

/// Makes `pins` pass `role`, which `producer` gives.
pub(crate) fn pass_role_through_pins(
    pins: &mut Vec<pin::InputPin<TypedAtConstruction>>,
    role: &InheritedRole,
    producer: pin::OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let index = role_pin_index(pins, role);
    pins[index].connect(producer)
}

/// The place in `pins` of the pin playing `role`, made to play it as `role` does (a shorter audio
/// window widened), else of a new one playing it, added after the others, unwired.
pub(crate) fn role_pin_index(
    pins: &mut Vec<pin::InputPin<TypedAtConstruction>>,
    role: &InheritedRole,
) -> usize {
    match pins.iter().position(|pin| pin.plays(role)) {
        Some(index) => {
            pins[index].role = Some(Role::Inherited(role.clone()));
            index
        }
        None => {
            pins.push(role_input(role));
            pins.len() - 1
        }
    }
}

/// The roles a function compiled to `parameters` reads when called with `arguments`, each the
/// data type of one and the role it passes: each role passed, as read, then those read past them.
pub(crate) fn roles_read<'a>(
    parameters: &BTreeMap<usize, Parameter>,
    arguments: impl IntoIterator<Item = Result<(DataType, Option<&'a InheritedRole>)>>,
    describe_caller: impl Fn() -> String,
) -> Result<Vec<InheritedRole>> {
    let mut roles = Vec::new();
    let mut passed = 0;
    for argument in arguments {
        let (data_type, passing) = argument?;
        if let Some(passing) = passing {
            let read = parameters.get(&passed).and_then(Parameter::inherited_role);
            roles.push(read.map_or_else(|| passing.clone(), |read| passing.merged_with(read)));
        }
        passed += leaf_data_types(&data_type).len();
    }
    roles.extend(roles_read_past(parameters, passed, describe_caller)?);
    Ok(roles)
}

/// The inherited roles `parameters` play from the index `passed` on, in order: a role whose value
/// is a Bundle is its first part's parameter alone, passing it passing them all. A parameter there
/// playing no role is our bug, in the caller `describe_caller` names.
fn roles_read_past(
    parameters: &BTreeMap<usize, Parameter>,
    passed: usize,
    describe_caller: impl Fn() -> String,
) -> Result<Vec<InheritedRole>> {
    (parameters.range(passed..))
        .filter(|(_, parameter)| parameter.role_part == 0)
        .map(|(index, parameter)| {
            parameter.inherited_role().cloned().with_internal_context(|| {
                format!(
                    "{} passes {passed} arguments, but what it calls reads its parameter {index}, which plays no inherited role",
                    describe_caller()
                )
            })
        })
        .collect()
}

/// The roles the gated body `callee`, compiled, reads past its positional parameters, in order.
pub(super) fn body_roles_read(callee: &Callee) -> Result<Vec<InheritedRole>> {
    let compiled = callee.compiled()?;
    let positional =
        (callee.body_parameters().iter()).map(|parameter| Ok((parameter.data()?.clone(), None)));
    let declared =
        (callee.body_roles().iter()).map(|role| Ok((DataType::Slot(role.slot_type()), Some(role))));
    roles_read(
        &compiled.executable.entry_function().code.parameters,
        positional.chain(declared),
        || format!("the container of {}", callee.name()),
    )
}
