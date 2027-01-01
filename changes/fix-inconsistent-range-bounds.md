### Fixed

- **A broken reply can no longer confirm a file’s size** ([#2222](https://github.com/anefzaoui/misterdownloadmanager/issues/2222))
  When a server sends a backward range or one that runs past the end of the file, MDM treats that reply as inconclusive.
