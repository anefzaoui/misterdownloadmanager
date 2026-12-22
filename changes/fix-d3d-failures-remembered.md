### Fixed

- **Windows: more graphics driver failures move MDM to OpenGL by themselves** ([#2729](https://github.com/anefzaoui/misterdownloadmanager/issues/2729)):
  after MDM crashed inside the graphics card's Direct3D 12 driver, or its window froze waiting for
  the card, the next start drew the same way and could fail again. Now it draws with OpenGL, as
  after a freeze inside the driver, and tries Direct3D 12 again after a driver update or a month.
  **View → Draw with** says why, and choosing **Direct3D** there tries it at the next start.
  When OpenGL failed too and only software drawing is left, MDM tries the graphics card once more
  6 hours later, so one display failure no longer leaves a good card unused for weeks.
