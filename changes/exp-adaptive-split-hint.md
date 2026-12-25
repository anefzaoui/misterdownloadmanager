### Changed

- **Adaptive HTTP range request sizing** ([#2739](https://github.com/anefzaoui/misterdownloadmanager/issues/2739)):
  HTTP range requests scale dynamically between 4 MiB and 64 MiB based on measured throughput, and splits prefer the aligned end of an active request instead of cutting it mid-flight.
