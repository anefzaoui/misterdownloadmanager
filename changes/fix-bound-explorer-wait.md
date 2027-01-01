### Fixed

- **Open folder waits less for a busy Explorer** ([#4103](https://github.com/anefzaoui/misterdownloadmanager/issues/4103))
  On Windows, MDM gives Explorer half a second to find a window it can reuse. If that takes longer, MDM opens the folder directly.
