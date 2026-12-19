### Fixed

- **Subtitles captured from a page's caption list**: a JSON answer that lists subtitle files (`[{label, file: …vtt}]` or name/address maps) is read when the video is looked up, so every language of the page is offered beside the ones the player loaded; file names like `…_English.vtt/` or `Bengali2.vtt` name their track, thumbnail sprite VTTs are ignored, and one master playlist with its variants counts as one video.
