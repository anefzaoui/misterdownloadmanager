### Fixed

- **Archives: no file of a 7z or RAR is lost for its name** ([#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730)):
  a file or folder whose name has a character Windows doesn't take (`What's Up?.mp3`), a leading
  space, a dot at its end (`R.E.M.`) or an invisible character (a Persian half-space, a family
  emoji) was deleted while the archive was extracted. It is now kept under a plain name
  (`What's Up_.mp3`).
