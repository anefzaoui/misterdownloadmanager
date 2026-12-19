### Fixed

- **A look-up keeps both readings' subtitles**: when MDM reads a stream's own playlists before yt-dlp answers (quicker, and the way most sites' videos come), the subtitles yt-dlp found were dropped — a site that keeps its subtitle tracks in its player, not in the playlist, showed none. Both lists are now put together, so a page shows the subtitles either of them found.
