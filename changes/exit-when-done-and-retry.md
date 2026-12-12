### Added

- **Retries when a download fails** ([#2694](https://github.com/anefzaoui/misterdownloadmanager/issues/2694), suggested by @Mystqr4): a number in **Options → Connection** (0, off, by default). A download that fails because of the network, a busy or unreachable server or a timeout starts again by itself that many times, a short wait apart (16 seconds, then 30), and goes on from where it stopped. Its status counts the wait down ("Retrying in 12 s (1 of 3)"), and it keeps its place in its queue instead of going to the end. A missing file, a refused password or a full disk is never tried again. See [Options → Connection](docs/options.md#connection).

### Changed

- **Exit when done counts down first** ([#2487](https://github.com/anefzaoui/misterdownloadmanager/issues/2487)): when MDM is about to exit after its downloads (**Options → Downloads → Exit MDM when all downloads finish**, a queue's or a download's **Exit when done**), a window counts down 10 seconds with **Exit now** and **Cancel**, as **Turn off computer when done** does with its 30. Cancel keeps MDM open.
