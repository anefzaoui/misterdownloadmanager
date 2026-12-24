### Fixed

- **Threads: a post's video downloads instead of its page** ([#2730](https://github.com/anefzaoui/misterdownloadmanager/issues/2730), from [discussion #3556](https://github.com/anefzaoui/misterdownloadmanager/discussions/3556); thanks to [@worldwide22](https://github.com/worldwide22)): the address of a Threads post given to **Add URL** (on a phone, **Add a link** or Share) opens **Download video**, which finds the post's video and names it after the post's text. yt-dlp can't read Threads, so MDM reads a public post's page itself. A post with several videos isn't offered yet.
