### Fixed

- **Magnet links with no usable tracker behind a proxy** ([#4093](https://github.com/anefzaoui/misterdownloadmanager/issues/4093)):
  when torrents used the SOCKS5 proxy (DHT off) and a magnet link had no HTTP or HTTPS tracker
  (only its info hash, or only `udp://` trackers), looking it up stopped at once with "no known
  way to resolve peers". It is now looked up through your own trackers and the public tracker
  list when that is on, when the link itself names none MDM may contact.
