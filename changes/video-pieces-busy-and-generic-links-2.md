### Fixed

- **A media playlist or file served only to a player is found again**: when yt-dlp's page request gets a 404, the look-up asks once more with a player's `Accept: */*`, and a declared video that is gone (404, 410) leaves the page's own find standing instead of failing the look-up.
