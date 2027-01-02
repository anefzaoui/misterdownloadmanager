### Fixed

- **Command line: `resume` takes an unfinished download by any path to it**
  ([#2739](https://github.com/anefzaoui/misterdownloadmanager/issues/2739)): `resume big.iso.mdm.json`
  after a plain `get` was refused with "does not belong to the file it names"; only
  `./big.iso.mdm.json`, from the same folder, went on. The file's name, its full path, a path from
  another folder and one through a linked folder now all continue the download. `repair` takes the
  same paths.
