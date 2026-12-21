### Changed

- **The key that leaves a download to the browser** ([#2741](https://github.com/anefzaoui/misterdownloadmanager/issues/2741)):
  **Options → General → Keys...** now has a **Key to hold:** list, with **Alt** (**Option** on a Mac)
  by default and **Shift** and **Del/Delete** to choose from, plus **Ctrl** on Windows and Linux
  (not on a Mac, where Ctrl+click is the context menu; the Windows key is not offered either:/n  holding it opens Windows shortcuts). Ctrl+click and Shift+click keep their browser meaning of a
  new tab or window (Shift+click on a Mac), and a download they start stays with the browser. The browser extension follows the
  choice while clicking a link, the add-on's hint names it, and MDM's failure advice and Link
  grabber use it too. A change applies without reopening the browser extension's popup or
  reloading the extension: the extension asks MDM for the current settings when the browser
  regains focus after being away (with a minute's fallback). One click with the chosen key leaves
  one download to the browser; once it has gone through the same link is MDM's again, and a plain
  click cancels a leave still pending. Downloads the browser would show or play itself are still
  left to it with the "Also take files the browser would open" box off.
