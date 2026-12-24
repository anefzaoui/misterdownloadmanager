### Fixed

- **A yt-dlp of yours that is too old for MDM is refused, with the reason**
  ([#2731](https://github.com/anefzaoui/misterdownloadmanager/issues/2731)): one from before
  March 2023, chosen with **Use another program...**, was taken and then stopped every video. MDM
  now says which version it needs, and uses its own copy when such a program was chosen before.
- **A video look-up that fails the way an out-of-date yt-dlp does names the yt-dlp you picked**
  ([#2731](https://github.com/anefzaoui/misterdownloadmanager/issues/2731)), in **Download video
  from a page** and in the browser's video menu, and **Use MDM's own copy** in that window looks the
  page up again with MDM's.
