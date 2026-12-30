### Changed

- **Resuming a download whose saved bytes differ from the server's now stops with a clear
  mismatch and offers an explicit repair choice instead of silently repairing or sampling the
  file:** when the server gives no ETag, date or checksum and the saved bytes fail the overlap
  check, the app asks how to proceed. **Verify all (safe)** (the default) downloads every saved
  byte again, so nothing unchecked is kept and the result is recorded as verified. **Repair with
  unchecked bytes (unsafe)** is a second-confirmed opt-in: it keeps sampled good bytes and
  fetches only detected damage and missing ranges to save bandwidth, but marks the result
  unverified unless a checksum confirms it. Cancel leaves the part file, state and error as they
  were.
- **The command line has explicit repair choices:** `resume --repair safe|unsafe` repairs before
  continuing; `repair <state>` inspects a state and accepts `--unsafe` and `--checksum`. A
  mismatch without `--repair` stays strict and prints both choices. JSON output includes
  `repair_offer` on a mismatch and `repair_unverified` on an unverified completion.
- **Repair states are protected from concurrent writers:** downloads, resumes and repairs take an
  exclusive cross-process lock in the system temp folder, keyed by the state path; a second
  writer stops with "in use" rather than racing the state.
- **Unsafe repair keeps strict guards:** states with validators or digests, another version at a
  new address, or more than 25% sampled differences are refused instead of salvaged.
- **Mismatch diagnostics:** a mismatch writes a small bounded `<state>.diag.json` beside the state
  with the failing byte offset, segment cursor, request ranges, response status/range/length/
  validator headers, HTTP version, connection id, exact peer IP/port, bytes read, response
  checksum and recent events. Cookies, authorization headers and response bodies are never
  included, and a normal successful download writes no report.
- **Reconnect corruption investigation:** truncation/reconnect harness coverage was added for
  concurrent validator-less connections; bounded probes and captured logs point to an external
  CDN/network body-shift under connection loss rather than an MDM write bug. Strict overlap
  detection remains the final guard and now offers the safe full re-download or explicit unsafe
  salvage. See `docs/reconnect-corruption.md`.
