//! `cargo bench -p tests`: every test timed, `tests::run_benchmark`.

fn main() -> std::process::ExitCode {
    tests::run_benchmark()
}
