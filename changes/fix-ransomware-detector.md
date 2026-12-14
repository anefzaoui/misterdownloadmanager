### Fixed

- **Big downloads no longer frozen by anti-ransomware protection**: MDM saves a download's progress and the download list without the read-then-replace pattern that tools such as Acronis Active Protection take for ransomware, which suspended MDM ("Not responding") a few minutes into large downloads. Each unfinished download now keeps its progress in two small files beside it (`.mdm.json` and `.mdm.alt`), so a crash during a save still resumes.
