### Fixed

- **Windows' proxy settings with a proxy for each protocol, or only a SOCKS one, are used**
  ([#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730)): with "Use system
  settings", MDM went around such a proxy, or could not connect. Each web download now goes through
  the proxy for its protocol, else through the SOCKS one, as SOCKS5. For a proxy that speaks only
  SOCKS4, choose the manual proxy and that type.
