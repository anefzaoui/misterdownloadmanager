### Fixed

- **Files behind a form refused with 403** ([#3298](https://github.com/anefzaoui/misterdownloadmanager/issues/3298)):
  when a site takes a form only once, MDM goes on from the address the browser reached. It now
  sends that address the same Referer the browser does: the site alone, not the whole page.
