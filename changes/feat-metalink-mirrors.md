### Added

- **Mirrors a server announces** (part of [#2066](https://github.com/anefzaoui/misterdownloadmanager/issues/2066)):
  some servers name other copies of a file along with its checksum (RFC 6249). MDM now takes parts
  of the file from up to four of those copies too. Each one has to match the original at the
  start, middle and end first, and none of them gets the site's cookies or login. A copy that
  fails is dropped and the download goes on. If the finished file doesn't match the server's
  checksum, MDM downloads it once more from its own address alone, and keeps that one with a
  warning if it doesn't match either. This needs HTTPS, a server that
  sends the file itself without a redirect, and no proxy. Downloads with mirrors you added
  yourself work as before.
