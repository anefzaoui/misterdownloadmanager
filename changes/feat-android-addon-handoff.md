### Added

- **Android: MDM's browser add-on in Firefox and Quetta** ([#2743](https://github.com/anefzaoui/misterdownloadmanager/issues/2743)):
  a tap on a download in a phone browser that takes add-ons now goes to MDM on the same phone, with
  the file's name and your sign-in for the site; a download sent while MDM is closed opens it.
  Connect the browser once: **Settings → Browser add-on → Make a code**, and paste the code in the
  add-on. The add-on lists what it sends, only MDM can read it, and MDM asks before each download. The add-on's menu also sends a page's videos and
  links. Private tabs' downloads stay in the browser. See
  [MDM on Android](docs/android.md#add-on).
