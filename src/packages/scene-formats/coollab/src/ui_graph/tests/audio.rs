use super::*;
use crate::built_in::AUDIO_WINDOW;
use crate::{AudioBands, BandId, DrawnBy, NewBand};
use compiler::gpu_helpers::DRAWN_FUNCTION_INPUT;
use slots::{InheritedRole, Role};
use std::time::Duration;

const SPECTRUM_ID: SceneId = SceneId::from_raw(40);
const WAVEFORM_ID: SceneId = SceneId::from_raw(41);
const PLOT_ID: SceneId = SceneId::from_raw(42);

/// Shown, Audio Levels compiles, hearing the audio its graph inherits over the window its spectrum
/// reads.
#[test]
fn audio_levels_compiles_hearing_the_audio_inherited() {
    let previewed = Previewed {
        graph: UiGraph::of_kinds(
            GRAPH_ID,
            vec![StoredKind::audio_levels(AudioBands::default())],
        ),
        shown: UiNodeIndex(0),
    };
    let executable = compile_against(&previewed, &scenes()).unwrap();
    assert_eq!(audio_history(&executable), Some(AUDIO_WINDOW));
}

/// Its bands edited - one added and moved first, one renamed, one removed - it still compiles.
#[test]
fn audio_levels_compiles_once_its_bands_are_edited() {
    let added = BandId::from_raw(u64::MAX);
    let kick = NewBand {
        name: Some("Kick".to_owned()),
        ..NewBand::default()
    };
    let bands = (AudioBands::default().with_band_added(added, kick))
        .and_then(|bands| bands.with_band_moved(added, 0))
        .and_then(|bands| bands.with_band_renamed(BandId::from_raw(1), "Low"))
        .and_then(|bands| bands.with_band_removed(BandId::from_raw(3)))
        .unwrap();
    let previewed = Previewed {
        graph: UiGraph::of_kinds(GRAPH_ID, vec![StoredKind::audio_levels(bands)]),
        shown: UiNodeIndex(0),
    };
    compile(&previewed).unwrap();
}

/// Plotted, the Spectrum and the Waveform compile: each a function of a number Plot draws.
#[test]
fn the_spectrum_and_the_waveform_compile_plotted() {
    for (shown, label) in [(SPECTRUM_ID, "spectrum"), (WAVEFORM_ID, "waveform")] {
        let previewed = Previewed {
            graph: UiGraph::new(
                GRAPH_ID,
                vec![ui_node(shown, label), ui_node(PLOT_ID, "plot")],
                vec![connection(0, label, 1, DRAWN_FUNCTION_INPUT)],
            ),
            shown: UiNodeIndex(1),
        };
        let executable = compile_against(&previewed, &audio_scenes()).unwrap();
        assert_eq!(audio_history(&executable), Some(AUDIO_WINDOW), "{label}");
    }
}

/// The scenes of the tests, and the Spectrum, the Waveform and Plot.
fn audio_scenes() -> Scenes {
    let mut scenes = scenes();
    for (id, built_in) in [
        (SPECTRUM_ID, "audio.spectrum"),
        (WAVEFORM_ID, "audio.waveform"),
    ] {
        let source = BuiltInSource {
            id: built_in.to_owned(),
        };
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            built_in,
            SceneHashes::of_whole_source(0),
            source,
        ));
    }
    scenes.insert_keeping_compiles(DrawnBy::Plot.scene(PLOT_ID));
    scenes
}

/// The window the entry asks its driver for of the audio role, if it hears it.
fn audio_history(executable: &Executable) -> Option<Duration> {
    (executable.entry_function().code.parameters.values()).find_map(|parameter| {
        match parameter.role {
            Some(Role::Inherited(InheritedRole::Audio { history })) => Some(history),
            _ => None,
        }
    })
}
