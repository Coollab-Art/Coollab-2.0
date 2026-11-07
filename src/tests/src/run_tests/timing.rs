use std::time::Duration;

/// What one source of a test cost, in benchmark mode only. Split along the
/// source/variant boundary because that is where the costs actually live:
/// compiling happens once per source, everything after it happens per variant.
pub(super) struct TestTiming {
    /// `TestDef::label` - the name plus kind and group (and the source, for a test
    /// with several), since a bare test name is not unique and these rows are
    /// there to be compared against each other.
    pub(super) label: String,
    /// Building the source's node + `expand` + `codegen`. Paid once per source,
    /// and for the model kind it is where the mesh and its textures are read off
    /// disk - so a multi-source model test legitimately pays it N times.
    pub(super) compile: Duration,
    pub(super) variants: Vec<VariantTiming>,
}

/// What one test variant cost. Its own row in the report, since variants of the same test
/// can differ wildly - a variable override can swap in a bigger image, more
/// iterations, or a heavier code path.
pub(super) struct VariantTiming {
    /// `TestDef::display_name` with no frame: the test's label when it declares a
    /// single variant, `<kind>/<group>/<test>-<variant>` when it declares several.
    /// Same spelling as the variant's reference images, minus the frame.
    pub(super) label: String,
    /// Blackboard + `Runtime::instantiate`.
    pub(super) instantiate: Duration,
    /// One entry per frame this variant rendered.
    pub(super) frame_renders: Vec<Duration>,
}

impl VariantTiming {
    fn render_total(&self) -> Duration {
        self.frame_renders.iter().sum()
    }

    /// What one frame of this variant costs - the number that says how expensive it is,
    /// as opposed to how many frames it happens to declare. `ZERO` when it rendered
    /// nothing (it failed before getting there).
    fn render_per_frame(&self) -> Duration {
        self.render_total()
            .checked_div(self.frame_renders.len() as u32)
            .unwrap_or(Duration::ZERO)
    }
}

pub(super) fn print_benchmark_results(timings: &[TestTiming]) {
    println!("Benchmark results (slowest first):");

    let mut by_compile_time: Vec<&TestTiming> = timings.iter().collect();
    by_compile_time.sort_by_key(|timing| std::cmp::Reverse(timing.compile));
    println!("  Compile (once per source):");
    for timing in &by_compile_time {
        println!(
            "  {:>10.2}ms  {}",
            timing.compile.as_secs_f64() * 1000.0,
            timing.label,
        );
    }

    let mut variant_timings: Vec<&VariantTiming> =
        timings.iter().flat_map(|timing| &timing.variants).collect();
    variant_timings.sort_by_key(|variant| std::cmp::Reverse(variant.render_per_frame()));
    println!("  Render per variant (average per frame):");
    for variant in &variant_timings {
        // The breakdown only earns its place when there is more than one frame to
        // break down.
        let across_frames = if variant.frame_renders.len() > 1 {
            format!(
                ", {} frames, {:.2}ms total",
                variant.frame_renders.len(),
                variant.render_total().as_secs_f64() * 1000.0,
            )
        } else {
            String::new()
        };
        println!(
            "  {:>10.2}ms  {}  (instantiate {:.2}ms{across_frames})",
            variant.render_per_frame().as_secs_f64() * 1000.0,
            variant.label,
            variant.instantiate.as_secs_f64() * 1000.0,
        );
    }

    let all_variants = || timings.iter().flat_map(|timing| &timing.variants);
    let compile_total: Duration = timings.iter().map(|timing| timing.compile).sum();
    let instantiate_total: Duration = all_variants().map(|variant| variant.instantiate).sum();
    let render_total: Duration = all_variants().map(VariantTiming::render_total).sum();
    println!(
        "  Total compile time:     {:.2}s",
        compile_total.as_secs_f64()
    );
    println!(
        "  Total instantiate time: {:.2}s",
        instantiate_total.as_secs_f64()
    );
    println!(
        "  Total render time:      {:.2}s",
        render_total.as_secs_f64()
    );
}
