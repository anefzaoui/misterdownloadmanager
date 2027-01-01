### Fixed

- **A queue starts after sleeping through an earlier stop** ([#3043](https://github.com/anefzaoui/misterdownloadmanager/issues/3043))
  If the computer sleeps through a queue’s stop time and wakes after its next start, the queue now runs. A later stop still stops it.
