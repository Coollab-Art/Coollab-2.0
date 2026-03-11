# ISF Non-Regression Tests

Renders ISF shaders and compares output images against reference images to catch visual regressions.

See [Design Decisions](../../docs/Dev/Design%20Decisions/2026-03-11%201-ISF%20Non-Regression%20Test%20Infrastructure.md) for rationale behind the architecture choices.

## Quick Start

```bash
# Run all tests
cargo run -p tests

# Update all reference images (after intentional visual changes)
cargo run -p tests -- --update-references

# Create references only for new tests that don't have one yet
cargo run -p tests -- --create-missing-references

# Run a specific test file (you can specify several files by using the --file flag several times)
cargo run -p tests -- --file "Soft Gradient"

# Run all tests in a folder (you can specify several folders by using the --folder flag several times)
cargo run -p tests -- --folder generative

# Benchmark render times
cargo run -p tests -- --benchmark

# Verbose output (prints each passing test)
cargo run -p tests -- --verbose
```

## Directory Structure

```
src-apps/tests/
  res/              ISF test files (.fs), organized in subfolders
    isf/            Main ISF shaders
      generative/
      ...
    failing/        Known-failing tests (skipped by default)
  reference/        Reference PNG images (flat folder)
  tmp/              Actual vs reference images for failed tests (auto-cleaned)
```

## Adding a Test

1. Place your `.fs` file in `res/isf/` (or a subfolder).
2. Run `cargo run -p tests -- --create-missing-references` to generate its reference image.
3. Commit the `.fs` file and the new reference PNG(s).

### Custom Test Configuration

To test a shader at specific resolutions, frames, or variable values, create a JSON file next to the `.fs` file with the same stem name:

```
res/isf/generative/MyShader.fs
res/isf/generative/MyShader.json
```

The JSON file contains an array of test cases:

```json
[
    {
        "width": 256,
        "height": 192,
        "frames": [0, 10, 50],
        "variables": {
            "speed": 2.5,
            "color": [1.0, 0.0, 0.0, 1.0],
            "enabled": true
        }
    },
    {
        "frames": [0]
    }
]
```

All fields are optional:
- `width`/`height`: render resolution (default: 128x96)
- `frames`: which frames to capture and compare (default: `[0]`)
- `variables`: override ISF input values by name

Each test case produces separate reference images named `{stem}_test_{index}_frame_{frame}.png`.

## The `failing/` Folder

Place tests that **do not pass yet** in `res/failing/`.

Failing tests are **skipped by default**. They are only included when explicitly targeted:

```bash
# Run only the failing tests
cargo run -p tests -- --folder failing

# Run a specific failing test
cargo run -p tests -- --file SpaceIsThePlace
```

Periodically run `--folder failing` to check if any previously-failing tests now pass (e.g. after implementing a missing feature), and move them out of `failing/` when they do.

## Reference Image Naming

Reference images use the convention: `{isf_stem}_test_{case_index}_frame_{frame}.png`

All references live in a flat `reference/` folder. The test runner detects stale references (images that no longer match any test case) and reports them as errors.

## Benchmark Mode

`--benchmark` measures the time spent in `runtime.render()` for each test frame and prints results sorted slowest-first. Note: for shaders that import images, the first render includes image loading time from disk which biases the results and needs to be fixed in the future (see `2026-03-11 1-ISF Non-Regression Test Infrastructure.md` for details).
