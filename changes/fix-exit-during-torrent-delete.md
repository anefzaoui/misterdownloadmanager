### Fixed

- **Closing MDM no longer waits for a big torrent being deleted** ([#2728](https://github.com/anefzaoui/misterdownloadmanager/issues/2728)):
  with thousands of files still to go, Exit could take several seconds longer than it should. The
  next start deletes what is left.
