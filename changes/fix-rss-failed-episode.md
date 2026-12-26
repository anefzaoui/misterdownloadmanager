### Fixed

- **RSS rules: an episode that couldn't be added is no longer lost**
  ([#2732](https://github.com/anefzaoui/misterdownloadmanager/issues/2732)): when the torrent a
  rule took couldn't be read (a site that is down, a magnet link nobody shares yet), or MDM was
  closed while it was being looked up, its episode still counted as added, so the rule skipped every
  later release of it. An episode now counts only when its torrent could be read; otherwise the next
  release posted is taken.
