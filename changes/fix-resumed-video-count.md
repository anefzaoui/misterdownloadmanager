### Fixed

- **A paused video keeps its progress on Resume**
  ([#3867](https://github.com/anefzaoui/misterdownloadmanager/issues/3867)): while its page was
  read again it showed 0 %, then a speed many times the real one and a wrong time left, and
  Scheduler → Download limits counted what it already had as downloaded again, which could stop
  every download. It now keeps what it had, and the speed and the limit count only what is new.
