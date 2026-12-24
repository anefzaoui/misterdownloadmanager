### Fixed

- **Android: move, rename and replace files on an SD card or a USB drive**
  ([#2736](https://github.com/anefzaoui/misterdownloadmanager/issues/2736)): in a download folder
  picked on a removable drive, moving or renaming a finished download failed, and choosing to
  replace the file already there saved a numbered copy beside it. Both work now; the file you
  replace goes only once the new one is whole. A damaged ZIP there is found and repaired as
  elsewhere, and Open finds files of every type.
