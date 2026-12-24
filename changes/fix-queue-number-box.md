### Fixed

- **A queue's number box left empty keeps its number** ([#3043](https://github.com/anefzaoui/misterdownloadmanager/issues/3043)):
  in the Scheduler, **Download [N] files at the same time** emptied and applied became 4, and the
  number of retries became 10. Both now keep the number that was last applied. The guides also say
  that downloads you start yourself with **Resume** or **Start Download** run at once, outside the
  queue's number.
