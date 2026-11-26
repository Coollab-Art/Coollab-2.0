/// The resources a generated shader declares, all in group 0, each at the binding after the one
/// declared before it. Their numbers mean nothing beyond that: a pass binds a resource by its name.
#[derive(Default)]
pub(super) struct Bindings {
    wgsl: String,
    next: u32,
}

/// How a shader accesses a storage buffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Access {
    Read,
    ReadWrite,
}

impl Bindings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn uniform(&mut self, name: &str, ty: &str) {
        self.declare("var<uniform>", name, ty);
    }

    /// A storage buffer `name` of `ty`, a whole type: `array<u32>`, `atomic<u32>`.
    pub fn storage(&mut self, access: Access, name: &str, ty: &str) {
        let access = match access {
            Access::Read => "read",
            Access::ReadWrite => "read_write",
        };
        self.declare(&format!("var<storage, {access}>"), name, ty);
    }

    /// `storage`, for an array of `element`s.
    pub fn array(&mut self, access: Access, name: &str, element: &str) {
        self.storage(access, name, &format!("array<{element}>"));
    }

    pub fn texture(&mut self, name: &str, ty: &str) {
        self.declare("var", name, ty);
    }

    /// The declarations, in the order they were made.
    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    fn declare(&mut self, var: &str, name: &str, ty: &str) {
        self.wgsl += &format!("@group(0) @binding({}) {var} {name}: {ty};\n", self.next);
        self.next += 1;
    }
}
