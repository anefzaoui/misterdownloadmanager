### Fixed

- **A stream's last pieces no longer crawl at 99 %**: when a piece server answers 429 or 503, all of a stream's connections wait out the pause together instead of closing one by one, so the last pieces still come in parallel.
