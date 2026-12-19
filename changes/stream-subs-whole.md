### Fixed

- **The whole subtitle file is kept, not a stub**: a page can name one language's subtitles more than once (its own track and the player's, say), and yt-dlp takes the last one it listed — which can be a file holding only the title, with none of the dialogue. MDM now fetches the subtitle files it knows itself, keeps the biggest one for each language, and asks yt-dlp only for the languages it can't fetch.
