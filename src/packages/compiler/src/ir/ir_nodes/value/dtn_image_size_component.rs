use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnImageSizeComponent {
    pub label: Option<String>,
    pub component: ImageSizeComponent,
    pub size: InputPin<DtyImageSize>,
}

impl DtnImageSizeComponent {
    pub fn new(component: ImageSizeComponent) -> Self {
        dtn_image_size_component_with_pins!({
            label: None,
            component,
        })
    }
}

impl_ir_node!(DtnImageSizeComponent => DtyInt, ImageSizeComponent);
