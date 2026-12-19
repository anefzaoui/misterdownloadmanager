### Fixed

- **A player's own request headers go with the stream**: a page whose player sends a proof header (or a token) with its HLS playlists and pieces had the look-up and download refused. The extension now passes the page's custom request headers (never standard ones or credentials) with the video, yt-dlp gets them, and MDM's stream reader and piece downloader send them too. A server that refuses a full browser User-Agent to a non-browser request is asked once more the way a player's script does, with `Accept: */*` and a plain `Mozilla/5.0`.
