# ffmpeg for Android

The Android app merges streams whose audio, video and subtitles come separately and converts sound with a small ffmpeg
build. It copies streams into MP4, MKV, WebM and M4A files with chapters and subtitles, and encodes sound as MP3, Opus,
FLAC and AAC. It has no video encoders and no network access.

- `build.sh` downloads ffmpeg 7.1.1, LAME 4.1 and Opus 1.6.1 from their own sites, checks their SHA-256 and builds
  `libffmpeg.so` for arm64-v8a, armeabi-v7a and x86_64 with the Android NDK. It needs Linux or macOS.
- The **Android ffmpeg** GitHub Actions workflow runs it on GitHub; its artifact holds the binaries.
- The binaries are copied to `android/app/src/main/jniLibs/<abi>/libffmpeg.so`. The app runs the file as a separate process.

ffmpeg is licensed under the LGPL 2.1 or later (`COPYING.LGPLv2.1`); its source is at
https://ffmpeg.org/releases/ffmpeg-7.1.1.tar.xz and the build options are in `build.sh`.

LAME is licensed under the LGPL 2 or later (`COPYING.LAME`) and is built without its decoder, which is under the GPL;
its source is at https://downloads.sourceforge.net/project/lame/lame/4.1/lame-4.1.tar.gz. Opus is under a BSD license
(`COPYING.OPUS`); its source is at https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz.
