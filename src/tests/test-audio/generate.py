"""
Writes `kicks_and_sweeps.wav` beside this script: what the audio tests hear (see `README.md`).

Usage: python generate.py
"""

import math
import struct
import wave
from pathlib import Path

# Not the 48 kHz the decoder gives, so the tests go through its resampling.
SAMPLE_RATE_IN_HERTZ = 44100
DURATION_IN_SECONDS = 4.0
KICK_PERIOD_IN_SECONDS = 0.5
KICK_LENGTH_IN_SECONDS = 0.25
SWEEP_LOWEST_IN_HERTZ = 100.0
SWEEP_HIGHEST_IN_HERTZ = 8000.0


def main() -> None:
    frame_count = int(SAMPLE_RATE_IN_HERTZ * DURATION_IN_SECONDS)
    left_phase = 0.0
    right_phase = 0.0
    frames = bytearray()
    for index in range(frame_count):
        time = index / SAMPLE_RATE_IN_HERTZ
        progress = time / DURATION_IN_SECONDS
        # Exponential sweeps, up on the left and down on the right, so the two channels differ.
        left_phase += 2 * math.pi * sweep_frequency(progress) / SAMPLE_RATE_IN_HERTZ
        right_phase += 2 * math.pi * sweep_frequency(1 - progress) / SAMPLE_RATE_IN_HERTZ
        kick_sample = kick(time % KICK_PERIOD_IN_SECONDS)
        left = 0.25 * math.sin(left_phase) + 0.6 * kick_sample
        right = 0.25 * math.sin(right_phase) + 0.6 * kick_sample
        frames += struct.pack("<hh", to_int16(left), to_int16(right))
    path = Path(__file__).resolve().parent / "kicks_and_sweeps.wav"
    with wave.open(str(path), "wb") as file:
        file.setnchannels(2)
        file.setsampwidth(2)
        file.setframerate(SAMPLE_RATE_IN_HERTZ)
        file.writeframes(bytes(frames))
    print(f"Wrote {path}")


def sweep_frequency(progress: float) -> float:
    return SWEEP_LOWEST_IN_HERTZ * (SWEEP_HIGHEST_IN_HERTZ / SWEEP_LOWEST_IN_HERTZ) ** progress


def kick(time_since_kick: float) -> float:
    """A sine falling from 150 Hz to 50 Hz, fading out: what a bass drum sounds like."""
    if time_since_kick >= KICK_LENGTH_IN_SECONDS:
        return 0.0
    # The phase of a frequency falling exponentially from 150 Hz towards 50 Hz.
    fall_rate = 30.0
    phase = 2 * math.pi * (50 * time_since_kick + 100 * (1 - math.exp(-fall_rate * time_since_kick)) / fall_rate)
    envelope = math.exp(-time_since_kick / 0.06)
    return envelope * math.sin(phase)


def to_int16(sample: float) -> int:
    return max(-32768, min(32767, round(sample * 32767)))


if __name__ == "__main__":
    main()
