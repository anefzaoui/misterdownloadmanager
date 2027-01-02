### Fixed

- **Archives: a ZIP split into `.z01`, `.z02`… and `.zip` is extracted** ([#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730)):
  MDM tested such an archive, then refused it as "not an archive MDM extracts". It is now
  extracted with 7-Zip once its last volume is in, and **Extract** works on any of its volumes.
