use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::time::Instant;

const GITHUB_TREE_URL: &str =
    "https://api.github.com/repos/Vidvox/ISF-Files/git/trees/master?recursive=1";
const RAW_CONTENT_BASE_URL: &str =
    "https://raw.githubusercontent.com/Vidvox/ISF-Files/master/";
const INDEX_TTL_SECONDS: u64 = 3600; // Refresh the shader index after 1 hour

#[derive(Debug, Clone, Serialize)]
pub struct OnlineShaderEntry {
    pub name: String,
    pub fs_path: String,
    pub vs_path: Option<String>,
    /// Other files in the same directory (for IMPORTED images etc.)
    pub sibling_paths: Vec<String>,
}

pub struct OnlineShaderIndex {
    pub shaders: Vec<OnlineShaderEntry>,
    pub fetched_at: Instant,
}

impl OnlineShaderIndex {
    pub fn is_expired(&self) -> bool {
        self.fetched_at.elapsed().as_secs() > INDEX_TTL_SECONDS
    }

    pub fn find(&self, shader_name: &str) -> Option<&OnlineShaderEntry> {
        self.shaders.iter().find(|s| s.name == shader_name)
    }
}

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

pub async fn fetch_shader_index() -> Result<OnlineShaderIndex, String> {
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

    // Collect all .fs and .vs files, grouped by directory + base name
    let mut fs_files: HashMap<String, String> = HashMap::new(); // base_name -> path
    let mut vs_files: HashMap<String, String> = HashMap::new(); // base_name -> path
    let mut dir_files: HashMap<String, Vec<String>> = HashMap::new(); // directory -> [paths]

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
                name: fs_name,
                fs_path,
                vs_path,
                sibling_paths,
            }
        })
        .collect();

    shaders.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(OnlineShaderIndex {
        shaders,
        fetched_at: Instant::now(),
    })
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

/// Fetches the .fs content and optionally the .vs content for a shader.
pub async fn fetch_shader_content(
    entry: &OnlineShaderEntry,
) -> Result<(String, Option<String>), String> {
    let fs_content = fetch_raw_file(&entry.fs_path).await?;
    let vs_content = match &entry.vs_path {
        Some(vs_path) => Some(fetch_raw_file(vs_path).await?),
        None => None,
    };
    Ok((fs_content, vs_content))
}
