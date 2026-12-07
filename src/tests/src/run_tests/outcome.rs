use crate::{describe_error, is_beyond_the_gpu};
use utils::{Error, ImageSize};

/// What a test that ended with `error` comes to: skipped when this machine's GPU cannot run
/// it, failed otherwise.
pub(super) fn outcome_of_error(error: &Error) -> TestOutcome {
    if is_beyond_the_gpu(error) {
        TestOutcome::Skipped(error.to_string())
    } else {
        TestOutcome::Failed(describe_error(error))
    }
}

pub(super) struct TestResult {
    pub(super) display_name: String,
    pub(super) outcome: TestOutcome,
}

pub(super) enum TestOutcome {
    /// Its comparison, or its check, ran and passed. `ssim` is the score an image comparison
    /// reached; `None` where nothing was compared by SSIM: a text or CSV
    /// snapshot, a checked test.
    Passed {
        ssim: Option<f64>,
    },
    /// Either an SSIM mismatch or any other failure (render/IO/compile error message).
    Failed(String),
    MissingReference,
    /// Not run to its end, its GPU lacking a feature it needs, which this says.
    Skipped(String),
    /// Not compared, because `--refs-override` names a set that holds no image for
    /// this frame. Not a failure: the set is allowed to be partial, and shrinking it
    /// is how a test graduates once we match its reference exactly.
    NotInReferenceSet,
    ReferenceCreated,
    /// Written to `tmp/` for eyeballing (preview mode); not compared.
    Preview(PreviewOutcome),
}

/// What one preview produced. An image's line can only report its size - the
/// picture is in `tmp/` - while a text one can carry the snapshot itself, which
/// is the whole thing the dev asked to see.
pub(super) enum PreviewOutcome {
    Image {
        rendered_size: ImageSize,
    },
    /// The snapshot, when it is short enough to read inline; `None` when it is
    /// long and only `tmp/` has it.
    Text(Option<String>),
}

#[derive(Default)]
pub struct TestsSummary {
    pub passed: u32,
    pub failed: u32,
    pub missing_references: u32,
    /// Frames the `--refs-override` set holds no image for. Reported so the run says
    /// how much of the set it actually covered - the number a graduating test moves.
    pub not_in_reference_set: u32,
    pub references_created: u32,
    /// Frames the GPU could not run (`TestOutcome::Skipped`).
    pub skipped: u32,
}

impl TestsSummary {
    pub(super) fn record(&mut self, result: &TestResult) {
        match &result.outcome {
            TestOutcome::Passed { .. } => self.passed += 1,
            TestOutcome::Failed(_) => self.failed += 1,
            TestOutcome::MissingReference => self.missing_references += 1,
            TestOutcome::NotInReferenceSet => self.not_in_reference_set += 1,
            TestOutcome::ReferenceCreated => self.references_created += 1,
            TestOutcome::Skipped(_) => self.skipped += 1,
            TestOutcome::Preview { .. } => {}
        }
    }
}
