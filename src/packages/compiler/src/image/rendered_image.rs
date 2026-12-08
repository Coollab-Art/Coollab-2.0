use slots::{Encoding, Form, LeafType};

/// The type of an image stored in `encoding`: an image of its ValueType, a
/// colour's with alpha where it stores one.
pub fn image_type_of(encoding: &Encoding) -> LeafType {
    LeafType::holding(encoding, Form::FUNCTION_OF_A_POSITION_2D)
}
