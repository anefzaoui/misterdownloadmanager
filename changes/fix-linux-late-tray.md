### Fixed

- **Linux: a notification area that comes late at sign-in takes MDM out of the dock** ([#3329](https://github.com/anefzaoui/misterdownloadmanager/issues/3329)): started with the session, MDM waits 30 seconds for the desktop's notification area, then minimizes its window so that it can't get lost. If the area came after that (a GNOME extension that loads late or is turned on later), the window stayed in the dock. It now goes to its tray icon, unless you opened it meanwhile.
