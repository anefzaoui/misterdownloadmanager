### Added

- **Peers that keep sending bad data are banned**
  ([#2738](https://github.com/anefzaoui/misterdownloadmanager/issues/2738), from
  [#2695](https://github.com/anefzaoui/misterdownloadmanager/issues/2695) and
  [#2697](https://github.com/anefzaoui/misterdownloadmanager/issues/2697); thanks to
  [@andreinverso](https://github.com/andreinverso)): a peer whose pieces fail their check, and
  come right from someone else, is let go by every torrent at the third one, until the torrent
  engine stops. The torrent's event log says so, and **Torrent settings → Peers → Banned
  peers...** shows these addresses, with **Lift these bans**. The blocklist now holds for
  trackers and web seeds as well as peers, and a new or changed list applies at once, to running
  torrents too.
