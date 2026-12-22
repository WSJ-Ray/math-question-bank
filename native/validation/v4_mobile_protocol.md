# MathBank Link v1: isolated Rust library messages

This source-level slice speaks bounded 4-byte big-endian v1 library frames and
responds with the incoming sequence number. It supports config (version and
filter limits), browse, detail by stable ID or display number, basket inspection,
staged draft, and receipt. It must receive the live device grant separately from
the frame; no grant, wrong device, insufficient scope, unknown actions and
malformed frames fail closed. There is no browser/desktop HTTP endpoint.

The caller supplies an existing current-project SQLite connection and
curriculum version once at session construction. The implementation performs read queries only. Staging
preserves order and zero scores. An accepted operation and its receipt exist
only in the current in-memory session. A repeated request returns the original
receipt; changed input with an accepted request ID conflicts. This experiment
does **not** persist a basket or make it visible in desktop records. The
production implementation will need a durable journal until an unknown result
can be checked after the desktop restarts.

Not wired: component verification, v1 handshake/control, actual device
approval, runtime connection, ACL persistence, durable receipts, asset reads,
edit/paper export/OCR, full curriculum and knowledge-point metadata. Test
fixtures do not represent successful user pairing. No new subprocess or
listener is created by this module. Its test data runs on an in-memory database,
not on a user's desktop library.

Test: `cargo test --locked --manifest-path native/Cargo.toml -p mathbank-api mobile_protocol`.
The independent desktop records front-end check is
[`v4_mobile_drafts_browser.cjs`](v4_mobile_drafts_browser.cjs).
