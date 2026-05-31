# Benchmark Cache Reset

*2026 May 18*

The snapshot test suite runs in two modes (`src/apps/tests/src/test_runner/mod.rs`): normal mode, where one `Runtime` is reused across all tests with its caches warm, and benchmark mode, where `Runtime::reset(true)` wipes per-graph GPU caches between tests so render-time numbers compare apples-to-apples. The question that came up: should `image_library` be one of the things `clear_gpu_caches` wipes?

We kept the wipe. The doc comment on `clear_gpu_caches` in `src/packages/runtime/src/runtime.rs` now explains the reasoning.

## Alternatives considered

**Keep `image_library` cached across benchmark resets.** Tried briefly. `ImageLibrary` primarily caches CPU-decoded input images, with lazy-uploaded GPU textures held inside each `ImageData`'s `gpu_cache` field. Keeping it alive across `clear_gpu_caches` saved the disk read AND the GPU upload, giving a measured ~20% render-time improvement (Total render time dropped from ~2.50s to ~1.99s across 154 tests). Reverted because the win came from the wrong place: the surviving `gpu_cache` meant the first test to use each image paid the upload cost, while subsequent tests reading the same image did not. That makes the first test an outlier — sorting render times by speed would put it among the slowest, identical ISFs running later among the fastest. Benchmark numbers stop being comparable across tests. Cold caches per test buy back that comparability at the cost of redundant disk reads + uploads we'd rather avoid.

**Pre-warm `isf_test_image.png` specifically** (the synthetic input the test runner wires to every input pin) without caching IMPORTED images. This is the surgically correct middle ground: the test image is a test-harness artifact, not part of any real ISF surface area, so its load cost shouldn't show up in per-test numbers; IMPORTED images are part of the real ISF being benchmarked and SHOULD be measured fresh. Deferred — adds complexity, and the better answer is to surface preload time separately from render time so we can see it as its own number (captured as future work in `Obsidian-Vault/Coollab/Benchmarking.md`). That eliminates the "should this cost be measured?" question entirely by measuring it on its own line.

User on the deciding tradeoff: *"the first test we benchmark will be the one doing all the loading and so will appear slower than the others. Actually maybe we revert and keep clearing everything so that benchmarks are honest"*. Honesty + comparability won over the 20% number.
