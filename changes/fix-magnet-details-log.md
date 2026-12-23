### Fixed

- **Magnet links: trackers no longer take MDM for a computer that has the whole torrent**
  ([#2732](https://github.com/anefzaoui/misterdownloadmanager/issues/2732)): while it waited for
  a magnet link's details, MDM told trackers that nothing was left to download, and some then
  leave out the very computers that have the details. MDM's log also says, every 30 seconds and at
  the end of the wait, how many DHT nodes, trackers and peers answered and why the others didn't,
  in numbers only.
