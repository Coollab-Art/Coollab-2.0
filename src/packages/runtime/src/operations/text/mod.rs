//! Operations producing text. `OpFloatToText` is filed here rather than with the
//! value operations it reads: a value-to-text conversion exists only to feed a
//! template, and it carries that type's *text* formatting options, so it belongs
//! beside the text it produces (see `131-IrNode and Operation Folders.md` for the
//! file-by-what-it-operates-on rule this bends, and `159-Text Snapshot Tests.md`
//! for why).

mod op_float_to_text;
mod op_text_template;
mod template;

pub use op_float_to_text::*;
pub use op_text_template::*;
pub use template::*;
