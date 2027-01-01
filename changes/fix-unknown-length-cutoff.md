### Fixed

- **Download size checks understand capitalized byte ranges** ([#2222](https://github.com/anefzaoui/misterdownloadmanager/issues/2222))
  A server can write Bytes or BYTES when it confirms that more data remains. MDM now recognizes the reply and leaves the download unfinished.
