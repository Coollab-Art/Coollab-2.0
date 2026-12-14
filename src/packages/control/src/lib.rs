//! External control: the devices a user moves (MIDI controllers, the virtual
//! controller), that listen (the audio input, whose samples a driver gives
//! the audio role) or that play (the output an audio file is heard on, whose
//! played position a driver's clock follows), the events they send, and what a
//! mapping makes of an event - a value for its target, or nothing. It knows no
//! value store and no document:
//! the host applies what [`Router::route`] returns, as an edit of the document
//! in the editor (`355-Controller Mappings.md`).
// TODO(Web) not built for a browser: only a Player there would need it, and midir has a Web MIDI
// backend, so porting it is mostly gating the native ones. Audio capture there goes through
// `getUserMedia`: cpal's WebAudio host is output only.

mod control;
mod devices;
mod evaluation;
mod mapping;
mod reading;
mod routing;

pub use control::*;
pub use devices::*;
pub use evaluation::*;
pub use mapping::*;
pub use reading::*;
pub use routing::*;
pub use wmidi::U7;

/// Counts the unit tests' allocations, per thread too: what says the audio
/// callbacks, the input's and the output's, allocate nothing.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: benchmark::CountingAllocator = benchmark::CountingAllocator::new();
