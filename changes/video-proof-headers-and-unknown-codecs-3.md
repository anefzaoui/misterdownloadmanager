### Fixed

- **A trick-play (I-frames only) playlist is never taken for the video**: the extension skips `#EXT-X-I-FRAMES-ONLY` playlists and prefers a master playlist when choosing which stream the button offers.
