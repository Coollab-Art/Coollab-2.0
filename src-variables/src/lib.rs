use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

mod var_boolean;
pub use var_boolean::*;
mod var_float;
pub use var_float::*;

// Content = Data + Metadata
#[typetag::serde(tag = "type")]
pub trait VariableContent: std::fmt::Debug + Send + Sync {
    fn debug(&self) -> String;
    fn as_bytes(&self) -> &[u8]; // TODO i think it can return a copy since we need to copy to the uniform buffer anyways. This would allow boolean to store an actual bool and just return uint there (maybe the name of the function should be more explicit ? eg as bytes for uniform buffer, just in case we could use it as bytes in other contexts where a bool is fine and we don't need a uint)
    fn glsl_type_as_string(&self) -> &'static str;
    fn eval_uniform_in_glsl(&self, name: &str) -> String;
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
    pub content: Arc<dyn VariableContent>,
}

#[derive(Default, Debug)]
pub struct Blackboard {
    variables: HashMap<String, Variable>,
}
impl Blackboard {
    pub fn get(&self, name: impl AsRef<str>) -> Option<&Variable> {
        self.variables.get(name.as_ref())
    }
    pub fn set(&mut self, name: String, value: Variable) {
        self.variables.insert(name, value);
    }
}
