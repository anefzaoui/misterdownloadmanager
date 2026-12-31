### Fixed

- **A mirror that doesn't answer in time** (part of [#2066](https://github.com/anefzaoui/misterdownloadmanager/issues/2066)):
  one stalled mirror no longer rules out the others you added. MDM keeps the ones that already
  passed the comparison, and the event log names the one that timed out.
