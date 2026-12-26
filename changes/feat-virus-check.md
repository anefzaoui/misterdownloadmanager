### Added

- **External antivirus checking after download** ([#2739](https://github.com/anefzaoui/misterdownloadmanager/issues/2739)):
  runs the configured antivirus executable directly via argv (no shell) with a timeout, shows the result in the Status column (`Complete (Antivirus exit N)` / `Complete (Antivirus failed)` / `Complete (Antivirus interrupted)`), and adds a right-click **Check for viruses** action while enabled.
