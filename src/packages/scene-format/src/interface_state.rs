use slots::Interface;
use std::sync::Arc;
use utils::{Error, Result, internal_error};

/// Where an interface - a scene's, or the pins of a UiNode - stands: owned, or borrowed
/// ([`Self::as_ref`]).
#[derive(Clone, Copy, Debug)]
pub enum InterfaceState<Ready = Arc<Interface>, Failure = Error> {
    /// Not known yet: it, or what it is derived from, is still being worked out on a task (an
    /// ISF's parsed, a particle rule reflected), and lands later. Read as "nothing known yet",
    /// never as "no slots"; a state, not an error (`319-Rule Reflection on a Task.md`).
    Pending,
    Ready(Ready),
    /// Why it has none: its source does not load.
    Failed(Failure),
}

impl<Ready, Failure> InterfaceState<Ready, Failure> {
    pub fn ready(&self) -> Option<&Ready> {
        match self {
            InterfaceState::Ready(interface) => Some(interface),
            InterfaceState::Pending | InterfaceState::Failed(_) => None,
        }
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, InterfaceState::Pending)
    }

    pub fn failure(&self) -> Option<&Failure> {
        match self {
            InterfaceState::Failed(error) => Some(error),
            InterfaceState::Pending | InterfaceState::Ready(_) => None,
        }
    }

    pub fn as_ref(&self) -> InterfaceState<&Ready, &Failure> {
        match self {
            InterfaceState::Pending => InterfaceState::Pending,
            InterfaceState::Ready(interface) => InterfaceState::Ready(interface),
            InterfaceState::Failed(error) => InterfaceState::Failed(error),
        }
    }
}

impl InterfaceState {
    /// The interface, for what builds or compiles with it: why it failed, and an internal error
    /// while pending - nothing builds before it lands.
    pub fn ready_or_error(&self) -> Result<&Arc<Interface>> {
        match self {
            InterfaceState::Ready(interface) => Ok(interface),
            InterfaceState::Failed(error) => Err(error.clone()),
            InterfaceState::Pending => Err(internal_error!(
                "an interface still being worked out is built with"
            )),
        }
    }
}

impl InterfaceState<&Arc<Interface>, &Error> {
    pub fn cloned(self) -> InterfaceState {
        match self {
            InterfaceState::Pending => InterfaceState::Pending,
            InterfaceState::Ready(interface) => InterfaceState::Ready(interface.clone()),
            InterfaceState::Failed(error) => InterfaceState::Failed(error.clone()),
        }
    }
}

impl From<Result<Arc<Interface>>> for InterfaceState {
    fn from(interface: Result<Arc<Interface>>) -> Self {
        match interface {
            Ok(interface) => InterfaceState::Ready(interface),
            Err(error) => InterfaceState::Failed(error),
        }
    }
}
