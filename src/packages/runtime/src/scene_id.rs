utils::hex_id!(
    /// Identifies a scene of a project, for as long as it exists. Drawn at
    /// random when the scene is made, never derived from anything the user
    /// changes. Here, below every crate naming a scene, because a value
    /// store's key holds one (`ValueKey`). See
    /// `211-Scenes and Library Copies.md`.
    SceneId,
    "scene"
);
