### Fixed

- **Windows: a freeze inside another program's overlay or recorder no longer moves MDM to OpenGL**
  ([#2729](https://github.com/anefzaoui/misterdownloadmanager/issues/2729)): MDM took it for a
  freeze of the graphics card's driver when the overlay sat between MDM and Direct3D 12, and drew
  with OpenGL from the next start for no reason. A freeze inside the driver itself still does that.
