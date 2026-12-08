//! The scenarios the benchmark calibrates the compiler's cost model by (`guidelines/profiling.md`):
//! checked tests, timed by `cargo bench -p tests -- --group _extras_bake_cost`.

use crate::coollab_tests;

coollab_tests!(heavy_function_at_taps {
    test_cheap_at_1_procedural,
    test_cheap_at_9_procedural,
    test_cheap_at_25_procedural,
    test_heavy_at_1_procedural,
    test_heavy_at_9_procedural,
    test_heavy_at_25_procedural,
    test_arithmetic_at_1_procedural,
    test_arithmetic_at_9_procedural,
    test_arithmetic_at_25_procedural,
    test_cheap_at_1_baked,
    test_cheap_at_9_baked,
    test_cheap_at_25_baked,
    test_heavy_at_1_baked,
    test_heavy_at_9_baked,
    test_heavy_at_25_baked,
    test_heavy_at_81_baked
}(check));
