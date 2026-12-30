# Reconnect corruption after connection loss

## What happens

Some large downloads from a CDN edge stopped with `the file changed on the server` after
connection drops. The server sent range answers without ETag, Last-Modified or digest. The log
showed repeated:

- `Connection ... was lost while receiving data (end of file before message length reached); retrying`
- `An existing connection was forcibly closed by the remote host` and DNS failures
- followed by a mismatch (`the file changed on the server`) or an overlap failure.

One damaged part had a localized byte shift relative to the server's copy. A second independent
copy was byte-identical, and the full volumes were stable. That pattern is a shifted body, not a
planner split or a wrong range start written by MDM.

## Bounded findings

- 96 live range probes (8 and 32 concurrent HTTP/1.1 requests) against the CDN matched the local
  known-good bytes. No server-wide offset error appeared under normal concurrency.
- The fault-injection test `reconnect_truncation_without_validators_keeps_known_bytes` in
  `crates/engine/tests/e2e.rs` downloads a known file through truncated ranged answers, two
  validator-less edge copies and concurrent reconnects. It asserts the final file matches byte
  for byte and that ranged connections reconnected and restarted after truncation.
- Existing tests cover garbled ranges (`a_finished_files_damaged_range_comes_again`,
  `a_damaged_range_is_never_taken_from_another_version`) and reconnects (`survives_drops_and_503s`).
  None reproduces an MDM write-path corruption.
- A mismatch now writes `<state>.diag.json` with the failing byte offset, segment cursor, request
  ranges, response status/range/length/validator headers, HTTP version, connection id, the exact
  peer IP and port, bytes read, an FNV-64 of the response body, and recent reset/retry events. It
  omits cookies, authorization headers and bodies and keeps at most 64 responses, 8 mismatches
  and 24 events. Per-response peer IPs show whether DNS moved a download between CDN edge
  addresses during the failure.

## Conclusion

The evidence points outside MDM's planner and write path: the CDN/edge or an intermediary can
deliver a body whose bytes are shifted or otherwise inconsistent after a connection loss or across
the reuse of HTTP/1.1 connections. The exact CDN-side mechanism was not reproduced here and would
need server-side capture at the edge. MDM's overlap comparison is what detects the shift instead of
saving a silently corrupted part.

## Mitigation and user guidance

- Strict resume remains the default: a mismatch stops rather than accepting sampled bytes.
- **Verify all (safe)** is the default repair: it downloads every saved byte again, so damaged or
  shifted bytes cannot survive unless the CDN serves the same wrong bytes again. It costs up to
  one full file of traffic, like a Redownload.
- **Repair with unchecked bytes (unsafe)** is an explicit, second-confirmed bandwidth saving; it
  fetches only detected damage and missing ranges and stays **Unverified** unless a checksum
  confirms the file. It is not the default.
- Supply a checksum with **Verify checksum…** or `--checksum` when the site publishes one: a
  matching checksum clears Unverified; a mismatch stops and keeps the data.
- If the same file keeps failing, save the generated `<state>.diag.json` (it contains no
  credentials or bodies) with the request to the CDN operator or MDM's issue tracker.
