use super::VideoEnding;
use utils::Clamped;

/// Where a time falls in a video, its ending applied (`video_time`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum VideoTime {
    /// Seconds from the video's start.
    At(f64),
    /// Outside its duration, where it shows nothing.
    Outside,
}

/// Where `time_in_seconds` falls in a video lasting `duration_in_seconds`,
/// unknown when its file does not say. Without a duration, the video holds
/// its last frame past its end whatever its ending: nothing says where to
/// wrap.
pub(super) fn video_time(
    time_in_seconds: f64,
    duration_in_seconds: Option<f64>,
    ending: VideoEnding,
) -> VideoTime {
    let Some(duration) = duration_in_seconds.filter(|duration| *duration > 0.) else {
        return match ending {
            VideoEnding::Transparent if time_in_seconds < 0. => VideoTime::Outside,
            VideoEnding::Loop | VideoEnding::Hold | VideoEnding::Transparent => {
                VideoTime::At(time_in_seconds.max(0.))
            }
        };
    };
    match ending {
        VideoEnding::Loop => VideoTime::At(time_in_seconds.rem_euclid(duration)),
        VideoEnding::Hold => VideoTime::At(time_in_seconds.clamped(0., duration)),
        VideoEnding::Transparent if (0. ..duration).contains(&time_in_seconds) => {
            VideoTime::At(time_in_seconds)
        }
        VideoEnding::Transparent => VideoTime::Outside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEN_SECONDS: Option<f64> = Some(10.);

    #[test]
    fn a_looping_video_wraps_both_ways() {
        assert_eq!(
            video_time(12.5, TEN_SECONDS, VideoEnding::Loop),
            VideoTime::At(2.5)
        );
        assert_eq!(
            video_time(-2.5, TEN_SECONDS, VideoEnding::Loop),
            VideoTime::At(7.5)
        );
        assert_eq!(
            video_time(10., TEN_SECONDS, VideoEnding::Loop),
            VideoTime::At(0.)
        );
    }

    #[test]
    fn a_held_video_shows_its_first_frame_before_and_its_last_after() {
        assert_eq!(
            video_time(-3., TEN_SECONDS, VideoEnding::Hold),
            VideoTime::At(0.)
        );
        assert_eq!(
            video_time(25., TEN_SECONDS, VideoEnding::Hold),
            VideoTime::At(10.)
        );
    }

    #[test]
    fn a_transparent_video_shows_nothing_outside_its_duration() {
        for time in [-0.1, 10., 25.] {
            assert_eq!(
                video_time(time, TEN_SECONDS, VideoEnding::Transparent),
                VideoTime::Outside,
                "{time}"
            );
        }
        assert_eq!(
            video_time(0., TEN_SECONDS, VideoEnding::Transparent),
            VideoTime::At(0.)
        );
    }

    #[test]
    fn without_a_duration_a_video_starts_at_zero_and_never_wraps() {
        for ending in [VideoEnding::Loop, VideoEnding::Hold] {
            assert_eq!(
                video_time(-1., None, ending),
                VideoTime::At(0.),
                "{ending:?}"
            );
            assert_eq!(
                video_time(300., None, ending),
                VideoTime::At(300.),
                "{ending:?}"
            );
        }
        assert_eq!(
            video_time(-1., None, VideoEnding::Transparent),
            VideoTime::Outside
        );
        assert_eq!(
            video_time(300., Some(0.), VideoEnding::Loop),
            VideoTime::At(300.)
        );
    }
}
