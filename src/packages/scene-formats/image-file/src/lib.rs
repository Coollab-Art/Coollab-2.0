//! An image file as a scene: the image as its output, and what it is outside the part of the
//! frame it spans as its one input. From outside it looks like any generator, which is the point
//! - a scene is anything with an interface (`208-Project Assets.md`).

use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::image::HirLoadImage;
use compiler::ir::{HirConstant, HirSpanImage};
use runtime::operations::image_file_extensions;
use runtime::operations::prelude::{DataType, FilePixels};
use scene_format::{EntryDeclaration, FileFormat, FileOnDisk, Loaded, ReadBy, SceneFormat};
use serde::{Deserialize, Serialize};
use slots::prelude::PathValue;
use slots::{
    AcceptedEncodings, BoundTypes, Encoding, EnumValueBridge, InputSlot, InputSlotContract,
    Interface, LeafType, Outside, ProducedEncoding, SlotId, SlotType, ValueType,
};
use std::path::Path;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result};

/// The name an image's one file goes by, for a caller matching files by name
/// across two sources.
const IMAGE_FILE_KEY: &str = "image";

/// The file is the whole scene, located as its holder locates it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageSource<Location> {
    pub image: Location,
}

impl<Location> ImageSource<Location> {
    /// Its one file, by name.
    pub fn files_by_name(&self) -> impl Iterator<Item = (&str, &Location)> {
        std::iter::once((IMAGE_FILE_KEY, &self.image))
    }

    /// The same source, its file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        mut locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<ImageSource<To>, E> {
        Ok(ImageSource {
            image: locate(IMAGE_FILE_KEY, &self.image)?,
        })
    }
}

impl FileFormat for ImageSource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        image_file_extensions()
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
    }

    fn read(path: &Path) -> Result<Self> {
        Ok(ImageSource {
            image: FileOnDisk::hashed(path.to_owned())?,
        })
    }

    /// Nothing: an image says nothing of itself, its sidecar may.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}

impl SceneFormat for ImageSource<FileOnDisk> {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        Ok((
            image_interface(pixels_of_format(&self.image.path))?,
            Vec::new(),
        ))
    }

    fn load(&self, _: &str) -> Result<Loaded> {
        Ok(Loaded::called(self.interface()?))
    }

    /// `scene_name` labels the load: an image declares no ids. Quick: the
    /// image is read when the executable runs.
    async fn build_graph(
        &self,
        scene_name: &str,
        _: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let mut graph = HirGraph::new();
        let pixels = pixels_of_format(&self.image.path);
        let (parameters, _) =
            graph.declare_parameters(&image_interface(pixels)?.inputs, &BoundTypes::default())?;
        let outside = parameters
            .into_iter()
            .next()
            .internal_context("an image file's scene takes what it is outside its extent")?;
        let path = graph.add_node(HirConstant::new(PathValue::new(self.image.path.clone())));
        let mut load = HirLoadImage::new();
        load.label = Some(scene_name.to_owned());
        load.content_hash = self.image.content_hash;
        load.pixels = pixels;
        load.path.connect(path);
        let image = graph.add_node(load);
        let mut spanned = HirSpanImage::new(DataType::Slot(SlotType::Leaf(pixels.image_type())));
        spanned.label = Some(format!("{scene_name}, outside its extent"));
        spanned.image.connect(image)?;
        spanned.outside.connect(outside)?;
        let image = graph.add_node(spanned);
        graph.set_output(image);
        Ok((graph, Vec::new()))
    }
}

/// The interface of an image file's scene holding `pixels`: an image of them out, of an encoding
/// known only once the file is read, and in what it is outside the part of the frame it spans,
/// transparent by default - a property of the image, which its readers cannot know.
pub fn image_interface(pixels: FilePixels) -> Result<Interface> {
    let mut interface =
        Interface::image_generator(pixels.image_type(), ProducedEncoding::AtRuntime)?;
    let outside = InputSlot::new(InputSlotContract::new(
        SlotId::new("outside")?,
        LeafType::single(ValueType::Enum),
        AcceptedEncodings::only(Encoding::Enum),
    ))
    .with_default(
        Outside::default_value().internal_context("an image is something outside its extent")?,
        Outside::editing_spec(),
    );
    interface.inputs.push(outside);
    Ok(interface)
}

/// What an image file of `path`'s format holds, without reading it:
/// `Radiance` in an HDR or EXR file, made to hold it; `Color` in any other, a
/// float TIFF's past 1.
fn pixels_of_format(path: &Path) -> FilePixels {
    match utils::extension_lowercase(path).as_deref() {
        Some("exr" | "hdr") => FilePixels::Radiance,
        _ => FilePixels::Color,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{
        AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, ColorAccepts, ColorParts,
        Generic, InputSlot, InputSlotContract, LeafType, OutputSlot, OutputSlotContract, Part,
        RadianceParts, RadianceToColor, SlotId, Transfer, ValueType,
    };

    #[test]
    fn an_image_file_holds_radiance_only_in_a_format_made_for_it() {
        for (file, pixels) in [
            ("sky.exr", FilePixels::Radiance),
            ("sky.HDR", FilePixels::Radiance),
            ("photo.png", FilePixels::Color),
            ("photo.jpeg", FilePixels::Color),
            ("scan.tiff", FilePixels::Color),
            ("no_extension", FilePixels::Color),
        ] {
            assert_eq!(pixels_of_format(Path::new(file)), pixels, "{file}");
        }
    }

    /// What an image file outputs is of its format's ValueType, which a generic
    /// "any colour" input wired to it is bound to: a PNG through a blur is
    /// a `Color`, never `Radiance` the output would tonemap.
    #[test]
    fn a_generic_colour_input_wired_to_an_image_file_is_bound_to_its_kind() {
        let image = InputSlotContract::new(
            SlotId::new("image").unwrap(),
            LeafType::RADIANCE_IMAGE,
            AcceptedEncodings::Color(ColorAccepts {
                color: Some(ColorParts {
                    transfers: Part::List(vec![Transfer::Srgb]),
                    alphas: Part::List(vec![AlphaEncoding::Straight]),
                    range: AcceptedRange::Overshoot,
                }),
                radiance: Some(RadianceParts {
                    alphas: Part::List(vec![AlphaEncoding::Straight]),
                }),
                alpha_removal: AlphaRemoval::default(),
                radiance_to_color: RadianceToColor::default(),
            }),
        )
        .generic_over(Generic::any_colour_of(&SlotId::new("image").unwrap()).unwrap());
        let blurred = OutputSlotContract::same_as(SlotId::new("blurred").unwrap(), &image);
        let blur = Interface {
            inputs: vec![InputSlot::new(image)],
            outputs: vec![OutputSlot::new(blurred)],
            functions: Vec::new(),
        };
        let bound_value_type = |file: &str| {
            let source = ImageSource {
                image: FileOnDisk {
                    path: file.into(),
                    content_hash: None,
                },
            };
            let (interface, _) = source.interface().unwrap();
            let produced = interface.outputs[0].contract.slot_type();
            let bound_types = blur.bind(None, |_| Some(produced.clone())).unwrap();
            let bound = blur.outputs[0].contract.bound_type(&bound_types).unwrap();
            *bound.as_leaf().unwrap().value_type()
        };
        assert_eq!(bound_value_type("photo.png"), ValueType::Color);
        assert_eq!(bound_value_type("sky.exr"), ValueType::Radiance);
    }
}
