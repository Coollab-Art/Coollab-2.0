use crate::pin::{InputPin, TypedAtConstruction};
use crate::shader_interface::ShaderInterface;
use slots::{Encoding, Role, SlotType, ValueType};
use utils::Result;

/// A pass HirNode whose pins are reflected from its shader, one per uniform field among them.
// Crate-private: its accessor hands out the crate-private `ShaderInterface`.
pub(crate) trait UniformFields {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]);

    /// Declares that the uniform field `name` stores a value of `encoding`'s ValueType as
    /// `encoding`, which its reflected type cannot tell (a `u32` holding a bool): its pin, not
    /// plugged yet, then takes that ValueType - and the role its value plays, which decides how it
    /// narrows (`Narrowing::for_role`). Errs on a name no field has, or one already plugged.
    fn declare_uniform_field(
        &mut self,
        name: &str,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        self.declare_uniform_field_taking(name, encoding.value_type(), encoding, role)
    }

    /// [`Self::declare_uniform_field`], its pin taking a value of `takes`, which the compiler
    /// converts into `encoding`'s ValueType (`UboField::taken_value_type`: an Enum's option as its
    /// number).
    fn declare_uniform_field_taking(
        &mut self,
        name: &str,
        takes: ValueType,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        let (interface, inputs) = self.interface_and_inputs();
        interface.declare_ubo_field(inputs, name, takes, encoding, role)
    }

    /// Declares that the storage array `name` holds elements of `element`, which its reflected
    /// type cannot tell (a colour in a `vec4<f32>`): its pin, not plugged yet, then takes a column
    /// of that ValueType, bound converted into `element`
    /// (`ShaderInterface::declare_storage_element`).
    fn declare_storage_element(&mut self, name: &str, element: Encoding) -> Result<()> {
        let (interface, inputs) = self.interface_and_inputs();
        interface.declare_storage_element(inputs, name, element, SlotType::column_holding(&element))
    }

    /// Declares that the storage array `name` holds a Table's packed rows: its pin, not plugged
    /// yet, then takes them (`ShaderInterface::declare_packed_rows`).
    fn declare_packed_rows(&mut self, name: &str) -> Result<()> {
        let (interface, inputs) = self.interface_and_inputs();
        interface.declare_packed_rows(inputs, name)
    }
}
