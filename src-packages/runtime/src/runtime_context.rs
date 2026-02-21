use crate::prelude::*;
use crate::{WgpuContext, runtime_graph::RuntimeGraph};
use variables::prelude::Blackboard;

/// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
/// Cheap to copy
#[derive(Clone, Debug)]
pub struct RuntimeContextHandle {
    inner: Arc<Inner>,
}

impl RuntimeContextHandle {
    pub fn new(
        blackboard: Blackboard,
        graph: RuntimeGraph,
        internal_variables: Blackboard,
        wgpu: WgpuContext,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                blackboard: RwLock::new(blackboard),
                graph: RwLock::new(graph),
                internal_variables: RwLock::new(internal_variables),
                wgpu: RwLock::new(wgpu),
            }),
        }
    }

    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_blackboard(&self) -> std::sync::RwLockReadGuard<'_, Blackboard> {
        self.inner.blackboard.read().unwrap()
    }
    pub fn lock_blackboard_mut(&self) -> std::sync::RwLockWriteGuard<'_, Blackboard> {
        self.inner.blackboard.write().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_graph(&self) -> std::sync::RwLockReadGuard<'_, RuntimeGraph> {
        self.inner.graph.read().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_graph_mut(&self) -> std::sync::RwLockWriteGuard<'_, RuntimeGraph> {
        self.inner.graph.write().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_internal_variables(&self) -> std::sync::RwLockReadGuard<'_, Blackboard> {
        self.inner.internal_variables.read().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_internal_variables_mut(&self) -> std::sync::RwLockWriteGuard<'_, Blackboard> {
        self.inner.internal_variables.write().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_wgpu(&self) -> std::sync::RwLockReadGuard<'_, WgpuContext> {
        self.inner.wgpu.read().unwrap()
    }
    /// !!! Very important to always access the Mutexes in the order they are declared in this struct (alphabetical order). Otherwise we might deadlock
    pub fn lock_wgpu_mut(&self) -> std::sync::RwLockWriteGuard<'_, WgpuContext> {
        self.inner.wgpu.write().unwrap()
    }
}

#[derive(Debug)]
struct Inner {
    // TODO some of them could be RwLock if they are rarely modified? E.g. the graph
    blackboard: RwLock<Blackboard>,
    graph: RwLock<RuntimeGraph>,
    internal_variables: RwLock<Blackboard>,
    wgpu: RwLock<WgpuContext>,
}
