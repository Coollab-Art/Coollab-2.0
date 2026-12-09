use slots::{Encoding, Form, LeafType};

/// The type of an ImageData stored in `encoding`: of its ValueType, a colour's with alpha where it
/// stores one.
pub fn image_data_type_storing(encoding: &Encoding) -> LeafType {
    LeafType::holding(encoding, Form::FUNCTION_OF_A_POSITION_2D)
}
