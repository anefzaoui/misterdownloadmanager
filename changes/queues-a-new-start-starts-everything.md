### Fixed

- **A queue that starts at its time starts every download in it**
  ([#3043](https://github.com/anefzaoui/misterdownloadmanager/issues/3043)): one you had stopped
  since MDM opened stayed stopped, the queue never ended, and MDM never exited or turned the
  computer off when done. A queue started again, by hand or at its time, also tries the files it
  gave up on (**Number of retries**) again.
