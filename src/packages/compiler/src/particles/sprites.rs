//! A minimal sprite renderer: an image per row of any Table, tinted by the row's colour.

use super::roles::column_playing;
use super::shape::shape_member_of;
use super::{Dimension, ParticleShape, attribute_wgsl_type, role_default_wgsl};
use crate::gpu_helpers::{
    FunctionShader, HirInitialColorAttachment, HirMeshPass, ImageFilter, LeafBinding,
    LeafBindingKind, TextureReads, UNIFORM_STRUCT, UNIFORM_VARIABLE, UniformFields,
    enum_position_constants_wgsl, enum_position_pin, linear_sampler, option_constant,
    set_footprint_wgsl,
};
use crate::hir_graph::{HirGraph, HirNode, TypedHirNode};
use crate::image::ADDED_LIGHT_ENCODING;
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::table::HirRowCount;
use crate::wgsl_composer::{CodeEnvironment, WrittenNames};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::prelude::{ColorValue, IntegerValue, PercentageValue};
use slots::{
    AlphaEncoding, Bundle, ChannelWidth, ElementRole, Encoding, EnumValueBridge, Form,
    InheritedRole, InputKind, IntWidth, Role, SlotId, Table,
};
use utils::{Result, user_error};

/// The roles a sprite reads, each from the column playing it, else its default
/// (`role_default_wgsl`).
const READ_ROLES: [ElementRole; 4] = [
    ElementRole::Position,
    ElementRole::Color,
    ElementRole::Opacity,
    ElementRole::Size,
];

/// The uniform fields holding the image's size, in pixels.
const WIDTH_FIELD: &str = "width_in_pixels";
const HEIGHT_FIELD: &str = "height_in_pixels";

/// Draws each row of a Table as its `sprite`, an image evaluated at each pixel of an axis-aligned
/// quad centred at the row's `position`, of sides its `size`, tinted by its `color` times its
/// `opacity`; its light added onto transparent in linear light, into a float image with
/// premultiplied alpha ([`ADDED_LIGHT_ENCODING`]). Between them the image stays transparent, so it
/// composites over what is below. One instanced quad per row, its vertex stage reading each column
/// it finds by role from a storage buffer by `instance_index`.
///
/// The sprite is read in its own frame, as any image is in its own: from -1 to 1 across the quad
/// on both axes, `y` up - stretched to its sides, so a Disk of radius 1 fills a sprite as an
/// ellipse. Its particles' shape is drawn by default ([`particle_shape_drawing`]), as their Table
/// carries it.
///
/// In 2D, a position's `y` goes up from -1 at the bottom of the image to 1 at its top, and `x`
/// goes as far as the aspect ratio takes it, so a sprite of equal sides stays square at any image
/// size.
// TODO(Particles) 3D, through a camera pin, once a storage array of `vec3` binds.
// TODO(Particles) a sprite turned by its `rotation`, once something writes it.
// TODO(Particles) a sprite larger than its quad - a Soft Shape `Centered` at a low hardness, an
// `Outside` Outline, a glow - is clipped by it, until the quad grows to the bounds of what it
// draws.
// TODO(Particles) a sprite varying per particle, through a map over the rows.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirParticleSprites {
    pub label: Option<String>,
    /// The Table of what it draws.
    pub particles: InputPin<TypedAtConstruction>,
    /// The size of the image it draws into, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    /// What each row is drawn as, a function of a point of its frame ([`Self::SPRITE_TYPE`]).
    pub sprite: InputPin<TypedAtConstruction>,
    table: Table,
}

impl HirParticleSprites {
    /// The encoding of the image it draws, which a scene placing it declares its output in.
    pub const IMAGE_ENCODING: Encoding = ADDED_LIGHT_ENCODING;

    /// What its `sprite` is read as: a colour, in linear light and premultiplied, of a position.
    pub const SPRITE_TYPE: ValueFunctionType = ValueFunctionType {
        encoding: Encoding::linear_float_color(AlphaEncoding::Premultiplied),
        form: Form::IMAGE,
    };

    /// Draws the rows of a Table of type `table`. A user error on a Table with no column, or one
    /// whose column playing a role it reads holds something else.
    pub fn new(table: Table) -> Result<Self> {
        if table.columns().next().is_none() {
            return Err(user_error!("the Table to draw as sprites has no column")
                .fix("give it a `position` column"));
        }
        for role in READ_ROLES {
            column_playing(&table, role, Dimension::Two)?;
        }
        // By hand: `particles`, typed by the Table, has no initializer the derive could inject.
        Ok(Self {
            label: None,
            particles: InputPin::new_typed("particles", DataType::Slot(table.slot_type())),
            render_size: InputPin::new("render_size")
                .with_role(Role::Inherited(InheritedRole::render_size())),
            sprite: InputPin::new_typed("sprite", Self::SPRITE_TYPE.pin_type()),
            table,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedHirNode for HirParticleSprites {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let particles = self.particles.require_producer()?;
        let render_size = self.render_size.require_producer()?;
        let member = |graph: &mut IrGraph, id| -> Result<OutputPin<TypedAtConstruction>> {
            let mut member = HirBundleMember::new(Bundle::clone(&self.table), id)?;
            member.bundle.connect(particles.clone())?;
            Ok(graph.add_node(member))
        };
        let mut read_columns = Vec::new();
        for role in READ_ROLES {
            if let Some((column, read_as)) = column_playing(&self.table, role, Dimension::Two)? {
                read_columns.push((role, column.id.clone(), read_as));
            }
        }
        let sprite = FunctionShader::of(
            graph,
            &self.sprite,
            &Self::SPRITE_TYPE,
            ImageFilter::default(),
        )?;
        let column_declarations = (read_columns.iter())
            .map(|(role, _, read_as)| {
                Ok(format!(
                    "var<storage, read> {}: array<{}>;",
                    column_binding(*role),
                    attribute_wgsl_type(*read_as)?
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let (vertex, fragment) = sprite.compose_with_vertex(
            &[(WIDTH_FIELD, "f32"), (HEIGHT_FIELD, "f32")],
            &column_declarations,
            |written| vertex_wgsl(written, &read_columns),
            fragment_wgsl,
        )?;
        let rows = {
            let mut count = HirRowCount::new(self.table.clone())?;
            count.table.connect(particles.clone())?;
            graph.add_node(count)?
        };
        let size = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(render_size);
            graph.add_node(split)
        };
        let color_attachment = {
            let mut attachment = HirInitialColorAttachment::new(Self::IMAGE_ENCODING)?;
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };
        let bindings = sprite.own_bindings();
        let texture_reads = (bindings.iter())
            .filter_map(|binding| match binding.kind {
                LeafBindingKind::Texture(accepts) => Some((binding.name.as_str(), accepts)),
                LeafBindingKind::Field { .. }
                | LeafBindingKind::Sampler
                | LeafBindingKind::Rows => None,
            })
            .map(|(name, accepts)| Ok((fragment.binding(name)?.to_owned(), accepts.clone())))
            .collect::<Result<Vec<_>>>()?;
        let mesh_pass = {
            let mut pass = HirMeshPass::new(
                &vertex.wgsl,
                &fragment.wgsl,
                TextureReads::ByName(texture_reads),
            )?;
            pass.label = self.label.or(Some("particle sprites".to_owned()));
            pass.add_color_target(
                "color",
                wgpu::ColorTargetState {
                    format: texture_format_of(&Self::IMAGE_ENCODING)?,
                    blend: Some(ADDITIVE),
                    write_mask: wgpu::ColorWrites::ALL,
                },
                color_attachment,
            )?;
            // The pass's pins are named after the fields and bindings as the shaders write them.
            // Both stages declare the one uniform block alike, so the vertex stage's names of its
            // fields are the fragment's too, the sprite's own fields included.
            let field = |name: &str| vertex.member(UNIFORM_STRUCT, name);
            pass.input_pin(field(WIDTH_FIELD)?)?.connect(size.width)?;
            pass.input_pin(field(HEIGHT_FIELD)?)?.connect(size.height)?;
            // Each in the encoding it declares: a colour in linear light, its alpha straight.
            for (role, id, read_as) in &read_columns {
                let name = vertex.binding(&column_binding(*role))?;
                pass.declare_storage_element(name, *read_as)?;
                pass.input_pin(name)?.connect(member(graph, id)?)?;
            }
            for LeafBinding { name, leaf, kind } in bindings {
                match kind {
                    LeafBindingKind::Field { takes, encoding } => {
                        let field_name = field(&name)?;
                        pass.declare_uniform_field_taking(field_name, takes, *encoding, None)?;
                        pass.input_pin(field_name)?.connect(leaf.producer.clone())?;
                    }
                    LeafBindingKind::Texture(_) | LeafBindingKind::Rows => {
                        pass.input_pin(fragment.binding(&name)?)?
                            .connect(leaf.producer.clone())?;
                    }
                    LeafBindingKind::Sampler => {
                        pass.input_pin(fragment.binding(&name)?)?
                            .connect(graph.add_node(linear_sampler()))?;
                    }
                }
            }
            pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(6))));
            pass.set_instance_end(rows);
            graph.add_node(pass)?
        };
        mesh_pass.output_pin_named("color")?.try_typed()
    }
}

/// The storage array the column playing `role` is bound to.
fn column_binding(role: ElementRole) -> String {
    format!("{}_column", role.slot_id())
}

/// Each sprite's light - its colour times its tint, both premultiplied, as the fragment stage
/// writes it - added onto what is there: sprites overlapping brighten. Its alpha combines as
/// coverage, `a + b(1 - a)`: commutative, so the draw order does not matter, and never past 1. An
/// isolated sprite thus composites exactly over what is below, overlapping ones adding their light.
const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The vertex stage: a quad around each row's sprite, its centre and half sides passed in pixels,
/// unvaried, so the fragment stage measures from its own pixel centre - the same on every GPU,
/// where an interpolated corner would not be.
fn vertex_wgsl(written: &WrittenNames, read: &[(ElementRole, SlotId, Encoding)]) -> Result<String> {
    let mut values = String::new();
    for role in READ_ROLES {
        let value = if read.iter().any(|(read_role, _, _)| *read_role == role) {
            format!("{}[instance]", written.prelude_item(&column_binding(role))?)
        } else {
            role_default_wgsl(role, Dimension::Two)?
        };
        values += &format!("    let particle_{} = {value};\n", role.slot_id());
    }
    let uniforms = written.prelude_item(UNIFORM_VARIABLE)?;
    let width = written.prelude_member(UNIFORM_STRUCT, WIDTH_FIELD)?;
    let height = written.prelude_member(UNIFORM_STRUCT, HEIGHT_FIELD)?;
    Ok(format!(
        r"
struct Sprite {{
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) half_size_in_pixels: vec2f,
    @location(2) @interpolate(flat) tint: vec4f,
}}

@vertex
fn main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> Sprite {{
{values}    var corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0),
        vec2f(-1.0, 1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    );
    let size = vec2f({uniforms}.{width}, {uniforms}.{height});
    // A unit of the 2D space spans half the image's height.
    let pixels_per_unit = 0.5 * size.y;
    // A negative side draws as its positive one.
    let half_size = 0.5 * abs(particle_size);
    let corner = particle_position + corners[vertex] * half_size;
    var sprite: Sprite;
    sprite.clip_position = vec4f(corner * pixels_per_unit / (0.5 * size), 0.0, 1.0);
    // Pixels count down from the image's top.
    sprite.center_in_pixels = 0.5 * size + vec2f(1.0, -1.0) * particle_position * pixels_per_unit;
    sprite.half_size_in_pixels = half_size * pixels_per_unit;
    let alpha = particle_color.a * particle_opacity;
    sprite.tint = vec4f(particle_color.rgb * alpha, alpha);
    return sprite;
}}
"
    ))
}

/// The fragment stage: `sprite` evaluated at the pixel's point of its frame, from -1 to 1
/// across the quad, `y` up, the footprint set first - a pixel's true extent in the frame on each
/// axis, a stretched sprite's included - then tinted.
fn fragment_wgsl(written: &WrittenNames, sprite: &str) -> Result<String> {
    // The frame is affine in the pixel, so a pixel spans `1 / half_size` of it along each axis:
    // exact and the same on every GPU, where derivatives are not.
    let set_footprint = set_footprint_wgsl(written, "1.0 / half_size")?;
    Ok(format!(
        r"
@fragment
fn main(
    @builtin(position) pixel: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) half_size_in_pixels: vec2f,
    @location(2) @interpolate(flat) tint: vec4f,
) -> @location(0) vec4f {{
    // Guarded: a zero side would divide by zero.
    let half_size = max(half_size_in_pixels, vec2f(1e-6));
    // Pixels count down, the frame's `y` up.
    let point = vec2f(1.0, -1.0) * (pixel.xy - center_in_pixels) / half_size;
    {set_footprint}
    return {sprite}(point) * tint;
}}
"
    ))
}

/// The hardness a particle scene draws its particles' shape with: crisp enough that small
/// particles no longer look blurry, yet short of 1 on purpose, to keep a thin soft rim.
pub const PARTICLE_SHAPE_HARDNESS: PercentageValue = PercentageValue(0.9);

/// What a particle scene draws its particles as when nothing is wired into its Sprites' `sprite`
/// ([`HirParticleSprites::sprite`]): their shape, numbered as [`add_shape_position`] numbers it in
/// its `shape` input, of radius 1 so it fills the sprite, softened inward by its `hardness` input,
/// a [`Percentage`](slots::ValueType::Percentage). Its edge is measured along each axis of the
/// footprint (`footprint_per_axis()`), a stretched sprite's pixels included.
pub fn particle_shape_drawing() -> Result<HirValueFunction> {
    // The shipped Bricks compute the same - `Soft Shape` at `align: Inside` of a `Disk` or a
    // `Square` of radius 1 - kept in step by hand (`soft_squares_by_default`): a default function
    // sets no function nested in the one it places. But it measures its edge along each axis of a
    // pixel, where Soft Shape's `footprint()`, the widest side, blurs the narrow ends of a
    // stretched sprite. See `324-Sprites Draw Any Image.md`.
    let shape_constants = enum_position_constants_wgsl::<ParticleShape>("SHAPE");
    let square = option_constant("SHAPE", ParticleShape::Square.label());
    let mut drawing = HirValueFunction::new(
        format!(
            r"
{shape_constants}
fn main(position: vec2f) -> f32 {{
    // Each shape's distance, and the direction it grows fastest in, of length 1, its signs
    // dropped; anything at the centre, where it has none. Both computed, then one selected.
    let disk_distance = length(position) - 1.0;
    let disk_gradient = abs(position) / max(length(position), 1e-6);
    let q = abs(position) - vec2f(1.0);
    let outside = max(q, vec2f(0.0));
    let square_distance = length(outside) + min(max(q.x, q.y), 0.0);
    let nearest_side = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), q.x > q.y);
    let square_gradient = select(
        nearest_side,
        outside / max(length(outside), 1e-20),
        square_distance > 0.0,
    );
    let is_square = shape() == {square};
    let distance = select(disk_distance, square_distance, is_square);
    let gradient = select(disk_gradient, square_gradient, is_square);
    let pixel_extent = footprint_per_axis();
    // How much `distance` changes over a pixel, across the edge there; at the centre, where the
    // gradient vanishes, a pixel of the widest side.
    let pixel_width = select(
        min(pixel_extent.x, pixel_extent.y),
        length(gradient * pixel_extent),
        length(gradient) > 0.5,
    );
    // The edge fades over a band inside the shape, `1 - hardness` of its radius wide, about a
    // pixel at a hardness of 1.
    let band = 1.0 - hardness() * max(1.0 - pixel_width, 0.0);
    return 1.0 - smoothstep(-band, 0.0, distance);
}}
"
        ),
        "main",
        ValueFunctionType {
            encoding: Encoding::Opacity(ChannelWidth::F32),
            form: Form::IMAGE,
        },
        vec![
            (
                SlotId::new(SHAPE_INPUT)?,
                ValueFunctionType {
                    encoding: Encoding::Integer(IntWidth::I32),
                    form: Form::Value,
                },
                InputKind::Ordinary,
            ),
            (
                SlotId::new(HARDNESS_INPUT)?,
                ValueFunctionType {
                    encoding: Encoding::Percentage(ChannelWidth::F32),
                    form: Form::Value,
                },
                InputKind::Ordinary,
            ),
        ],
        CodeEnvironment::none(),
    )?;
    drawing.label = Some("the particles' shape".to_owned());
    Ok(drawing)
}

const SHAPE_INPUT: &str = "shape";
const HARDNESS_INPUT: &str = "hardness";

/// [`particle_shape_drawing`] added to `graph` at [`PARTICLE_SHAPE_HARDNESS`], drawing `shape`.
pub fn add_shape_drawing(
    graph: &mut HirGraph,
    shape: ParticleShape,
) -> Result<OutputPin<TypedAtConstruction>> {
    let shape_position = add_shape_position(graph, shape)?;
    add_drawing_of(graph, shape_position)
}

/// [`particle_shape_drawing`] added to `graph` at [`PARTICLE_SHAPE_HARDNESS`], drawing the shape
/// `particles`, a Table of type `table`, carries (`shape_member`): a Disk when it carries none, a
/// Table not of particles.
pub fn add_carried_shape_drawing(
    graph: &mut HirGraph,
    table: &Table,
    particles: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let Some(shape) = shape_member_of(table) else {
        return add_shape_drawing(graph, ParticleShape::Disk);
    };
    let mut member = HirBundleMember::new(Bundle::clone(table), &shape.id)?;
    member.bundle.connect(particles)?;
    let carried = graph.add_node(member);
    let shape_position = enum_position_pin::<ParticleShape>(graph, carried)?;
    add_drawing_of(graph, shape_position)
}

/// The position of `shape`'s option among [`ParticleShape`]'s, which [`particle_shape_drawing`]'s
/// `shape` input takes.
pub fn add_shape_position(
    graph: &mut HirGraph,
    shape: ParticleShape,
) -> Result<OutputPin<DtyInteger>> {
    let shape = graph.add_node(HirConstant::new(shape));
    enum_position_pin::<ParticleShape>(graph, shape)
}

/// [`particle_shape_drawing`] added to `graph` at [`PARTICLE_SHAPE_HARDNESS`], drawing the shape
/// whose position [`add_shape_position`] gives.
fn add_drawing_of(
    graph: &mut HirGraph,
    shape_position: OutputPin<DtyInteger>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut drawing = particle_shape_drawing()?;
    drawing.input_pin(SHAPE_INPUT)?.connect(shape_position)?;
    (drawing.input_pin(HARDNESS_INPUT)?)
        .connect(graph.add_node(HirConstant::new(PARTICLE_SHAPE_HARDNESS)))?;
    Ok(graph.add_node(drawing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plug_unwired_value_inputs_with_constants;
    use crate::test_utils::compile_blocking;
    use slots::{Member, SlotType, ValueType};

    /// The columns it finds by role reach its vertex stage, the roles it lacks reading their
    /// default: it codegens with a position and no colour, opacity or size.
    #[test]
    fn a_table_with_only_positions_draws() {
        let table = Table::new(
            vec![
                column("text", ValueType::Text),
                column("position", ValueType::Vector2),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = HirGraph::new();
        let drawing = add_shape_drawing(&mut graph, ParticleShape::Disk).unwrap();
        compile_sprites(graph, table, drawing).unwrap();
    }

    /// Its own uniforms and the sprite's single values share one uniform block, which both stages
    /// declare alike: a function of a position reading a colour wired as a single value composes.
    #[test]
    fn a_sprite_reading_a_single_value_shares_the_uniform_block() {
        let mut graph = HirGraph::new();
        let tint = graph.add_node(HirConstant::new(ColorValue::new(1.0, 0.5, 0.0, 1.0)));
        let mut sprite = HirValueFunction::new(
            "fn main(position: vec2f) -> vec4f { return tint() * position.x; }",
            "main",
            HirParticleSprites::SPRITE_TYPE,
            vec![(
                SlotId::new("tint").unwrap(),
                ValueFunctionType {
                    form: Form::Value,
                    ..HirParticleSprites::SPRITE_TYPE
                },
                InputKind::Ordinary,
            )],
            CodeEnvironment::none(),
        )
        .unwrap();
        sprite.input_pin("tint").unwrap().connect(tint).unwrap();
        let sprite = graph.add_node(sprite);
        compile_sprites(graph, positions_and_sizes(), sprite).unwrap();
    }

    /// The Square drawn, antialiased over each axis of the footprint, composes.
    #[test]
    fn a_square_drawn_composes() {
        let mut graph = HirGraph::new();
        let drawing = add_shape_drawing(&mut graph, ParticleShape::Square).unwrap();
        compile_sprites(graph, positions_and_sizes(), drawing).unwrap();
    }

    /// Composed into the fragment stage, a sprite may take derivatives.
    #[test]
    fn a_sprite_needing_the_fragment_stage_composes() {
        let mut graph = HirGraph::new();
        let sprite = graph.add_node(
            HirValueFunction::new(
                "fn main(position: vec2f) -> vec4f { return vec4f(fwidth(position.x)); }",
                "main",
                HirParticleSprites::SPRITE_TYPE,
                vec![],
                CodeEnvironment::none(),
            )
            .unwrap(),
        );
        compile_sprites(graph, positions_and_sizes(), sprite).unwrap();
    }

    #[test]
    fn a_column_not_holding_the_role_it_plays_is_refused() {
        let table = Table::new(vec![column("size", ValueType::Number)], vec![]).unwrap();
        assert!(HirParticleSprites::new(table).is_err());
    }

    fn compile_sprites(
        mut graph: HirGraph,
        table: Table,
        sprite: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        let rows = graph.add_parameter_dyn("rows", DataType::Slot(table.slot_type()));
        let mut sprites = HirParticleSprites::new(table)?;
        sprites.particles.connect(rows)?;
        sprites.sprite.connect(sprite)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        let drawn = graph.add_node(sprites);
        graph.set_output(drawn);
        compile_blocking(Box::new(graph)).map(|_| ())
    }

    fn positions_and_sizes() -> Table {
        Table::new(
            vec![
                column("position", ValueType::Vector2),
                column("size", ValueType::Vector2),
            ],
            vec![],
        )
        .unwrap()
    }

    /// A column of `value_type` playing the role its id names, as a CSV import gives it one.
    fn column(id: &str, value_type: ValueType) -> Member {
        Member::deducing_role(SlotId::new(id).unwrap(), SlotType::column_of(value_type))
    }
}
