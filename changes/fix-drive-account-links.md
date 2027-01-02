### Fixed

- **Google Drive files opened from a second Google account are recognised**
  ([#3343](https://github.com/anefzaoui/misterdownloadmanager/issues/3343); thanks to
  [@smbd-az](https://github.com/smbd-az)): with several accounts signed in, Drive's page address
  starts with the account's number (`drive.google.com/u/1/file/d/…`). The **Download video**
  button there answered "HTTP Error 404", and the address pasted into MDM wasn't taken as a file.
  Both now download the file itself, as that account.
