// Depth-only pass: writes no color, only the fixed-function depth test fills the
// depth attachment. The pipeline still requires a fragment stage, so this is an
// empty entry point with no outputs (matching the pipeline's empty color targets).
@fragment
fn main() {}
