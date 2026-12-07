### Fixed

- **Android: a queue's start time asks for Alarms & reminders** ([#2476](https://github.com/anefzaoui/misterdownloadmanager/issues/2476)): Android 14 and later don't let an app set an exact alarm until it is allowed in **Settings → Alarms & reminders**, and the start time's alarm was refused without a word, so a queue started only if MDM happened to be open. Setting a start time now says why and opens that setting. Without it, Android opens MDM in the 10 minutes before the start (later while the phone sleeps deeply), and the queue's page says so, with a row that opens the setting.
