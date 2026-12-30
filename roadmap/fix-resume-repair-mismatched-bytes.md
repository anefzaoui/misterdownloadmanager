### Done

- Resuming a download whose saved bytes differ from the server's no longer silently repairs or
  starts over: on a validator-less server it offers **Verify all (safe)** (download every saved
  byte again, keeping nothing unchecked) or an explicit, second-confirmed **Repair with unchecked
  bytes (unsafe)** that saves bandwidth but stays unverified unless a checksum confirms it; a
  mismatch without a repair choice stays strict. The state is now locked across processes, and a
  bounded diagnostic report beside it records the failing offset, request/response summary and
  byte checksums without cookies or bodies.
