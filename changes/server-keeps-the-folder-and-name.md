### Fixed

- **MDM on a server keeps the folder and name you give**
  ([#2739](https://github.com/anefzaoui/misterdownloadmanager/issues/2739)): without a window
  (`--headless`), the command line's folder and file name (`/p` and `/f`, or `add -o` and `-f`)
  were dropped without a word, and the file went to its category's folder under its address's
  name. Both are now kept, as they are with the window. A magnet link's `-o` is kept too, and so is
  the name of a file the browser on the same computer hands over.
