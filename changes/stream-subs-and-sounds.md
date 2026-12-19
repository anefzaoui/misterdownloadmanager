### Fixed

- **Subtitles a stream names now come in**: a video's own HLS playlist names its subtitle renditions (`#EXT-X-MEDIA`), which yt-dlp often doesn't list, and the Subtitles list was empty for those pages. MDM reads them itself now and brings them in: as files beside the video, or inside it with **Put them into the video**. Every site whose video is an HLS stream gets it, with no site-specific code.
