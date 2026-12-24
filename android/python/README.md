# Python and QuickJS for Android

yt-dlp is a Python program, and it needs a JavaScript engine to read YouTube. Android doesn't let an app run programs it
downloaded, so both come inside the app; yt-dlp itself is downloaded only when the user agrees to install it.

- `build.sh` downloads python.org's Android packages of Python 3.15.3 for arm64-v8a and x86_64, builds the same version
  from source for armeabi-v7a and builds QuickJS-ng 0.19.0 for all three. Every download is checked against a SHA-256 or
  a commit. It needs Linux and the Android NDK.
- `launcher.c` runs Python as a process of its own. `run.py` starts yt-dlp from a compiled copy and reports the time and
  memory it took. `pack_stdlib.py` packs the standard library, `check_elf.py` checks the libraries for 16 KB pages and
  unexpected dependencies, and `versions.sh` holds what the scripts share.
- `test_host.sh` tries all of it on a Linux computer.
- The **Android Python** GitHub Actions workflow runs both; the **Android** workflow builds the same files into the app.
  They aren't in the repository. Without `out/` the app builds, but it can't install yt-dlp.

Python is under the PSF license and QuickJS-ng under the MIT license. The Python packages also contain OpenSSL (Apache 2.0),
bzip2, XZ Utils and Zstandard.
