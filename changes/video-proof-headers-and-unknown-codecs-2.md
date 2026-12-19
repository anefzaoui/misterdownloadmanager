### Fixed

- **An HLS picture whose codecs its playlist leaves unnamed keeps its line**: when a master names no `CODECS` and its sound is separate renditions, the variant is a picture alone, merged with the chosen language's sound; it is no longer taken as carrying sound of its own, which lost every video line on a multi-language stream.
