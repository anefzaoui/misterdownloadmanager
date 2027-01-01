### Changed

- **The Linux AppImage is built with sharun** ([#2742](https://github.com/anefzaoui/misterdownloadmanager/issues/2742)):
  it carries the libraries MDM needs, so it starts on distributions whose own libraries are older
  or missing, while keeping its release name and zsync updates. Its browser helper is a static
  build copied out of the image, so browser integration keeps working on musl systems too.
