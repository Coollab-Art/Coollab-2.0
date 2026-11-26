# Clamped

*2026 November 26*

The standard `clamp` (`f32`, `f64`, `Ord`) panics when its bounds cross or a float bound is `NaN`, and the editor ends on any panic. A code review found the number widget clamping its drag between bounds a caller could cross. `utils::Clamped::clamped` replaced every call, and clippy's `disallowed-methods` refuses the standard one in the three `clippy.toml`, with egui's `Rangef`, `Vec2`, `Pos2` and `Rect` clamps, which call it inside egui where the lint can't see. `egui-noodle`, which depends on no workspace crate, keeps it with an `#[expect]` where its bounds are in order by construction, and clamps its zoom to the style's range, which a caller sets, with `max` then `min`.

## Alternatives considered

**Crossed bounds answered silently, vs. a warning or an assertion.** The user asked whether crossed bounds should raise an internal warning. A shared package reports only through a `Result` or a returned warning (it never logs `warn!`), so a warning means a `Result` on every call, noise for the many constant bounds that cannot cross. Crossed bounds are also often correct: `width.clamped(min_width, available_space)` in a window narrower than the minimum. Where they would mean a bug, the check belongs earlier, at the caller that knows (a soft range's ends are refused when read, `SoftRange::verified`). A `debug_assert!` inside `clamped` was rejected for the same reason: it would fail tests on correct code like the narrow window.

**One rule for crossed bounds, the minimum winning, vs. a policy parameter.** The user asked whether `clamped` should take a policy, since the minimum winning suits a width but may not suit everything. Most calls have constant bounds, which would each name a policy that changes nothing. The minimum winning is CSS's rule (`min-width` beats `max-width`): a minimum is what the caller needs, a maximum what it can spare. A caller needing another answer writes it where it is, with a comment. The first version answered the minimum below it and the maximum above it, so crossed bounds gave either depending on the value; it now gives the minimum whatever the value.
