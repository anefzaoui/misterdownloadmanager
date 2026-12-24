### Added

- **A playlist's codec** ([#3552](https://github.com/anefzaoui/misterdownloadmanager/issues/3552); thanks to [@AhmedSamir899](https://github.com/AhmedSamir899)):
  Download video has a **Codec** list beside a playlist's quality: AV1, VP9 or H.264 for every
  video. A video without it comes in H.264, or else in the codec it has, and its log and Download
  complete say which. MDM remembers the choice; on the command line, `playlist-get --codec av1`.
