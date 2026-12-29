### Fixed

- **Resuming a download whose saved bytes differ from the server's no longer has to start
  over:** when the server gives no ETag, date or checksum (a CDN or a proxy that served a
  wrong part during a cut-off download), the resume checks the bytes on disk against the
  server's copy and fetches again only the ranges that differ, keeping the good bytes, then
  goes on by itself. A file that differs everywhere, or the copy at a new address, is still
  refused as changed on the server. The command line's `repair <state>` command does the check
  on its own, leaving the state ready to resume in the app.
