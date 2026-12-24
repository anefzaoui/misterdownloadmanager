### Fixed

- **Windows: a graphics driver that hangs while showing MDM's main window is noticed**
  ([#2729](https://github.com/anefzaoui/misterdownloadmanager/issues/2729)): MDM's freeze watch
  stopped once its own drawing was done, so a hang right after it left the window stuck with no
  report, and the next start drew the same way again. It is now reported like any other freeze, and
  MDM draws another way from the next start when the report shows the driver was stuck.
  A freeze that ends by itself (a graphics reset, a driver update) no longer changes how MDM draws,
  unless it happens again within 7 days.
