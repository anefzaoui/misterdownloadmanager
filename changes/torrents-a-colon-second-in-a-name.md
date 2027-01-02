### Fixed

- **Torrents that hold a file like `1: Introduction.mp4` download**
  ([#2732](https://github.com/anefzaoui/misterdownloadmanager/issues/2732)): on Linux and macOS, a
  torrent with such a name (a colon as its second character) for a file or a folder in it stopped
  at once with "The torrent ownership record contains an unsafe path". One that stopped this way
  downloads after **Resume**; if you typed the name in **Add torrent**, delete it and add it again.
