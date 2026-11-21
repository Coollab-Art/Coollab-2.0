//! A minimal sprite renderer: a soft disc per row of any Table.

use super::{Dimension, attribute_wgsl_type, role_default_wgsl, role_encoding};
use crate::data_graph::{DataNode, TypedDataNode};
use crate::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass, TextureReads};
use crate::ir::*;
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;
use slots::prelude::{ColorValue, IntegerValue};
use slots::{Bundle, ElementRole, Encoding, InheritedRole, Role, SimpleType, Table};
use utils::{OptionExt, Result, user_error};

/// The roles a sprite reads, each from the column playing it, else its default
/// (`role_default_wgsl`).
const READ_ROLES: [ElementRole; 4] = [
    ElementRole::Position,
    ElementRole::Color,
    ElementRole::Opacity,
    ElementRole::Radius,
];

/// Draws each row of a Table as a soft disc, added onto black: centred at its `position`, of its
/// `radius`, in its `color` times its `opacity`. One instanced quad per row, its vertex stage
/// reading each column it finds by role from a storage buffer by `instance_index`.
///
/// In 2D, a position's `y` goes up from -1 at the bottom of the image to 1 at its top, and `x`
/// goes as far as the aspect ratio takes it, so a disc stays round at any image size.
// TODO(Particles) 3D, through a camera pin, once a storage array of `vec3` binds.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnParticleSprites {
    pub label: Option<String>,
    /// The Table of what it draws.
    pub particles: InputPin<TypedAtConstruction>,
    /// The size of the image it draws into, playing the render size.
    pub render_size: InputPin<DtyImageSize>,
    table: Table,
}

impl DtnParticleSprites {
    /// Draws the rows of a Table of type `table`. A user error on a Table with no column, or one
    /// whose column playing a role it reads holds something else.
    pub fn new(table: Table) -> Result<Self> {
        if table.columns().next().is_none() {
            return Err(user_error!("the Table to draw as sprites has no column")
                .fix("give it a `position` column"));
        }
        for role in READ_ROLES {
            column_of(&table, role)?;
        }
        // By hand: `particles`, typed by the Table, has no initializer the derive could inject.
        Ok(Self {
            label: None,
            particles: InputPin::new_typed("particles", DataType::Slot(table.slot_type())),
            render_size: InputPin::new("render_size")
                .with_role(Role::Inherited(InheritedRole::render_size())),
            table,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedDataNode for DtnParticleSprites {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let particles = self.particles.require_producer()?;
        let render_size = self.render_size.require_producer()?;
        let member = |graph: &mut IrGraph, id| -> Result<OutputPin<TypedAtConstruction>> {
            let mut member = DtnBundleMember::new(Bundle::clone(&self.table), id)?;
            member.bundle.connect(particles.clone())?;
            Ok(graph.add_node(member))
        };
        let mut read = Vec::new();
        for role in READ_ROLES {
            if let Some(column) = column_of(&self.table, role)? {
                read.push((role, column.id.clone()));
            }
        }
        let rows = {
            let first = (self.table.columns().next())
                .internal_context("a Table to draw with no column")?;
            let mut count = DtnElementCount::new(DataType::Slot(first.slot_type.clone()))?;
            count.buffer.connect(member(graph, &first.id)?)?;
            graph.add_node(count)
        };
        let size = {
            let mut split = DtnSplitImageSize::new();
            split.size.connect(render_size);
            graph.add_node(split)
        };
        let color_attachment = {
            let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT);
            attachment.size.connect(render_size);
            attachment
                .clear_color
                .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 1.0))));
            graph.add_node(attachment)?
        };
        let mesh_pass = {
            let mut pass =
                DtnMeshPass::new(&vertex_wgsl(&read)?, FRAGMENT_WGSL, TextureReads::NONE)?;
            pass.label = self.label.or(Some("particle sprites".to_owned()));
            pass.add_color_target(
                "color",
                wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(ADDITIVE),
                    write_mask: wgpu::ColorWrites::ALL,
                },
                color_attachment,
            )?;
            pass.input_pin("width_in_pixels")?.connect(size.width)?;
            pass.input_pin("height_in_pixels")?.connect(size.height)?;
            for (role, id) in &read {
                pass.input_pin(role.slot_id().as_str())?
                    .connect(member(graph, id)?)?;
            }
            pass.set_vertex_end(graph.add_node(DtnConstant::new(IntegerValue(6))));
            pass.set_instance_end(rows);
            graph.add_node(pass)?
        };
        mesh_pass.output_pin_named("color")?.try_typed()
    }
}

/// The column of `table` playing `role`, if any. A user error when it holds what the role is
/// not stored as.
fn column_of(table: &Table, role: ElementRole) -> Result<Option<&slots::Member>> {
    let Some(column) = table.column_with_role(role) else {
        return Ok(None);
    };
    let wanted = role_encoding(role, Dimension::Two).kind();
    if column.slot_type.column_type().map(SimpleType::kind) != Some(&wanted) {
        return Err(user_error!(
            "the column `{}` plays the sprites' {}, but holds {}",
            column.id,
            role.slot_id(),
            column.slot_type
        )
        .fix(format!("give it a column of {}", wanted.label())));
    }
    Ok(Some(column))
}

/// Each source pixel added onto what is there: discs overlapping brighten.
const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The vertex stage: a quad around each row's disc, its centre and radius passed in pixels,
/// unvaried, so the fragment stage measures from its own pixel centre - the same on every GPU,
/// where an interpolated corner would not be.
fn vertex_wgsl(read: &[(ElementRole, slots::SlotId)]) -> Result<String> {
    let mut wgsl = String::from(
        "struct Parameters { width_in_pixels: f32, height_in_pixels: f32 }\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n",
    );
    for (binding, (role, _)) in read.iter().enumerate() {
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, read> {}: array<{}>;\n",
            binding + 1,
            role.slot_id(),
            attribute_wgsl_type(role_encoding(*role, Dimension::Two))?
        );
    }
    let mut values = String::new();
    for role in READ_ROLES {
        let name = role.slot_id();
        let value = match read.iter().any(|(read_role, _)| *read_role == role) {
            true => format!("{name}[instance]"),
            false => role_default_wgsl(role, Dimension::Two)?,
        };
        values += &format!("    let particle_{name} = {value};\n");
    }
    wgsl += &format!(
        r"
struct Sprite {{
    @builtin(position) clip_position: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) radius_in_pixels: f32,
    @location(2) @interpolate(flat) color: vec4f,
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
    let corner = particle_position + corners[vertex] * particle_radius;
    var sprite: Sprite;
    sprite.clip_position = vec4f(corner * pixels_per_unit / (0.5 * size), 0.0, 1.0);
    // Pixels count down from the image's top.
    sprite.center_in_pixels = 0.5 * size + vec2f(1.0, -1.0) * particle_position * pixels_per_unit;
    sprite.radius_in_pixels = particle_radius * pixels_per_unit;
    sprite.color = vec4f(particle_color.rgb, particle_color.a * particle_opacity);
    return sprite;
}}
"
    );
    Ok(wgsl)
}

const FRAGMENT_WGSL: &str = r"
@fragment
fn main(
    @builtin(position) pixel: vec4f,
    @location(0) @interpolate(flat) center_in_pixels: vec2f,
    @location(1) @interpolate(flat) radius_in_pixels: f32,
    @location(2) @interpolate(flat) color: vec4f,
) -> @location(0) vec4f {
    let distance = length(pixel.xy - center_in_pixels) / radius_in_pixels;
    let coverage = 1.0 - smoothstep(0.0, 1.0, distance);
    let alpha = color.a * coverage;
    return vec4f(color.rgb * alpha, alpha);
}
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::test_utils::compile_blocking;
    use slots::{Member, SlotId, SlotType, TypeKind};

    /// The columns it finds by role reach its vertex stage, the roles it lacks reading their
    /// default: it codegens with a position and no colour, opacity or radius.
    #[test]
    fn a_table_with_only_positions_draws() {
        let table = Table::new(
            vec![
                column("text", TypeKind::Text),
                column("position", TypeKind::Vector2),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = DataGraph::new();
        let rows = graph.add_parameter_dyn("rows", DataType::Slot(table.slot_type()));
        let mut sprites = DtnParticleSprites::new(table).unwrap();
        sprites.particles.connect(rows).unwrap();
        let image = graph.add_node(sprites);
        graph.set_output(image);
        compile_blocking(Box::new(graph)).unwrap();
    }

    #[test]
    fn a_column_not_holding_the_role_it_plays_is_refused() {
        let table = Table::new(vec![column("radius", TypeKind::Vector2)], vec![]).unwrap();
        assert!(DtnParticleSprites::new(table).is_err());
    }

    fn column(id: &str, kind: TypeKind) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(kind),
            role: None,
        }
    }
}
