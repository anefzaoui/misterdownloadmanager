### Fixed

- **Android: videos can be saved on an SD card or a USB drive**
  ([#2736](https://github.com/anefzaoui/misterdownloadmanager/issues/2736)): a video from a page
  failed when its folder was on such a drive. MDM now makes it in its own storage and then copies it
  to the folder you chose, with its subtitles and chapters; if the drive is full or unplugged,
  **Resume** copies it without downloading it again, and **Move/Rename** takes it to another folder
  first.
