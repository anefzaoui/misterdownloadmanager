# Licences carried in the Android package

The `noticeAssets` task in `android/app/build.gradle.kts` copies this folder into the APK's and
AAB's `assets/licenses/`, next to the texts the build generates from the components it compiles
(7-Zip, ffmpeg and its libraries) and MDM's own `GPL-3.0.txt`. Keeping the texts here, in the
repository, makes the package's licence set reviewable in a diff instead of appearing only at build
time.

| Component | Version in this build | Licence | Text |
| --- | --- | --- | --- |
| Mister Download Manager | 0.6.0-pre.1 | GPL-3.0-or-later | `LICENSE` at the repository root, copied as `GPL-3.0.txt` |
| Python (standard library, inside `libpython.zip.so`) | 3.12, as built by youtubedl-android 0.18.1 | PSF License Agreement | `Python-3.12.txt` |
| QuickJS (`libqjs.so`) | as built by youtubedl-android 0.18.1 | MIT | `QuickJS.txt` |
| yt-dlp | 2026.11.23 (frozen in the Play edition; the full edition installs its own) | Unlicense | `yt-dlp.txt` |
| Kotlin standard library, AndroidX (appcompat, core-ktx, webkit, games-activity), rustls-platform-verifier | as declared in `android/app/build.gradle.kts` and `Cargo.lock` | Apache-2.0 | `Apache-2.0.txt` |
| AWS-LC (the TLS and hashing code inside `libmdm.so`, via `aws-lc-sys` 0.47.0) | 0.47.0 | Apache-2.0 OR ISC, with OpenSSL-derived parts | `AWS-LC.txt` |
| LLVM libc++ (`libc++_shared.so`, from NDK 28.2.13676358) | NDK r28c | Apache-2.0 WITH LLVM-exception | `LLVM-libc++.txt` |

Not in this folder, because the build writes them from the source it compiled:

- **7-Zip** — `DOC/License.txt` of `7z2606-src`, copied by `build7zip`; the program ships as
  `lib7zz.so` and runs as a separate process.
- **ffmpeg, libav\*, lame, libvpx, dav1d, opus, openh264, OpenSSL** — copied from ffmpeg's build by
  `slimFfmpeg` into `assets/licenses/ffmpeg/`.

Not shipped at all: Mesa's software renderer (downloaded on request by the desktop editions), and
the yt-dlp zip in the full edition (fetched by the app at first use, from its pinned release).

## Why these files exist

Three of these texts were missing from the package before 2026-12-05: the PSF licence for Python,
MIT for QuickJS and Apache-2.0 for the Kotlin/AndroidX/libc++ code. The Apache-2.0 and PSF licences
require their text to travel with a binary redistribution, and MIT requires its notice to be
retained, so "the AAR did not include them" was not a defence. The texts are not a substitute for
the owners' own notices where a component ships one; none of the bundled archives carried a
`NOTICE` file.

## Adding a component

Add its text here, add a row above, and make sure the file's name says which component it covers.
Do not paste a licence into this README: a reader of the APK needs the text itself.
