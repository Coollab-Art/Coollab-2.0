utils::hex_id!(
    /// Identifies a scene of a project, for as long as it exists. Drawn at
    /// random when the scene is made, never derived from anything the user
    /// changes - but for a scene no project stores, only the UiNode placing it holds (a Math
    /// Expression's), derived from that placement's id. Here, below every crate naming a scene,
    /// because a value store's key holds one (`ValueKey`). See
    /// `211-Scenes and Library Copies.md`.
    SceneId,
    "scene"
);
