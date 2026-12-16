use super::{
    BundleContract, Carrier, Condition, InputContent, InputSlotContract, LeafInput, LeafOutput,
    OutputContent, OutputSlotContract, SameAsInput, Signature,
};
use crate::{
    AcceptedEncodings, AlphaEncoding, AlphaRemoval, ByDimension, ColorSpace, ConvertedInto, Domain,
    Encoding, Form, Format, Generic, GenericBound, Genericity, Held, InheritedRole, LeafType,
    OptionId, ProducedEncoding, ResolutionSource, Role, Side, SlotId, SlotType, StorageRequirement,
    ValueType,
};
use std::collections::HashSet;
use utils::{Result, ResultExt, first_duplicate, user_error};

impl Signature {
    /// Errors on the first slot that breaks a rule a declaration must follow.
    pub fn verify(&self) -> Result<()> {
        if let Some(duplicate) = first_duplicate(self.slots().map(|(id, _)| id)) {
            return Err(
                user_error!("two slots have the id `{duplicate}`").fix("rename one of them")
            );
        }
        for input in &self.inputs {
            self.verify_input(input)
                .with_context(|| format!("in input `{}`", input.id))?;
        }
        for output in &self.outputs {
            self.verify_output(output)
                .with_context(|| format!("in output `{}`", output.id))?;
        }
        match first_duplicate(self.archetype_parts()) {
            Some(part) => Err(user_error!("two slots play {}", part.label())),
            None => Ok(()),
        }
    }

    fn input(&self, id: &SlotId) -> Option<&InputSlotContract> {
        self.inputs.iter().find(|input| &input.id == id)
    }

    /// `input`, or a member of it at any depth: a member is verified as an
    /// input of its own, the inputs it names being the signature's, but is
    /// used and compiled as its Bundle is, so it says neither.
    fn verify_input(&self, input: &InputSlotContract) -> Result<()> {
        let slot_type = input.slot_type();
        match &input.content {
            InputContent::Leaf(leaves) => match leaves.as_ref() {
                ByDimension::Same(leaf) => self.verify_leaf_input(input, leaf)?,
                ByDimension::Each(each) => {
                    for (dimension, leaf) in each.iter() {
                        (self.verify_leaf_input(input, leaf))
                            .with_context(|| format!("in {}", dimension.label()))?;
                    }
                }
            },
            InputContent::Bundle(bundle) => {
                // A generic input's bound may be a Table of no column, which
                // every Table is a subtype of.
                if input.generic != Some(Genericity::Subtype) {
                    verify_not_empty(bundle)?;
                }
                for member in bundle.members() {
                    verify_bundle_member(member)
                        .and_then(|()| self.verify_input(member))
                        .with_context(|| format!("in member `{}`", member.id))?;
                }
            }
        }
        if let Some(role) = &input.role {
            self.verify_role(&slot_type, role, Side::Input)?;
        }
        if let Some(condition) = &input.used_when {
            self.verify_condition(input, condition)?;
        }
        Ok(())
    }

    /// The leaf `leaf` of `input`, in one dimension for an input following the dimension.
    fn verify_leaf_input(&self, input: &InputSlotContract, leaf: &LeafInput) -> Result<()> {
        let slot_type = SlotType::Leaf(leaf.slot_type.clone());
        // "Any colour" accepts what it declares when bound to a
        // `Color`, its `Radiance` part checked on its own.
        let accepted_value_type = match &input.generic {
            Some(Genericity::Subtype) => {
                return Err(
                    user_error!("a leaf is generic by subtype, which only a Bundle is")
                        .fix("make it generic over a parameter of a bound"),
                );
            }
            Some(Genericity::Parameter(Generic {
                bound: GenericBound::ColorOrRadiance,
                ..
            })) => {
                verify_any_colour(leaf)?;
                &ValueType::Color
            }
            Some(Genericity::Parameter(Generic {
                bound: GenericBound::Interpolable | GenericBound::Arithmetic,
                ..
            }))
            | None => leaf.slot_type.value_type(),
            Some(Genericity::CalledOnRowsOf(_)) => {
                if *leaf.slot_type.form() != Form::Value {
                    return Err(user_error!(
                        "a leaf called on each row of a Table is declared as the single value it gives"
                    ));
                }
                leaf.slot_type.value_type()
            }
        };
        self.verify_accepts(leaf, accepted_value_type)?;
        self.verify_same_encoding_as(leaf)?;
        verify_domain(&slot_type, leaf.domain.as_ref())?;
        verify_options(&slot_type, &leaf.options)
    }

    /// The leaf `leaf` of an output, in one dimension for an output following the dimension.
    fn verify_leaf_output(&self, leaf: &LeafOutput) -> Result<()> {
        let slot_type = SlotType::Leaf(leaf.slot_type.clone());
        self.verify_produces(leaf)?;
        verify_domain(&slot_type, leaf.domain.as_ref())?;
        verify_options(&slot_type, &leaf.options)
    }

    fn verify_output(&self, output: &OutputSlotContract) -> Result<()> {
        let slot_type = output.slot_type();
        match &output.content {
            OutputContent::Leaf(leaves) => match leaves.as_ref() {
                ByDimension::Same(leaf) => self.verify_leaf_output(leaf)?,
                ByDimension::Each(each) => {
                    for (dimension, leaf) in each.iter() {
                        (self.verify_leaf_output(leaf))
                            .with_context(|| format!("in {}", dimension.label()))?;
                    }
                }
            },
            OutputContent::Bundle(bundle) => {
                verify_not_empty(bundle)?;
                for member in bundle.members() {
                    if member.follows_dimension() {
                        return Err(user_error!(
                            "the member `{}` names a ValueType without its dimension",
                            member.id
                        )
                        .fix("name it with its dimension"));
                    }
                    if matches!(
                        member.content,
                        OutputContent::SameAs(_) | OutputContent::ColumnsAdded(_)
                    ) || member.generic.is_some()
                    {
                        return Err(user_error!(
                            "the member `{}` is what an input received: only a whole output is",
                            member.id
                        ));
                    }
                    self.verify_output(member)
                        .with_context(|| format!("in member `{}`", member.id))?;
                }
            }
            OutputContent::SameAs(same_as) => self.verify_same_as(same_as)?,
            OutputContent::ColumnsAdded(columns_added) => {
                self.verify_same_as(&columns_added.base)?;
                self.verify_same_as(&columns_added.columns_from)?;
                let declared = columns_added
                    .base
                    .declared
                    .with_columns_of(&columns_added.columns_from.declared)?;
                if declared != columns_added.declared {
                    return Err(user_error!(
                        "it is declared a {}, but adds the columns of `{}` to `{}`, a {declared}",
                        columns_added.declared,
                        columns_added.columns_from.input,
                        columns_added.base.input
                    ));
                }
            }
        }
        if let Some(generic) = &output.generic {
            self.verify_generic_output(output, generic)?;
        }
        if let Some(role) = &output.role {
            self.verify_role(&slot_type, role, Side::Output)?;
        }
        Ok(())
    }

    /// What `input` accepts holds `value_type`, its ValueType (or the `Color`
    /// "any colour" may be bound to), accepts something, reads only inputs
    /// that exist, and stores an alpha exactly for a type with one.
    fn verify_accepts(&self, input: &LeafInput, value_type: &ValueType) -> Result<()> {
        if let Some(storage) = &input.storage {
            self.verify_storage(storage, input, value_type)?;
        }
        let colors = match &input.encodings {
            AcceptedEncodings::Any => return Ok(()),
            AcceptedEncodings::List(list) => {
                verify_encodings(value_type, list)?;
                return verify_alpha(&input.slot_type, list.iter().filter_map(Encoding::alpha));
            }
            AcceptedEncodings::Color(colors) => colors,
        };
        if !value_type.is_color() {
            return Err(user_error!("a {value_type:?} accepts no colour parts"));
        }
        if colors.color.is_none() && colors.radiance.is_none() {
            return Err(user_error!("it accepts colours of neither kind"));
        }
        self.verify_reads_inputs(colors.slots_named())?;
        let alphas = colors.listed_alphas();
        verify_alpha(&input.slot_type, alphas.iter().copied())?;
        // Alphas another input names are known only at runtime.
        if colors.alpha_removal == AlphaRemoval::Drop
            && !alphas.is_empty()
            && !alphas.contains(&AlphaEncoding::Opaque)
        {
            return Err(user_error!(
                "it drops the alpha of what it reads, but accepts no colour without alpha"
            ));
        }
        match input.encodings.listed(value_type) {
            Some(listed) if listed.is_empty() => Err(user_error!(
                "none of the colour encodings it lists can hold a {value_type:?}"
            )
            .fix("list a space and an alpha")),
            Some(_) | None => Ok(()),
        }
    }

    /// What `same_as` gives is a generic input's, as that input declares it.
    fn verify_same_as(&self, same_as: &SameAsInput) -> Result<()> {
        let Some(input) = self.input(&same_as.input) else {
            return Err(user_error!(
                "it gives what `{}` received, which is not an input",
                same_as.input
            ));
        };
        if !input.is_generic() {
            return Err(user_error!(
                "it gives what `{}` received, which is not generic",
                same_as.input
            )
            .fix("make the input generic, or declare the output's type"));
        }
        if input.slot_type() != same_as.declared {
            return Err(user_error!(
                "it is declared a {}, but gives what `{}` received, declared a {}",
                same_as.declared,
                same_as.input,
                input.slot_type()
            ));
        }
        Ok(())
    }

    /// `output`, of the type `generic` is bound to, is a leaf, and an input names `generic`.
    fn verify_generic_output(&self, output: &OutputSlotContract, generic: &Generic) -> Result<()> {
        if output.leaf().is_none() {
            return Err(user_error!(
                "it is of the type `{}` is bound to, but is no leaf",
                generic.name
            ));
        }
        let named = (self.inputs.iter()).any(|input| input.parameter() == Some(generic));
        if !named {
            return Err(user_error!(
                "it is of the type `{}` is bound to, which no input names",
                generic.name
            )
            .fix(format!("type an input `{}`, which binds it", generic.name)));
        }
        Ok(())
    }

    /// The input `input` shares its encoding with exists, and is of its ValueType.
    fn verify_same_encoding_as(&self, input: &LeafInput) -> Result<()> {
        let Some(shared) = &input.same_encoding_as else {
            return Ok(());
        };
        let value_type = input.slot_type.value_type();
        match self.input(shared).and_then(InputSlotContract::leaf) {
            Some(other) if other.slot_type.value_type() == value_type => Ok(()),
            Some(_) => Err(user_error!(
                "it shares its encoding with `{shared}`, of another kind"
            )),
            None => Err(user_error!(
                "it shares its encoding with `{shared}`, which is not a leaf input"
            )),
        }
    }

    /// What `output` produces holds its ValueType, reads only inputs that exist, and stores an
    /// alpha exactly for a type with one. A fixed one is stored, its format with it, exactly
    /// where the output is data sitting in a format (an image, a column).
    fn verify_produces(&self, output: &LeafOutput) -> Result<()> {
        let value_type = output.slot_type.value_type();
        match &output.encoding {
            ProducedEncoding::Fixed(held) => {
                let encoding = held.encoding();
                verify_encodings(value_type, std::slice::from_ref(&encoding))?;
                verify_alpha(&output.slot_type, encoding.alpha())?;
                let is_stored_data = output.carrier() == Carrier::Data
                    && !matches!(output.slot_type.form(), Form::Value)
                    && encoding.sits_in_a_format();
                match held {
                    Held::Stored(stored) if is_stored_data => verify_unsigned(
                        std::slice::from_ref(&stored.format()),
                        output.domain.as_ref(),
                    ),
                    Held::Value(_) if !is_stored_data => Ok(()),
                    Held::Value(_) => Err(user_error!(
                        "it is stored data, but fixes only its encoding, {encoding:?}, without a format"
                    )
                    .fix("state the format it is stored in beside its encoding")),
                    Held::Stored(stored) => Err(user_error!(
                        "it is no stored data, but fixes a format, {}",
                        stored.format()
                    )
                    .fix("state only its encoding")),
                }
            }
            ProducedEncoding::SameAs(slot) | ProducedEncoding::NamedBy(slot) => {
                self.verify_reads_inputs([slot])
            }
            ProducedEncoding::AtRuntime => Ok(()),
            ProducedEncoding::Join(joined) => {
                if !matches!(value_type, ValueType::Color) {
                    return Err(user_error!(
                        "a {value_type:?} joins no encodings: only `Color`s join"
                    ));
                }
                if joined.is_empty() {
                    return Err(user_error!("it joins the encodings of no input"));
                }
                self.verify_reads_inputs(joined)?;
                self.verify_joined_inputs(joined)
            }
        }
    }

    /// Each of `joined` is a `Color` input accepting one space and one alpha,
    /// the same for all of them, as `Stored::join` requires.
    fn verify_joined_inputs(&self, joined: &[SlotId]) -> Result<()> {
        let mut agreed = None;
        for slot in joined {
            let Some(input) = self
                .input(slot)
                .and_then(InputSlotContract::leaf)
                .filter(|input| *input.slot_type.value_type() == ValueType::Color)
            else {
                return Err(user_error!(
                    "it joins the encoding of `{slot}`, which holds no `Color`"
                ));
            };
            let pairs: HashSet<_> = (input.encodings.listed(&ValueType::Color))
                .unwrap_or_default()
                .iter()
                .map(|encoding| (encoding.color_space().map(ColorSpace::id), encoding.alpha()))
                .collect();
            let count = pairs.len();
            let (1, Some(pair)) = (count, pairs.into_iter().next()) else {
                return Err(user_error!(
                    "it joins the encoding of `{slot}`, which accepts {count} colour spaces and alphas: a join needs one"
                ));
            };
            if *agreed.get_or_insert(pair) != pair {
                return Err(user_error!(
                    "it joins inputs accepting different colour spaces or alphas: `{slot}` disagrees with the first"
                ));
            }
        }
        Ok(())
    }

    /// The storage `input` requires lists a format, holds what it accepts, and takes a
    /// resolution only from an input of an image's size.
    fn verify_storage(
        &self,
        storage: &StorageRequirement,
        input: &LeafInput,
        value_type: &ValueType,
    ) -> Result<()> {
        let formats = storage.formats.allowed_formats();
        if formats.is_empty() {
            return Err(
                user_error!("it requires stored data, in no format data is stored in")
                    .fix("list the formats it reads, or require no storage"),
            );
        }
        verify_unsigned(&formats, input.domain.as_ref())?;
        verify_a_format_admits(&formats, &input.encodings, value_type)?;
        let ResolutionSource::FromInput(slot) = &storage.resolution else {
            return Ok(());
        };
        let image_size = SlotType::Leaf(LeafType::single(ValueType::ImageSize));
        match self.input(slot) {
            Some(source) if source.slot_type() == image_size => Ok(()),
            Some(_) | None => Err(user_error!(
                "its resolution comes from `{slot}`, which is no input of an image's size"
            )
            .fix("take it from an input of an image's size, or from the render size")),
        }
    }

    /// Every slot an encoding is read from is an input.
    fn verify_reads_inputs<'a>(&self, slots: impl IntoIterator<Item = &'a SlotId>) -> Result<()> {
        match slots.into_iter().find(|slot| self.input(slot).is_none()) {
            Some(slot) => Err(user_error!(
                "its encoding comes from `{slot}`, which is not an input"
            )),
            None => Ok(()),
        }
    }

    fn verify_role(&self, slot_type: &SlotType, role: &Role, side: Side) -> Result<()> {
        if !role.accepts(slot_type) {
            return Err(user_error!(
                "a {slot_type:?} slot cannot play the {role} role"
            ));
        }
        if let Some(expected) = role.side()
            && expected != side
        {
            return Err(user_error!(
                "the {role} role is played by an {expected:?}, not an {side:?}"
            ));
        }
        if let Role::Inherited(InheritedRole::RenderSize { for_outputs }) = role {
            let image_outputs: Vec<&SlotId> = self
                .outputs
                .iter()
                .filter(|output| {
                    output
                        .leaf()
                        .is_some_and(|leaf| leaf.slot_type.is_function_of_a_position_2d())
                })
                .map(|output| &output.id)
                .collect();
            if for_outputs.is_empty() && image_outputs.len() > 1 {
                return Err(user_error!(
                    "its render size names no output, but the scene has {} image outputs",
                    image_outputs.len()
                )
                .fix("name the outputs it is for"));
            }
            if let Some(other) = for_outputs
                .iter()
                .find(|output| !image_outputs.contains(output))
            {
                return Err(user_error!(
                    "its render size is for `{other}`, which is not an image output"
                ));
            }
        }
        Ok(())
    }

    fn verify_condition(&self, input: &InputSlotContract, condition: &Condition) -> Result<()> {
        if let Some(through) = self.controls_itself(input) {
            return Err(user_error!(
                "whether it is used depends, through `{through}`, on itself"
            ));
        }
        self.verify_condition_part(condition)
    }

    fn verify_condition_part(&self, condition: &Condition) -> Result<()> {
        let (controlling, options) = match condition {
            Condition::IsTrue(slot) => (slot, None),
            Condition::IsOneOf { slot, options } => (slot, Some(options)),
            Condition::AnyOf(conditions) | Condition::AllOf(conditions) => {
                if conditions.is_empty() {
                    return Err(user_error!("its `AnyOf` or `AllOf` lists no condition")
                        .fix("list at least one condition, or remove `used_when`"));
                }
                return conditions
                    .iter()
                    .try_for_each(|condition| self.verify_condition_part(condition));
            }
        };
        let Some(target) = self.input(controlling) else {
            return Err(user_error!(
                "it is used depending on `{controlling}`, which is not an input"
            ));
        };
        let target_value_type = target.slot_type().single_value_type().copied();
        match (target_value_type, options) {
            (Some(ValueType::Bool), None) => Ok(()),
            (Some(ValueType::Enum), Some(options)) => {
                let declared = target
                    .leaf()
                    .map(|leaf| leaf.options.as_slice())
                    .unwrap_or_default();
                if options.is_empty() {
                    return Err(user_error!(
                        "it is used for none of `{controlling}`'s options"
                    ));
                }
                match options.iter().find(|option| !declared.contains(option)) {
                    Some(unknown) => Err(user_error!("`{controlling}` has no option `{unknown}`")),
                    None => Ok(()),
                }
            }
            _ => Err(user_error!(
                "it is used depending on `{controlling}`, which is neither a Bool nor an Enum"
            )),
        }
    }

    /// The input through which following `used_when` from `input` leads back to it, if it does.
    fn controls_itself<'a>(&'a self, input: &'a InputSlotContract) -> Option<&'a SlotId> {
        let mut visited = HashSet::new();
        let mut to_visit: Vec<&InputSlotContract> = vec![input];
        while let Some(current) = to_visit.pop() {
            let Some(condition) = &current.used_when else {
                continue;
            };
            for controlling in condition.controlling_slots() {
                if controlling == &input.id {
                    return Some(&current.id);
                }
                if visited.insert(controlling) {
                    to_visit.extend(self.input(controlling));
                }
            }
        }
        None
    }
}

/// A Bundle of no member, the bound of a generic input, is a type nothing
/// else declares.
fn verify_not_empty<Slot>(bundle: &BundleContract<Slot>) -> Result<()> {
    if bundle.members.is_empty() {
        Err(user_error!("it is a Bundle of no member")
            .fix("declare its members, or make it a generic input"))
    } else {
        Ok(())
    }
}

/// A generic leaf input is "any colour", bound to a `Color` or to
/// `Radiance`: declared `Radiance`, the widest colour ValueType, as one value or
/// an image, accepting colours part by part, of either ValueType.
fn verify_any_colour(input: &LeafInput) -> Result<()> {
    if *input.slot_type.value_type() != ValueType::Radiance
        || !matches!(
            ConvertedInto::of(input.slot_type.form()),
            Some(ConvertedInto::Value | ConvertedInto::FunctionOfAPosition2D)
        )
    {
        return Err(user_error!(
            "a generic input is a Bundle, or any colour, but it is declared a {}",
            SlotType::Leaf(input.slot_type.clone())
        )
        .fix("declare it `Radiance`, single or an image, or make it a Bundle"));
    }
    let AcceptedEncodings::Color(colors) = &input.encodings else {
        return Err(user_error!(
            "a generic colour input accepts colours part by part, to be bound to either kind"
        ));
    };
    match AcceptedEncodings::Color(colors.clone()).listed(&ValueType::Radiance) {
        Some(listed) if listed.is_empty() => Err(user_error!(
            "a generic colour input accepts no `Radiance`, which it may be bound to"
        )
        .fix("list the `Radiance` it accepts")),
        Some(_) | None => Ok(()),
    }
}

/// A member is received with its Bundle, whole: whether it is used, and
/// whether it shapes the code, are the Bundle's.
fn verify_bundle_member(member: &InputSlotContract) -> Result<()> {
    if member.is_generic() {
        return Err(user_error!("a Bundle member is received with its Bundle")
            .fix("make the whole input generic"));
    }
    if member.used_when.is_some() {
        return Err(
            user_error!("a Bundle member is used whenever its Bundle is")
                .fix("put the condition on the Bundle"),
        );
    }
    if member.compile_time {
        return Err(user_error!("a Bundle member is compiled as its Bundle is")
            .fix("mark the Bundle as compile-time"));
    }
    if member.follows_dimension() {
        return Err(
            user_error!("a Bundle member names a ValueType without its dimension")
                .fix("name it with its dimension"),
        );
    }
    Ok(())
}

fn verify_encodings(value_type: &ValueType, declared: &[Encoding]) -> Result<()> {
    if declared.is_empty() {
        return Err(user_error!("it lists no encoding").fix("list the encodings it accepts"));
    }
    match declared
        .iter()
        .find(|encoding| !encoding.stores(value_type))
    {
        Some(foreign) => Err(user_error!("{foreign:?} does not store a {value_type:?}")),
        None => Ok(()),
    }
}

/// An encoding holds exactly its type's values: a colour with alpha stores
/// it, straight or premultiplied, and one without stores none (`Opaque`).
fn verify_alpha(
    slot_type: &LeafType,
    alphas: impl IntoIterator<Item = AlphaEncoding>,
) -> Result<()> {
    let has_alpha = slot_type.wrappers().with_alpha;
    match alphas
        .into_iter()
        .find(|alpha| alpha.has_alpha() != has_alpha)
    {
        Some(alpha) if has_alpha => Err(user_error!(
            "a colour with alpha is stored {alpha:?}, which drops its alpha"
        )),
        Some(alpha) => Err(user_error!(
            "a colour without alpha is stored {alpha:?}, as if it had one"
        )
        .fix("store it Opaque")),
        None => Ok(()),
    }
}

fn verify_options(slot_type: &SlotType, options: &[OptionId]) -> Result<()> {
    let is_enum = slot_type
        .as_leaf()
        .is_some_and(|leaf| *leaf.value_type() == ValueType::Enum);
    match (is_enum, options.is_empty()) {
        (true, true) => Err(user_error!("an Enum has no option").fix("list its options")),
        (false, false) => Err(user_error!(
            "a {slot_type:?} has no options: only an Enum has"
        )),
        (true, false) => match first_duplicate(options) {
            Some(duplicate) => Err(user_error!("it has the option `{duplicate}` twice")),
            None => Ok(()),
        },
        (false, true) => Ok(()),
    }
}

/// One of `formats` admits an encoding `accepts` lists for `value_type`: one none admits
/// could never be read. Encodings known only at runtime, or any, are checked then.
fn verify_a_format_admits(
    formats: &[Format],
    accepts: &AcceptedEncodings,
    value_type: &ValueType,
) -> Result<()> {
    let Some(listed) = accepts.listed(value_type) else {
        return Ok(());
    };
    let admitted =
        (listed.iter()).any(|encoding| formats.iter().any(|format| encoding.admits(format)));
    if admitted || listed.is_empty() {
        return Ok(());
    }
    let formats: Vec<String> = formats.iter().map(Format::to_string).collect();
    Err(user_error!(
        "none of the formats it requires, {}, holds an encoding it accepts",
        formats.join(", ")
    )
    .fix("require a format holding what it reads"))
}

/// An unsigned integer format holds only a slot that never receives a negative value.
fn verify_unsigned(declared: &[Format], domain: Option<&Domain>) -> Result<()> {
    if !declared.iter().any(Format::is_unsigned_integer) {
        return Ok(());
    }
    match domain {
        Some(domain) if Domain::NON_NEGATIVE.contains(domain) => Ok(()),
        _ => Err(
            user_error!("an unsigned format needs a domain at or above 0")
                .fix("declare its domain, or a signed format"),
        ),
    }
}

fn verify_domain(slot_type: &SlotType, domain: Option<&Domain>) -> Result<()> {
    let Some(domain) = domain else {
        return Ok(());
    };
    let value_type_domain = slot_type
        .as_leaf()
        .and_then(|leaf| Domain::of_value_type(leaf.value_type()));
    let Some(value_type_domain) = value_type_domain else {
        return Err(user_error!("a {slot_type:?} has no domain"));
    };
    if !value_type_domain.contains(domain) {
        return Err(user_error!(
            "its domain reaches outside what a {slot_type:?} holds"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signature::tests::{id, image_output, number, signature};
    use crate::{
        AcceptedRange, ArchetypePart, ClockRole, ColorAccepts, ColorParts, ColorRange,
        ColorSpaceId, ElementRole, Part, RadianceToColor, RadianceUnit, StorageFormats,
    };

    fn toggle(name: &str) -> InputSlotContract {
        InputSlotContract::new(
            id(name),
            LeafType::single(ValueType::Bool),
            AcceptedEncodings::List(vec![Encoding::Bool]),
        )
    }

    fn enumeration(name: &str, options: Vec<OptionId>) -> InputSlotContract {
        let mut mode = InputSlotContract::new(
            id(name),
            LeafType::single(ValueType::Enum),
            AcceptedEncodings::List(vec![Encoding::Enum]),
        );
        if let Some(leaf) = mode.leaf_mut() {
            leaf.options = options;
        }
        mode
    }

    /// `input`, its leaf part changed by `change`.
    fn with_leaf(
        mut input: InputSlotContract,
        change: impl FnOnce(&mut LeafInput),
    ) -> InputSlotContract {
        if let Some(leaf) = input.leaf_mut() {
            change(leaf);
        }
        input
    }

    fn used_when(input: InputSlotContract, controlling: &str) -> InputSlotContract {
        InputSlotContract {
            used_when: Some(Condition::IsTrue(id(controlling))),
            ..input
        }
    }

    /// An output joins the encodings of `Color` inputs only, at least one,
    /// and is a `Color` itself.
    #[test]
    fn a_join_reads_colour_inputs_into_a_colour() {
        let image = |name: &str| {
            InputSlotContract::new(
                id(name),
                LeafType::IMAGE,
                AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE),
            )
        };
        let joining = |slot_type: LeafType, joined: &[&str], inputs| Signature {
            inputs,
            outputs: vec![OutputSlotContract::new(
                id("output"),
                slot_type,
                ProducedEncoding::Join(joined.iter().map(|name| id(name)).collect()),
            )],
        };
        let images = || vec![image("image"), image("mask"), number("amount")];
        let join = |joined: &[&str]| joining(LeafType::IMAGE, joined, images());
        assert!(join(&["image", "mask"]).verify().is_ok());
        assert!(join(&[]).verify().is_err());
        assert!(join(&["image", "missing"]).verify().is_err());
        assert!(join(&["image", "amount"]).verify().is_err());
        let numbers = LeafType::single(ValueType::Number);
        assert!(joining(numbers, &["image"], images()).verify().is_err());
        let radiance = InputSlotContract::new(
            id("radiance"),
            LeafType::RADIANCE_IMAGE,
            AcceptedEncodings::only(Encoding::Radiance {
                unit: RadianceUnit::Relative,
                alpha: AlphaEncoding::Premultiplied,
            }),
        );
        let with_radiance = vec![image("image"), radiance];
        assert!(
            joining(LeafType::IMAGE, &["image", "radiance"], with_radiance)
                .verify()
                .is_err(),
            "a `Radiance` input joins nothing"
        );
        let premultiplied = InputSlotContract::new(
            id("mask"),
            LeafType::IMAGE,
            AcceptedEncodings::only(srgb_premultiplied()),
        );
        let disagreeing = vec![image("image"), premultiplied];
        assert!(
            joining(LeafType::IMAGE, &["image", "mask"], disagreeing)
                .verify()
                .is_err(),
            "inputs accepting different alphas"
        );
        let either_alpha = InputSlotContract::new(
            id("mask"),
            LeafType::IMAGE,
            AcceptedEncodings::List(vec![Encoding::SRGB_STRAIGHT_IN_RANGE, srgb_premultiplied()]),
        );
        assert!(
            joining(LeafType::IMAGE, &["mask"], vec![either_alpha])
                .verify()
                .is_err(),
            "an input accepting two alphas"
        );
    }

    fn srgb_premultiplied() -> Encoding {
        Encoding::Color {
            space: ColorSpace::Srgb {
                range: ColorRange::InRange,
            },
            alpha: AlphaEncoding::Premultiplied,
        }
    }

    #[test]
    fn a_well_formed_signature_verifies() {
        let gated = used_when(number("glow_radius"), "glow");
        assert!(signature(vec![toggle("glow"), gated]).verify().is_ok());
    }

    #[test]
    fn two_slots_cannot_share_an_id_even_on_both_sides() {
        assert!(
            signature(vec![number("radius"), number("radius")])
                .verify()
                .is_err()
        );
        assert!(signature(vec![number("image")]).verify().is_err());
    }

    #[test]
    fn an_encoding_must_store_its_slots_kind() {
        let wrong = with_leaf(number("radius"), |leaf| {
            leaf.encodings = AcceptedEncodings::List(vec![Encoding::Bool]);
        });
        assert!(signature(vec![wrong]).verify().is_err());
    }

    #[test]
    fn an_input_accepts_at_least_one_encoding() {
        let wrong = with_leaf(number("radius"), |leaf| {
            leaf.encodings = AcceptedEncodings::List(vec![])
        });
        assert!(signature(vec![wrong]).verify().is_err());
    }

    fn tint(slot_type: LeafType, alpha: AlphaEncoding) -> InputSlotContract {
        InputSlotContract::new(
            id("tint"),
            slot_type,
            AcceptedEncodings::only(Encoding::Color {
                space: ColorSpace::Srgb {
                    range: ColorRange::InRange,
                },
                alpha,
            }),
        )
    }

    /// A colour without alpha has nothing to premultiply by.
    #[test]
    fn a_colour_without_alpha_is_never_premultiplied() {
        let without_alpha = LeafType::single(ValueType::Color);
        let premultiplied = tint(without_alpha.clone(), AlphaEncoding::Premultiplied);
        assert!(signature(vec![premultiplied]).verify().is_err());
        let opaque = tint(without_alpha, AlphaEncoding::Opaque);
        assert!(signature(vec![opaque]).verify().is_ok());
    }

    /// An encoding without alpha would lose a colour's.
    #[test]
    fn a_colour_with_alpha_is_never_stored_opaque() {
        let with_alpha = LeafType::single(ValueType::Color).with_alpha();
        let opaque = tint(with_alpha.clone(), AlphaEncoding::Opaque);
        assert!(signature(vec![opaque]).verify().is_err());
        let premultiplied = tint(with_alpha, AlphaEncoding::Premultiplied);
        assert!(signature(vec![premultiplied]).verify().is_ok());
    }

    /// Dropping alpha is a way to read a colour without one: a reader
    /// accepting none has no alpha to drop.
    #[test]
    fn only_a_reader_of_colours_without_alpha_drops_alpha() {
        let dropping = |slot_type, alpha| {
            InputSlotContract::new(
                id("tint"),
                slot_type,
                AcceptedEncodings::Color(ColorAccepts {
                    color: Some(ColorParts {
                        spaces: Part::List(vec![ColorSpaceId::LinearSrgb]),
                        alphas: Part::List(vec![alpha]),
                        range: AcceptedRange::Overshoot,
                    }),
                    radiance: None,
                    alpha_removal: AlphaRemoval::Drop,
                    radiance_to_color: RadianceToColor::default(),
                }),
            )
        };
        let image = LeafType::function_of_a_position_2d(ValueType::Color);
        let without_alpha = dropping(image.clone(), AlphaEncoding::Opaque);
        assert!(signature(vec![without_alpha]).verify().is_ok());
        let with_alpha = dropping(image.with_alpha(), AlphaEncoding::Straight);
        assert!(signature(vec![with_alpha]).verify().is_err());
    }

    #[test]
    fn a_condition_must_name_a_bool_or_enum_input() {
        let on_number = used_when(number("strength"), "radius");
        assert!(
            signature(vec![number("radius"), on_number])
                .verify()
                .is_err()
        );
        let on_nothing = used_when(number("strength"), "missing");
        assert!(signature(vec![on_nothing]).verify().is_err());
    }

    #[test]
    fn conditions_cannot_loop() {
        assert!(
            signature(vec![used_when(toggle("glow"), "glow")])
                .verify()
                .is_err()
        );
        let first = used_when(toggle("first"), "second");
        let second = used_when(toggle("second"), "first");
        assert!(signature(vec![first, second]).verify().is_err());
    }

    #[test]
    fn any_of_verifies_each_condition_and_finds_a_loop_through_any() {
        let any_of = |slots: &[&str]| {
            Some(Condition::AnyOf(
                slots
                    .iter()
                    .map(|slot| Condition::IsTrue(id(slot)))
                    .collect(),
            ))
        };
        let strength = InputSlotContract {
            used_when: any_of(&["drive_color", "drive_opacity"]),
            ..number("strength")
        };
        let toggles = || vec![toggle("drive_color"), toggle("drive_opacity")];
        assert!(
            signature([toggles(), vec![strength.clone()]].concat())
                .verify()
                .is_ok()
        );

        let on_missing = InputSlotContract {
            used_when: any_of(&["drive_color", "missing"]),
            ..number("strength")
        };
        assert!(
            signature([toggles(), vec![on_missing]].concat())
                .verify()
                .is_err()
        );
        let on_nothing = InputSlotContract {
            used_when: any_of(&[]),
            ..number("strength")
        };
        assert!(signature(vec![on_nothing]).verify().is_err());

        let looping = InputSlotContract {
            used_when: any_of(&["drive_color", "glow"]),
            ..toggle("glow")
        };
        assert!(
            signature(vec![toggle("drive_color"), looping])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_condition_on_an_enum_names_its_options() {
        let fast = || OptionId::new("fast").unwrap();
        let mode = enumeration("mode", vec![fast()]);
        let on = |options: Vec<OptionId>| InputSlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options,
            }),
            ..number("speed")
        };
        let slow = OptionId::new("slow").unwrap();
        assert!(
            signature(vec![mode.clone(), on(vec![fast()])])
                .verify()
                .is_ok()
        );
        assert!(
            signature(vec![mode.clone(), on(vec![slow])])
                .verify()
                .is_err()
        );
        assert!(signature(vec![mode, on(vec![])]).verify().is_err());
    }

    #[test]
    fn all_of_verifies_each_condition_and_lists_one_at_least() {
        let all_of = |slots: &[&str]| InputSlotContract {
            used_when: Some(Condition::AllOf(
                slots
                    .iter()
                    .map(|slot| Condition::IsTrue(id(slot)))
                    .collect(),
            )),
            ..number("strength")
        };
        let toggles = || vec![toggle("glow"), toggle("drive_color")];
        let both = all_of(&["glow", "drive_color"]);
        assert!(signature([toggles(), vec![both]].concat()).verify().is_ok());
        let on_missing = all_of(&["glow", "missing"]);
        assert!(
            signature([toggles(), vec![on_missing]].concat())
                .verify()
                .is_err()
        );
        assert!(
            signature([toggles(), vec![all_of(&[])]].concat())
                .verify()
                .is_err()
        );
    }

    #[test]
    fn only_an_enum_has_options_and_it_has_distinct_ones() {
        let fast = || OptionId::new("fast").unwrap();
        let mode = |options| enumeration("mode", options);
        assert!(signature(vec![mode(vec![fast()])]).verify().is_ok());
        assert!(signature(vec![mode(vec![])]).verify().is_err());
        assert!(
            signature(vec![mode(vec![fast(), fast()])])
                .verify()
                .is_err()
        );
        let number_with_options = with_leaf(number("speed"), |leaf| leaf.options = vec![fast()]);
        assert!(signature(vec![number_with_options]).verify().is_err());
    }

    /// A function baked for an input takes its resolution only from an input of an image's size.
    #[test]
    fn a_resolution_comes_from_an_input_of_an_image_size() {
        let image = |resolution: &str| {
            InputSlotContract::new(id("picture"), LeafType::IMAGE, AcceptedEncodings::Any)
                .with_storage(StorageRequirement::new(
                    StorageFormats::Sampled(crate::SampleType::Float { filterable: true }),
                    ResolutionSource::FromInput(id(resolution)),
                ))
        };
        let size = InputSlotContract::new(
            id("resolution"),
            LeafType::single(ValueType::ImageSize),
            AcceptedEncodings::Any,
        );
        assert!(
            signature(vec![image("resolution"), size.clone()])
                .verify()
                .is_ok()
        );
        assert!(
            signature(vec![image("amount"), number("amount")])
                .verify()
                .is_err()
        );
        assert!(signature(vec![image("missing"), size]).verify().is_err());
    }

    /// Being unsigned is a domain: a `u32` holds only a non-negative slot.
    #[test]
    fn an_unsigned_format_needs_a_non_negative_domain() {
        let count = |domain| {
            let count = InputSlotContract::new(
                id("count"),
                LeafType::single(ValueType::Integer),
                AcceptedEncodings::List(vec![Encoding::Integer]),
            );
            with_leaf(count, |leaf| {
                leaf.domain = domain;
                leaf.storage = Some(StorageRequirement::native(StorageFormats::One(Format::U32)));
            })
        };
        let natural = Domain::NON_NEGATIVE;
        assert!(signature(vec![count(Some(natural))]).verify().is_ok());
        assert!(signature(vec![count(None)]).verify().is_err());
        let any_sign = Domain::inclusive(-1.0, 1.0).unwrap();
        assert!(signature(vec![count(Some(any_sign))]).verify().is_err());
    }

    #[test]
    fn a_role_must_accept_its_slots_type_and_side() {
        let time = number("time").with_role(Role::Inherited(InheritedRole::Clock(
            ClockRole::CurrentTime,
        )));
        assert!(signature(vec![time]).verify().is_err());
        let finished = InputSlotContract::new(
            id("done"),
            LeafType::single(ValueType::Event),
            AcceptedEncodings::List(vec![Encoding::Event]),
        );
        assert!(
            signature(vec![finished.with_role(Role::Finished)])
                .verify()
                .is_err()
        );
    }

    #[test]
    fn a_domain_belongs_to_a_numeric_kind_and_inside_its_restriction() {
        let unit = Domain::inclusive(0.0, 1.0).unwrap();
        let on_toggle = with_leaf(toggle("glow"), |leaf| leaf.domain = Some(unit));
        assert!(signature(vec![on_toggle]).verify().is_err());
        let index = InputSlotContract::new(
            id("row"),
            LeafType::single(ValueType::Index),
            AcceptedEncodings::List(vec![Encoding::Integer]),
        );
        let negative = with_leaf(index, |leaf| {
            leaf.domain = Some(Domain::inclusive(-1.0, 2.0).unwrap());
        });
        assert!(signature(vec![negative]).verify().is_err());
        let percentage = InputSlotContract::new(
            id("amount"),
            LeafType::single(ValueType::Percentage),
            AcceptedEncodings::List(vec![Encoding::Percentage]),
        );
        let past_its_range = with_leaf(percentage, |leaf| {
            leaf.domain = Some(Domain::inclusive(0.0, 2.0).unwrap());
        });
        assert!(
            signature(vec![past_its_range]).verify().is_ok(),
            "a percentage of a range may leave it"
        );
    }

    #[test]
    fn an_archetype_part_is_played_once_and_on_its_side() {
        let from = || number("from").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let twice = InputSlotContract {
            id: id("again"),
            ..from()
        };
        assert!(signature(vec![from(), twice]).verify().is_err());
        let misplaced =
            image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let on_an_output = Signature {
            inputs: vec![],
            outputs: vec![misplaced],
        };
        assert!(on_an_output.verify().is_err());
    }

    #[test]
    fn a_render_size_names_image_outputs_or_the_only_one_or_none() {
        let named = |outputs| signature(vec![render_size(outputs)]).verify();
        assert!(named(vec![id("image")]).is_ok());
        assert!(named(vec![]).is_ok());
        assert!(named(vec![id("depth")]).is_err());
        let two_images = Signature {
            inputs: vec![render_size(vec![])],
            outputs: vec![image_output("left"), image_output("right")],
        };
        assert!(two_images.verify().is_err());
    }

    /// A scene with no image output renders at its caller's size, which an
    /// empty `for_outputs` names: a number read off an ISF it samples.
    #[test]
    fn a_scene_with_no_image_output_reads_its_callers_render_size() {
        let numbers_only = |size| Signature {
            inputs: vec![number("amount"), size],
            outputs: vec![OutputSlotContract::new(
                id("level"),
                LeafType::single(ValueType::Number),
                ProducedEncoding::SameAs(id("amount")),
            )],
        };
        assert!(numbers_only(render_size(vec![])).verify().is_ok());
        assert!(
            numbers_only(render_size(vec![id("level")]))
                .verify()
                .is_err()
        );
    }

    fn render_size(for_outputs: Vec<SlotId>) -> InputSlotContract {
        InputSlotContract::new(
            id("size"),
            LeafType::single(ValueType::ImageSize),
            AcceptedEncodings::List(vec![Encoding::ImageSize]),
        )
        .with_role(Role::Inherited(InheritedRole::RenderSize { for_outputs }))
    }

    /// A Bundle's members are verified as inputs of their own, and its type
    /// is derived from them, roles included.
    #[test]
    fn a_bundle_input_is_its_members() {
        let position = number("x").with_role(Role::Element(ElementRole::Position));
        let bundle = BundleContract::new(vec![position, number("y")], false).unwrap();
        let point = InputSlotContract::bundle(id("point"), bundle);
        let SlotType::Bundle {
            bundle: derived, ..
        } = point.slot_type()
        else {
            panic!("a Bundle input has a Bundle type");
        };
        assert_eq!(derived.members().len(), 2);
        assert_eq!(
            derived.members()[0].role,
            Some(Role::Element(ElementRole::Position))
        );
        assert!(signature(vec![point]).verify().is_ok());

        let wrong_member = with_leaf(number("x"), |leaf| {
            leaf.encodings = AcceptedEncodings::List(vec![])
        });
        let wrong = BundleContract::new(vec![wrong_member], false).unwrap();
        assert!(
            signature(vec![InputSlotContract::bundle(id("point"), wrong)])
                .verify()
                .is_err()
        );
    }

    /// A member arrives with its Bundle: a condition or a compile-time flag
    /// of its own would mean nothing.
    #[test]
    fn a_bundle_member_has_no_condition_and_is_not_compile_time() {
        let in_point = |member: InputSlotContract| {
            let bundle = BundleContract::new(vec![member], false).unwrap();
            signature(vec![
                toggle("glow"),
                InputSlotContract::bundle(id("point"), bundle),
            ])
        };
        assert!(in_point(number("x")).verify().is_ok());
        assert!(in_point(used_when(number("x"), "glow")).verify().is_err());
        let compile_time = InputSlotContract {
            compile_time: true,
            ..number("x")
        };
        assert!(in_point(compile_time).verify().is_err());
    }
}
