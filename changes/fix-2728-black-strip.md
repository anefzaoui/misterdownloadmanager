### Fixed

- **No black strip when a window grows** ([#2728](https://github.com/anefzaoui/misterdownloadmanager/issues/2728)):
  on Windows, drawing with Direct3D 12, **Show details >>** showed a black strip at the bottom of a
  download's window for a moment. The window now grows with its details already drawn, and a window
  made larger another way shows its own colour there, in every theme, until it is drawn again.
