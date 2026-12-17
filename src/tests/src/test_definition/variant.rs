use crate::test_inputs::read_image_size;
use runtime::{Clock, Counter};
use serde::Deserialize;
use slots::InheritedRole;
use slots::prelude::TimePointValue;
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{ImageSize, ResultExt, user_error};

/// What every variant gives, compared or checked - all a checked test's
/// variant is, so its `config.json5` refuses by name a key only a compared
/// test reads (`clock.frames`, `ssim`, `counters`, `soak`).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// Goes into the reference image filename (`{test_name}-{variant_name}.png`
    /// when present; falls back to `{test_name}-variant{idx}.png` otherwise).
    #[serde(default)]
    pub name: Option<String>,
    /// What the test's driver gives its root instead of what it would, by
    /// slot id: the root's own inputs (an ISF's), and the inherited roles it
    /// reads - `render_size` (`[width, height]`, read through
    /// `render_size()`), `current_date`, even `current_time`, which then holds
    /// on every frame. See `TestArguments::resolve`.
    #[serde(default)]
    pub inputs: BTreeMap<String, serde_json::Value>,
    /// The root's own inputs set at a frame, by frame, over `inputs`: each
    /// holds from that frame on, until a later frame sets it again. How a
    /// test changes an input during a run - a switch, a toggle.
    #[serde(default)]
    pub inputs_at: BTreeMap<u32, BTreeMap<String, serde_json::Value>>,
    /// How the driver runs time.
    #[serde(default)]
    pub clock: TestClock,
}

/// A compared test's variant: what every variant gives, and the frames it
/// compares and how.
#[derive(Deserialize, Debug, Clone)]
#[serde(from = "ComparedVariantConfig")]
pub struct ComparedVariant {
    pub variant: Variant,
    /// The frames compared, each against a reference of its own, the ones
    /// before run too, unseen: frame 0 alone unless the variant gives some.
    pub frames: Vec<u32>,
    /// Minimum SSIM this variant must reach to pass. `None` falls back to
    /// `DEFAULT_SSIM`. Loosen it for a variant whose render legitimately drifts
    /// across platforms in a way SSIM over-penalizes while the visual difference is still imperceptible (e.g. gaussian blur).
    pub ssim: Option<f64>,
    /// What the runtime must count while it makes a frame, by frame: the
    /// contract of an optimization (`guidelines/testing.md`). A variant
    /// declaring any, or a soak, runs on an empty cache store, so what it
    /// measures never depends on the tests before it.
    pub counters: BTreeMap<u32, BTreeMap<Counter, u64>>,
    /// Makes the frames before each of `frames` a soak (`run_tests/soak.rs`).
    pub soak: Option<Soak>,
}

impl Default for ComparedVariant {
    fn default() -> Self {
        ComparedVariantConfig::default().into()
    }
}

/// A compared variant as its `config.json5` spells it: its frames in its
/// `clock`.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ComparedVariantConfig {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    inputs: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    inputs_at: BTreeMap<u32, BTreeMap<String, serde_json::Value>>,
    #[serde(default)]
    clock: ComparedClockConfig,
    #[serde(default)]
    ssim: Option<f64>,
    #[serde(default)]
    counters: BTreeMap<u32, BTreeMap<Counter, u64>>,
    #[serde(default)]
    soak: Option<Soak>,
}

/// A compared variant's `clock`: a [`TestClock`], and the frames it compares.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ComparedClockConfig {
    #[serde(default)]
    start_time: f64,
    #[serde(default)]
    timestep: Option<f64>,
    #[serde(default)]
    frames: Option<Vec<u32>>,
}

impl From<ComparedVariantConfig> for ComparedVariant {
    fn from(config: ComparedVariantConfig) -> Self {
        let ComparedVariantConfig {
            name,
            inputs,
            inputs_at,
            clock:
                ComparedClockConfig {
                    start_time,
                    timestep,
                    frames,
                },
            ssim,
            counters,
            soak,
        } = config;
        Self {
            variant: Variant {
                name,
                inputs,
                inputs_at,
                clock: TestClock {
                    start_time,
                    timestep,
                },
            },
            frames: frames.unwrap_or_else(|| vec![0]),
            ssim,
            counters,
            soak,
        }
    }
}

/// What changes during a soak, cycle after cycle.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Soak {
    /// A cycle's length, in frames.
    pub every: u32,
    /// The root's own inputs each cycle sets, in turn, on the frame it
    /// begins, the first cycle at the variant's own: each holds until a later
    /// cycle, or a later frame of the variant's `inputs_at`, sets it again
    /// (`inputs_at` winning on a frame both set). No render size, which
    /// `sizes` cycles.
    #[serde(default)]
    pub inputs: Vec<BTreeMap<String, serde_json::Value>>,
    /// The render sizes of an image test's cycles, in turn.
    #[serde(default)]
    pub sizes: Vec<ImageSize>,
    /// Whether each cycle restarts the simulation, its states reset.
    #[serde(default)]
    pub restart: bool,
}

/// How a test's driver runs time: from `start_time`, `timestep` a frame,
/// whatever the frame took to make, so every machine renders the same
/// frames. Not an input of the root: `current_time`, `frame_delta`,
/// `frame_index` and `frame_rate` all follow from it, consistently.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct TestClock {
    /// The time of frame 0, in seconds.
    #[serde(default)]
    pub start_time: f64,
    /// How far each frame moves time, in seconds: 1/60 s unless given.
    #[serde(default)]
    pub timestep: Option<f64>,
}

/// The timestep of a test's clock unless its variant gives one: 1/60 s,
/// rounded to the nearest nanosecond.
const DEFAULT_TIMESTEP: Duration = Duration::from_nanos(16_666_667);
const DEFAULT_FRAME_RATE_IN_HERTZ: f64 = 60.0;

impl TestClock {
    /// The clock of frame `frame`: `start_time`, plus `frame` timesteps.
    pub fn of_frame(&self, frame: u32) -> utils::Result<Clock> {
        let (timestep, frame_rate_in_hertz) = match self.timestep {
            None => (DEFAULT_TIMESTEP, DEFAULT_FRAME_RATE_IN_HERTZ),
            Some(seconds) => (
                Duration::try_from_secs_f64(seconds)
                    .ok()
                    .filter(|timestep| !timestep.is_zero())
                    .ok_or_else(|| {
                        user_error!("a clock's timestep of {seconds} s is no duration")
                            .fix("give it a positive number of seconds")
                    })?,
                1.0 / seconds,
            ),
        };
        Ok(Clock::of_fixed_step(
            TimePointValue::from_seconds_f64(self.start_time).0,
            u64::from(frame),
            timestep,
            frame_rate_in_hertz,
        ))
    }
}

impl Variant {
    /// The size its root renders at when it reads the render size: its
    /// `inputs.render_size`. 128x96 is right for almost every test, so
    /// declaring one is the exception - see `guidelines/testing.md`.
    pub fn render_size(&self) -> utils::Result<ImageSize> {
        match self
            .inputs
            .get(InheritedRole::render_size().slot_id().as_str())
        {
            Some(size) => read_image_size(size).context("reading the variant's render size"),
            None => ImageSize::new(128, 96),
        }
    }
}

/// A variant of either judgement, as its test names it: what every variant
/// gives, and the frames a compared one compares, which the names of its
/// frames are padded to.
pub trait NamedVariant {
    fn variant(&self) -> &Variant;
    /// `None` for a checked test's, whose frames its check chooses.
    fn compared_frames(&self) -> Option<&[u32]>;
}

impl NamedVariant for Variant {
    fn variant(&self) -> &Variant {
        self
    }

    fn compared_frames(&self) -> Option<&[u32]> {
        None
    }
}

impl NamedVariant for ComparedVariant {
    fn variant(&self) -> &Variant {
        &self.variant
    }

    fn compared_frames(&self) -> Option<&[u32]> {
        Some(&self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::{DeserializeOwned, Error as _, Visitor};
    use std::collections::BTreeSet;
    use strum::EnumCount;

    /// What a deserializer is asked for by `T`'s `Deserialize`: the field
    /// names of a struct, which it records instead of deserializing anything.
    struct FieldsOf<'a>(&'a mut &'static [&'static str]);

    impl<'de> serde::Deserializer<'de> for FieldsOf<'_> {
        type Error = serde::de::value::Error;

        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
            Err(Self::Error::custom("only a struct's fields are recorded"))
        }

        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _: &'static str,
            fields: &'static [&'static str],
            _: V,
        ) -> Result<V::Value, Self::Error> {
            *self.0 = fields;
            Err(Self::Error::custom("the fields are recorded"))
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
            option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier
            ignored_any
        }
    }

    /// The field names `T` is read by, as serde spells them.
    fn serde_fields<T: DeserializeOwned>() -> BTreeSet<String> {
        let mut fields: &'static [&'static str] = &[];
        let _ = T::deserialize(FieldsOf(&mut fields));
        fields.iter().map(|field| (*field).to_owned()).collect()
    }

    /// `schema.json5` is written by hand: what VS Code checks a
    /// `config.json5` against must name what the runner reads, no more.
    #[test]
    fn the_schema_names_the_fields_and_counters_a_config_is_read_by() {
        let schema: serde_json::Value =
            json5::from_str(include_str!("../../schema.json5")).unwrap();
        let properties = |pointer: &str| -> BTreeSet<String> {
            let object = schema.pointer(pointer).unwrap().as_object().unwrap();
            object.keys().cloned().collect()
        };
        assert_eq!(
            properties("/items/properties"),
            serde_fields::<ComparedVariantConfig>()
        );
        assert_eq!(
            properties("/items/properties/clock/properties"),
            serde_fields::<ComparedClockConfig>()
        );
        assert_eq!(
            properties("/items/properties/soak/properties"),
            serde_fields::<Soak>()
        );
        let counters = schema
            .pointer("/items/properties/counters/additionalProperties/propertyNames/enum")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(counters.len(), Counter::COUNT);
        for counter in counters {
            serde_json::from_value::<Counter>(counter.clone()).unwrap();
        }
    }

    #[test]
    fn a_compared_variant_reads_its_frames_from_its_clock() {
        let variant: ComparedVariant =
            json5::from_str("{ clock: { start_time: 2.5, frames: [3, 10] }, ssim: 0.9 }").unwrap();
        assert_eq!(variant.frames, [3, 10]);
        assert_eq!(variant.variant.clock.start_time, 2.5);
        // Frame 0 alone unless it names some.
        let unnamed: ComparedVariant = json5::from_str("{}").unwrap();
        assert_eq!(unnamed.frames, [0]);
    }

    #[test]
    fn a_checked_variant_refuses_what_only_a_compared_one_reads() {
        assert!(json5::from_str::<Variant>("{ name: \"big\", inputs: { speed: 2 } }").is_ok());
        for compare_only in [
            "{ clock: { frames: [10] } }",
            "{ ssim: 0.9 }",
            "{ counters: { \"5\": { OpsExecuted: 0 } } }",
            "{ soak: { every: 10 } }",
        ] {
            assert!(
                json5::from_str::<Variant>(compare_only).is_err(),
                "{compare_only}"
            );
        }
        // The same keys are a compared variant's.
        assert!(
            json5::from_str::<ComparedVariant>("{ clock: { frames: [10] }, ssim: 0.9 }").is_ok()
        );
    }
}
