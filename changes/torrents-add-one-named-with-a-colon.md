### Fixed

- **Add torrent takes a torrent named like `1: Course` or `What If...?`**
  ([#2732](https://github.com/anefzaoui/misterdownloadmanager/issues/2732)): one of several files
  whose own name has a `:`, `?`, `/` or another character a folder name can't have, or ends with a
  dot, was refused until you typed another name. Now **Rename** starts with the name its folder
  gets (`1_ Course`), and **Download Now** works at once.
