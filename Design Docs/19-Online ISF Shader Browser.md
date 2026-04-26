# Online ISF Shader Browser

*2026-03-06*

Browse and use ISF shaders from the Vidvox/ISF-Files GitHub repository and from editor.isf.video community submissions, directly from the Coollab editor, without downloading them permanently.

## Two Shader Sources

### 1. Vidvox/ISF-Files GitHub repo ("Official")

200+ official ISF generators, filters, transitions. Open source, reliable, well-structured.

**Fetch strategy**: One Git Trees API call (`GET /repos/Vidvox/ISF-Files/git/trees/master?recursive=1`) returns all file paths in one request. Cached in memory for 1 hour. Stays within the 60 req/hour unauthenticated limit. Individual file content fetched from `raw.githubusercontent.com` on demand (no rate limit). The index pairs `.fs` with matching `.vs` files and tracks sibling files (for IMPORTED images).

### 2. editor.isf.video API ("Community")

Community-uploaded shaders. The website has an undocumented but working REST API:

- `GET /api/shaders?private=false&limit=200&skip=N&sort=title` -- paginated listing
- `GET /api/shaders/{id}` -- full shader content via `rawFragmentSource`/`rawVertexSource` fields
- `GET /api/categories` -- category listing
- No authentication required

Both sources are fetched sequentially (GitHub first, then ISF editor pages) and streamed to the frontend via Tauri events as each batch arrives. Source badges distinguish them (V=Official green, C=Community gray).

### Streaming via Tauri Events

Alternatives considered:
1. **Return full list from command** -- simple, but blocks UI until all pages are fetched (ISF editor has 2000+ shaders across many pages)
2. **Stream via Tauri events** (chosen) -- `fetch_online_shaders` emits `online_shaders_batch` events as each source/page completes, then `online_shaders_done` when finished. Frontend appends shaders incrementally

The `OnlineShaderIndex` cache is initialized immediately (empty) before fetching starts, and each batch is appended as it arrives. This is critical: users can click on shaders from early batches while later pages are still loading, so the cache must contain those shaders already.

### UI: Merged list vs separate tabs

Alternatives considered:
1. **Single "Online" tab with subtabs** (Official/Community) -- more organized but adds navigation depth
2. **Two separate tabs** -- more visible but takes more tab space
3. **Merged into one list** (chosen) -- simplest, with source badges to distinguish. User chose this approach

## Remote Use: Stream in Memory

Alternatives considered:
1. **Download to cache folder** -- full compat with `.vs` and images, but adds complexity
2. **Stream content in memory** (chosen) -- fetch `.fs`/`.vs` as strings, pass directly to `compile_isf`

For IMPORTED images (GitHub shaders only): download to a temp directory so `compile_isf` can resolve relative paths. Community shaders from editor.isf.video don't have associated image files in the API.

## compile_isf refactoring

The signature was extended to support both local and remote shaders:
- `path_to_folder_containing_node` changed from `&Path` to `Option<&Path>`
- New `vertex_shader_code: Option<&str>` -- when `Some`, uses provided code instead of disk lookup
- New `fallback_image_path: &Path` -- used for INPUT images when no node folder is available

User's input on image handling: "in the case of INPUT Image, we can always use the testpattern image even if we don't know path_to_folder_containing_node". IMPORTED images also fall back to the test pattern when no folder is available.

## UI: "Online" Tab in NodesMenu

Hard-coded "Online" tab appended after local library tabs. Lazy-loads on first click. Search bar filters by name. Each shader tile has: click to preview, download button (copies to `res/Nodes/Online/Online/`), source badge.

## Notes for Later

- **Category extraction**: Background-fetch all shader metadata to extract ISF CATEGORIES and group shaders. Low priority since search works well
- **Shader content caching**: Currently re-fetches on each click. Could add in-memory cache
- **ETag / conditional requests**: Use HTTP ETags for the GitHub tree API
- **Thumbnail generation**: Complex, low priority
- **ISF editor category filtering**: Could use `?category=NAME` parameter to let users filter by category
- **ISF editor featured/starred sorting**: API supports `?featured=true` and `?sort=stars`
- **ISF v1 compatibility** (`vv_` prefixes): Some older shaders use `vv_FragNormCoord` and `vv_vertShaderInit` instead of `isf_` prefixes. These are ISF v1 shaders that don't appear on editor.isf.video but exist in the GitHub repo. Proper support deferred -- will need `#define` aliases or text replacements
