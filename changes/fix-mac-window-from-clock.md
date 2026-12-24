### Changed

- **On a Mac, MDM's windows no longer wait for its main window** ([#2735](https://github.com/anefzaoui/misterdownloadmanager/issues/2735)):
  while the main window is in the Dock or covered, MDM asks for Download complete and its other
  windows itself. In one try, Download complete came 0.8 s after the file was there instead of
  2.9 s. The reports of windows that open only from the Dock could not be reproduced and stay open.
