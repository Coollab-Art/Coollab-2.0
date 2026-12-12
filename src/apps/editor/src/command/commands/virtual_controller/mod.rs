//! The virtual controller: its window opened and closed, its sliders moved and its buttons
//! pressed, as a MIDI controller's would be.

pub(in crate::command) mod close;
pub(in crate::command) mod move_slider;
pub(in crate::command) mod open;
pub(in crate::command) mod press_button;

pub use close::Close;
pub use move_slider::MoveSlider;
pub use open::Open;
pub use press_button::PressButton;
