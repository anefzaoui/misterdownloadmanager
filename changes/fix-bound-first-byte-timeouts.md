### Fixed

- **Less waiting when a download stays at zero bytes** ([#4148](https://github.com/anefzaoui/misterdownloadmanager/issues/4148))
  If the server sends a file size but never starts sending the file, each connection now waits through at most two timeouts. A single connection used to try six times by default.
