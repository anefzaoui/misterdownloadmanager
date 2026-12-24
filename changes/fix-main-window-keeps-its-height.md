### Fixed

- **Windows: the main window keeps its size from start to start with a theme's own title bar**
  ([#2729](https://github.com/anefzaoui/misterdownloadmanager/issues/2729)): MDM made it with
  Windows' title bar around the size it had saved, then gave that title bar's place to its own
  content, so the window's inside was a title bar taller at each start. A start maximized isn't
  covered.
