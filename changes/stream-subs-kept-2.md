### Fixed

- **Tracks named without a language are still known**: a playlist that names its renditions (`NAME="Türkçe"`, `NAME="English"`) but writes no `LANGUAGE` for them had no Sound list and no subtitles; the name now gives the language, as a player's own list does.
