use runtime::operations::prelude::{IndexData, MipmapMode, SamplerAddressMode, SamplerFilter};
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

trait GltfMaterialExt {
    fn is_masked(&self) -> bool;
    fn is_transparent(&self) -> bool;
    fn alpha_cutoff(&self) -> f32;
}

impl GltfMaterialExt for asset_importer::Material {
    fn is_masked(&self) -> bool {
        self.get_string_property_str("$mat.gltf.alphaMode")
            .ok()
            .flatten()
            .as_deref()
            == Some("MASK")
    }

    fn is_transparent(&self) -> bool {
        let is_blend = self
            .get_string_property_str("$mat.gltf.alphaMode")
            .ok()
            .flatten()
            .as_deref()
            == Some("BLEND");

        let has_transmission = self
            .get_float_property_str("$mat.transmission.factor")
            .ok()
            .flatten()
            .unwrap_or(0.0)
            > 0.0;

        let has_opacity = self.opacity().unwrap_or(1.0) < 1.0;

        is_blend || has_transmission || has_opacity
    }

    fn alpha_cutoff(&self) -> f32 {
        self.get_float_property_str("$mat.gltf.alphaCutoff")
            .ok()
            .flatten()
            .unwrap_or(0.5)
    }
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
        let decoded_path = path_str.replace("%20", " ").replace('\\', "/");
        TextureSource::File(parent_dir.join(&decoded_path))
    };

    let uv_index = tex_ref.uv_index;

    fn map_address_mode(mode: asset_importer::material::TextureMapMode) -> SamplerAddressMode {
        match mode {
            asset_importer::material::TextureMapMode::Wrap => SamplerAddressMode::Repeat,
            asset_importer::material::TextureMapMode::Clamp => SamplerAddressMode::Clamp,
            asset_importer::material::TextureMapMode::Mirror => SamplerAddressMode::MirrorRepeat,
            asset_importer::material::TextureMapMode::Decal => SamplerAddressMode::Clamp,
            _ => SamplerAddressMode::Clamp,
        }
    }

    // asset-importer doesn't expose minification/magnification filters on
    // TextureInfoRef, so we default to trilinear filtering (linear within a
    // mip level, linear between levels), appropriate for PBR models.
    Some(TextureInfo {
        source,
        uv_index,
        magnification: SamplerFilter::Linear,
        mipmap_mode: MipmapMode::Linear,
        address_mode_u: map_address_mode(tex_ref.map_modes[0]),
        address_mode_v: map_address_mode(tex_ref.map_modes[1]),
    })
}

/// Every file extension `parse_model` accepts, lowercase and without the dot -
/// for a file-open filter, or for finding the model among a folder's files.
pub fn importable_model_extensions() -> Vec<String> {
    asset_importer::get_all_importer_descs_iter()
        .flat_map(|importer| importer.file_extensions)
        .map(|extension| extension.to_lowercase())
        .collect()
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

pub fn parse_model(path: &Path) -> Result<ModelData, String> {
    let scene = asset_importer::Scene::from_file_with_flags(
        path,
        asset_importer::postprocess::PostProcessSteps::CALC_TANGENT_SPACE
            | asset_importer::postprocess::PostProcessSteps::TRIANGULATE
            | asset_importer::postprocess::PostProcessSteps::PRE_TRANSFORM_VERTICES
            | asset_importer::postprocess::PostProcessSteps::GEN_NORMALS
            | asset_importer::postprocess::PostProcessSteps::FIX_INFACING_NORMALS
            | asset_importer::postprocess::PostProcessSteps::FLIP_UVS
            | asset_importer::postprocess::PostProcessSteps::TRANSFORM_UV_COORDS,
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

        let positions = vertices;

        let normals = mesh
            .normals()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|v| vec![v.x, v.y, v.z])
            .collect::<Vec<f32>>();

        let uvs = if let Some(coords) = mesh.texture_coords(0) {
            let uvs_vec = coords
                .into_iter()
                .flat_map(|v| vec![v.x, v.y])
                .collect::<Vec<f32>>();
            if uvs_vec.is_empty() {
                None
            } else {
                Some(uvs_vec)
            }
        } else {
            None
        };

        let tangents = if let Some(t_vec) = mesh.tangents() {
            let data = t_vec
                .into_iter()
                .flat_map(|v| vec![v.x, v.y, v.z])
                .collect::<Vec<f32>>();
            if data.is_empty() { None } else { Some(data) }
        } else {
            None
        };

        let bitangents = if let Some(b_vec) = mesh.bitangents() {
            let data = b_vec
                .into_iter()
                .flat_map(|v| vec![v.x, v.y, v.z])
                .collect::<Vec<f32>>();
            if data.is_empty() { None } else { Some(data) }
        } else {
            None
        };

        let indices = mesh
            .has_triangles()
            .then(|| mesh.triangle_indices_iter().collect::<Vec<u32>>())
            .filter(|indices| !indices.is_empty())
            // Most meshes hold well under 65536 vertices, so this halves the
            // index buffer for almost all of them at no visual cost.
            .map(IndexData::narrowest);

        let mut pbr_mat = PbrMaterial::default();
        if let Some(mat) = scene.material(mesh.material_index()) {
            // TODO(3D): "the file declares no material" does not reach here the
            // same way in every format, and it should. glTF, PLY and STL leave us
            // on `PbrMaterial::default()`, but assimp's OBJ importer fabricates a
            // grey default material when the file has no `mtllib` - so
            // `diffuse_color()` below is Some, and the same mesh renders visibly
            // darker as an OBJ than in any other format. We want to know a
            // material is absent and always fall back to our own default; that
            // needs a fix on the assimp side (or a way to tell its fabricated
            // material from an authored one), not a workaround here. The tests'
            // `model/failing/unit_cube_obj` holds the darker render this
            // currently produces, beside `model/core/unit_cube` holding what it
            // should look like.
            if let Some(base_color) = mat.base_color() {
                pbr_mat.base_color = [base_color.x, base_color.y, base_color.z, base_color.w];
            } else if let Some(diffuse) = mat.diffuse_color() {
                let opacity = mat.opacity().unwrap_or(1.0);
                pbr_mat.base_color = [diffuse.x, diffuse.y, diffuse.z, opacity];
            }

            pbr_mat.transmission_factor = mat
                .get_float_property_str("$mat.transmission.factor")
                .ok()
                .flatten()
                .unwrap_or(pbr_mat.transmission_factor);
            pbr_mat.has_transmission = pbr_mat.transmission_factor > 0.0;
            pbr_mat.ior = mat
                .get_float_property_str("$mat.refracti")
                .ok()
                .flatten()
                .unwrap_or(pbr_mat.ior);
            pbr_mat.thickness_factor = mat
                .get_float_property_str("$mat.volume.thicknessFactor")
                .ok()
                .flatten()
                .unwrap_or(pbr_mat.thickness_factor);
            pbr_mat.attenuation_distance = mat
                .get_float_property_str("$mat.volume.attenuationDistance")
                .ok()
                .flatten()
                .unwrap_or(pbr_mat.attenuation_distance);
            if let Some(color) = mat
                .get_color_property_str("$mat.volume.attenuationColor")
                .ok()
                .flatten()
            {
                pbr_mat.attenuation_color = [color.x, color.y, color.z];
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

            // The standard way is to check the shading model, but we keep the specific glTF key as a fallback.
            pbr_mat.unlit = mat.is_unlit()
                || mat
                    .get_integer_property_str("$mat.gltf.unlit")
                    .ok()
                    .flatten()
                    .unwrap_or(0)
                    != 0;

            pbr_mat.double_sided = mat.is_two_sided();
            pbr_mat.is_masked = mat.is_masked();
            pbr_mat.is_transparent = mat.is_transparent();
            pbr_mat.alpha_cutoff = mat.alpha_cutoff();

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
            pbr_mat.occlusion_texture = extract_texture(&scene, &mat, TextureType::Ambient, path)
                .or_else(|| extract_texture(&scene, &mat, TextureType::Lightmap, path));
            // Assimp doesn't seem to expose occlusion strength directly on the material via a standard accessor,
            // but for glTF we can try reading it from the custom property. It usually defaults to 1.0.
            pbr_mat.occlusion_strength = mat
                .get_float_property_str("$mat.gltf.occlusionStrength")
                .ok()
                .flatten()
                .unwrap_or(1.0);
        }

        parsed_meshes.push(MeshData {
            positions,
            normals,
            uvs,
            tangents,
            bitangents,
            indices,
            material: pbr_mat,
        });
    }

    let mut parsed_lights = Vec::new();
    for light in scene.lights() {
        let mut light_data = LightData {
            light_type: 0,
            position: [0.0; 3],
            direction: [0.0; 3],
            color: [1.0; 3],
            range: 0.0,
            inner_cone_angle: 0.0,
            outer_cone_angle: std::f32::consts::FRAC_PI_4,
        };

        use asset_importer::light::LightType;
        light_data.light_type = match light.light_type() {
            LightType::Directional => 1,
            LightType::Point => 2,
            LightType::Spot => 3,
            _ => 0,
        };

        let pos = light.position();
        light_data.position = [pos.x, pos.y, pos.z];

        let dir = light.direction();
        light_data.direction = [dir.x, dir.y, dir.z];

        let color = light.color_diffuse();
        light_data.color = [color.x, color.y, color.z];

        let attenuation = light.attenuation_quadratic();
        light_data.range = if attenuation > 0.0 {
            (1.0_f32 / attenuation).sqrt()
        } else {
            0.0
        };

        light_data.inner_cone_angle = light.angle_inner_cone();
        light_data.outer_cone_angle = light.angle_outer_cone();

        parsed_lights.push(light_data);
    }

    Ok(ModelData {
        meshes: parsed_meshes,
        lights: parsed_lights,
    })
}
