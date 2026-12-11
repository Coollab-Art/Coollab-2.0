//! A video file as a scene: its frame at the time it inherits as its output, and as inputs what
//! it shows outside its duration and outside its extent. From outside it looks like any
//! generator, as an image file does (`208-Project Assets.md`).

use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirConstant, HirSetImageSpan, HirVideoPlayer};
use runtime::operations::VIDEO_FILE_EXTENSIONS;
use runtime::operations::prelude::{DataType, Outside, VideoEnding};
use scene_format::{EntryDeclaration, FileFormat, FileOnDisk, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::prelude::PathValue;
use slots::{
    BoundTypes, ClockRole, InheritedRole, InputSlot, Interface, LeafType, ProducedEncoding,
    SlotType, Stored,
};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result};

/// The name a video's one file goes by, for a caller matching files by name
/// across two sources.
const VIDEO_FILE_KEY: &str = "video";

/// The file is the whole scene, located as its holder locates it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VideoSource<Location> {
    pub video: Location,
}

impl<Location> VideoSource<Location> {
    /// Its one file, by name.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        std::iter::once((VIDEO_FILE_KEY, &self.video))
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<VideoSource<To>, E> {
        Ok(VideoSource {
            video: locate(VIDEO_FILE_KEY, &self.video)?,
        })
    }
}

impl FileFormat for VideoSource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        VIDEO_FILE_EXTENSIONS.to_vec()
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
    }

    fn read(path: &Path) -> Result<Self> {
        Ok(VideoSource {
            video: FileOnDisk::hashed(path.to_owned())?,
        })
    }

    /// Nothing: a video says nothing of itself, its sidecar may.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}

impl SceneFormat for VideoSource<FileOnDisk> {
    /// The same for every video: what it holds changes no type.
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((video_interface()?, Vec::new()))
    }

    /// `scene_name` labels the player: a video declares no ids. Quick: the
    /// video is opened when the executable runs.
    async fn build_graph(
        &self,
        scene_name: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let mut graph = HirGraph::new();
        // In `video_interface`'s order. Its time, playing an inherited role,
        // is the player's own: the graph forwards it.
        let (parameters, _) =
            graph.declare_parameters(&video_interface()?.inputs, &BoundTypes::default())?;
        let mut parameters = parameters.into_iter();
        let ending = parameters
            .next()
            .internal_context("a video file's scene declares no input of its ending")?;
        let outside = parameters.next().internal_context(
            "a video file's scene declares no input of what it is outside its extent",
        )?;
        // TODO(Assets) a path input, which a scene whose interface does not
        // depend on its file (`Format::shared_interface`) can take wired.
        let path = graph.add_node(HirConstant::new(PathValue::new(self.video.path.clone())));
        let mut player = HirVideoPlayer::new();
        player.label = Some(scene_name.to_owned());
        player.content_hash = self.video.content_hash;
        player.path.connect(path);
        player.ending.connect(ending)?;
        let frame = graph.add_node(player);
        let mut spanned = HirSetImageSpan::new(DataType::Slot(SlotType::Leaf(LeafType::IMAGE)));
        spanned.label = Some(format!("{scene_name}, spanned"));
        spanned.image.connect(frame);
        spanned.outside.connect(outside)?;
        let spanned = graph.add_node(spanned);
        graph.set_output(spanned);
        Ok((graph, Vec::new()))
    }
}

/// The interface of a video file's scene: its frame out, an image of `Color` in 8-bit sRGB
/// whatever the file holds; in, what it shows outside its duration, looping by default, and
/// outside the part of the frame it spans, transparent by default; and the time it plays at,
/// inherited unless wired - a time of the user's own plays it faster, or offset.
pub fn video_interface() -> Result<Interface> {
    let mut interface = Interface::image_generator(
        LeafType::IMAGE,
        ProducedEncoding::stored(Stored::SRGB_U8_STRAIGHT),
    )?;
    interface.inputs.extend([
        InputSlot::of_enum::<VideoEnding>("ending")?,
        InputSlot::of_enum::<Outside>("outside")?,
        InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::CurrentTime)),
    ]);
    Ok(interface)
}
