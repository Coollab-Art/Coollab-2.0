//! What a model file holds once imported, as the renderers consume it.

// Native only: assimp is C++ and does not link into a browser build, where
// `parse_model` fails instead. See [[3D Renderer]].
#[cfg(not(target_arch = "wasm32"))]
mod assimp;

#[cfg(not(target_arch = "wasm32"))]
pub use assimp::{importable_model_extensions, parse_model};

use runtime::operations::prelude::{IndexData, MipmapMode, SamplerAddressMode, SamplerFilter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use utils::{Result, unsupported_in_browser};

/// How the coordinates of a model file are read into the scene's, meters, right-handed, `Z` up
/// (`slots`'s `frame.rs`): converted once, at load, never carried on a wire. A file whose format
/// declares its axes and its unit has them brought into `Y` up by the importer, and is read in
/// what it declares, ignoring these: a glTF is `Y` up in meters by its spec, an FBX and a Collada
/// file declare theirs. Any other (an OBJ, a PLY, an STL) is read as the user says, `Y` up in
/// meters unless told otherwise. See `326-Units and Axes.md`.
// TODO(3D) shown and set on the model's UiNode, once there is one: only the tests place a model.
// TODO(3D) a Blender file is `Z` up by Blender's convention, which assimp leaves as it is: read as
// the user says, `Y` up by default, it lies on its back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelCoordinates {
    /// The file's axis pointing up.
    pub up: UpAxis,
    /// How long one of the file's units is.
    pub meters_per_unit: f32,
}

/// The axis a model file points up along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpAxis {
    /// glTF's, assimp's, most tools' own: rotated into `Z` up at load.
    Y,
    /// Already the scene's.
    Z,
}

/// `Y` up in meters: glTF's, and an OBJ's unless told.
impl Default for ModelCoordinates {
    fn default() -> Self {
        Self {
            up: UpAxis::Y,
            meters_per_unit: 1.0,
        }
    }
}

impl ModelCoordinates {
    /// What assimp brings a file of the format of `path` into, when the format declares its axes
    /// and its unit; `None` for one that declares neither.
    pub fn declared_by(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_lowercase();
        let meters_per_unit = match extension.as_str() {
            // Its spec's.
            "gltf" | "glb" => 1.0,
            // Its `<unit>` and `<up_axis>`, applied by assimp.
            "dae" => 1.0,
            // Its axes, turned `Y` up by assimp, and its unit made centimeters: FBX's own,
            // whatever `AI_CONFIG_FBX_CONVERT_TO_M` says, which assimp reads and never applies.
            "fbx" => 0.01,
            _ => return None,
        };
        Some(Self {
            up: UpAxis::Y,
            meters_per_unit,
        })
    }

    /// The transform taking a point of the file into the scene: turned `Z` up, then scaled into
    /// meters.
    pub fn scene_from_file(&self) -> glam::Mat4 {
        let rotation = match self.up {
            // Right-handed both: `(x, y, z)` becomes `(x, -z, y)`.
            UpAxis::Y => glam::Mat3::from_cols(glam::Vec3::X, glam::Vec3::Z, -glam::Vec3::Y),
            UpAxis::Z => glam::Mat3::IDENTITY,
        };
        glam::Mat4::from_mat3(rotation * self.meters_per_unit)
    }
}

/// Represents where a texture's data lives
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureSource {
    /// An external file on disk
    File(PathBuf),
    /// Raw bytes extracted from an embedded model texture
    InMemory(Arc<Vec<u8>>),
}

/// Information about a texture, including its source, UV channel, and how it is
/// sampled (the renderer turns the latter into a `HirSampler`).
#[derive(Clone, Debug)]
pub struct TextureInfo {
    pub source: TextureSource,
    pub uv_index: u32,
    pub magnification: SamplerFilter,
    pub mipmap_mode: MipmapMode,
    pub address_mode_u: SamplerAddressMode,
    pub address_mode_v: SamplerAddressMode,
}

/// PBR material properties extracted from a model file.
#[derive(Clone, Debug)]
pub struct PbrMaterial {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],

    pub base_color_texture: Option<TextureInfo>,
    pub metallic_roughness_texture: Option<TextureInfo>,
    pub normal_texture: Option<TextureInfo>,
    pub emissive_texture: Option<TextureInfo>,
    pub occlusion_texture: Option<TextureInfo>,

    pub unlit: bool,
    pub double_sided: bool,
    pub is_masked: bool,
    pub is_transparent: bool,
    pub has_transmission: bool,
    pub transmission_factor: f32,
    pub ior: f32,
    pub thickness_factor: f32,
    pub attenuation_distance: f32,
    pub attenuation_color: [f32; 3],

    pub alpha_cutoff: f32,
    pub occlusion_strength: f32,
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 1.0,
            emissive: [0.0, 0.0, 0.0],
            base_color_texture: None,
            metallic_roughness_texture: None,
            normal_texture: None,
            emissive_texture: None,
            occlusion_texture: None,
            unlit: false,
            double_sided: false,
            is_masked: false,
            is_transparent: false,
            has_transmission: false,
            transmission_factor: 0.0,
            ior: 1.5,
            thickness_factor: 0.0,
            attenuation_distance: f32::INFINITY,
            attenuation_color: [1.0, 1.0, 1.0],
            alpha_cutoff: 0.5,
            occlusion_strength: 1.0,
        }
    }
}

/// One mesh's vertex attributes, in the flat float layout a `HirVertexBuffer`
/// holds. No element count: the pass derives it from the shader's declared
/// attribute widths, and a field that can contradict the buffers is worth not
/// having.
#[derive(Clone, Debug)]
pub struct MeshData {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Option<Vec<f32>>,
    pub tangents: Option<Vec<f32>>,
    pub bitangents: Option<Vec<f32>>,
    pub indices: Option<IndexData>,
    pub material: PbrMaterial,
}

impl MeshData {
    pub fn vertex_count(&self) -> usize {
        self.positions.len() / 3
    }
}

#[derive(Clone, Debug)]
pub struct LightData {
    pub light_type: u32,
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub color: [f32; 3],
    pub range: f32,
    pub inner_cone_angle: f32,
    pub outer_cone_angle: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ModelData {
    pub meshes: Vec<MeshData>,
    pub lights: Vec<LightData>,
}

impl ModelData {
    pub fn bounding_box(&self) -> Option<(glam::Vec3, glam::Vec3)> {
        let mut min = glam::Vec3::splat(f32::MAX);
        let mut max = glam::Vec3::splat(f32::MIN);
        let mut has_vertices = false;

        for mesh in &self.meshes {
            for &[x, y, z] in mesh.positions.as_chunks::<3>().0 {
                let position = glam::Vec3::new(x, y, z);
                min = min.min(position);
                max = max.max(position);
                has_vertices = true;
            }
        }

        has_vertices.then_some((min, max))
    }
}

// TODO(Web) a pure-Rust importer (glTF at least) for browser builds.
#[cfg(target_arch = "wasm32")]
pub fn parse_model(_path: &Path, _undeclared: ModelCoordinates) -> Result<ModelData> {
    Err(unsupported_in_browser!("Importing 3D models"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_y_up_file_is_turned_z_up() {
        let scene_from_file = ModelCoordinates::default().scene_from_file();
        let near = |a: glam::Vec3, b: glam::Vec3| a.abs_diff_eq(b, 1e-6);
        assert!(near(
            scene_from_file.transform_vector3(glam::Vec3::Y),
            glam::Vec3::Z
        ));
        assert!(near(
            scene_from_file.transform_vector3(glam::Vec3::Z),
            -glam::Vec3::Y
        ));
        assert!(near(
            scene_from_file.transform_vector3(glam::Vec3::X),
            glam::Vec3::X
        ));
        // A rotation, never a mirror: a face keeps its winding.
        assert!((scene_from_file.determinant() - 1.).abs() < 1e-6);
    }

    #[test]
    fn a_format_declaring_its_coordinates_ignores_the_users() {
        let declared = |name| ModelCoordinates::declared_by(Path::new(name));
        assert_eq!(declared("model.GLB"), Some(ModelCoordinates::default()));
        assert!(declared("model.fbx").is_some_and(|fbx| fbx.meters_per_unit == 0.01));
        assert_eq!(declared("model.obj"), None);
        assert_eq!(declared("model"), None);
    }
}
