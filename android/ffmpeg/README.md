# ffmpeg for Android

The Android app merges streams whose audio, video and subtitles come separately with a small ffmpeg build
that can only remux (copy streams into MP4, turn WebVTT/SubRip into MP4 text). It has no codecs and no network access.

- `build.sh` downloads ffmpeg 7.1.1 from ffmpeg.org, checks its SHA-256 and builds `libffmpeg.so` for
  arm64-v8a, armeabi-v7a and x86_64 with the Android NDK. It needs Linux or macOS.
- The **Android ffmpeg** GitHub Actions workflow runs it on GitHub; its artifact holds the binaries.
- The binaries are copied to `android/app/src/main/jniLibs/<abi>/libffmpeg.so`. The app runs the file as a separate process.

ffmpeg is licensed under the LGPL 2.1 or later (`COPYING.LGPLv2.1`); its source is at
https://ffmpeg.org/releases/ffmpeg-7.1.1.tar.xz and the build options are in `build.sh`.
