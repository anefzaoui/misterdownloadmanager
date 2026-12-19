### Fixed

- **Subtitles put into the video are really there**: a remux can come out slightly smaller than the file it came from, and the check for "it worked" compared sizes exactly, so every subtitle put into an MKV was thrown away and left as a separate file.
