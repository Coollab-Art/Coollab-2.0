use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::time::Instant;

const GITHUB_TREE_URL: &str =
    "https://api.github.com/repos/Vidvox/ISF-Files/git/trees/master?recursive=1";
const RAW_CONTENT_BASE_URL: &str =
    "https://raw.githubusercontent.com/Vidvox/ISF-Files/master/";
const ISF_EDITOR_API_URL: &str = "https://editor.isf.video/api/shaders";
const INDEX_TTL_SECONDS: u64 = 3600; // Refresh the shader index after 1 hour
const ISF_EDITOR_PAGE_SIZE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShaderSource {
    Official,  // Vidvox/ISF-Files GitHub repo
    Community, // editor.isf.video user-submitted
}

#[derive(Debug, Clone, Serialize)]
pub struct OnlineShaderEntry {
    pub name: String,
    pub source: ShaderSource,
    pub has_vertex_shader: bool,
    pub github_fs_path: Option<String>,
    pub github_vs_path: Option<String>,
    pub github_sibling_paths: Vec<String>,
    pub isf_editor_id: Option<String>,
}

pub struct OnlineShaderIndex {
    pub shaders: Vec<OnlineShaderEntry>,
    pub fetched_at: Instant,
    pub community_skip: usize,
    pub community_has_more: bool,
}

impl OnlineShaderIndex {
    pub fn is_expired(&self) -> bool {
        self.fetched_at.elapsed().as_secs() > INDEX_TTL_SECONDS
    }

    pub fn find(&self, shader_name: &str, source: ShaderSource) -> Option<&OnlineShaderEntry> {
        self.shaders
            .iter()
            .find(|s| s.name == shader_name && s.source == source)
    }
}

// --- GitHub API ---

#[derive(Deserialize)]
struct GitHubTreeResponse {
    tree: Vec<GitHubTreeEntry>,
}

#[derive(Deserialize)]
struct GitHubTreeEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
}

pub async fn fetch_github_shaders() -> Result<Vec<OnlineShaderEntry>, String> {
    let client = reqwest::Client::new();
    let response: GitHubTreeResponse = client
        .get(GITHUB_TREE_URL)
        .header("User-Agent", "Coollab")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch GitHub tree: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Failed to parse GitHub tree response: {e}"))?;

    let mut fs_files: HashMap<String, String> = HashMap::new();
    let mut vs_files: HashMap<String, String> = HashMap::new();
    let mut dir_files: HashMap<String, Vec<String>> = HashMap::new();

    for entry in &response.tree {
        if entry.entry_type != "blob" {
            continue;
        }
        let directory = entry
            .path
            .rsplit_once('/')
            .map(|(dir, _)| dir.to_owned())
            .unwrap_or_default();

        if entry.path.ends_with(".fs") {
            let base_name = entry
                .path
                .rsplit_once('/')
                .map(|(_, name)| name)
                .unwrap_or(&entry.path);
            fs_files.insert(base_name.to_owned(), entry.path.clone());
        } else if entry.path.ends_with(".vs") {
            let base_name = entry
                .path
                .rsplit_once('/')
                .map(|(_, name)| name)
                .unwrap_or(&entry.path);
            vs_files.insert(base_name.to_owned(), entry.path.clone());
        }

        dir_files
            .entry(directory)
            .or_default()
            .push(entry.path.clone());
    }

    let mut shaders: Vec<OnlineShaderEntry> = fs_files
        .into_iter()
        .map(|(fs_name, fs_path)| {
            let base = fs_name.strip_suffix(".fs").unwrap_or(&fs_name);
            let vs_name = format!("{base}.vs");
            let vs_path = vs_files.get(&vs_name).cloned();

            let directory = fs_path
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_owned())
                .unwrap_or_default();
            let sibling_paths = dir_files
                .get(&directory)
                .map(|paths| {
                    paths
                        .iter()
                        .filter(|p| !p.ends_with(".fs") && !p.ends_with(".vs"))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            OnlineShaderEntry {
                name: fs_name.clone(),
                source: ShaderSource::Official,
                has_vertex_shader: vs_path.is_some(),
                github_fs_path: Some(fs_path),
                github_vs_path: vs_path,
                github_sibling_paths: sibling_paths,
                isf_editor_id: None,
            }
        })
        .collect();

    shaders.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(shaders)
}

pub async fn fetch_raw_file(path: &str) -> Result<String, String> {
    let url = format!("{RAW_CONTENT_BASE_URL}{path}");
    reqwest::get(&url)
        .await
        .map_err(|e| format!("Failed to fetch '{path}': {e}"))?
        .text()
        .await
        .map_err(|e| format!("Failed to read response for '{path}': {e}"))
}

pub async fn fetch_raw_file_bytes(path: &str) -> Result<Vec<u8>, String> {
    let url = format!("{RAW_CONTENT_BASE_URL}{path}");
    reqwest::get(&url)
        .await
        .map_err(|e| format!("Failed to fetch '{path}': {e}"))?
        .bytes()
        .await
        .map(|b| b.to_vec())
        .map_err(|e| format!("Failed to read response for '{path}': {e}"))
}

pub async fn fetch_github_shader_content(
    entry: &OnlineShaderEntry,
) -> Result<(String, Option<String>), String> {
    let fs_path = entry
        .github_fs_path
        .as_ref()
        .ok_or("Not a GitHub shader")?;
    let fs_content = fetch_raw_file(fs_path).await?;
    let vs_content = match &entry.github_vs_path {
        Some(vs_path) => Some(fetch_raw_file(vs_path).await?),
        None => None,
    };
    Ok((fs_content, vs_content))
}

// --- ISF Editor API ---

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct IsfEditorShader {
    _id: String,
    title: String,
    rawFragmentSource: Option<String>,
    rawVertexSource: Option<String>,
}

/// Fetches one page of ISF editor shaders. Returns the entries and whether there are more pages.
pub async fn fetch_isf_editor_shaders_page(
    skip: usize,
) -> Result<(Vec<OnlineShaderEntry>, bool), String> {
    let client = reqwest::Client::new();
    let url = format!(
        "{ISF_EDITOR_API_URL}?private=false&limit={ISF_EDITOR_PAGE_SIZE}&skip={skip}&sort=title"
    );
    let batch: Vec<IsfEditorShader> = client
        .get(&url)
        .header("User-Agent", "Coollab")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch ISF editor shaders: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Failed to parse ISF editor response: {e}"))?;

    let has_more = batch.len() >= ISF_EDITOR_PAGE_SIZE;
    let entries: Vec<OnlineShaderEntry> = batch
        .into_iter()
        .map(|shader| {
            let has_vs = shader
                .rawVertexSource
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty());
            OnlineShaderEntry {
                name: format!("{}.fs", shader.title),
                source: ShaderSource::Community,
                has_vertex_shader: has_vs,
                github_fs_path: None,
                github_vs_path: None,
                github_sibling_paths: Vec::new(),
                isf_editor_id: Some(shader._id),
            }
        })
        .collect();

    Ok((entries, has_more))
}

pub async fn fetch_isf_editor_shader_content(
    shader_id: &str,
) -> Result<(String, Option<String>), String> {
    let url = format!("{ISF_EDITOR_API_URL}/{shader_id}");
    let shader: IsfEditorShader = reqwest::Client::new()
        .get(&url)
        .header("User-Agent", "Coollab")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch shader from ISF editor: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Failed to parse ISF editor shader: {e}"))?;

    let fs_content = shader
        .rawFragmentSource
        .ok_or("Shader has no fragment source")?;
    let fs_content = strip_imported_from_isf_metadata(&fs_content);
    let vs_content = shader
        .rawVertexSource
        .filter(|s| !s.trim().is_empty());

    Ok((fs_content, vs_content))
}

/// Strips the `IMPORTED` section from ISF shader metadata.
/// Community shaders declare IMPORTED images but the website doesn't host them,
/// so these are dead references that would cause errors.
fn strip_imported_from_isf_metadata(fs_content: &str) -> String {
    let Some(start) = fs_content.find("/*") else {
        return fs_content.to_owned();
    };
    let Some(end) = fs_content.find("*/") else {
        return fs_content.to_owned();
    };
    let json_str = &fs_content[start + 2..end];
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return fs_content.to_owned();
    };
    let Some(object) = value.as_object_mut() else {
        return fs_content.to_owned();
    };
    // Remove IMPORTED regardless of case (the key is typically uppercase but could vary)
    let had_imported = object.remove("IMPORTED").is_some()
        || object.remove("imported").is_some()
        || object.remove("Imported").is_some();
    if !had_imported {
        return fs_content.to_owned();
    }
    let new_json = serde_json::to_string_pretty(&value).unwrap_or_else(|_| json_str.to_owned());
    format!("/*\n{new_json}\n*/{}", &fs_content[end + 2..])
}

fn is_default_vertex_shader(content: &str) -> bool {
    let stripped: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    stripped == "voidmain(){vv_vertShaderInit();}"
        || stripped == "voidmain(){isf_vertShaderInit();}"
}

// TODO Cache fetched shader content to avoid re-fetching on each click
pub async fn fetch_shader_content(
    entry: &OnlineShaderEntry,
) -> Result<(String, Option<String>), String> {
    let (fs_content, vs_content) = match entry.source {
        ShaderSource::Official => fetch_github_shader_content(entry).await?,
        ShaderSource::Community => {
            let id = entry
                .isf_editor_id
                .as_ref()
                .ok_or("Community shader missing ID")?;
            fetch_isf_editor_shader_content(id).await?
        }
    };
    // Skip default vertex shaders — the compiler generates these when no .vs is provided
    let vs_content = vs_content.filter(|vs| !is_default_vertex_shader(vs));
    Ok((fs_content, vs_content))
}
