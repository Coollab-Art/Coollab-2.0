//! What a model file holds once imported, as the renderers consume it.

// Native only: assimp is C++ and does not link into a browser build, where
// `parse_model` fails instead. See [[3D Renderer]].
#[cfg(not(target_arch = "wasm32"))]
mod assimp;

#[cfg(not(target_arch = "wasm32"))]
pub use assimp::{importable_model_extensions, parse_model};

use runtime::operations::prelude::{IndexData, MipmapMode, SamplerAddressMode, SamplerFilter};
#[cfg(target_arch = "wasm32")]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use utils::{Result, unsupported_in_browser};

/// Represents where a texture's data lives
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureSource {
    /// An external file on disk
    File(PathBuf),
    /// Raw bytes extracted from an embedded model texture
    InMemory(Arc<Vec<u8>>),
}

/// Information about a texture, including its source, UV channel, and how it is
/// sampled (the renderer turns the latter into a `DtnSampler`).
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

/// One mesh's vertex attributes, in the flat float layout a `DtnVertexBuffer`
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
                let v = glam::Vec3::new(x, y, z);
                min = min.min(v);
                max = max.max(v);
                has_vertices = true;
            }
        }

        has_vertices.then_some((min, max))
    }
}

// TODO(Web) a pure-Rust importer (glTF at least) for browser builds.
#[cfg(target_arch = "wasm32")]
pub fn parse_model(_path: &Path) -> Result<ModelData> {
    Err(unsupported_in_browser!("Importing 3D models"))
}
