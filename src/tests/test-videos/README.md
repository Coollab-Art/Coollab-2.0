Clips of FFmpeg's `testsrc2` pattern with each frame's number drawn over it, 64x64, 10 seconds at 10 fps with a keyframe every second: what the video tests seek between (`src/coollab_tests/video/`) and the editor's import tests read. Made with FFmpeg 6.0 on Windows, the font being Arial Bold:

```sh
VF="drawtext=fontfile='C\:/Windows/Fonts/arialbd.ttf':text='%{frame_num}':fontsize=34:fontcolor=white:box=1:boxcolor=black@0.6:x=(w-tw)/2:y=(h-th)/2"
ffmpeg -f lavfi -i testsrc2=size=64x64:rate=10:duration=10 -vf "$VF" -c:v libvpx-vp9 -g 10 -keyint_min 10 -crf 30 -b:v 0 -pix_fmt yuv420p counter.webm
ffmpeg -f lavfi -i testsrc2=size=64x64:rate=10:duration=10 -vf "$VF" -c:v libx264 -g 10 -keyint_min 10 -sc_threshold 0 -crf 18 -pix_fmt yuv420p -movflags +faststart counter.mp4
```
