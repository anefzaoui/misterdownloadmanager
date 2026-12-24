### Fixed

- **Files on older secure servers** ([#3323](https://github.com/anefzaoui/misterdownloadmanager/issues/3323)):
  a server that knows only the older encryption browsers still accept (Windows Server 2012 R2 and
  before) closed MDM's connection at once. MDM now offers it too when a server ends the first try
  that way, and still checks the server's certificate. Not in the Windows 7 downloads.
