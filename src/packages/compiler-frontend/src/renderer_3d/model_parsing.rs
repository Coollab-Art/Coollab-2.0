use compiler_backend::ir::{IrnGraph, IrnIndexBuffer, IrnVertexBuffer, NodeRef};
use runtime::operations::prelude::{DtyIndexBuffer, DtyVertexBuffer, TextureSampling};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Represents where a texture's data lives
#[derive(Clone, Debug)]
pub enum TextureSource {
    /// An external file on disk
    File(PathBuf),
    /// Raw bytes extracted from an embedded model texture
    InMemory(Arc<Vec<u8>>),
}

/// Information about a texture, including its source, UV channel, and sampling mode.
#[derive(Clone, Debug)]
pub struct TextureInfo {
    pub source: TextureSource,
    pub uv_index: u32,
    pub sampling: TextureSampling,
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
        }
    }
}

pub struct MeshData {
    pub positions: NodeRef<DtyVertexBuffer>,
    pub normals: NodeRef<DtyVertexBuffer>,
    pub uvs: Option<NodeRef<DtyVertexBuffer>>,
    pub tangents: Option<NodeRef<DtyVertexBuffer>>,
    pub bitangents: Option<NodeRef<DtyVertexBuffer>>,
    pub indices: Option<NodeRef<DtyIndexBuffer>>,
    pub vertex_count: u32,
    pub element_count: u32,
    pub material: PbrMaterial,
}

fn extract_texture(
    scene: &asset_importer::Scene,
    material: &asset_importer::Material,
    tex_type: asset_importer::TextureType,
    model_path: &Path,
) -> Option<TextureInfo> {
    let tex_ref = material.texture_ref(tex_type, 0)?;
    let path_str = tex_ref.path_str();

    let source = if path_str.starts_with('*') {
        // Embedded texture
        let embedded = scene
            .embedded_texture_by_name(path_str.as_ref())
            .ok()
            .flatten()?;
        let data = embedded.data().ok()?;
        let bytes = match data {
            asset_importer::texture::TextureData::Compressed(b) => b,
            asset_importer::texture::TextureData::Texels(t) => t
                .into_iter()
                .flat_map(|texel| [texel.r, texel.g, texel.b, texel.a])
                .collect(),
        };
        TextureSource::InMemory(Arc::new(bytes))
    } else {
        // External texture
        let parent_dir = model_path.parent().unwrap_or_else(|| Path::new(""));
        let decoded_path = path_str.replace("%20", " ");
        TextureSource::File(parent_dir.join(&decoded_path))
    };

    let uv_index = tex_ref.uv_index;

    // asset-importer doesn't expose minification/magnification filters on TextureInfoRef,
    // so we default to Trilinear filtering which is appropriate for PBR models.
    let sampling = TextureSampling::Trilinear;

    Some(TextureInfo {
        source,
        uv_index,
        sampling,
    })
}

pub fn parse_model(path: &Path, graph: &mut IrnGraph) -> Result<Vec<MeshData>, String> {
    let scene = asset_importer::Scene::from_file_with_flags(
        path,
        asset_importer::postprocess::PostProcessSteps::CALC_TANGENT_SPACE
            | asset_importer::postprocess::PostProcessSteps::TRIANGULATE
            | asset_importer::postprocess::PostProcessSteps::PRE_TRANSFORM_VERTICES
            | asset_importer::postprocess::PostProcessSteps::GEN_NORMALS
            | asset_importer::postprocess::PostProcessSteps::FIX_INFACING_NORMALS
            | asset_importer::postprocess::PostProcessSteps::FLIP_UVS,
    )
    .map_err(|e| format!("Failed to import model: {e}"))?;

    let mut parsed_meshes = Vec::new();

    for mesh in scene.meshes() {
        if !mesh.has_vertices() {
            continue;
        }

        // Extract vertices (f32 x,y,z interleaved)
        let vertices = mesh
            .vertices()
            .into_iter()
            .flat_map(|v| vec![v.x, v.y, v.z])
            .collect::<Vec<f32>>();
        let vertex_count = (vertices.len() / 3) as u32;

        if vertex_count == 0 {
            continue;
        }

        let vbo_node = {
            let mut vbo = IrnVertexBuffer::new();
            vbo.label = Some("Position".into());
            vbo.data = vertices;
            graph.add_node(vbo)
        };

        let normals = mesh
            .normals()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|v| vec![v.x, v.y, v.z])
            .collect::<Vec<f32>>();
        let nbo_node = {
            let mut nbo = IrnVertexBuffer::new();
            nbo.label = Some("Normal".into());
            nbo.data = normals;
            graph.add_node(nbo)
        };

        let uvs_node = if let Some(coords) = mesh.texture_coords(0) {
            let uvs = coords
                .into_iter()
                .flat_map(|v| vec![v.x, v.y])
                .collect::<Vec<f32>>();
            if uvs.is_empty() {
                None
            } else {
                let mut ubo = IrnVertexBuffer::new();
                ubo.label = Some("UV".into());
                ubo.data = uvs;
                Some(graph.add_node(ubo))
            }
        } else {
            None
        };

        let tangents_node = if let Some(tangents) = mesh.tangents() {
            let data = tangents
                .into_iter()
                .flat_map(|v| vec![v.x, v.y, v.z])
                .collect::<Vec<f32>>();
            if data.is_empty() {
                None
            } else {
                let mut tbo = IrnVertexBuffer::new();
                tbo.label = Some("Tangent".into());
                tbo.data = data;
                Some(graph.add_node(tbo))
            }
        } else {
            None
        };

        let bitangents_node = if let Some(bitangents) = mesh.bitangents() {
            let data = bitangents
                .into_iter()
                .flat_map(|v| vec![v.x, v.y, v.z])
                .collect::<Vec<f32>>();
            if data.is_empty() {
                None
            } else {
                let mut bbo = IrnVertexBuffer::new();
                bbo.label = Some("Bitangent".into());
                bbo.data = data;
                Some(graph.add_node(bbo))
            }
        } else {
            None
        };

        let (ibo_node, element_count) = if mesh.has_triangles() {
            let indices: Vec<u32> = mesh.triangle_indices_iter().collect();
            let count = indices.len() as u32;
            if count == 0 {
                (None, vertex_count)
            } else {
                let node = {
                    let mut ibo = IrnIndexBuffer::new();
                    ibo.data = indices;
                    graph.add_node(ibo)
                };
                (Some(node), count)
            }
        } else {
            (None, vertex_count)
        };

        let mut pbr_mat = PbrMaterial::default();
        if let Some(mat) = scene.material(mesh.material_index()) {
            if let Some(base_color) = mat.base_color() {
                pbr_mat.base_color = [base_color.x, base_color.y, base_color.z, base_color.w];
            } else if let Some(diffuse) = mat.diffuse_color() {
                let opacity = mat.opacity().unwrap_or(1.0);
                pbr_mat.base_color = [diffuse.x, diffuse.y, diffuse.z, opacity];
            }

            pbr_mat.metallic = mat.metallic_factor().unwrap_or(0.0);

            if let Some(roughness) = mat.roughness_factor() {
                pbr_mat.roughness = roughness;
            } else if let Some(shininess) = mat.shininess() {
                pbr_mat.roughness = (1.0 - (shininess / 1000.0).sqrt()).clamp(0.0, 1.0);
            }

            if let Some(emissive) = mat.emissive_color() {
                let intensity = mat.emissive_intensity().unwrap_or(1.0);
                pbr_mat.emissive = [
                    emissive.x * intensity,
                    emissive.y * intensity,
                    emissive.z * intensity,
                ];
            }

            // Extract textures
            use asset_importer::TextureType;

            pbr_mat.base_color_texture =
                extract_texture(&scene, &mat, TextureType::BaseColor, path)
                    .or_else(|| extract_texture(&scene, &mat, TextureType::Diffuse, path));

            pbr_mat.metallic_roughness_texture =
                extract_texture(&scene, &mat, TextureType::Unknown, path)
                    .or_else(|| extract_texture(&scene, &mat, TextureType::Metalness, path));

            pbr_mat.normal_texture = extract_texture(&scene, &mat, TextureType::Normals, path);
            pbr_mat.emissive_texture =
                extract_texture(&scene, &mat, TextureType::EmissionColor, path)
                    .or_else(|| extract_texture(&scene, &mat, TextureType::Emissive, path));
        }

        parsed_meshes.push(MeshData {
            positions: vbo_node,
            normals: nbo_node,
            uvs: uvs_node,
            tangents: tangents_node,
            bitangents: bitangents_node,
            indices: ibo_node,
            vertex_count,
            element_count,
            material: pbr_mat,
        });
    }

    Ok(parsed_meshes)
}
