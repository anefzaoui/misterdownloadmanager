### Added

- **Video sites: your browser's cookies, only when a site needs them** ([#2737](https://github.com/anefzaoui/misterdownloadmanager/issues/2737)): the Download video button's look-up goes first without the site's cookies. When the site refuses it for want of your session (a sign-in, an age check, a bot check) and no other cookies went with it, MDM asks the browser add-on for that site's cookies and looks it up once more, never more. The cookies go to that one look-up through a private copy deleted after it, are never logged, and never leave your computer.
