### Fixed

- **Windows 10: no bright white edge while a window animates with a style theme** ([#2728](https://github.com/anefzaoui/misterdownloadmanager/issues/2728), report [#874](https://github.com/anefzaoui/misterdownloadmanager/issues/874)): with Metro, Adwaita, Aero or another style theme, a bright white edge showed round MDM's windows for a few frames while they minimized, maximized, restored or faded into the notification area. That edge is now painted in the theme's own frame colours. Windows 11 and the Classic look are unchanged.
