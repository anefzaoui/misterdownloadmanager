### Fixed

- **Linux, native Wayland windows: a minimized window comes back when you ask for it** ([#2734](https://github.com/anefzaoui/misterdownloadmanager/issues/2734)): on KDE Plasma, GNOME and other desktops with a dock or a taskbar, starting MDM again, the tray icon and Options and the other windows asked for a second time left the window minimized. It is now shown again, on top. The desktop chooses where, as for a new window, so a window that was only behind others may blink and move.
