### Fixed

- **Exit MDM when all downloads finish, with an archive last** ([#3043](https://github.com/anefzaoui/misterdownloadmanager/issues/3043)):
  MDM stayed open when the last download ended while an archive was being extracted, its own or
  another one. It now exits once the extraction is over.
