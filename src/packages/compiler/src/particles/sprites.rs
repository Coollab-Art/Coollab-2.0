//! A minimal sprite renderer: an ellipse or a rectangle per row of any Table, from soft to crisp.

use super::bindings::{Access, Bindings};
use super::roles::column_playing;
use super::shape::shape_member_of;
use super::{Dimension, ParticleShape, attribute_wgsl_type, role_default_wgsl};
use crate::gpu_helpers::{
    HirInitialColorAttachment, HirMeshPass, TextureReads, UniformFields, enum_position_constant,
    enum_position_constants_wgsl, enum_position_pin,
};
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::image::ADDED_LIGHT_ENCODING;
use crate::ir::*;
use crate::pin::{InputPin, IntoOutputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::table::HirRowCount;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::prelude::{ColorValue, IntegerValue, NormalizedValue, Value};
use slots::{
    Bundle, ElementRole, Encoding, EnumValueBridge, InheritedRole, IntWidth, NormalizedWidth, Role,
    Table,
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

/// What [`HirParticleSprites`] draws each row as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, EnumValueBridge, EnumDataType)]
pub enum SpriteShape {
    /// The shape its Table carries - a particle Table its system's - else a disk.
    #[default]
    Particles,
    Disk,
    Box,
}

/// Draws each row of a Table as a [`ParticleShape`] - a disk, stretched into an ellipse when its
/// sides differ, or an axis-aligned rectangle - soft or crisp as its `hardness` says, its light
/// added onto transparent in linear light, into a float image with premultiplied alpha
/// ([`ADDED_LIGHT_ENCODING`]): centred at its `position`, of sides its `size`, in its `color` times
/// its `opacity`. Between them the image stays transparent, so it composites over what is below.
/// One instanced quad per row, its vertex stage reading each column it finds by role from a
/// storage buffer by `instance_index`.
///
/// In 2D, a position's `y` goes up from -1 at the bottom of the image to 1 at its top, and `x`
/// goes as far as the aspect ratio takes it, so a disk of equal sides stays round at any image
/// size.
// TODO(Particles) 3D, through a camera pin, once a storage array of `vec3` binds.
// TODO(Particles) a rectangle turned by its `rotation`, once something writes it.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirParticleSprites {
    pub label: Option<String>,
    /// The Table of what it draws.
    pub particles: InputPin<TypedAtConstruction>,
    /// The size of the image it draws into, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    /// 0 fades each shape from its centre to its edge, 1 draws it solid, its edge anti-aliased
    /// over about a pixel.
    pub hardness: InputPin<DtyNormalized>,
    /// What it draws each row as: by default the shape its Table carries - a particle Table its
    /// system's - else a disk.
    pub shape: InputPin<DtySpriteShape>,
    table: Table,
}

impl HirParticleSprites {
    /// Crisp enough that small particles no longer look blurry, yet short of 1 on purpose, to keep
    /// a thin soft rim.
    pub const DEFAULT_HARDNESS: NormalizedValue = NormalizedValue(0.9);

    /// The encoding of the image it draws, which a scene placing it declares its output in.
    pub const IMAGE_ENCODING: Encoding = ADDED_LIGHT_ENCODING;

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
            hardness: InputPin::new("hardness")
                .with_default(Value::Normalized(Self::DEFAULT_HARDNESS)),
            shape: InputPin::new("shape"),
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
        let hardness = self.hardness.require_producer()?;
        let member = |graph: &mut IrGraph, id| -> Result<OutputPin<TypedAtConstruction>> {
            let mut member = HirBundleMember::new(Bundle::clone(&self.table), id)?;
            member.bundle.connect(particles.clone())?;
            Ok(graph.add_node(member))
        };
        let drawn_shape_position =
            enum_position_pin::<SpriteShape>(graph, self.shape.require_producer()?)?;
        let particles_shape_position = {
            let carried = match shape_member_of(&self.table) {
                Some(carried) => member(graph, &carried.id)?,
                None => graph
                    .add_node(HirConstant::new(ParticleShape::default()))
                    .into_output_pin(),
            };
            enum_position_pin::<ParticleShape>(graph, carried)?
        };
        let mut read = Vec::new();
        for role in READ_ROLES {
            if let Some((column, read_as)) = column_playing(&self.table, role, Dimension::Two)? {
                read.push((role, column.id.clone(), read_as));
            }
        }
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
        let mesh_pass = {
            let mut pass =
                HirMeshPass::new(&vertex_wgsl(&read)?, &fragment_wgsl(), TextureReads::NONE)?;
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
            pass.input_pin("width_in_pixels")?.connect(size.width)?;
            pass.input_pin("height_in_pixels")?.connect(size.height)?;
            pass.declare_uniform_field(
                "hardness",
                Encoding::Normalized(NormalizedWidth::F32),
                None,
            )?;
            pass.input_pin("hardness")?.connect(hardness)?;
            for (field, position) in [
                ("drawn_shape", drawn_shape_position),
                ("particles_shape", particles_shape_position),
            ] {
                pass.declare_uniform_field(field, Encoding::Integer(IntWidth::I32), None)?;
                pass.input_pin(field)?.connect(position)?;
            }
            // Each in the encoding it declares: a colour in linear light, its alpha straight.
            for (role, id, read_as) in &read {
                let name = role.slot_id();
                pass.declare_storage_element(name.as_str(), *read_as)?;
                pass.input_pin(name.as_str())?.connect(member(graph, id)?)?;
            }
            pass.set_vertex_end(graph.add_node(HirConstant::new(IntegerValue(6))));
            pass.set_instance_end(rows);
            graph.add_node(pass)?
        };
        mesh_pass.output_pin_named("color")?.try_typed()
    }
}

/// Each shape's light - its colour premultiplied by its coverage and alpha, as the fragment stage
/// writes it - added onto what is there: shapes overlapping brighten. Its alpha combines as
/// coverage, `a + b(1 - a)`: commutative, so the draw order does not matter, and never past 1. An
/// isolated shape thus composites exactly over what is below, overlapping ones adding their light.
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

/// The vertex stage: a quad around each row's shape, its centre and half sides passed in pixels,
/// unvaried, so the fragment stage measures from its own pixel centre - the same on every GPU,
/// where an interpolated corner would not be.
fn vertex_wgsl(read: &[(ElementRole, slots::SlotId, Encoding)]) -> Result<String> {
    let mut bindings = Bindings::new();
    bindings.uniform("parameters", "Parameters");
    for (role, _, read_as) in read {
        bindings.array(
            Access::Read,
            role.slot_id().as_str(),
            attribute_wgsl_type(*read_as)?,
        );
    }
    let mut wgsl = String::from(
        "struct Parameters { width_in_pixels: f32, height_in_pixels: f32, hardness: f32, drawn_shape: i32, particles_shape: i32 }\n",
    );
    wgsl += bindings.wgsl();
    wgsl += &enum_position_constants_wgsl::<ParticleShape>("SHAPE");
    wgsl += &enum_position_constants_wgsl::<SpriteShape>("DRAWN");
    let mut values = String::new();
    for role in READ_ROLES {
        let name = role.slot_id();
        let value = if read.iter().any(|(read_role, _, _)| *read_role == role) {
            format!("{name}[instance]")
        } else {
            role_default_wgsl(role, Dimension::Two)?
        };
        values += &format!("    let particle_{name} = {value};\n");
    }
    wgsl += &format!(
        r"
struct Sprite {{
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) half_size_in_pixels: vec2f,
    @location(2) @interpolate(flat) color: vec4f,
    @location(3) @interpolate(flat) hardness: f32,
    @location(4) @interpolate(flat) shape: i32,
}}

@vertex
fn main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> Sprite {{
{values}    var corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0),
        vec2f(-1.0, 1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    );
    let size = vec2f(parameters.width_in_pixels, parameters.height_in_pixels);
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
    sprite.color = vec4f(particle_color.rgb, particle_color.a * particle_opacity);
    sprite.hardness = parameters.hardness;
    // The particles' own shape, unless it draws one of its own.
    sprite.shape = parameters.particles_shape;
    if parameters.drawn_shape == {drawn_disk} {{ sprite.shape = {disk}; }}
    if parameters.drawn_shape == {drawn_box} {{ sprite.shape = {box_constant}; }}
    return sprite;
}}
",
        drawn_disk = enum_position_constant("DRAWN", SpriteShape::Disk),
        drawn_box = enum_position_constant("DRAWN", SpriteShape::Box),
        disk = enum_position_constant("SHAPE", ParticleShape::Disk),
        box_constant = enum_position_constant("SHAPE", ParticleShape::Box),
    );
    Ok(wgsl)
}

/// The fragment stage: each pixel's coverage of its shape, fading from where `hardness` says to
/// the edge. Distances are in the shape's half sides, its edge at 1, so a soft one fades from its
/// centre whatever its sides; a pixel spans the length of that distance's gradient - computed,
/// as `fwidth` may be coarse or fine depending on the GPU - so a crisp edge is about a pixel wide
/// all around, an ellipse's included, where scaling a circle's distance by one side would not be.
fn fragment_wgsl() -> String {
    format!(
        r"{shapes}
/// The coverage of a point `distance` from the centre, in half sides, a pixel spanning
/// `pixel_width` of them.
fn coverage_at(distance: f32, pixel_width: f32, hardness: f32) -> f32 {{
    // The fade starts at the centre when soft, about a pixel inside the edge when hard.
    let fade_start = hardness * max(1.0 - pixel_width, 0.0);
    return 1.0 - smoothstep(fade_start, 1.0, distance);
}}

@fragment
fn main(
    @builtin(position) pixel: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) half_size_in_pixels: vec2f,
    @location(2) @interpolate(flat) color: vec4f,
    @location(3) @interpolate(flat) hardness: f32,
    @location(4) @interpolate(flat) shape: i32,
) -> @location(0) vec4f {{
    // Guarded: a zero side would divide by zero.
    let half_size = max(half_size_in_pixels, vec2f(1e-6));
    let offset = (pixel.xy - center_in_pixels) / half_size;
    var coverage: f32;
    if shape == {box_constant} {{
        // Each axis fades on its own, the corners where both do.
        let pixel_width = 1.0 / half_size;
        coverage = coverage_at(abs(offset.x), pixel_width.x, hardness)
            * coverage_at(abs(offset.y), pixel_width.y, hardness);
    }} else {{
        let distance = length(offset);
        // A pixel spans the length of `distance`'s gradient, `offset / half_size / distance`,
        // across the edge there; at the centre, where it has no direction, a pixel of the widest
        // side.
        let pixel_width = select(
            1.0 / max(half_size.x, half_size.y),
            length(offset / half_size) / distance,
            distance > 1e-6,
        );
        coverage = coverage_at(distance, pixel_width, hardness);
    }}
    let alpha = color.a * coverage;
    return vec4f(color.rgb * alpha, alpha);
}}
",
        shapes = enum_position_constants_wgsl::<ParticleShape>("SHAPE"),
        box_constant = enum_position_constant::<ParticleShape>("SHAPE", ParticleShape::Box),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::HirGraph;
    use crate::plug_unwired_value_inputs_with_constants;
    use crate::test_utils::compile_blocking;
    use slots::{ElementRole, Member, Role, SlotId, SlotType, ValueType};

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
        let rows = graph.add_parameter_dyn("rows", DataType::Slot(table.slot_type()));
        let mut sprites = HirParticleSprites::new(table).unwrap();
        sprites.particles.connect(rows).unwrap();
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites).unwrap();
        let image = graph.add_node(sprites);
        graph.set_output(image);
        compile_blocking(Box::new(graph)).unwrap();
    }

    #[test]
    fn a_column_not_holding_the_role_it_plays_is_refused() {
        let table = Table::new(vec![column("size", ValueType::Number)], vec![]).unwrap();
        assert!(HirParticleSprites::new(table).is_err());
    }

    /// A column of `kind` playing the role its id names, as a CSV import gives it one.
    fn column(id: &str, kind: ValueType) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(kind),
            role: ElementRole::named(id).map(Role::Element),
        }
    }
}
