### Fixed

- **Downloads from servers that send small parts** ([#2222](https://github.com/anefzaoui/misterdownloadmanager/issues/2222))
  When a server sends a shorter part than requested, MDM continues where that part ends. Extra data after it can no longer take the place of the next part.
