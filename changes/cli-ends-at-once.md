### Fixed

- **Command line: a small file no longer takes half a second** ([#4041](https://github.com/anefzaoui/misterdownloadmanager/issues/4041)):
  `misterdownloadmanager-cli get` ends as soon as the file is there. Before, it noticed only at its
  next progress line, up to half a second later, which a script fetching many small files paid for
  each one.
