### Added

- **Video sites: your browser's cookies, only when a site needs them** ([#2737](https://github.com/anefzaoui/misterdownloadmanager/issues/2737)): the Download video button's look-up goes first without the site's cookies. When the site refuses it for want of your session (a sign-in, an age check, a bot check) and no other cookies went with it, MDM asks the browser add-on for that site's cookies and looks it up once more, never more. The cookies go to that one look-up through a private copy deleted after it, are never logged, and never leave your computer.

### Changed

- **Browser add-on: reading cookies is asked for when first needed** ([#2737](https://github.com/anefzaoui/misterdownloadmanager/issues/2737)): in Chrome, Edge, Brave, Opera, Vivaldi and Firefox, the add-on no longer asks at install to read your cookies. The first time a video site wants you signed in, its toolbar button asks once; **Settings → Use this browser's sign-in when a video site needs it** gives or takes back the permission at any time. Without it, a download you click still goes with the cookies the browser sent for it, and **Options → Sites Logins → Cookies for video sites** (**From browser**, **From a file**) works as before.
