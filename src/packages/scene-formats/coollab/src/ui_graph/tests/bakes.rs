use super::*;
use compiler::BakeDecisions;

/// Costs many instructions per pixel, as a noise of many octaves does.
const HEAVY: &str = r#"/*
{ "DESCRIPTION": "heavy", "CATEGORIES": [], "INPUTS": [] }
*/
void main() {
    float sum = 0.0;
    for (int i = 0; i < 200; i++) { sum += sin(isf_FragNormCoord.x * float(i)); }
    gl_FragColor = vec4(vec3(sum), 1.0);
}
"#;

/// Reads its image at many taps around each pixel, as far as its uniform `radius` says, as the
/// shipped Bilateral Filter does.
const BLUR: &str = r#"/*
{
  "DESCRIPTION": "blur",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "radius", "TYPE": "float", "DEFAULT": 4.0, "MIN": 1.0, "MAX": 30.0 }
  ]
}
*/
void main() {
    int range = int(floor(radius + 0.5));
    vec4 sum = vec4(0.0);
    for (int x = -range; x <= range; x++) {
        for (int y = -range; y <= range; y++) {
            sum += IMG_NORM_PIXEL(inputImage, isf_FragNormCoord + vec2(x, y) / RENDERSIZE);
        }
    }
    gl_FragColor = sum / float((2 * range + 1) * (2 * range + 1));
}
"#;

const HEAVY_ID: SceneId = SceneId::from_raw(1);
const BLUR_ID: SceneId = SceneId::from_raw(2);

/// The decisions of the preview of [`BLUR`] reading [`HEAVY`].
fn decisions_of_a_blur_of_a_heavy_isf() -> BakeDecisions {
    let mut scenes = Scenes::new();
    for (id, name, fragment) in [(HEAVY_ID, "heavy.fs", HEAVY), (BLUR_ID, "blur.fs", BLUR)] {
        let isf = IsfSource::read_beside(Path::new("nowhere"), name, fragment).unwrap();
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(0),
            isf,
        ));
    }
    let previewed = Previewed {
        graph: UiGraph::new(
            GRAPH_ID,
            vec![ui_node(HEAVY_ID, "heavy"), ui_node(BLUR_ID, "blur")],
            vec![wire(0, 1, "input_image")],
        ),
        shown: UiNodeIndex(1),
    };
    let (graph, _) = build_preview(&previewed, &scenes).unwrap();
    let tasks = Tasks::new(Config {
        worker_stack_size: Some(NAGA_STACK_SIZE),
        ..Config::default()
    })
    .unwrap();
    let compiled = tasks.run_and_wait("compile", |task| async move {
        compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
    });
    tasks.shutdown();
    compiled.unwrap().bake_decisions
}

/// A heavy ISF read at many taps by an ISF reading it as a texture is read baked at the render
/// size, the texture's, though the reader, a scene of its own, does not know where its caller
/// draws it (report `2026-12-09-edeca033`: Bilateral Filter reading a noise ISF, 210 ms a frame
/// composed, 5 ms baked).
#[test]
fn a_heavy_isf_read_at_many_taps_by_an_isf_is_baked() {
    let decisions = decisions_of_a_blur_of_a_heavy_isf();
    assert!(!decisions.all().is_empty());
    assert!(
        (decisions.all().iter()).all(|bake| bake.decision.baked()),
        "{decisions:?}"
    );
}
