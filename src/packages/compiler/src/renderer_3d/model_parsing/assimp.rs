use super::{
    LightData, MeshData, ModelCoordinates, ModelData, PbrMaterial, TextureInfo, TextureSource,
};
use asset_importer::postprocess::PostProcessSteps;
use asset_importer::types::{Matrix4x4, Vector4D};
use runtime::operations::prelude::{IndexData, MipmapMode, SamplerAddressMode, SamplerFilter};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use utils::Clamped;
use utils::Result;
use utils::ResultExt;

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

/// The model's embedded textures read so far, by their name (`*0`, `*1`...):
/// every reference to one shares its bytes, so the renderer sees one texture.
type EmbeddedTextures = HashMap<String, Arc<Vec<u8>>>;

fn extract_texture(
    scene: &asset_importer::Scene,
    material: &asset_importer::Material,
    tex_type: asset_importer::TextureType,
    model_path: &Path,
    embedded_textures: &mut EmbeddedTextures,
) -> Option<TextureInfo> {
    let tex_ref = material.texture_ref(tex_type, 0)?;
    let path_str = tex_ref.path_str();

    let source = if path_str.starts_with('*') {
        let bytes = match embedded_textures.get(path_str.as_ref()) {
            Some(bytes) => bytes.clone(),
            None => {
                let embedded = scene
                    .embedded_texture_by_name(path_str.as_ref())
                    .ok()
                    .flatten()?;
                let data = embedded.data().ok()?;
                let bytes = match data {
                    asset_importer::texture::TextureData::Compressed(b) => b,
                    // TODO(3D) Raw texels have no header for `HirDecodeImage` to read
                    // their size from, so such a texture never decodes: build the
                    // image from them and `embedded.width()` / `height()` instead.
                    asset_importer::texture::TextureData::Texels(t) => t
                        .into_iter()
                        .flat_map(|texel| [texel.r, texel.g, texel.b, texel.a])
                        .collect(),
                };
                let bytes = Arc::new(bytes);
                embedded_textures.insert(path_str.to_string(), bytes.clone());
                bytes
            }
        };
        TextureSource::InMemory(bytes)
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

/// The model at `path`, its points and directions in the scene's frame (meters, `Z` up): as its
/// format declares them, or as `undeclared` says for a format declaring nothing
/// ([`ModelCoordinates`]).
pub fn parse_model(path: &Path, undeclared: ModelCoordinates) -> Result<ModelData> {
    let coordinates = ModelCoordinates::declared_by(path).unwrap_or(undeclared);
    let scene_from_file = coordinates
        .scene_from_file()
        .to_cols_array_2d()
        .map(|column| {
            let [x, y, z, w] = column;
            Vector4D::new(x, y, z, w)
        });
    let scene = asset_importer::Importer::new()
        .read_file(path)
        .with_post_process(
            PostProcessSteps::CALC_TANGENT_SPACE
                | PostProcessSteps::TRIANGULATE
                | PostProcessSteps::PRE_TRANSFORM_VERTICES
                | PostProcessSteps::GEN_NORMALS
                | PostProcessSteps::FIX_INFACING_NORMALS
                | PostProcessSteps::FLIP_UVS
                | PostProcessSteps::TRANSFORM_UV_COORDS,
        )
        // Above the file's own root, so baking the nodes' transforms into the vertices
        // (`PRE_TRANSFORM_VERTICES`) brings every point, normal and light into the scene's frame;
        // a normal or a tangent normalized again, a light's direction not.
        // TODO(3D) `PRE_TRANSFORM_VERTICES` skips a node whose transform it finds the identity to
        // within 0.01 (`AI_CONFIG_CHECK_IDENTITY_MATRIX_EPSILON_DEFAULT`), dropping any translation
        // under that: in a model a few millimeters wide (`metal_rough_spheres_no_textures`), a
        // label turned back upright by this transform loses its offset. Loosening the epsilon
        // would only hide it: the fix is to drop `PRE_TRANSFORM_VERTICES` and flatten the node
        // hierarchy ourselves, which animation needs anyway (`3D Renderer.md`).
        .with_property_bool("PP_PTV_ADD_ROOT_TRANSFORMATION", true)
        .with_property_matrix(
            "PP_PTV_ROOT_TRANSFORMATION",
            Matrix4x4::from_cols(
                scene_from_file[0],
                scene_from_file[1],
                scene_from_file[2],
                scene_from_file[3],
            ),
        )
        .import()
        .with_context(|| format!("importing the model {}", path.display()))?;
    let flat = |vector: asset_importer::types::Vector3D| [vector.x, vector.y, vector.z];

    let mut parsed_meshes = Vec::new();

    let mut embedded_textures = EmbeddedTextures::new();
    for mesh in scene.meshes() {
        if !mesh.has_vertices() {
            continue;
        }

        // Extract vertices (f32 x,y,z interleaved)
        let vertices = mesh
            .vertices()
            .into_iter()
            .flat_map(flat)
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
            .flat_map(flat)
            .collect::<Vec<f32>>();

        let uvs = if let Some(coords) = mesh.texture_coords(0) {
            let uvs_vec = coords
                .into_iter()
                .flat_map(|uv| [uv.x, uv.y])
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
            let data = t_vec.into_iter().flat_map(flat).collect::<Vec<f32>>();
            if data.is_empty() { None } else { Some(data) }
        } else {
            None
        };

        let bitangents = if let Some(b_vec) = mesh.bitangents() {
            let data = b_vec.into_iter().flat_map(flat).collect::<Vec<f32>>();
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
            // same way in every format, and it should. assimp's OBJ importer
            // fabricates a grey default material when the file has no `mtllib` -
            // so `diffuse_color()` below is Some, and the same mesh renders
            // visibly darker as an OBJ than as a PLY or STL. assimp names every
            // such fabricated material `AI_DEFAULT_MATERIAL_NAME`, so it can be
            // told apart, but skipping it by name is not the fix: the glTF
            // importer fabricates one too, holding glTF's spec-defined default
            // (which `model/core/triangle`, `box_vertex_colors` and `simple_skin`
            // render with), and skipping it changes those. Which formats'
            // defaults we honour, and what our own fallback is, is still to be
            // decided. `model/failing/unit_cube_obj` and `model/failing/unit_cube`
            // track it.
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
                .unwrap_or(0.0);
            pbr_mat.has_transmission = pbr_mat.transmission_factor > 0.0;
            pbr_mat.ior = mat
                .get_float_property_str("$mat.refracti")
                .ok()
                .flatten()
                .unwrap_or(1.5);
            // Lengths in the file's unit, as a light's range.
            pbr_mat.thickness_factor = mat
                .get_float_property_str("$mat.volume.thicknessFactor")
                .ok()
                .flatten()
                .unwrap_or(0.0)
                * coordinates.meters_per_unit;
            pbr_mat.attenuation_distance = mat
                .get_float_property_str("$mat.volume.attenuationDistance")
                .ok()
                .flatten()
                .unwrap_or(f32::INFINITY)
                * coordinates.meters_per_unit;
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
                pbr_mat.roughness = (1.0 - (shininess / 1000.0).sqrt()).clamped(0.0, 1.0);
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

            let mut texture =
                |tex_type| extract_texture(&scene, &mat, tex_type, path, &mut embedded_textures);
            pbr_mat.base_color_texture =
                texture(TextureType::BaseColor).or_else(|| texture(TextureType::Diffuse));

            pbr_mat.metallic_roughness_texture =
                texture(TextureType::Unknown).or_else(|| texture(TextureType::Metalness));

            pbr_mat.normal_texture = texture(TextureType::Normals);
            pbr_mat.emissive_texture =
                texture(TextureType::EmissionColor).or_else(|| texture(TextureType::Emissive));
            pbr_mat.occlusion_texture =
                texture(TextureType::Ambient).or_else(|| texture(TextureType::Lightmap));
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

        light_data.position = flat(light.position());
        // Scaled into meters with the rest; a point light's is zero.
        light_data.direction = glam::Vec3::from(flat(light.direction()))
            .normalize_or_zero()
            .to_array();

        let color = light.color_diffuse();
        light_data.color = [color.x, color.y, color.z];

        let attenuation = light.attenuation_quadratic();
        light_data.range = if attenuation > 0.0 {
            (1.0_f32 / attenuation).sqrt() * coordinates.meters_per_unit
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_3d::model_parsing::UpAxis;
    use std::io::Write;

    /// The vertices and normals of one triangle of the OBJ `obj`, read as `coordinates` says.
    fn triangle(obj: &str, coordinates: ModelCoordinates) -> (Vec<glam::Vec3>, Vec<glam::Vec3>) {
        let mut file = tempfile::Builder::new().suffix(".obj").tempfile().unwrap();
        file.write_all(obj.as_bytes()).unwrap();
        let model = parse_model(file.path(), coordinates).unwrap();
        let vectors = |flat: &[f32]| {
            (flat.as_chunks::<3>().0.iter())
                .map(|&vector| glam::Vec3::from(vector))
                .collect()
        };
        let mesh = &model.meshes[0];
        (vectors(&mesh.positions), vectors(&mesh.normals))
    }

    /// A triangle in the file's `x`-`z` plane, its normal the file's `+y`.
    const FLAT_ON_Y: &str = "v 0 0 0\nv 0 0 -100\nv 100 0 0\nvn 0 1 0\nf 1//1 3//1 2//1\n";

    #[test]
    fn a_y_up_file_lies_on_the_ground() {
        let (positions, normals) = triangle(FLAT_ON_Y, ModelCoordinates::default());
        assert!(positions.iter().all(|position| position.z.abs() < 1e-4));
        assert!(positions.contains(&glam::Vec3::new(0., 100., 0.)));
        assert!(
            normals
                .iter()
                .all(|normal| normal.abs_diff_eq(glam::Vec3::Z, 1e-4))
        );
    }

    #[test]
    fn a_z_up_file_is_read_as_it_is() {
        let coordinates = ModelCoordinates {
            up: UpAxis::Z,
            meters_per_unit: 1.,
        };
        let (positions, normals) = triangle(FLAT_ON_Y, coordinates);
        assert!(positions.contains(&glam::Vec3::new(0., 0., -100.)));
        assert!(
            normals
                .iter()
                .all(|normal| normal.abs_diff_eq(glam::Vec3::Y, 1e-4))
        );
    }

    #[test]
    fn a_unit_scales_the_points_but_not_the_directions() {
        let centimeters = ModelCoordinates {
            meters_per_unit: 0.01,
            ..ModelCoordinates::default()
        };
        let (positions, normals) = triangle(FLAT_ON_Y, centimeters);
        assert!(
            (positions.iter()).any(|position| position.abs_diff_eq(glam::Vec3::X, 1e-4)),
            "{positions:?}"
        );
        assert!(
            normals
                .iter()
                .all(|normal| (normal.length() - 1.).abs() < 1e-4)
        );
    }
}
