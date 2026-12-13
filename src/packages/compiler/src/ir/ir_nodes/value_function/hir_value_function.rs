use super::RowLayout;
use crate::FRAME_WGSL;
use crate::gpu_helpers::{
    CapturedTexture, FOOTPRINT_IMPORTS, ReadAdapters, add_texture_reading_part, conversions_wgsl,
    option_constants_wgsl, texture_read_size, texture_read_size_type,
};
use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{
    InputPin, InputPinGroup, IntoOutputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction,
};
use crate::shader_interface::{
    FragmentStageUse, calls_elsewhere, calls_per_evaluation, fragment_stage_uses, function_cost,
    verify_calls_declared,
};
use crate::uniform_field::wgsl_type_of_code;
use crate::wgsl_composer::{
    CodeEnvironment, FunctionSignature, PartFunction, PartItem, PartNames, SignatureArgument,
    WgslComposer,
};
use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::{DataType, SamplerFilter};
use shader_utils::TextureConvention;
use slots::prelude::EnumOption;
use slots::{
    AlphaEncoding, Application, AppliedInput, Bounds, CodeEncoding, Encoding, Form, InputKind,
    LeafType, Parameters, ResolvedValueConversion, SlotId, Stored, ValueType,
    application_of_types, applied_code_encoding, placed_output,
};
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

/// What a ValueFunction's code costs ([`HirValueFunction::cost_profile`]).
#[derive(Clone, Debug)]
pub(crate) struct CostProfile {
    /// One evaluation of its own code, calling what is wired into its inputs costing nothing.
    pub(crate) own_cost: f64,
    /// How many times one evaluation calls each input.
    pub(crate) reads: Vec<(SlotId, f64)>,
}

impl CostProfile {
    /// How many times one evaluation calls the input `id`.
    pub(crate) fn reads_of(&self, id: &SlotId) -> f64 {
        (self.reads.iter())
            .find_map(|(input, reads)| (input == id).then_some(*reads))
            .unwrap_or(0.)
    }
}

/// The last [`HirValueFunction::cost_profile`] composed, with the [`HirValueFunction::hash_code`]
/// it was composed for: composed again once its code changes, whatever changed it.
#[derive(Debug, Default)]
struct CostProfileCache(Mutex<Option<(u64, Arc<CostProfile>)>>);

impl Clone for CostProfileCache {
    fn clone(&self) -> Self {
        Self(Mutex::new(utils::lock(&self.0).clone()))
    }
}

/// The code of a [`HirValueFunction`] composed alone (`HirValueFunction::composed_alone`).
struct ComposedAlone {
    composer: WgslComposer,
    /// Its part.
    part: PartNames,
    /// The stub each input is bound to, and the input's id.
    stubs: HashMap<naga::Handle<naga::Function>, String>,
}

/// The names of the texture and the sampler the prelude of code composed alone declares for its
/// `index`th read of a texture of its own.
fn stub_texture_and_sampler(index: usize) -> (String, String) {
    (
        format!("stub_texture_{index}"),
        format!("stub_sampler_{index}"),
    )
}

/// A ValueFunction: WGSL defining a function, `fn main` by convention, whose signature is the type
/// it declares it computes - one argument per parameter - and that returns what it computes. Its
/// code reads each input by calling it by its id - `radius()` for a single value, `shape(p)` for a
/// function of `p` - and a single value wired into an input is called as a constant function of
/// it. A function wired where it reads one value is applied by type ([`Self::apply_wired`]):
/// lifted, read at the point it is evaluated at, or called at the value of a role input by the
/// domain rule. Passed as a function of some of its inputs ([`Self::as_function_of`]), it reads
/// them from its arguments. See `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirValueFunction {
    pub label: Option<String>,
    /// Shared by every placement of its Brick, which each clone it.
    wgsl: Arc<str>,
    /// The name of the function of `wgsl` computing it: its other functions are its own helpers.
    function: Arc<str>,
    /// What its function's signature declares it computes.
    declared_type: ValueFunctionType,
    /// What it computes where it is placed: what it declares, over the parameters of what is
    /// lifted into its inputs, or the function its domain input is called as. Placed again by
    /// each call changing how an input reads what is wired into it.
    computed_type: ValueFunctionType,
    /// What its code is composed in: its holder's modules, and its dimension.
    environment: CodeEnvironment,
    #[hir_node(pin_in = "pin")]
    pub(crate) inputs: Vec<ValueFunctionInput>,
    /// Its Table inputs, each read through accessors over its rows packed into one buffer
    /// (`RowLayout`), which its consumer packs when it composes it.
    #[hir_node(pin_in = "pin")]
    pub(crate) tables: Vec<ValueFunctionTable>,
    /// The inputs its code reads from its own arguments, in order: those of a ValueFunction passed
    /// as a function of them, none otherwise.
    pub(crate) argument_inputs: Vec<ArgumentInput>,
    /// The input naming the space it computes a colour in, known only at runtime
    /// (`CodeEncoding::ColorSpaceAtRuntime`).
    computed_space: Option<SlotId>,
    /// The code lowered by naga its WGSL calls, if any ([`Self::set_texture_reading_code`]).
    texture_reading_code: Option<TextureReadingCode>,
    cost_profile: CostProfileCache,
    /// The input it computes, at each point, from what that input computes there alone
    /// ([`Self::set_pointwise_of`]).
    pointwise_of: Option<SlotId>,
}

/// Code written in another language - an ISF's GLSL - lowered by naga, which the WGSL of a
/// [`HirValueFunction`] calls under the name of its function: a part of whatever shader composes
/// the ValueFunction, with no entry point. It reads its image inputs through their read functions
/// (`shader_utils::rewrite_image_reads`), declared as stubs, each implemented where it is composed
/// by calling the function wired into an input of the ValueFunction ([`TextureRead`]).
#[derive(Debug, Clone)]
pub struct TextureReadingCode {
    /// Shared by every placement of its scene, which each clone it.
    module: Arc<naga::Module>,
    /// What identifies `module` in [`HirValueFunction::hash_code`].
    module_hash: u64,
    function: String,
    reads: Vec<TextureReadInputs>,
    /// Why the ValueFunction calling it needs the fragment stage, found once: what its lowered
    /// code is never changes.
    fragment_stage_uses: Vec<FragmentStageUse>,
}

impl TextureReadingCode {
    pub(crate) fn module(&self) -> &naga::Module {
        &self.module
    }

    /// The name of its function the ValueFunction's WGSL calls.
    pub(crate) fn function(&self) -> &str {
        &self.function
    }

    pub(crate) fn reads(&self) -> &[TextureReadInputs] {
        &self.reads
    }
}

/// A session hash of `module`, from its debug form: two modules lowered from the same source
/// share it.
fn module_hash(module: &naga::Module) -> u64 {
    /// Writes what it is given into a hasher.
    struct HashWriter<'a>(&'a mut DefaultHasher);
    impl fmt::Write for HashWriter<'_> {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    utils::session_hash_with(|hasher| {
        // Writing into a hasher never fails.
        let _ = write!(HashWriter(hasher), "{module:?}");
    })
}

/// An image code reads as a texture, through its read functions: its name in the code, which its
/// read functions are named after, through `filter`, by the `convention` its format declares.
#[derive(Debug, Clone, Hash)]
pub struct TextureRead {
    pub image: String,
    /// `Nearest` reads each texel of its resolution whole: an image read pixel for pixel, whose
    /// texels a linear filter would blend where rounding moves a read off their centre.
    pub filter: SamplerFilter,
    pub convention: TextureConvention,
    pub access: TextureAccess,
}

/// How code reads an image of a [`TextureRead`]. See `343-ISF Captured Textures.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TextureAccess {
    /// Through its read functions only, what is wired in composed where they are called.
    ReadFunctions,
    /// Also through the texture and the sampler the code declares as these globals, by the reads
    /// no read function expresses (`textureGather`), or by every read where which call reads the
    /// image is unknown to its rewrite: what is wired in is baked into an image at the resolution
    /// it is read over, which the globals bind, sampled through `filter`, clamped to its edge. Its
    /// read functions then read that image too.
    ReadFunctionsAndTexture { texture: String, sampler: String },
}

impl TextureRead {
    /// The read of `image` through `filter`, as `access` says, by GL's convention: a read of code
    /// written for a GL host (an ISF).
    pub fn gl(image: &str, filter: SamplerFilter, access: TextureAccess) -> Self {
        Self {
            image: image.to_owned(),
            filter,
            convention: shader_utils::GL_TEXTURE_CONVENTION,
            access,
        }
    }

    /// What the code reads: an image in its convention's encoding, whatever is wired in converted
    /// into it.
    pub fn function_type(&self) -> ValueFunctionType {
        ValueFunctionType {
            encoding: self.convention.encoding.into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        }
    }
}

/// A [`TextureRead`] of a ValueFunction: the input taking what it reads - its
/// [`TextureRead::function_type`] - and the one taking the resolution it reads it over, a
/// [`texture_read_size_type`], wired when the ValueFunction expands
/// (`texture_read_size`).
#[derive(Debug, Clone, Hash)]
pub(crate) struct TextureReadInputs {
    pub(crate) texture_read: TextureRead,
    pub(crate) function_input: SlotId,
    pub(crate) size_input: SlotId,
}

// An input of a ValueFunction: its pin, named after its id and of the type of what is wired into
/// it, the type its code calls it as, and how its code reads what is wired.
#[derive(Debug, Clone)]
pub(crate) struct ValueFunctionInput {
    pub(crate) id: SlotId,
    pub(crate) pin: InputPin<TypedAtConstruction>,
    pub(crate) reads: ValueFunctionType,
    /// A role input is what the domain rule applies to.
    pub(crate) kind: InputKind,
    pub(crate) application: Application,
    /// An Enum's options, each a constant its code compares it with (`extrapolation_REPEAT`);
    /// none for any other ValueType.
    pub(crate) options: Vec<EnumOption>,
    /// How far from the point it is evaluated at its code calls it, as its Brick declares
    /// (`slots::Bounds`), which [`HirValueFunction::verify`] requires of an input its code calls
    /// elsewhere.
    pub(crate) bounds: Option<Bounds>,
    /// The input naming the space it reads a colour in, known only at runtime
    /// (`CodeEncoding::ColorSpaceAtRuntime`).
    pub(crate) space: Option<SlotId>,
    /// Where it is the subject whose alpha the ValueFunction's colour carries on
    /// (`slots::AppliedInput::straight_read_conversion`), what its code reads of the colour
    /// lifted into it, read straight - its pin taking that colour premultiplied, in linear light
    /// ([`linear_light_of`]).
    pub(crate) straight_read_conversion: Option<ResolvedValueConversion>,
}

/// A Table input of a ValueFunction: its pin, named after its id, taking the Table, whose rows its
/// consumer packs as `layout` says (`HirPackTable`), which its code reads through `<id>_count()`
/// and `<id>_<member>(row)`.
#[derive(Debug, Clone)]
pub(crate) struct ValueFunctionTable {
    pub(crate) id: SlotId,
    pub(crate) pin: InputPin<TypedAtConstruction>,
    pub(crate) layout: RowLayout,
    /// The input naming the space it reads a colour member in, known only at runtime
    /// (`RowLayout::reads_a_runtime_space`).
    pub(crate) space: Option<SlotId>,
}

impl ValueFunctionTable {
    /// Its accessors over `rows`, the `array<u32>` its rows are packed into, which
    /// `rows_declaration` declares when the composer's prelude does not, added to `composer` as one
    /// part: each under the name its code calls it by (`keys_count`, `keys_position`,
    /// `keys_LINEAR`). A colour member read in a space known only at runtime is packed in it,
    /// read as it is.
    pub(crate) fn add_accessors(
        &self,
        composer: &mut WgslComposer,
        rows: &str,
        rows_declaration: &str,
    ) -> Result<Vec<(String, PartItem)>> {
        let accessors = self.layout.accessors(self.id.as_str(), rows)?;
        let wgsl = std::iter::once(rows_declaration)
            .chain(accessors.iter().map(|(_, wgsl)| wgsl.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        let part = composer.add_part(&wgsl, &[], &CodeEnvironment::none())?;
        (accessors.into_iter())
            .map(|(name, _)| {
                let item = part.bindable_item(&name)?;
                Ok((name, item))
            })
            .collect()
    }
}

/// An input a ValueFunction passed as a function reads from its argument.
#[derive(Debug, Clone)]
pub(crate) struct ArgumentInput {
    pub(crate) id: SlotId,
    pub(crate) reads: ValueFunctionType,
}

/// What code declared to compute `declared` computes once `applied` apply what is wired into them
/// ([`ValueFunctionType::applied`]): the function a domain input is called as, in the encoding it
/// is wired in; else `declared` over the point its lifted inputs read at
/// (`slots::placed_output`). What a call's output and the ValueFunction it places both compute.
pub fn placed_function_type(
    declared: &ValueFunctionType,
    applied: &[AppliedInput],
) -> Result<ValueFunctionType> {
    let placed = placed_output(&declared.leaf_type(), applied)?;
    Ok(ValueFunctionType {
        encoding: applied_code_encoding(declared.encoding, applied)?,
        form: placed.form().clone(),
    })
}

/// What a ValueFunction computes, or what one of its inputs gives it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValueFunctionType {
    /// The encoding its code holds the value in, which decides its WGSL type: a colour's space
    /// maybe known only at runtime.
    pub encoding: CodeEncoding,
    /// What it is a function of: `Form::Value` for a single value.
    pub form: Form,
}

impl ValueFunctionType {
    pub fn leaf_type(&self) -> LeafType {
        self.encoding.leaf_type(self.form.clone())
    }

    pub fn pin_type(&self) -> PinType {
        PinType::ValueFunction(self.clone())
    }

    /// What code holds a `leaf` in, reading or computing it in `encoding` - the encoding a
    /// contract's code holds a slot in at its placement
    /// (`slots::InputSlotContract::bound_code_encoding`,
    /// `slots::OutputSlotContract::bound_code_encoding`). An internal error for an encoding of
    /// another ValueType.
    pub fn of_code(leaf: &LeafType, encoding: impl Into<CodeEncoding>) -> Result<Self> {
        let encoding = encoding.into();
        if encoding.value_type() != *leaf.value_type() {
            return Err(internal_error!(
                "a {:?} held by code in an encoding of a {:?}",
                leaf.value_type(),
                encoding.value_type()
            ));
        }
        Ok(Self {
            encoding,
            form: leaf.form().clone(),
        })
    }

    /// The function an input whose code reads `declared` reads what is wired into it as, applied
    /// as `applied` says: over the wired function's parameters where lifted, or that function in
    /// the encoding it is wired in by the domain rule.
    pub fn applied(declared: &Self, applied: &AppliedInput) -> Result<Self> {
        match applied.application {
            Application::Direct => Ok(declared.clone()),
            // The colour itself, its alpha kept, which its code reads straight.
            Application::Lifted if applied.straight_read_conversion.is_some() => Self::of_code(
                &applied.wired,
                linear_light_of(*applied.wired.value_type(), AlphaEncoding::Premultiplied)?,
            ),
            Application::Lifted => Ok(Self {
                encoding: declared.encoding,
                form: applied.wired.form().clone(),
            }),
            Application::ByDomainRule => Self::of_code(
                &applied.wired,
                applied_code_encoding(declared.encoding, std::slice::from_ref(applied))?,
            ),
        }
    }

    /// A WGSL function `name` of this type, which ignores its arguments and returns `value`.
    pub(crate) fn wgsl_function_returning(&self, name: &str, value: &str) -> Result<String> {
        self.wgsl_function(name, &format!("return {value};"))
    }

    /// A WGSL function `name` of this type, its arguments named as [`argument_name`] names them,
    /// whose body is `body`.
    pub(crate) fn wgsl_function(&self, name: &str, body: &str) -> Result<String> {
        let arguments = (self.parameter_wgsl_types()?.iter().enumerate())
            .map(|(index, ty)| format!("{}: {ty}", argument_name(index)))
            .collect::<Vec<_>>()
            .join(", ");
        let result = wgsl_type_of_code(&self.encoding)?;
        Ok(format!("fn {name}({arguments}) -> {result} {{ {body} }}"))
    }

    /// Its arguments, as a function of [`Self::wgsl_function`] names them, passed on.
    pub(crate) fn wgsl_argument_list(&self) -> Result<String> {
        Ok((0..self.parameter_wgsl_types()?.len())
            .map(argument_name)
            .collect::<Vec<_>>()
            .join(", "))
    }

    /// Each parameter's ValueType, in order: none for a single value.
    pub(crate) fn parameter_value_types(&self) -> Vec<ValueType> {
        (self.form.parameters().into_iter())
            .flat_map(Parameters::value_types)
            .collect()
    }

    pub(crate) fn parameter_wgsl_types(&self) -> Result<Vec<&'static str>> {
        match &self.form {
            Form::Value => Ok(Vec::new()),
            Form::Function { parameters } => (parameters.value_types())
                .map(parameter_wgsl_type)
                .collect(),
            Form::List => Err(unsupported_error!("a ValueFunction of a List")),
        }
    }
}

/// The name of the `index`-th argument of a WGSL function [`ValueFunctionType::wgsl_function`]
/// writes.
pub(crate) fn argument_name(index: usize) -> String {
    format!("argument_{index}")
}

/// The encoding holding a colour of `value_type` in linear light, its alpha `alpha`: a `Color`
/// in linear sRGB, `Radiance` relative to the reference white. An internal error for a ValueType
/// that is no colour.
pub(crate) fn linear_light_of(value_type: ValueType, alpha: AlphaEncoding) -> Result<Encoding> {
    match value_type {
        ValueType::Color => Ok(Encoding::linear_color(alpha)),
        ValueType::Radiance => Ok(Encoding::relative_radiance(alpha)),
        other => Err(internal_error!("a {} is no colour", other.label())),
    }
}

impl HirValueFunction {
    /// Feeds `hasher` what identifies its code: what it composes into, without composing it -
    /// its WGSL and the modules it imports, what it computes and how each input reads what is
    /// wired into it. What is wired into it is its caller's to hash.
    pub(crate) fn hash_code(&self, hasher: &mut impl Hasher) -> Result<()> {
        // Destructured, so a field added later is hashed or said not to be.
        let Self {
            label: _,
            wgsl,
            function,
            declared_type,
            computed_type,
            environment,
            inputs,
            tables,
            argument_inputs,
            computed_space,
            texture_reading_code,
            cost_profile: _,
            pointwise_of,
        } = self;
        environment.hash_code(wgsl, hasher)?;
        (
            function,
            declared_type,
            computed_type,
            computed_space,
            pointwise_of,
        )
            .hash(hasher);
        for input in inputs {
            let ValueFunctionInput {
                id,
                pin: _,
                reads,
                kind,
                application,
                options,
                bounds,
                space,
                straight_read_conversion,
            } = input;
            (
                id,
                reads,
                kind,
                application,
                options,
                bounds,
                space,
                straight_read_conversion,
            )
                .hash(hasher);
        }
        for table in tables {
            (&table.id, &table.layout, &table.space).hash(hasher);
        }
        for argument in argument_inputs {
            (&argument.id, &argument.reads).hash(hasher);
        }
        if let Some(code) = texture_reading_code {
            (code.module_hash, &code.function, &code.reads).hash(hasher);
        }
        Ok(())
    }

    /// `wgsl` defines `fn <function>`, computing `declared_type`, calls each of `inputs` - its id,
    /// the type it calls it as, and whether it is a role input - by its id, and is composed in
    /// `environment`. Errs on two inputs of one id; its code is verified only when it is composed
    /// into a shader, or by [`Self::verify`]: a naga parse with its modules, never for the UI
    /// thread to wait on.
    pub fn new(
        wgsl: impl Into<Arc<str>>,
        function: &str,
        declared_type: ValueFunctionType,
        inputs: Vec<(SlotId, ValueFunctionType, InputKind)>,
        environment: CodeEnvironment,
    ) -> Result<Self> {
        let mut function = Self {
            label: None,
            wgsl: wgsl.into(),
            function: function.into(),
            computed_type: declared_type.clone(),
            declared_type,
            environment,
            inputs: Vec::with_capacity(inputs.len()),
            tables: Vec::new(),
            argument_inputs: Vec::new(),
            texture_reading_code: None,
            cost_profile: CostProfileCache::default(),
            computed_space: None,
            pointwise_of: None,
        };
        for (id, reads, kind) in inputs {
            function.add_input(id, reads, kind)?;
        }
        Ok(function)
    }

    /// Its code calls its input `id`, reading it as `reads`. Errs on an input of that id already.
    fn add_input(&mut self, id: SlotId, reads: ValueFunctionType, kind: InputKind) -> Result<()> {
        self.verify_no_input(&id)?;
        self.inputs.push(ValueFunctionInput {
            pin: InputPin::new_typed(id.as_str(), reads.pin_type()),
            id,
            reads,
            kind,
            application: Application::Direct,
            options: Vec::new(),
            bounds: None,
            space: None,
            straight_read_conversion: None,
        });
        Ok(())
    }

    /// Errs on an input `id`, of a value or a Table.
    fn verify_no_input(&self, id: &SlotId) -> Result<()> {
        let mut ids = (self.inputs.iter().map(|input| &input.id))
            .chain(self.tables.iter().map(|table| &table.id));
        if ids.any(|existing| existing == id) {
            return Err(internal_error!(
                "a ValueFunction declares two inputs `{id}`"
            ));
        }
        Ok(())
    }

    /// Its WGSL calls `function` of `module`, code lowered by naga, reading each image of
    /// `reads` from the producer given with it: an input taking it and one taking the resolution
    /// it is read over added for each, the second wired when it expands. Errs on code that does
    /// not compose.
    pub fn set_texture_reading_code(
        &mut self,
        module: naga::Module,
        function: &str,
        reads: Vec<(TextureRead, OutputPin<TypedAtConstruction>)>,
    ) -> Result<()> {
        let mut texture_reading = Vec::with_capacity(reads.len());
        for (index, (read, wired)) in reads.into_iter().enumerate() {
            let function_input = SlotId::new(format!("texture_read_{index}"))?;
            let size_input = SlotId::new(format!("texture_read_{index}_size"))?;
            let ordinary = InputKind::Ordinary;
            self.add_input(function_input.clone(), read.function_type(), ordinary)?;
            self.add_input(size_input.clone(), texture_read_size_type(), ordinary)?;
            self.input_pin(function_input.as_str())?.connect(wired)?;
            texture_reading.push(TextureReadInputs {
                texture_read: read,
                function_input,
                size_input,
            });
        }
        self.texture_reading_code = Some(TextureReadingCode {
            module_hash: module_hash(&module),
            module: Arc::new(module),
            function: function.to_owned(),
            reads: texture_reading,
            fragment_stage_uses: Vec::new(),
        });
        let uses = self.composed_fragment_stage_uses()?;
        if let Some(code) = &mut self.texture_reading_code {
            code.fragment_stage_uses = uses;
        }
        Ok(())
    }

    pub(crate) fn texture_reading_code(&self) -> Option<&TextureReadingCode> {
        self.texture_reading_code.as_ref()
    }

    /// Reads the Table input `id` through its accessors over its rows packed as `layout` says
    /// ([`RowLayout`]). Errs on an input of that id already.
    pub fn add_table(&mut self, id: SlotId, layout: RowLayout) -> Result<()> {
        self.verify_no_input(&id)?;
        self.tables.push(ValueFunctionTable {
            // Packed into the encodings its code reads, whatever its columns hold.
            pin: InputPin::new_typed(id.as_str(), DataType::Slot(layout.table().slot_type()))
                .with_part_accepts(slots::AcceptedEncodings::Any),
            id,
            layout,
            space: None,
        });
        Ok(())
    }

    /// Its code compares its Enum input `input` with a constant per option of `options`, named
    /// after the input and the option (`extrapolation_REPEAT`), of the number it reads it as.
    pub fn set_options(&mut self, input: &str, options: Vec<EnumOption>) -> Result<()> {
        self.input_mut(input)?.options = options;
        Ok(())
    }

    /// Its Brick declares how far from the point it is evaluated at its code calls its function
    /// input `input`: `bounds`.
    pub fn declare_bounds(&mut self, input: &str, bounds: Bounds) -> Result<()> {
        self.input_mut(input)?.bounds = Some(bounds);
        Ok(())
    }

    /// Its input `input` - or a member of its Table input `input` - reads a colour in the space its
    /// input `space` holds, known only at runtime (`CodeEncoding::ColorSpaceAtRuntime`). An
    /// internal error where it reads no such colour, or has no input `space`.
    pub fn read_in_space_of(&mut self, input: &str, space: &SlotId) -> Result<()> {
        self.input(space.as_str())?;
        if let Some(table) = (self.tables.iter_mut()).find(|table| table.id.as_str() == input) {
            if !table.layout.reads_a_runtime_space() {
                return Err(internal_error!(
                    "the Table `{input}` reads a colour in the space `{space}` holds, but no member in it"
                ));
            }
            table.space = Some(space.clone());
            return Ok(());
        }
        let slot = self.input_mut(input)?;
        if slot.reads.encoding.fixed().is_some() {
            return Err(internal_error!(
                "the input `{input}` reads a colour in the space `{space}` holds, but in {:?}",
                slot.reads.encoding
            ));
        }
        slot.space = Some(space.clone());
        Ok(())
    }

    /// It computes a colour in the space its input `space` holds, known only at runtime. An
    /// internal error where it computes no such colour, or has no input `space`.
    pub fn compute_in_space_of(&mut self, space: &SlotId) -> Result<()> {
        self.input(space.as_str())?;
        if self.declared_type.encoding.fixed().is_some() {
            return Err(internal_error!(
                "a ValueFunction computes a colour in the space `{space}` holds, but in {:?}",
                self.declared_type.encoding
            ));
        }
        self.computed_space = Some(space.clone());
        Ok(())
    }

    /// The input naming the space it computes a colour in, known only at runtime.
    pub(crate) fn computed_space(&self) -> Option<&SlotId> {
        self.computed_space.as_ref()
    }

    /// It computes, at each point, what its input `input` computes there alone - a conversion
    /// (`Self::converting`) - so code reading it as a texture reads it over the resolution and the
    /// region of the ImageData that input reads (`source_image_data_of`). Declared, never derived
    /// from how it reads that input (`351-One Conversion Plan.md`). An internal error where it has
    /// no input `input`.
    pub(crate) fn set_pointwise_of(&mut self, input: SlotId) -> Result<()> {
        self.input(input.as_str())?;
        self.pointwise_of = Some(input);
        Ok(())
    }

    /// The input it computes pointwise from ([`Self::set_pointwise_of`]).
    pub(crate) fn pointwise_of(&self) -> Option<&ValueFunctionInput> {
        let id = self.pointwise_of.as_ref()?;
        self.inputs.iter().find(|input| input.id == *id)
    }

    /// The constants its code compares its Enum inputs with, added to `composer` as one part, each
    /// under its name.
    pub(crate) fn add_option_constants(
        &self,
        composer: &mut WgslComposer,
    ) -> Result<Vec<(String, PartItem)>> {
        let mut constants = Vec::new();
        for input in &self.inputs {
            let options =
                (input.options.iter()).map(|option| (option.as_string.as_str(), option.as_int));
            constants.extend(option_constants_wgsl(
                input.id.as_str(),
                wgsl_type_of_code(&input.reads.encoding)?,
                options,
            ));
        }
        if constants.is_empty() {
            return Ok(Vec::new());
        }
        let wgsl = (constants.iter())
            .map(|(_, wgsl)| wgsl.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let part = composer.add_part(&wgsl, &[], &CodeEnvironment::none())?;
        (constants.into_iter())
            .map(|(name, _)| {
                let item = part.bindable_item(&name)?;
                Ok((name, item))
            })
            .collect()
    }

    /// Reads what is wired into its input `input` as `applied` says - of `applied.wired`,
    /// in `applied.wired_encoding` where known, needed where it is called by the domain rule -,
    /// as [`application_of_types`] applies it, and places what it computes again
    /// ([`placed_output`]) - an internal error where that is not `applied.application`, which
    /// its scene's contract says. Where the input is the subject whose alpha its UiNode's colours
    /// carry on, its code reads the colour lifted into it, its alpha handed over by the wire, as
    /// `applied.straight_read_conversion` says: straight if it computes a colour, which takes that
    /// alpha, composited over black otherwise. A user error where the parameters do not merge, or two inputs are read by
    /// the domain rule; an internal error on an alpha forwarded by an input that lifts nothing.
    pub fn apply_wired(&mut self, input: &str, applied: &AppliedInput) -> Result<()> {
        let slot = self.input_mut(input)?;
        let application = application_of_types(&slot.reads.leaf_type(), slot.kind, &applied.wired);
        if application != applied.application {
            return Err(internal_error!(
                "the input `{input}` applies what is wired into it {application:?}, its contract {:?}",
                applied.application
            ));
        }
        let straight_read_conversion = applied.straight_read_conversion;
        if straight_read_conversion.is_some() && application != Application::Lifted {
            return Err(internal_error!(
                "the input `{input}` forwards the alpha of what it reads by {application:?}"
            ));
        }
        if application == Application::Direct {
            return Ok(());
        }
        let pin_type = ValueFunctionType::applied(&slot.reads, applied)?;
        slot.pin = InputPin::new_typed(input, pin_type.pin_type());
        slot.application = application;
        slot.straight_read_conversion = straight_read_conversion;
        self.computed_type = self.placed_type()?;
        Ok(())
    }

    /// What it computes once its inputs are applied as they are.
    fn placed_type(&self) -> Result<ValueFunctionType> {
        let applied: Vec<AppliedInput> = (self.inputs.iter())
            .filter(|input| input.application != Application::Direct)
            .map(|input| {
                let wired = input.wired_type()?;
                Ok(AppliedInput {
                    id: input.id.clone(),
                    application: input.application,
                    wired: wired.leaf_type(),
                    wired_encoding: Some(wired.encoding),
                    straight_read_conversion: input.straight_read_conversion,
                })
            })
            .collect::<Result<_>>()?;
        placed_function_type(&self.declared_type, &applied)
    }

    /// It passed as the function of its inputs `arguments` it computes: their types, in that
    /// order, to what it declares, read from its arguments, which have no pin; its other inputs
    /// keep theirs. Only where `slots::Interface::arguments_for` says it can be: an internal error
    /// where it is no single value, applies a function wired into an input, or an argument is
    /// none of its inputs, a function, or given twice.
    pub fn as_function_of(&self, arguments: &[SlotId]) -> Result<Self> {
        let not_passable = || {
            internal_error!(
                "a ValueFunction computing a {} passed as a function of {arguments:?}, which it is not",
                self.computed_type.pin_type()
            )
        };
        let applies_none =
            (self.inputs.iter()).all(|input| input.application == Application::Direct);
        if self.declared_type.form != Form::Value || !applies_none {
            return Err(not_passable());
        }
        let mut passed = self.clone();
        let mut taken = Vec::with_capacity(arguments.len());
        for id in arguments {
            let at = (passed.inputs.iter())
                .position(|input| input.id == *id && input.reads.form == Form::Value)
                .ok_or_else(not_passable)?;
            let input = passed.inputs.remove(at);
            taken.push(ArgumentInput {
                id: input.id,
                reads: input.reads,
            });
        }
        let parameters = (taken.iter())
            .map(|argument| argument.reads.encoding.value_type())
            .collect();
        let parameters =
            Parameters::new(parameters).internal_context("a ValueFunction passed as a function")?;
        passed.computed_type = ValueFunctionType {
            encoding: self.declared_type.encoding,
            form: Form::Function { parameters },
        };
        passed.argument_inputs = taken;
        Ok(passed)
    }

    /// The function of `parameters`, each a single value its code holds in an encoding, returning
    /// the one `returned` as it is. An internal error where `returned` is none of them.
    pub fn identity(parameters: &[(SlotId, CodeEncoding)], returned: &SlotId) -> Result<Self> {
        let value = |encoding: CodeEncoding| ValueFunctionType {
            encoding,
            form: Form::Value,
        };
        let (_, encoding) = (parameters.iter())
            .find(|(id, _)| id == returned)
            .with_internal_context(|| format!("the identity of `{returned}`, no parameter"))?;
        let wgsl = format!(
            "fn main() -> {} {{ return {returned}(); }}",
            wgsl_type_of_code(encoding)?
        );
        let inputs = (parameters.iter())
            .map(|(id, encoding)| (id.clone(), value(*encoding), InputKind::Ordinary))
            .collect();
        let ids: Vec<SlotId> = parameters.iter().map(|(id, _)| id.clone()).collect();
        Self::new(
            wgsl,
            "main",
            value(*encoding),
            inputs,
            CodeEnvironment::none(),
        )?
        .as_function_of(&ids)
    }

    /// Errs on code that does not compile, each input bound to a stub of its type, or declares no
    /// `fn <function>` of its declared type's parameters and result, naming its line in its WGSL;
    /// and where its code calls an image input - a function of a 2D position, which a bake of
    /// what is wired there covers part of the frame of - away from the point it is evaluated at,
    /// its first `Position2D`, but the input declares no `bounds`.
    pub fn verify(&self) -> Result<()> {
        let composed = self.composed_alone()?;
        let function = self.verify_signature(&composed.composer, &composed.part)?;
        self.verify_bounds_declared(&composed, function)
    }

    /// Errs where `function`, computing it in `composed`, calls an image input away from the
    /// point it is evaluated at, its first `Position2D`, but the input declares no `bounds`.
    fn verify_bounds_declared(
        &self,
        composed: &ComposedAlone,
        function: PartFunction,
    ) -> Result<()> {
        let input = |id: &str| (self.inputs.iter()).find(|input| input.id.as_str() == id);
        let images = (composed.stubs.iter())
            .filter(|(_, id)| {
                input(id)
                    .is_some_and(|input| input.reads.leaf_type().is_function_of_a_position_2d())
            })
            .map(|(stub, id)| (*stub, id.clone()))
            .collect();
        let parameters = self.declared_type.parameter_value_types();
        let point = (parameters.iter()).position(|value_type| *value_type == ValueType::Position2D);
        let point_arguments = (0..parameters.len())
            .map(|index| Some(index) == point)
            .collect::<Vec<_>>();
        let module = composed.composer.module();
        let found = calls_elsewhere(module, function.handle(), &point_arguments, &images);
        let declares = |id: &str| input(id).is_some_and(|input| input.bounds.is_some());
        verify_calls_declared(found, declares, &composed.part)
    }

    /// Why its own code needs the fragment stage - a derivative, a sample choosing its own level -
    /// in its function or a helper it calls, each named as its code wrote it; empty when it runs
    /// in any stage. What is wired into its inputs is not its code: each is asked on its own.
    pub(crate) fn fragment_stage_uses(&self) -> Result<Vec<FragmentStageUse>> {
        match &self.texture_reading_code {
            Some(code) => Ok(code.fragment_stage_uses.clone()),
            None => self.composed_fragment_stage_uses(),
        }
    }

    /// What one evaluation of its own code costs, what is wired into its inputs aside, and how many
    /// times one evaluation calls each of its inputs, loops counted (`function_cost`).
    pub(crate) fn cost_profile(&self) -> Result<Arc<CostProfile>> {
        let mut hashed = Ok(());
        let code = utils::session_hash_with(|hasher| hashed = self.hash_code(hasher));
        hashed?;
        if let Some((composed_for, profile)) = &*utils::lock(&self.cost_profile.0)
            && *composed_for == code
        {
            return Ok(profile.clone());
        }
        let profile = Arc::new(self.composed_cost_profile()?);
        *utils::lock(&self.cost_profile.0) = Some((code, profile.clone()));
        Ok(profile)
    }

    fn composed_cost_profile(&self) -> Result<CostProfile> {
        let composed = self.composed_alone()?;
        let function = self.verify_signature(&composed.composer, &composed.part)?;
        let module = composed.composer.module();
        let own_cost = function_cost(module, function.handle(), &|called| {
            composed.stubs.contains_key(&called).then_some(0.)
        });
        let reads = (composed.stubs.iter())
            .map(|(stub, id)| {
                let reads = calls_per_evaluation(module, function.handle(), *stub);
                Ok((SlotId::new(id)?, reads))
            })
            .collect::<Result<_>>()?;
        Ok(CostProfile { own_cost, reads })
    }

    /// [`Self::fragment_stage_uses`], found by composing it alone.
    fn composed_fragment_stage_uses(&self) -> Result<Vec<FragmentStageUse>> {
        let ComposedAlone { composer, part, .. } = self.composed_alone()?;
        let function = self.verify_signature(&composer, &part)?;
        Ok(fragment_stage_uses(composer.module(), function.handle())
            .into_iter()
            .map(|found| FragmentStageUse {
                function: (part.written_name_of(&found.function))
                    .map_or(found.function.clone(), str::to_owned),
                what: found.what,
            })
            .collect())
    }

    /// Its code composed alone, each input bound to a stub of its type.
    fn composed_alone(&self) -> Result<ComposedAlone> {
        // A texture and a sampler stub each read the code samples as a texture of its own.
        let captured_reads = (self.texture_reading_code.iter())
            .flat_map(|code| &code.reads)
            .filter(|read| read.texture_read.access != TextureAccess::ReadFunctions)
            .count();
        let stub_bindings: String = (0..captured_reads)
            .map(|index| {
                let (texture, sampler) = stub_texture_and_sampler(index);
                format!(
                    r"@group(0) @binding({}) var {texture}: texture_2d<f32>;
@group(0) @binding({}) var {sampler}: sampler;
",
                    2 * index,
                    2 * index + 1
                )
            })
            .collect();
        let mut composer = WgslComposer::new(&format!(
            "{}{}{FRAME_WGSL}{stub_bindings}",
            FOOTPRINT_IMPORTS,
            conversions_wgsl()
        ))?;
        let reads = (self.inputs.iter())
            .map(|input| (input.id.as_str(), &input.reads))
            .chain(
                (self.argument_inputs.iter())
                    .map(|argument| (argument.id.as_str(), &argument.reads)),
            );
        let named_stubs = reads
            .map(|(id, reads)| {
                let zero = format!("{}()", wgsl_type_of_code(&reads.encoding)?);
                let stub = reads.wgsl_function_returning("stub", &zero)?;
                let stub = composer
                    .add_part(&stub, &[], &CodeEnvironment::none())?
                    .function("stub")?;
                Ok((id.to_owned(), stub))
            })
            .collect::<Result<Vec<_>>>()?;
        let stub_handles = (named_stubs.iter())
            .filter(|(id, _)| (self.inputs.iter()).any(|input| input.id.as_str() == id))
            .map(|(id, stub)| (stub.handle(), id.clone()))
            .collect();
        let mut stubs = Vec::with_capacity(named_stubs.len());
        if let Some(code) = &self.texture_reading_code {
            let stub = |id: &SlotId| {
                (named_stubs.iter())
                    .find(|(name, _)| name == id.as_str())
                    .map(|(_, stub)| *stub)
                    .with_internal_context(|| format!("no stub of the input `{id}`"))
            };
            let mut captured_index = 0;
            let function = add_texture_reading_part(
                &mut composer,
                code,
                |_, read| {
                    Ok(ReadAdapters {
                        root: stub(&read.function_input)?,
                        size: stub(&read.size_input)?,
                        sampled_region: None,
                    })
                },
                |composer, _| {
                    let (texture, sampler) = stub_texture_and_sampler(captured_index);
                    captured_index += 1;
                    Ok(CapturedTexture {
                        texture: composer.prelude_binding(&texture)?,
                        sampler: composer.prelude_binding(&sampler)?,
                    })
                },
            )
            .context("checking the lowered code")?;
            stubs.push((code.function.clone(), function));
        }
        stubs.extend((named_stubs.into_iter()).map(|(id, stub)| (id, PartItem::from(stub))));
        for table in &self.tables {
            stubs.extend(table.add_accessors(
                &mut composer,
                "stub_rows",
                "var<private> stub_rows: array<u32, 1>;",
            )?);
        }
        stubs.extend(self.add_option_constants(&mut composer)?);
        let part = composer
            .add_part(&self.wgsl, &stubs, &self.environment)
            .context("checking the ValueFunction")?;
        Ok(ComposedAlone {
            composer,
            part,
            stubs: stub_handles,
        })
    }

    /// The function computing it in `part`, its code as `composer` composed it, verified to take
    /// one argument of each parameter of its declared type, in order and named after it, and to
    /// return a value of its encoding; errs naming its line in its WGSL.
    pub(crate) fn verify_signature(
        &self,
        composer: &WgslComposer,
        part: &PartNames,
    ) -> Result<PartFunction> {
        let function = &*self.function;
        let found = part.find_function(function).ok_or_else(|| {
            user_error!("the code declares no `fn {function}`").fix(format!(
                "declare the function it computes as `fn {function}`"
            ))
        })?;
        verify_signature(
            composer.signature(found, part, &self.wgsl)?,
            function,
            &self.declared_type,
        )?;
        Ok(found)
    }

    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    /// The name of the function of [`Self::wgsl`] computing it.
    pub fn function_name(&self) -> &str {
        &self.function
    }

    /// What it computes where it is placed.
    pub fn computed_type(&self) -> &ValueFunctionType {
        &self.computed_type
    }

    /// What its function's signature declares it computes.
    pub fn declared_type(&self) -> &ValueFunctionType {
        &self.declared_type
    }

    /// What its code is composed in.
    pub fn environment(&self) -> &CodeEnvironment {
        &self.environment
    }

    /// Its input read by the domain rule, if any.
    pub(crate) fn domain_input(&self) -> Option<&ValueFunctionInput> {
        (self.inputs.iter()).find(|input| input.application == Application::ByDomainRule)
    }

    fn input(&self, id: &str) -> Result<&ValueFunctionInput> {
        (self.inputs.iter())
            .find(|input| input.id.as_str() == id)
            .with_internal_context(|| format!("the ValueFunction has no input `{id}`"))
    }

    fn input_mut(&mut self, id: &str) -> Result<&mut ValueFunctionInput> {
        (self.inputs.iter_mut())
            .find(|input| input.id.as_str() == id)
            .with_internal_context(|| format!("the ValueFunction has no input `{id}`"))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

impl ValueFunctionInput {
    /// The type of what is wired into it, as its pin reads it.
    pub(crate) fn wired_type(&self) -> Result<ValueFunctionType> {
        match self.pin.pin_type() {
            PinType::ValueFunction(function) => Ok(function),
            PinType::Data(_) => Err(internal_error!("the input `{}` reads data", self.id)),
        }
    }
}

/// Verifies `signature`, of `fn <function>`, takes one argument of each parameter of
/// `declared_type`, in order, named as it likes, and returns a value of its encoding.
fn verify_signature(
    signature: FunctionSignature,
    function: &str,
    declared_type: &ValueFunctionType,
) -> Result<()> {
    let on_its_line = |error: Error| match signature.line {
        Some(line) => error.context(format!("line {line}: in `fn {function}`")),
        None => error.context(format!("in `fn {function}`")),
    };
    let parameters = declared_type.parameter_value_types();
    if signature.arguments.len() != parameters.len() {
        let expected = match parameters.as_slice() {
            [] => "none: it computes a single value".to_owned(),
            parameters => (parameters.iter())
                .map(|value_type| format!("a {}", value_type.label()))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let count = signature.arguments.len();
        return Err(on_its_line(
            user_error!(
                "it takes {count} argument{}, but its parameters are {expected}",
                utils::plural_suffix(count)
            )
            .fix("take one argument per parameter its output's type declares, in order"),
        ));
    }
    for (SignatureArgument { name, wgsl_type }, value_type) in
        signature.arguments.iter().zip(&parameters)
    {
        let expected = parameter_wgsl_type(*value_type)?;
        if wgsl_type != expected {
            return Err(on_its_line(
                user_error!(
                    "it takes `{name}` as a `{wgsl_type}`, where its output's type declares a {}",
                    value_type.label()
                )
                .fix(format!("take it as a `{expected}`")),
            ));
        }
    }
    let expected = wgsl_type_of_code(&declared_type.encoding)?;
    if signature.result.as_deref() != Some(expected) {
        let computed = declared_type.encoding.value_type().label();
        return Err(on_its_line(
            match &signature.result {
                Some(result) => {
                    user_error!("it returns a `{result}`, but it computes a {computed}")
                }
                None => user_error!("it returns nothing, but it computes a {computed}"),
            }
            .fix(format!("return a `{expected}`")),
        ));
    }
    Ok(())
}

/// The WGSL type a function's parameter of `value_type` is passed as.
pub(crate) fn parameter_wgsl_type(value_type: ValueType) -> Result<&'static str> {
    parameter_shader_type(value_type).map(ShaderType::wgsl)
}

/// The shader type a function's parameter of `value_type` is passed as: its shader value's
/// (`Encoding::of_shader_value`), for a ValueType of no encoding choice.
pub(crate) fn parameter_shader_type(value_type: ValueType) -> Result<ShaderType> {
    let unsupported = || unsupported_error!("a function's parameter of a {}", value_type.label());
    // A truth value and an event reach a shader as the `u32` a uniform holds, which no function's
    // code declares a parameter as; an event has no value at a point either.
    if matches!(value_type, ValueType::Bool | ValueType::Event) {
        return Err(unsupported());
    }
    // A ValueType with an encoding choice (an angle's unit, a colour's space) has no one type a
    // parameter is passed as.
    let encoding = Encoding::of_shader_value(value_type).ok_or_else(unsupported)?;
    let stored = Stored::of_shader_encoding(encoding)
        .with_context(|| format!("a function's parameter of a {}", value_type.label()))?;
    ShaderType::of_stored(&stored).ok_or_else(unsupported)
}

impl DynOutputNode for HirValueFunction {
    fn pin_type(&self) -> PinType {
        self.computed_type.pin_type()
    }
}

impl TypedHirNode for HirValueFunction {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    /// Each of its texture reads given the resolution it reads over
    /// (`texture_read_size`).
    fn expand_into(mut self, graph: &mut IrGraph) -> Self::Outputs {
        let texture_reading =
            (self.texture_reading_code.as_ref()).map_or_else(Vec::new, |code| code.reads.clone());
        for read in texture_reading {
            let function = &self.input(read.function_input.as_str())?.pin;
            let size = texture_read_size(graph, function)?;
            (self.input_pin(read.size_input.as_str())?).connect(size.into_output_pin())?;
        }
        Ok(graph.add_atomic(self))
    }
}

impl IntoIrNode for HirValueFunction {
    fn into_node(self) -> IrNode {
        IrNode::ValueFunction(Box::new(self))
    }
}
