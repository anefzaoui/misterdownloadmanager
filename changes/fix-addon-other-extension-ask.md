### Fixed

- **Browser add-on: Chrome's "Save As" window no longer comes before MDM for another extension's
  downloads** ([#3534](https://github.com/anefzaoui/misterdownloadmanager/issues/3534)): with
  Chrome's **Ask where to save each file before downloading** on, a download started by another
  extension opened Chrome's window first, and went to MDM only once that window was answered.
  Once three downloads in a row from the same extension went through that window under the
  browser's own names, MDM takes that extension's next ones before the window opens. An extension
  that gives its files names of its own is still waited for, so those names are kept; MDM looks
  again at every fifth download, in case an extension starts to do so.
