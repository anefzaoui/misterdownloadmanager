### Fixed

- **A new download address never joins two different copies of a file**
  ([#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730)): when the site
  gives nothing to tell the file by, MDM compares what it already has with the file at the new
  address before it goes on (all of it up to 8 MB, 4 MB in places spread over it beyond that), and
  says the file changed on the server when they differ. A copy that differed in only a few bytes
  was taken for the same file.
