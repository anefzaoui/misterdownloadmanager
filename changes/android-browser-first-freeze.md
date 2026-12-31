### Fixed

- **Android: the browser no longer waits for a first freeze on phones whose graphics chip is known
  for it** ([#2736](https://github.com/anefzaoui/misterdownloadmanager/issues/2736)): with Android 14
  or later on a Mali-G52, G57, G68 or G615, pages are drawn without the graphics chip from the
  start, and MDM says so once. Pages scroll slower there and videos inside a page show only in full
  screen; the browser's settings switch the chip back on. Built from reports, not yet tried on one
  of those phones.
