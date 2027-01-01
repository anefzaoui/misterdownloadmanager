### Fixed

- **A download that starts over on one connection still checks for a cut** ([#2222](https://github.com/anefzaoui/misterdownloadmanager/issues/2222))
  When the new answer omits the file size, MDM uses the size of the same version or asks for the end again. A short file stays unfinished.
