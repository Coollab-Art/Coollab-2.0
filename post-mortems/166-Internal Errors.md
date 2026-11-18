# Internal Errors

*2026 August 22*

*Superseded by [204-Error Reporting.md](204-Error Reporting.md) - describes the marker-type `InternalError` recovered by downcast, replaced by a concrete `utils::Error` with a `kind`.*

*Status: implemented, then superseded.*

The guideline "never panic, even on programming errors - use `debug_assert!` + `Result`" produced this idiom at seven sites: `debug_assert!(false, "{message}"); return Err(message.into())`. The intent was right - Coollab is live generative-art software, so a panic mid-performance is catastrophic while a black frame is survivable - but the implementation inverted it. Tests and CI run in debug, where the assert fires first, so the `Err` was dead code in every run we ever make: **the graceful-degradation path, the entire reason the pattern exists, was the one path nothing ever executed.** It also could not be unit-tested, because the assert panicked before the test could observe the `Err`. A wrong-sized buffer or a half-built encoder behind one of those `Err`s would have surfaced first in a live show.

The fix moves the "this is a bug" classification out of a side effect and into the error *value*: `utils::InternalError`, built with the `internal!` macro, recovered with `utils::is_internal`. Loudness moves to the boundary - the `tests` app already turns any `Err` into a hard test failure, and an app logs or displays it and keeps rendering.

## Alternatives considered

**A marker type recovered by downcast, vs. turning `utils::Error` into a real enum.** The enum is the textbook answer and the one to expect re-proposed. `Error` is `Box<dyn std::error::Error>` and every error site in the workspace builds one with `format!(...).into()`, so an enum means touching essentially every `Err` in the codebase. It buys nothing the downcast doesn't: `Box<dyn Error>` already carries a concrete type and `downcast_ref::<InternalError>()` recovers it, so the classification is just as reliable, and the hundreds of untouched `format!(...).into()` sites keep working unchanged. The alias needs no `Send + Sync` bound for this - adding one later would be the breaking change, not the downcast.

**Classification in the value, vs. a plain `Err` with no classification at all.** The simplest thing is to delete the `debug_assert!` and keep the `Err`. Rejected: it makes a compiler bug indistinguishable from a user typing a bad value, so a bug becomes a silently wrong render that passes the snapshot suite. What the assert genuinely provided was loudness, and that has to survive somewhere - the marker moves it to the boundary rather than dropping it.

**Degrade in release, vs. `panic!`/`unreachable!` always.** Always panicking is what most codebases do for a "can't happen", and it is the loudest possible option. Rejected for the reason the original guideline existed: this software runs live performances, and a hard crash during one costs far more than a wrong frame. The `tests` app is the exception that keeps this honest - it is dev-only and explicitly allowed to panic, so a bug still fails loudly exactly where a human is watching.

**Keeping the `debug_assert!(false)` + `Err` pair.** Worth stating explicitly, since it reads as belt-and-braces: assert loudly in dev, degrade in prod. It does not work, because the two halves are mutually exclusive at runtime - in debug you get only the assert, in release only the `Err`, and debug is what every test run and CI job uses. The pair guarantees that the path you care about protecting is the path you never test.

**An expression macro, vs. a `bail!`-style early return.** `bail!` (which, notably, has zero call sites in the workspace) expands to a `return`. `internal!` expands to an `Error` value instead, because two sites need the value rather than the control flow - `write_ubo_bytes`' `mismatch` closure returns an `Error` its callers pass to `Err(...)` themselves. `return Err(internal!(...))` at the other sites costs six characters and keeps one macro for both shapes.

## Sites re-classified rather than converted

Two of the eleven `debug_assert!`s turned out not to be reporting our own bugs, and the conversion pass was the moment to notice:

**`ValueWithMetadata::set_value` returned `()`** - it asserted and then did nothing, so in release a mismatched write was **silently dropped**, leaving the variable at its old value with no trace. That is a live bug, not just an untestable path. It now returns `Result<()>`; its one caller (`midi.rs`) adds a `?`.

~~**`Executor::update_time`'s missing `global_time_speed`** is a setup error by whoever owns the blackboard, not a bug on our side, so it returns a plain `Err` naming the fix (`register_system_variables`) rather than an `internal!`. Its silent `1.0` fallback is gone, and `update_variables` propagates.~~ The time speed went with the system variables (`250-Clock Roles.md`).

The four conditional asserts were judged individually rather than blanket-converted. `codegen.rs`'s single-output check and `ndi`'s frame-size check became `internal!` errors (the NDI one was writing its condition and message twice, once in the assert and once in a following `if`). `MultiChannelBufferData::new`'s equal-channel-length check and `Blackboard::register`'s duplicate-id check stay bare `debug_assert!`s: both sit on infallible signatures whose conversion would ripple through every caller (and a trait, for `register`), and the blackboard one has a known live collision bug tracked by `TODO(Variables)` in `plug_inputs.rs` - swallowing it into an error the trait cannot return would hide the thing that needs fixing. **A bare `debug_assert!(<condition>)` guarding an invariant with no error path to take remains legitimate**; only the `debug_assert!(false)` + `Err` pair is the anti-pattern.
