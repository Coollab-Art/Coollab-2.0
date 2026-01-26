use serde::{Deserialize, Serialize};
use std::{any::Any, collections::HashMap};

mod var_bool;
pub use var_bool::*;
mod var_color;
pub use var_color::*;
mod var_float;
pub use var_float::*;
mod var_int;
pub use var_int::*;
mod var_vec2;
pub use var_vec2::*;
mod var_enum;
pub use var_enum::*;

// Content = Data + Metadata
#[typetag::serde(tag = "type")]
pub trait VariableContent:
    std::fmt::Debug + Send + Sync + Any + VariableContentClone + VariableContentAny
/* TODO "Any" is to allow us to downcast, e.g. to update Time manually, but maybe we want to use a different approach */
{
    fn as_bytes(&self) -> &[u8]; // TODO i think it can return a copy since we need to copy to the uniform buffer anyways. This would allow boolean to store an actual bool and just return uint there (maybe the name of the function should be more explicit ? eg as bytes for uniform buffer, just in case we could use it as bytes in other contexts where a bool is fine and we don't need a uint)
    fn glsl_type_as_string(&self) -> &'static str;
    fn eval_uniform_in_glsl(&self, name: &str) -> String;
}

pub trait VariableContentClone {
    fn clone_box(&self) -> Box<dyn VariableContent>;
}

pub trait VariableContentAny {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T> VariableContentAny for T
where
    T: VariableContent,
{
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl<T> VariableContentClone for T
where
    T: 'static + VariableContent + Clone,
{
    fn clone_box(&self) -> Box<dyn VariableContent> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn VariableContent> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

// pub trait VariableData {
//     fn set_in_uniform_buffer(); // It's more complicated than that. A Color Gradient needs to set a whole 1D Texture
//     fn set_in_lua_script();
//     fn get_from_lua_script();
// }

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Variable {
    pub name: String,
    #[serde(flatten)]
    pub content: Box<dyn VariableContent>,
}

#[derive(Default, Debug)]
pub struct Blackboard {
    variables: HashMap<String, Variable>,
}
impl Blackboard {
    pub fn new() -> Self {
        Default::default()
    }
    pub fn get(&self, name: impl AsRef<str>) -> Option<&Variable> {
        self.variables.get(name.as_ref())
    }
    pub fn get_mut(&mut self, name: impl AsRef<str>) -> Option<&mut Variable> {
        self.variables.get_mut(name.as_ref())
    }
    pub fn set(&mut self, name: String, value: Variable) {
        self.variables.insert(name, value);
    }
}
