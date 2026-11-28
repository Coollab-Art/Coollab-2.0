use crate::pin::{InputPin, TypedAtConstruction};
use crate::shader_interface::ShaderInterface;
use slots::{Encoding, Role, SlotType};
use utils::Result;

/// A pass DataNode whose pins are reflected from its shader, one per uniform field among them.
// Crate-private: its accessor hands out the crate-private `ShaderInterface`.
pub(crate) trait UniformFields {
    fn interface_and_inputs(
        &mut self,
    ) -> (&mut ShaderInterface, &mut [InputPin<TypedAtConstruction>]);

    /// Declares that the uniform field `name` stores a value of `encoding`'s kind as `encoding`,
    /// which its reflected type cannot tell (a `u32` holding a bool): its pin, not plugged yet,
    /// then takes that kind - and the role its value plays, which decides how it narrows
    /// (`Narrowing::for_role`). Errs on a name no field has, or one already plugged.
    fn declare_uniform_field(
        &mut self,
        name: &str,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        let (interface, inputs) = self.interface_and_inputs();
        interface.declare_ubo_field(inputs, name, encoding.kind(), encoding, role)
    }

    /// Declares that the storage array `name` holds elements of `element`, which its reflected
    /// type cannot tell (a colour in a `vec4<f32>`): its pin, not plugged yet, then takes a column
    /// of that kind, bound converted into `element` (`ShaderInterface::declare_storage_element`).
    fn declare_storage_element(&mut self, name: &str, element: Encoding) -> Result<()> {
        self.declare_storage_column(name, element, SlotType::column_holding(&element))
    }

    /// [`Self::declare_storage_element`], its pin taking a column of type `column`, of the
    /// element's kind: one without alpha, for a colour bound gaining an alpha of 1.
    fn declare_storage_column(
        &mut self,
        name: &str,
        element: Encoding,
        column: SlotType,
    ) -> Result<()> {
        let (interface, inputs) = self.interface_and_inputs();
        interface.declare_storage_element(inputs, name, element, column)
    }
}
