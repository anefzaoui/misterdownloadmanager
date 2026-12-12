# Instructions for AI coding agents

These rules apply to any AI assistant or bot (Codex, Copilot, Cursor, Gemini, Claude, Devin and
others) writing code or pull requests for Mister Download Manager. Read
[CONTRIBUTING.md](CONTRIBUTING.md) in full before you start; what follows are the rules agents
most often skip. A pull request that breaks them is not merged.

1. **Screenshots for every visible change, before and after.** If your change touches one pixel
   of what people see (a window, dialog, menu, tooltip, text, icon, colour, spacing, the browser
   add-on, the website, the phone app), the pull request's description must show it: every
   changed window and state, before (main) and after (your branch), light and dark theme, German
   (`de`) and Arabic (`ar`, right to left), the whole window at 1x. A new feature shows every step
   from where it starts to its result. How: [CONTRIBUTING.md#screenshots](CONTRIBUTING.md#screenshots)
   and [tools/shots/README.md](tools/shots/README.md). Only a change with nothing to see writes
   `Screenshots: none (<why>)`. Never claim a visual result you did not capture.
2. **New features start with an issue.** Agree the design in an issue first and link it in the
   changelog entry; don't open a feature pull request on your own design.
3. **Run it for real.** Build it and run the real program the way a person would (a separate data
   folder: `MDM_DATA_DIR`), then write `Verified:` (how you ran it) and `Not verified:` (what you
   couldn't check) in the description. Tests passing is not "verified".
4. **Every visible text goes through `crate::i18n`**; run `python tools/i18n/extract.py` after
   adding one.
5. **Clean room.** No code, artwork, icons, sounds or text from Internet Download Manager or any
   other download manager; never decompile or inspect their files.
6. **Changelog and roadmap.** A change people see adds a `changes/<branch>.md` entry and its
   ROADMAP.md line (CONTRIBUTING.md, "Changelog entries").
7. **Say what you are.** If an AI wrote the pull request, say so in its description.
