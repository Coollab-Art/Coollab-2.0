//! Graph tests for the text nodes. A graph whose output pin is a String is
//! snapshotted as a `.txt` and compared exactly - see `guidelines/testing.md`.
//!
//! `float_to_text_*` and `text_template` each exercise one node alone - the two
//! `float_to_text_*` being one `FloatTextFormat` each; `formatted_message` is the
//! real-life arrangement they combine into.

use crate::graph_tests;

graph_tests!(
    float_to_text_decimals,
    float_to_text_shortest,
    formatted_message,
    text_template,
);
