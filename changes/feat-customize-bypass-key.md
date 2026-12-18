### Changed

- **The key that leaves a download to the browser**: **Options → General → Keys...** now has a
  **Key to hold:** list, with **Alt** (**Option** on a Mac) by default and **Ctrl**, **Shift** and
  **Del/Delete** to choose from (the Windows key is not offered: holding it opens Windows
  shortcuts). The browser extension follows the choice while clicking a link, the add-on's hint
  names it, and MDM's failure advice and Link grabber use it too. A change applies without
  reopening the browser extension's popup: returning to the browser, pressing the chosen key or
  starting a download asks MDM for the current settings. Downloads the
  browser would show or play itself are still left to it with the "Also take files the browser
  would open" box off.
