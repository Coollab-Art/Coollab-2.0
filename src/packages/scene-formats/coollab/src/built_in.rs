//! Scenes defined in Rust, each a HirNode of `compiler` built against what
//! its placement binds (the table operations - Keep the first rows, Sort,
//! Filter, Add columns - work on any Table, and so does the sprite renderer,
//! drawing its rows; Image pixels makes a Table of an image's pixels; Every,
//! Flip Flop and On First Frame, in `events`, fire events, keeping a state of
//! their own; Filter calls the scene fed to its predicate on each row; Plot and
//! Color Plot draw a function of a number, the way to see one; Spectrum and
//! Waveform, in `audio`, are the audio heard as such functions): the *built-in*
//! format. Its source is a scene's id, which a project stores, and
//! [`built_in_scenes`] is every scene this build defines, which the library
//! lists. An id this build does not know - a project saved by a newer one -
//! is a scene that does not load, shown on the UiNodes placing it.
//!
//! The `test-support` feature adds the scenes tests place, here and in the
//! editor: a scene calling a function picked for it on each row of a Table,
//! and the functions to pick, a predicate among them.
//!
//! See `261-Built-In Scenes.md`.

#[cfg_attr(
    not(any(test, feature = "test-support")),
    expect(
        dead_code,
        reason = "Spectrum and Waveform are Unreleased until the audio plan's step 5b"
    )
)]
mod audio;
mod events;

#[cfg(test)]
pub(crate) use audio::AUDIO_WINDOW;
pub(crate) use audio::{
    ATTACK_INPUT, FLOOR_INPUT, RELEASE_INPUT, downmixed_audio, heard_audio, smoothing_inputs,
    spectrum_of,
};
pub use audio::{
    SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ, SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ,
    spectrum_frequency_in_hertz, spectrum_position,
};

use compiler::BoundSlots;
use compiler::gpu_helpers::{DRAWN_FUNCTION_INPUT, HirColorPlot, HirPlot, PREVIEW_ENCODING};
use compiler::hir_graph::{ErasedHirNode, HirGraph, HirNode};
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::ValueFunctionType;
use compiler::particles::HirParticleSprites;
use compiler::table::{HirAddColumns, HirFilterRows, HirKeepFirstRows, HirSortRows};
use scene_format::{EntryDeclaration, EntryMetadata, Scene, SceneFormat, SceneHashes, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::{BoolValue, TextValue, Value};
use slots::{
    AcceptedEncodings, ArchetypePart, BundleContract, DefaultFunction, DefaultInput, Encoding,
    Form, InheritedRole, InputSlot, InputSlotContract, Interface, LeafType, OutputSlot,
    OutputSlotContract, QuickFix, Role, SlotId, Stored, Table, ValueType,
};
use slots::{EditingSpec, EntryId, LibraryEntryId};
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// A built-in scene, by its id ([`BuiltInScene::id`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BuiltInSource {
    pub id: String,
}

/// The built-in scenes drawing the function of a number wired into their input
/// [`DRAWN_FUNCTION_INPUT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawnBy {
    /// A curve: a function of a number computing a number.
    Plot,
    /// The colours along it: a function of a number computing a colour.
    ColorPlot,
}

impl DrawnBy {
    pub fn built_in(self) -> &'static BuiltInScene {
        match self {
            DrawnBy::Plot => &PLOT,
            DrawnBy::ColorPlot => &COLOR_PLOT,
        }
    }

    /// Its built-in scene, as the scene `id`.
    pub fn scene(self, id: SceneId) -> Scene {
        let built_in = self.built_in();
        // Its compile depends on nothing but this build.
        Scene::from_source(
            id,
            built_in.label,
            SceneHashes::of_whole_source(0),
            built_in.source(),
        )
    }
}

/// Who a built-in scene is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// Every build lists it: it ships.
    Users,
    /// Only a build with tests (`test-support`) lists it: a scene tests
    /// place, never shipped, which may not even compile (a stand-in).
    Tests,
    /// Only a build with tests (`test-support`) lists it: a scene not
    /// finished yet, kept out of a release so it saves no shape to keep
    /// reading.
    Unreleased,
}

/// A scene this build defines in Rust: what the library lists it as, its
/// interface, and the HirNode it is for what a placement binds.
pub struct BuiltInScene {
    /// What a project names it by: never changed once released, or the
    /// projects naming it no longer find it.
    pub id: &'static str,
    /// What the library and its UiNodes call it.
    pub label: &'static str,
    /// Its [`EntryMetadata::categories`].
    categories: &'static [&'static str],
    /// Its [`EntryMetadata::keywords`]: words a user would naturally search
    /// it by, never one already in its label.
    keywords: &'static [&'static str],
    /// Its [`EntryMetadata::description`].
    description: Option<&'static str>,
    interface: fn() -> Result<Interface>,
    /// The wires `slots::plug` refuses that placing it between their two
    /// ends bridges (`slots::QuickFix`): what the editor inserts for one.
    pub quick_fixes: &'static [QuickFix],
    pub audience: Audience,
    /// Its input pins are named as the interface's inputs, its outputs in
    /// the interface's order; each function picked for it, it calls.
    hir_node: fn(&BoundSlots) -> Result<Box<dyn ErasedHirNode>>,
}

const KEEP_FIRST_ROWS: BuiltInScene = BuiltInScene {
    id: "table.keep_first_rows",
    label: "Keep the first rows",
    categories: &[],
    keywords: &["head", "limit", "top"],
    description: None,
    interface: keep_first_rows_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |bound| {
        Ok(Box::new(HirKeepFirstRows::new(bound_table(
            bound, "table",
        )?)))
    },
};

const SORT: BuiltInScene = BuiltInScene {
    id: "table.sort",
    label: "Sort",
    categories: &[],
    keywords: &["order", "rank"],
    description: None,
    interface: sort_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |bound| Ok(Box::new(HirSortRows::new(bound_table(bound, "table")?))),
};

const FILTER: BuiltInScene = BuiltInScene {
    id: "table.filter",
    label: "Filter",
    categories: &[],
    keywords: &["where", "select", "query"],
    description: None,
    interface: filter_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |bound| {
        let predicate = bound.picked_function(&SlotId::new("predicate")?)?;
        Ok(Box::new(HirFilterRows::new(
            bound_table(bound, "table")?,
            predicate,
        )?))
    },
};

const ADD_COLUMNS: BuiltInScene = BuiltInScene {
    id: "table.add_columns",
    label: "Add columns",
    categories: &[],
    keywords: &["join", "merge", "append"],
    description: None,
    interface: add_columns_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |bound| {
        Ok(Box::new(HirAddColumns::new(
            bound_table(bound, "table")?,
            bound_table(bound, "added")?,
        )?))
    },
};

const IMAGE_PIXELS: BuiltInScene = BuiltInScene {
    id: "table.image_pixels",
    label: "Image pixels",
    categories: &[],
    keywords: &["texels", "sample"],
    description: None,
    interface: image_pixels_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| Ok(Box::new(HirImagePixels::new()?)),
};

const PARTICLE_SPRITES: BuiltInScene = BuiltInScene {
    id: "particles.sprites",
    label: "Sprites",
    categories: &[],
    keywords: &["points", "billboards", "quads"],
    description: None,
    interface: particle_sprites_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |bound| {
        Ok(Box::new(HirParticleSprites::new(bound_table(
            bound,
            PARTICLES_INPUT,
        )?)?))
    },
};

const PLOT: BuiltInScene = BuiltInScene {
    id: "view.plot",
    label: "Plot",
    categories: &[],
    keywords: &["graph", "curve"],
    description: None,
    interface: plot_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| {
        Ok(Box::new(HirPlot::new(function_of_a_number(
            PLOTTED_ENCODING,
        ))?))
    },
};

const COLOR_PLOT: BuiltInScene = BuiltInScene {
    id: "view.color_plot",
    label: "Color Plot",
    categories: &["Color"],
    keywords: &["gradient", "preview"],
    description: None,
    interface: color_plot_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| {
        Ok(Box::new(HirColorPlot::new(function_of_a_number(
            COLOR_PLOT_ENCODING,
        ))?))
    },
};

/// What the function a Plot draws computes, its interface and its HirNode alike.
const PLOTTED_ENCODING: Encoding = Encoding::Number;

/// What the function a Color Plot draws computes, its interface and its HirNode alike: what it
/// draws in, converting nothing.
const COLOR_PLOT_ENCODING: Encoding = PREVIEW_ENCODING;

/// The input of a renderer's particles, its subject, playing `ArchetypePart::ModifierInput`.
const PARTICLES_INPUT: &str = "particles";

/// The input of what Sprites draws each particle as.
const SPRITE_INPUT: &str = "sprite";

/// What draws a particle scene's particles when no renderer is placed in it,
/// at all its defaults: a project holds a copy of it for each particle scene to
/// resolve its default functions through.
pub fn default_particle_renderer() -> &'static BuiltInScene {
    &PARTICLE_SPRITES
}

#[cfg(not(any(test, feature = "test-support")))]
const BUILT_IN_SCENES: &[BuiltInScene] = &[
    KEEP_FIRST_ROWS,
    SORT,
    FILTER,
    ADD_COLUMNS,
    IMAGE_PIXELS,
    PARTICLE_SPRITES,
    PLOT,
    COLOR_PLOT,
    events::EVERY,
    events::FLIP_FLOP,
    events::ON_FIRST_FRAME,
];

#[cfg(any(test, feature = "test-support"))]
const BUILT_IN_SCENES: &[BuiltInScene] = &[
    KEEP_FIRST_ROWS,
    SORT,
    FILTER,
    ADD_COLUMNS,
    IMAGE_PIXELS,
    PARTICLE_SPRITES,
    PLOT,
    COLOR_PLOT,
    events::EVERY,
    events::FLIP_FLOP,
    events::ON_FIRST_FRAME,
    audio::SPECTRUM,
    audio::WAVEFORM,
    test_scenes::ON_EACH_ROW,
    test_scenes::DOUBLE_X,
    test_scenes::DOUBLE_Z,
    test_scenes::X_GREATER_THAN_Y,
    test_scenes::SAMPLE_IMAGE,
];

pub fn built_in_scenes() -> &'static [BuiltInScene] {
    BUILT_IN_SCENES
}

/// The built-in scene inserted for `fix`; `None` while this build has none.
// TODO(Slots) Sample Image and Average Colour need an op reading an image
// back into a value on the CPU, and a "default when absent" scene a generic
// input bound to the Optional's inner type: none of the three exists yet.
pub fn scene_for_quick_fix(fix: QuickFix) -> Option<&'static BuiltInScene> {
    BUILT_IN_SCENES
        .iter()
        .find(|scene| scene.quick_fixes.contains(&fix))
}

impl BuiltInScene {
    pub fn interface(&self) -> Result<Interface> {
        (self.interface)()
    }

    /// Its HirNode, for what a placement binds (`hir_node`).
    pub(crate) fn hir_node(&self, bound: &BoundSlots) -> Result<Box<dyn ErasedHirNode>> {
        (self.hir_node)(bound)
    }

    /// Its graph: its HirNode for what `bound` binds, labelled `label`, each of its inputs a
    /// parameter of the graph - but those playing an inherited role, which the HirNode asks its
    /// graph for itself - and its outputs the graph's.
    fn graph(&self, label: String, bound: &BoundSlots) -> Result<HirGraph> {
        let interface = self.interface()?;
        let mut graph = HirGraph::new();
        let mut node = self.hir_node(bound)?;
        node.set_label(label);
        let (parameters, _) = graph.declare_parameters_by_id(&interface.inputs, &bound.types)?;
        for (id, parameter) in parameters {
            node.input_pin(id.as_str())?.connect(parameter)?;
        }
        let outputs = graph.add_erased_node(node);
        for (index, output) in interface.outputs.iter().enumerate() {
            graph.add_output(output.contract.id.as_str(), outputs.at(index)?);
        }
        Ok(graph)
    }

    /// What the library and a project identify it by: its id, in the package `coollab`.
    pub fn entry_id(&self) -> Result<LibraryEntryId> {
        Ok(LibraryEntryId::coollab(self.declared_id()?))
    }

    /// What it declares of itself: its id, and its label as its name.
    pub fn declaration(&self) -> Result<EntryDeclaration> {
        let strings = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect();
        Ok(EntryDeclaration {
            id: Some(self.declared_id()?),
            name: Some(self.label.to_owned()),
            metadata: EntryMetadata {
                categories: strings(self.categories),
                keywords: strings(self.keywords),
                description: self.description.map(str::to_owned),
            },
        })
    }

    /// [`Self::id`], as its package knows it.
    fn declared_id(&self) -> Result<EntryId> {
        EntryId::new(self.id).with_internal_context(|| format!("the built-in scene `{}`", self.id))
    }

    /// What a project stores of it.
    pub fn source(&self) -> BuiltInSource {
        BuiltInSource {
            id: self.id.to_owned(),
        }
    }
}

impl BuiltInSource {
    /// The scene it names; an error when this build defines none of that id.
    pub fn scene(&self) -> Result<&'static BuiltInScene> {
        BUILT_IN_SCENES
            .iter()
            .find(|scene| scene.id == self.id)
            .ok_or_else(|| {
                user_error!("this version has no built-in scene '{}'", self.id)
                    .fix("open the project with the version that saved it")
            })
    }
}

impl SceneFormat for BuiltInSource {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((self.scene()?.interface()?, Vec::new()))
    }

    /// One parameter per input, each wired into the HirNode's input pin
    /// of its id; its outputs are the graph's.
    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let graph = self.scene()?.graph(scene_name.to_owned(), bound)?;
        Ok((graph, Vec::new()))
    }
}

/// The Table the generic input `input` is bound to.
fn bound_table(bound: &BoundSlots, input: &str) -> Result<Table> {
    bound
        .types
        .require(&SlotId::new(input)?)?
        .as_table()
        .with_internal_context(|| format!("`{input}` is bound to no Table: {:?}", bound.types))
}

/// Any Table, a generic input `id`: bound to the Table wired into it.
fn any_table(id: &str) -> Result<InputSlotContract> {
    Ok(
        InputSlotContract::bundle(SlotId::new(id)?, BundleContract::new(Vec::new(), true)?)
            .generic(),
    )
}

/// The Table a table operation modifies, its generic input `table`.
fn modifier_input_table() -> Result<InputSlotContract> {
    Ok(any_table("table")?.with_role(Role::Archetype(ArchetypePart::ModifierInput)))
}

/// `output` playing a modifier's result: the Table a table operation gives back, the Table of
/// an image's pixels, a function drawn.
fn as_modifier_output(output: OutputSlotContract) -> OutputSlotContract {
    output.with_role(Role::Archetype(ArchetypePart::ModifierOutput))
}

/// Any Table, and how many of its rows to keep; the same Table out.
fn keep_first_rows_interface() -> Result<Interface> {
    let table = modifier_input_table()?;
    let kept = as_modifier_output(OutputSlotContract::same_as(SlotId::new("kept")?, &table));
    let count = InputSlot::new(InputSlotContract::new(
        SlotId::new("count")?,
        LeafType::single(ValueType::Integer),
        AcceptedEncodings::only(Encoding::Integer),
    ))
    .with_default(
        Value::Integer(HirKeepFirstRows::DEFAULT_COUNT),
        EditingSpec::default(),
    );
    Ok(Interface {
        inputs: vec![InputSlot::new(table), count],
        outputs: vec![OutputSlot::new(kept)],
    })
}

/// Any Table, the id of the column to sort it by and whether descending; the
/// same Table out.
// TODO(Tables) a dropdown of the bound Table's columns for `key`, once
// an editing spec can follow what a generic input is bound to: until
// then the user types the column's id.
fn sort_interface() -> Result<Interface> {
    let table = modifier_input_table()?;
    let sorted = as_modifier_output(OutputSlotContract::same_as(SlotId::new("sorted")?, &table));
    let key = InputSlot::new(InputSlotContract::new(
        SlotId::new("key")?,
        LeafType::single(ValueType::Text),
        AcceptedEncodings::only(Encoding::Text),
    ))
    .with_default(
        Value::Text(TextValue(String::new())),
        EditingSpec::default(),
    );
    let descending = InputSlot::new(InputSlotContract::new(
        SlotId::new("descending")?,
        LeafType::single(ValueType::Bool),
        AcceptedEncodings::only(Encoding::Bool),
    ))
    .with_default(Value::Bool(BoolValue(false)), EditingSpec::default());
    Ok(Interface {
        inputs: vec![InputSlot::new(table), key, descending],
        outputs: vec![OutputSlot::new(sorted)],
    })
}

/// Any Table, and a predicate: a scene reading a row of it and giving a Bool; the same Table
/// out.
fn filter_interface() -> Result<Interface> {
    let table = modifier_input_table()?;
    let kept = as_modifier_output(OutputSlotContract::same_as(SlotId::new("kept")?, &table));
    let predicate = HirFilterRows::predicate_input()?;
    Ok(Interface {
        inputs: vec![InputSlot::new(table), InputSlot::new(predicate)],
        outputs: vec![OutputSlot::new(kept)],
    })
}

/// Two Tables; the first with the columns of the second out.
fn add_columns_interface() -> Result<Interface> {
    let table = modifier_input_table()?;
    let added = any_table("added")?;
    let merged = as_modifier_output(OutputSlotContract::columns_added(
        SlotId::new("merged")?,
        &table,
        &added,
    )?);
    Ok(Interface {
        inputs: vec![InputSlot::new(table), InputSlot::new(added)],
        outputs: vec![OutputSlot::new(merged)],
    })
}

/// An image, which of its pixels to keep - by what, above which threshold - and
/// every how many; the Table of those pixels out, their `position` and `color`: a modifier of
/// the image, analyzing it.
fn image_pixels_interface() -> Result<Interface> {
    let image = InputSlot::new(
        InputSlotContract::new(
            SlotId::new("image")?,
            LeafType::IMAGE,
            HirImagePixels::image_accepts(),
        )
        .with_storage(HirImagePixels::image_storage()?)
        .with_role(Role::Archetype(ArchetypePart::ModifierInput)),
    );
    // No default: unwired, its pin plays the render size (`HirImagePixels::resolution`).
    let resolution = InputSlot::new(InputSlotContract::new(
        SlotId::new("resolution")?,
        LeafType::single(ValueType::ImageSize),
        AcceptedEncodings::only(Encoding::ImageSize),
    ));
    let keep_by = InputSlot::of_enum::<KeepPixelsBy>("keep_by")?;
    let threshold = InputSlot::new(InputSlotContract::new(
        SlotId::new("threshold")?,
        LeafType::single(ValueType::Number),
        AcceptedEncodings::only(Encoding::Number),
    ))
    .with_default(
        Value::Number(HirImagePixels::DEFAULT_THRESHOLD),
        EditingSpec::default(),
    );
    let stride = InputSlot::new(InputSlotContract::new(
        SlotId::new("stride")?,
        LeafType::single(ValueType::Integer),
        AcceptedEncodings::only(Encoding::Integer),
    ))
    .with_default(
        Value::Integer(HirImagePixels::DEFAULT_STRIDE),
        EditingSpec::default(),
    );
    Ok(Interface {
        inputs: vec![image, keep_by, threshold, stride, resolution],
        outputs: vec![OutputSlot::new(as_modifier_output(
            HirImagePixels::output_contract()?,
        ))],
    })
}

/// A function of a number computing values of `computed`.
fn function_of_a_number(computed: Encoding) -> ValueFunctionType {
    ValueFunctionType {
        encoding: computed.into(),
        form: Form::FUNCTION_OF_A_NUMBER,
    }
}

/// A function of a number computing values of `computed`, read by code, placing its type's
/// default function while nothing is wired into it, as every format's interface does
/// (`with_stand_in_functions`); the image drawing it out, in `drawn`, at the render size, over
/// what the driver views of it, `viewed`: a modifier of the function, rendering it.
fn drawing_interface(
    computed: Encoding,
    drawn: Encoding,
    viewed: &[InheritedRole],
) -> Result<Interface> {
    let function = function_of_a_number(computed);
    let input = InputSlot::new(
        InputSlotContract::read_by_code(
            SlotId::new(DRAWN_FUNCTION_INPUT)?,
            function.encoding.leaf_type(function.form),
            computed,
        )
        .with_role(Role::Archetype(ArchetypePart::ModifierInput)),
    );
    let image = as_modifier_output(OutputSlotContract::stored(
        SlotId::new("image")?,
        LeafType::holding(&drawn, Form::FUNCTION_OF_A_POSITION_2D),
        Stored::of_shader_encoding(drawn)?,
    ));
    let mut inputs = vec![
        input,
        InputSlot::of_inherited_role(InheritedRole::render_size()),
    ];
    inputs.extend((viewed.iter().cloned()).map(InputSlot::of_inherited_role));
    Ok(Interface {
        inputs,
        outputs: vec![OutputSlot::new(image)],
    })
}

/// A curve, `Number -> Number`; its graph out.
fn plot_interface() -> Result<Interface> {
    let viewed = [InheritedRole::ViewedArguments, InheritedRole::ViewedValues];
    drawing_interface(PLOTTED_ENCODING, PREVIEW_ENCODING, &viewed)
}

/// Colours along a number, `Number -> Color`; a ramp of them out.
fn color_plot_interface() -> Result<Interface> {
    let viewed = [InheritedRole::ViewedArguments];
    drawing_interface(COLOR_PLOT_ENCODING, PREVIEW_ENCODING, &viewed)
}

/// What Sprites draw each particle as by default: the shipped Soft Shape, `align: inside` so it
/// stays inside the sprite's quad, of the shipped Particle Shape, the shape the particles collide
/// as.
fn soft_particle_shape() -> Result<DefaultFunction> {
    let entry = |id: &str| -> Result<LibraryEntryId> {
        let id = EntryId::new(id).internal_context("the default sprite")?;
        Ok(LibraryEntryId::coollab(id))
    };
    let particle_shape = DefaultFunction::of_entry(entry("Particle Shape")?);
    Ok(DefaultFunction {
        entry: entry("Soft Shape")?,
        inputs: [
            (
                SlotId::new("align")?,
                DefaultInput::Value(serde_json::json!("inside")),
            ),
            (
                SlotId::new("shape")?,
                DefaultInput::Function(particle_shape),
            ),
        ]
        .into(),
    })
}

/// Any Table, the particles it draws, the sprite it draws each as - an image,
/// a function of a point of the sprite read by its code - and the size of its
/// image; the image out: a modifier rendering its Table. Inside a particle scene, while no wire
/// feeds its particles, they are its system's. While nothing feeds its sprite,
/// it draws a Soft Shape, softened inward, of the Particle Shape, which reads the
/// shape the Table it draws carries (`Role::ParticleShape`): a Disk for a Table
/// of no particles.
fn particle_sprites_interface() -> Result<Interface> {
    let particles =
        any_table(PARTICLES_INPUT)?.with_role(Role::Archetype(ArchetypePart::ModifierInput));
    let sprite = {
        let sprite_type = HirParticleSprites::SPRITE_TYPE;
        let contract = InputSlotContract::read_by_code(
            SlotId::new(SPRITE_INPUT)?,
            sprite_type.encoding.leaf_type(sprite_type.form),
            (sprite_type.encoding.fixed())
                .internal_context("a sprite read in a space known only at runtime")?,
        );
        InputSlot {
            default_function: Some(soft_particle_shape()?),
            ..InputSlot::new(contract)
        }
    };
    let image = OutputSlotContract::stored(
        SlotId::new("image")?,
        LeafType::holding(
            &HirParticleSprites::IMAGE.encoding(),
            Form::FUNCTION_OF_A_POSITION_2D,
        ),
        HirParticleSprites::IMAGE,
    )
    .with_role(Role::Archetype(ArchetypePart::ModifierOutput));
    Ok(Interface {
        inputs: vec![
            InputSlot::new(particles),
            sprite,
            InputSlot::of_inherited_role(InheritedRole::render_size()),
        ],
        outputs: vec![OutputSlot::new(image)],
    })
}

/// The scenes tests place: Call on each row, its function picked among
/// those reading a row's members and giving one number, and two such
/// functions - one fitting a Table of `x`, one not; a predicate, reading a
/// row's `x` and `y`, for a Filter to pick; and a stand-in for Sample Image,
/// the scene a quick fix inserts.
#[cfg(any(test, feature = "test-support"))]
mod test_scenes {
    use super::{Audience, BuiltInScene, any_table, bound_table};
    use compiler::BoundSlots;
    use compiler::hir_graph::ErasedHirNode;
    use compiler::ir::{HirCompareNumbers, HirMathExpression};
    use compiler::table::HirCallOnEachRow;
    use runtime::operations::Comparison;
    use slots::{
        AcceptedEncodings, AlphaEncoding, ColorRange, ColorSpace, Encoding, InputSlot,
        InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract, ProducedEncoding,
        QuickFix, SlotId, Stored, ValueType,
    };
    use utils::{OptionExt, Result, unsupported_error};

    /// A colour image in, a colour out.
    fn sample_image_interface() -> Result<Interface> {
        let color = LeafType::single(ValueType::Color);
        Ok(Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("image")?,
                LeafType::function_of_a_position_2d(ValueType::Color),
                AcceptedEncodings::only(Encoding::Color {
                    space: ColorSpace::LinearSrgb {
                        range: ColorRange::Overshoot,
                    },
                    alpha: AlphaEncoding::Opaque,
                }),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("color")?,
                color,
                ProducedEncoding::AtRuntime,
            ))],
        })
    }

    pub const ON_EACH_ROW: BuiltInScene = BuiltInScene {
        id: "test.on_each_row",
        label: "Call on each row",
        categories: &["Rows"],
        keywords: &[],
        description: None,
        interface: on_each_row_interface,
        quick_fixes: &[],
        audience: Audience::Tests,
        hir_node: on_each_row,
    };

    pub const DOUBLE_X: BuiltInScene = BuiltInScene {
        id: "test.double_x",
        label: "Double x",
        categories: &["Functions"],
        keywords: &[],
        description: None,
        interface: || doubling_interface("x", ValueType::Number),
        quick_fixes: &[],
        audience: Audience::Tests,
        hir_node: |_| Ok(Box::new(HirMathExpression::new("{x} * 2.0"))),
    };

    pub const DOUBLE_Z: BuiltInScene = BuiltInScene {
        id: "test.double_z",
        label: "Double z",
        categories: &["Functions"],
        keywords: &[],
        description: None,
        interface: || doubling_interface("z", ValueType::Angle),
        quick_fixes: &[],
        audience: Audience::Tests,
        hir_node: |_| Ok(Box::new(HirMathExpression::new("{z} * 2.0"))),
    };

    pub const X_GREATER_THAN_Y: BuiltInScene = BuiltInScene {
        id: "test.x_greater_than_y",
        label: "x greater than y",
        categories: &["Functions"],
        keywords: &[],
        description: None,
        interface: x_greater_than_y_interface,
        quick_fixes: &[],
        audience: Audience::Tests,
        hir_node: |_| Ok(Box::new(HirCompareNumbers::new(Comparison::Greater))),
    };

    /// A stand-in for the Sample Image quick fix, which no build has yet:
    /// what the editor places between an image and a value input. It only
    /// declares its pins, and does not compile.
    pub const SAMPLE_IMAGE: BuiltInScene = BuiltInScene {
        id: "test.sample_image",
        label: "Sample Image (stand-in)",
        categories: &["Quick fixes"],
        keywords: &[],
        description: None,
        interface: sample_image_interface,
        quick_fixes: &[QuickFix::SampleImage],
        audience: Audience::Tests,
        hir_node: |_| Err(unsupported_error!("the Sample Image stand-in of the tests")),
    };

    fn number() -> LeafType {
        LeafType::single(ValueType::Number)
    }

    /// Any Table, a function giving a number called on each of its rows, and
    /// the numbers it gave out, a column.
    fn on_each_row_interface() -> Result<Interface> {
        let table = any_table("table")?;
        let values = OutputSlotContract::new(
            SlotId::new("values")?,
            LeafType::list(ValueType::Number),
            ProducedEncoding::stored(Stored::NUMBER_F64),
        );
        let function = InputSlotContract::new(
            SlotId::new("function")?,
            number(),
            AcceptedEncodings::only(Encoding::Number),
        )
        .called_on_rows_of(table.id.clone());
        Ok(Interface {
            inputs: vec![InputSlot::new(table), InputSlot::new(function)],
            outputs: vec![OutputSlot::new(values)],
        })
    }

    fn on_each_row(bound: &BoundSlots) -> Result<Box<dyn ErasedHirNode>> {
        let function = bound.picked_function(&SlotId::new("function")?)?;
        Ok(Box::new(HirCallOnEachRow::new(
            bound_table(bound, "table")?,
            function,
        )?))
    }

    /// The numbers `x` and `y` in, whether `x` is the greater out.
    fn x_greater_than_y_interface() -> Result<Interface> {
        let number = |id: &str| -> Result<InputSlot> {
            Ok(InputSlot::new(InputSlotContract::new(
                SlotId::new(id)?,
                number(),
                AcceptedEncodings::only(Encoding::Number),
            )))
        };
        Ok(Interface {
            inputs: vec![number("x")?, number("y")?],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("passes")?,
                LeafType::single(ValueType::Bool),
                ProducedEncoding::AtRuntime,
            ))],
        })
    }

    /// `input`, a value of `value_type`, in, twice it out, a number.
    fn doubling_interface(input: &str, value_type: ValueType) -> Result<Interface> {
        let encoding = Encoding::of_cpu_value(value_type)
            .with_internal_context(|| format!("a {} has no encoding", value_type.label()))?;
        Ok(Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new(input)?,
                LeafType::single(value_type),
                AcceptedEncodings::only(encoding),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("twice")?,
                number(),
                ProducedEncoding::AtRuntime,
            ))],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_graph::rendered_table_input;
    use compiler::CompileDebugOptions;
    use compiler::ir::UpdateRate;
    use compiler::ir::{HirConstant, HirConstantDyn};
    use compiler::pin::InputPinGroup;
    use compiler::table::HirLoadCsv;
    use scene_format::{Scene, SceneHashes, SceneId};
    use slots::prelude::{BoolValue, IntegerValue, PathValue, TextValue, Value};
    use slots::{
        Archetype, Arriving, Carrier, Dimension, Member, PlugEnd, PlugInto, SlotId, SlotPath,
        SlotType, ValueType,
    };
    use std::collections::BTreeSet;
    use tasks::{Config, Tasks};

    /// A project names a built-in scene by its id: two sharing one would
    /// make it open as whichever comes first.
    #[test]
    fn every_built_in_scene_has_an_id_of_its_own() {
        let ids: BTreeSet<&str> = built_in_scenes().iter().map(|scene| scene.id).collect();
        assert_eq!(ids.len(), built_in_scenes().len());
    }

    /// Each declares a slot as a declaration must, and the table
    /// operations take any Table.
    #[test]
    fn the_interfaces_of_the_built_in_scenes_verify() {
        for scene in built_in_scenes() {
            scene.interface().unwrap().verify().unwrap();
        }
        for scene in [&KEEP_FIRST_ROWS, &SORT, &FILTER, &ADD_COLUMNS] {
            assert!(
                scene.interface().unwrap().is_generic(),
                "{} takes any Table",
                scene.id
            );
        }
    }

    /// A built-in declares its inputs apart from its HirNode's pins: each
    /// positional input names a pin, at the same default, or the scene's
    /// parameters wire nothing and the implicit renderer, plugging the
    /// HirNode's defaults, draws at others than the library shows. Filter
    /// is left out: its HirNode needs a scene picked for its predicate.
    #[test]
    fn each_input_of_a_built_in_scene_is_a_pin_of_its_hir_node_at_its_default() {
        let shipped = built_in_scenes()
            .iter()
            .filter(|scene| scene.audience != Audience::Tests);
        for scene in shipped {
            let interface = scene.interface().unwrap();
            if interface.inputs_called_on_rows().next().is_some() {
                continue;
            }
            // Each generic input bound to a Table of a column of its own.
            let bound = BoundSlots::of_types(
                interface
                    .bind(None, |input| {
                        let column = Member {
                            id: input.clone(),
                            slot_type: SlotType::column_of(ValueType::Number),
                            role: None,
                        };
                        Some(Arriving::encoding_unknown(
                            Table::new(vec![column], vec![]).unwrap().slot_type(),
                        ))
                    })
                    .unwrap(),
            );
            let node = scene.hir_node(&bound).unwrap();
            let pins = node.input_pins();
            for input in interface.positional_inputs() {
                let id = input.contract.id.as_str();
                let pin = pins
                    .iter()
                    .find(|pin| pin.name() == id)
                    .unwrap_or_else(|| panic!("{} has no pin `{id}`", scene.id));
                assert_eq!(
                    pin.default_value(),
                    input.fields(Dimension::Two).default.as_ref(),
                    "{}'s `{id}`",
                    scene.id
                );
            }
        }
    }

    /// A table operation gives back the Table it takes, and Sprites draws the particles of one:
    /// modifiers both, Sprites alone drawing the particles of a particle scene it is placed in.
    #[test]
    fn the_table_operations_modify_a_table_and_sprites_renders_one() {
        let interface = |scene: &BuiltInScene| scene.interface().unwrap();
        for scene in [&KEEP_FIRST_ROWS, &SORT, &FILTER, &ADD_COLUMNS] {
            let interface = interface(scene);
            assert_eq!(
                interface.archetype(),
                Some(Archetype::Modifier),
                "{}",
                scene.id
            );
            assert!(rendered_table_input(&interface).is_none(), "{}", scene.id);
        }
        assert!(rendered_table_input(&interface(&PARTICLE_SPRITES)).is_some());
    }

    /// The menu files a scene by its archetype, which a built-in scene has no file to declare.
    #[test]
    fn every_built_in_scene_has_an_archetype() {
        let shipped = BUILT_IN_SCENES
            .iter()
            .filter(|scene| scene.audience != Audience::Tests);
        for scene in shipped {
            let interface = scene.interface().unwrap();
            assert!(interface.archetype().is_some(), "{} has none", scene.id);
        }
    }

    /// Keep First Rows reads its `count` on the CPU, sizing the Table: an Integer computed by code
    /// does not plug into it, where only a readback would get it.
    #[test]
    fn a_single_value_of_code_into_an_input_read_on_the_cpu_is_refused() {
        let interface = KEEP_FIRST_ROWS.interface().unwrap();
        let integer = SlotType::single(ValueType::Integer);
        let of_code = PlugEnd {
            carrier: Carrier::Code,
            ..PlugEnd::new(&integer)
        };
        let count = SlotPath::of_slot(SlotId::new("count").unwrap());
        let plugged = interface.plug_into(&count, "Count", of_code, None, |_| None);
        assert!(matches!(plugged, PlugInto::Refused { .. }));
        let of_data = PlugEnd::new(&integer);
        let plugged = interface.plug_into(&count, "Count", of_data, None, |_| None);
        assert!(matches!(plugged, PlugInto::Allowed(_)));
    }

    #[test]
    fn an_id_this_build_does_not_know_does_not_load() {
        let unknown = BuiltInSource {
            id: "table.from_the_future".to_owned(),
        };
        assert!(unknown.interface().is_err());
    }

    /// Placed on a Table loaded from a CSV, a built-in table operation
    /// compiles for the type it is bound to.
    #[test]
    fn the_table_operations_compile_placed_on_a_table() {
        compiles_placed_on_a_table(
            "table.keep_first_rows",
            vec![("count", Value::Integer(IntegerValue(2)))],
        );
        compiles_placed_on_a_table(
            "table.sort",
            vec![
                ("key", Value::Text(TextValue("x".to_owned()))),
                ("descending", Value::Bool(BoolValue(true))),
            ],
        );
        compiles_placed_on_a_table("table.add_columns", Vec::new());
    }

    /// Places the built-in scene `id`, each generic input wired a Table of
    /// a column `x` loaded from a CSV, and each of `values` into its input,
    /// and compiles it.
    fn compiles_placed_on_a_table(id: &str, values: Vec<(&str, Value)>) {
        let source = built_in_scenes()
            .iter()
            .find(|scene| scene.id == id)
            .unwrap()
            .source();
        let scene = Scene::from_source(
            SceneId::from_raw(1),
            id,
            SceneHashes::of_whole_source(0),
            source,
        );
        let interface = scene.interface().ready().unwrap().clone();
        let mut graph = HirGraph::new();
        let table = {
            let table_type = Table::new(
                vec![Member {
                    id: SlotId::new("x").unwrap(),
                    slot_type: SlotType::column_of(ValueType::Number),
                    role: None,
                }],
                vec![],
            )
            .unwrap();
            let path = graph.add_node(HirConstant::new(PathValue::new("rows.csv")));
            let mut load = HirLoadCsv::new(table_type).unwrap();
            load.path.connect(path);
            graph.add_node(load)
        };
        let bound = BoundSlots::of_types(
            interface
                .bind(None, |_| {
                    (table.pin_type().as_data_slot().cloned()).map(Arriving::encoding_unknown)
                })
                .unwrap(),
        );
        let (placed, _) = scene.place(id, &bound, UpdateRate::EveryFrame).unwrap();
        let mut call = placed;
        for input in interface
            .inputs
            .iter()
            .filter(|input| input.contract.is_generic())
        {
            call.input_pin(input.contract.id.as_str())
                .unwrap()
                .connect(table.clone())
                .unwrap();
        }
        for (input, value) in values {
            let value = graph.add_node(HirConstantDyn::new(value));
            call.input_pin(input).unwrap().connect(value).unwrap();
        }
        let call = graph.add_node(call);
        graph.set_output(call.output_pin().unwrap());

        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
            })
            .unwrap();
        tasks.shutdown();
    }
}
