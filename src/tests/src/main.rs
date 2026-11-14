//! `cargo run -p tests`: the snapshot suite, `tests::run_snapshot_suite`.

fn main() -> std::process::ExitCode {
    tests::run_snapshot_suite()
}
