### Fixed

- **Magnet links that name no usable tracker** ([#4093](https://github.com/anefzaoui/misterdownloadmanager/issues/4093)):
  a link with only its info hash, or with only `udp://` trackers while torrents use the SOCKS5
  proxy, is now looked up through your own trackers and, when it is on, the public tracker list.
  With the DHT off, as it is behind the proxy, the look-up stopped at once with "no known way to
  resolve peers". A torrent that turns out to be private doesn't keep these trackers.
