### Fixed

- **Android: you are told when pages are drawn another way because the browser hung** ([#2736](https://github.com/anefzaoui/misterdownloadmanager/issues/2736)):
  when a page's drawing hung and you closed MDM, it draws pages without the graphics chip from then
  on, and now says so at the next page, with a button to its settings. On a phone that is only busy
  for a moment, a page that stays black is no longer taken for a drawn one.
