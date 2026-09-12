//! `cargo xtask preview` - renders one ISF effect to a picture or an animation.
//! Which of the two is decided by the effect rather than by a flag, so pointing
//! it at any `.fs` needs no per-effect setup. See `169-Effect Previews.md`.

use clap::Parser;
use compiler::EffectRole;
use compiler::isf::{DrivenInput, ProgressDrive};
use effect_preview::{DEFAULT_FPS, PreviewKind, animates, render_preview, save};
use runtime::Runtime;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use utils::{ImageSize, Result};

#[derive(Parser)]
#[command(about = "Render an ISF effect to a .png or an animated .gif")]
struct Cli {
    /// The `.fs` file to render.
    #[arg(long)]
    shader: PathBuf,

    /// Feed an image input pin, as `pinName=path`. Repeat per pin. A transition
    /// wants `startImage` and `endImage`; a post-process wants `inputImage`.
    #[arg(long = "image", value_name = "PIN=PATH")]
    images: Vec<String>,

    /// Override a value input, as `Name=number`. The name is the input's LABEL
    /// when it has one, else its NAME.
    #[arg(long = "variable", value_name = "NAME=VALUE")]
    variables: Vec<String>,

    /// Render resolution, as `WIDTHxHEIGHT`.
    #[arg(long, default_value = "512x512")]
    size: String,

    /// Where to write it. The extension has to match what the effect produces.
    #[arg(long)]
    out: PathBuf,

    /// First frame to keep. Feedback effects and simulations are blank early, so
    /// their preview usually wants to start later.
    #[arg(long, default_value_t = 0)]
    frame: u32,

    /// How many frames an animation gets.
    #[arg(long, default_value_t = 48)]
    frames: u32,

    /// Sweep a transition out and back, so the animation loops seamlessly.
    #[arg(long)]
    ping_pong: bool,

    /// How long a ping-pong sweep rests on each end picture before reversing, or
    /// a fading loop rests on its first frame. Zero runs straight through.
    /// Defaults differ by kind - see `TRANSITION_HOLD_SECONDS`.
    #[arg(long)]
    hold_seconds: Option<f32>,

    /// Cross-fade this many seconds of the tail back into the first frame, so an
    /// effect that never returns to its starting state still loops. Zero off.
    #[arg(long, default_value_t = 0.0)]
    fade_seconds: f32,

    /// Drive a float input from the clock instead of holding it at one value, as
    /// `pinName=expression`, where `{t}` is the clock in seconds. The pin's
    /// declared NAME, not its LABEL. Repeat per input.
    #[arg(long = "drive", value_name = "PIN=EXPR")]
    driven: Vec<String>,

    /// Frames per second - of the clock *and* of playback, so what is rendered
    /// runs at the speed it will be watched at.
    #[arg(long, default_value_t = DEFAULT_FPS)]
    fps: u32,

    /// Take one image out of an effect that would otherwise animate.
    #[arg(long)]
    still: bool,
}

/// A transition's two end frames are *pictures*, so a short beat is enough to
/// read them before the sweep runs back.
const TRANSITION_HOLD_SECONDS: f32 = 0.6;

/// A time-based effect fading back to its own first frame needs longer: there is
/// no new picture to look at, so the pause is the only thing telling the eye that
/// this is a loop point rather than a stutter.
const LOOPING_HOLD_SECONDS: f32 = 1.4;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let size = parse_size(&cli.size)?;
    let images = parse_pairs(&cli.images, "--image")?;
    let variables = parse_float_pairs(&cli.variables)?;
    let driven: Vec<DrivenInput> = parse_pairs(&cli.driven, "--drive")?
        .into_iter()
        .map(|(pin, expression)| DrivenInput { pin, expression })
        .collect();

    // The clock sweeps `progress` across exactly the frames we are going to
    // keep, so the first lands on 0 and the last on 1.
    let duration_seconds = (cli.frames.max(2) - 1) as f32 / cli.fps.max(1) as f32;
    let (graph, role) = compiler::isf::graph_from_file(
        &cli.shader,
        |pin_name| image_for(&images, pin_name, &cli.shader),
        ProgressDrive::Clock {
            seconds_per_step: 1.0 / cli.fps.max(1) as f32,
            duration_seconds,
            ping_pong: cli.ping_pong,
        },
        &driven,
    )?;

    let desc = compiler::ir::codegen(&compiler::expand(Box::new(graph))?)?;

    // Asked of the desc *before* any progress wiring would confuse it - which is
    // why the role is carried out of graph building rather than re-derived here.
    let kind = if cli.still || !animates(&desc, role) {
        PreviewKind::Still { frame: cli.frame }
    } else if cli.ping_pong {
        PreviewKind::PingPong {
            frames: cli.frames,
            // In frames because that is what the sequence is made of, but asked
            // for in seconds, so the dwell keeps its length if `--fps` changes.
            hold_frames: in_frames(cli.hold_seconds.unwrap_or(TRANSITION_HOLD_SECONDS), cli.fps),
        }
    } else if cli.fade_seconds > 0.0 {
        PreviewKind::Looping {
            frames: cli.frames,
            start_frame: cli.frame,
            fade_frames: in_frames(cli.fade_seconds, cli.fps),
            hold_frames: in_frames(cli.hold_seconds.unwrap_or(LOOPING_HOLD_SECONDS), cli.fps),
        }
    } else {
        PreviewKind::Animated {
            frames: cli.frames,
            start_frame: cli.frame,
        }
    };
    report(&cli.shader, role, &kind);

    let mut runtime = Runtime::new_headless();
    let preview = render_preview(&mut runtime, &desc, kind, size, cli.fps, &variables)?;
    save(&preview, &cli.out, cli.fps)?;
    println!("wrote {}", cli.out.display());
    Ok(())
}

fn report(shader: &Path, role: EffectRole, kind: &PreviewKind) {
    let what = match kind {
        PreviewKind::Still { frame } => format!("one image, at frame {frame}"),
        PreviewKind::Animated { frames, .. } => format!("{frames} frames"),
        PreviewKind::PingPong {
            frames,
            hold_frames,
        } => {
            format!("{frames} frames, holding {hold_frames} at each end")
        }
        PreviewKind::Looping {
            frames,
            fade_frames,
            hold_frames,
            ..
        } => format!("{frames} frames, fading {fade_frames} back then holding {hold_frames}"),
    };
    println!("{}: {role:?} -> {what}", effect_name(shader));
}

/// What to call the effect in the output. A test-suite effect in a folder is
/// always `shader.fs`, so the folder is the name a reader recognises.
fn effect_name(shader: &Path) -> String {
    let stem = shader.file_stem().unwrap_or_default().to_string_lossy();
    if stem != "shader" {
        return stem.into_owned();
    }
    shader
        .parent()
        .and_then(|folder| folder.file_name())
        .map(|folder| folder.to_string_lossy().into_owned())
        .unwrap_or_else(|| stem.into_owned())
}

/// Which picture feeds a given image pin. Unfed pins fall back to the shader's
/// own folder being searched for `<pin>.png`, so a quick look needs no flags.
fn image_for(images: &HashMap<String, String>, pin_name: &str, shader: &Path) -> PathBuf {
    match images.get(pin_name) {
        Some(path) => PathBuf::from(path),
        None => shader
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!("{pin_name}.png")),
    }
}

fn parse_pairs(pairs: &[String], flag: &str) -> Result<HashMap<String, String>> {
    pairs
        .iter()
        .map(|pair| {
            pair.split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .ok_or_else(|| format!("{flag} wants `name=value`, got '{pair}'").into())
        })
        .collect()
}

/// `--variable Name=1.5`. Floats only, which covers every knob these effects
/// expose; a non-numeric value says so rather than being silently dropped.
// TODO(Preview) widen past floats when something needs it - a bool toggle, a
// `long` dropdown or a color are all legal ISF inputs and all error here.
fn parse_float_pairs(pairs: &[String]) -> Result<HashMap<String, f64>> {
    parse_pairs(pairs, "--variable")?
        .into_iter()
        .map(|(name, value)| {
            value
                .parse::<f64>()
                .map(|number| (name.clone(), number))
                .map_err(|_| format!("--variable {name} wants a number, got '{value}'").into())
        })
        .collect()
}

/// Durations are asked for in seconds so they keep their length if `--fps`
/// changes, but applied in frames, which is what a sequence is made of.
fn in_frames(seconds: f32, fps: u32) -> u32 {
    (seconds * fps as f32).round().max(0.0) as u32
}

fn parse_size(size: &str) -> Result<ImageSize> {
    let (width, height) = size
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("--size wants `WIDTHxHEIGHT`, got '{size}'"))?;
    let parse = |side: &str, which: &str| {
        side.trim()
            .parse::<u32>()
            .map_err(|_| format!("--size's {which} is not a number: '{side}'"))
    };
    ImageSize::new(parse(width, "width")?, parse(height, "height")?)
}
