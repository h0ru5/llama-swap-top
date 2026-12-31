# llama-swap-top

Terminal UI that polls llama-swap servers once a second. README.md documents the endpoints, what each row means and the known limits. CONTRIBUTING.md has the checks to run before you finish and the test layout.

## Layout

- `src/lib.rs`: pure code. Response types, parsers, `ServerState`, `render`. No I/O.
- `src/poll.rs`: all HTTP. One `poll` call refreshes one `ServerState`.
- `src/main.rs`: arguments, one polling thread per server, the draw loop.

A new backend touches `Kind`, `parse_running` (detects the backend from the model's `cmd`), a parser in `lib.rs`, a match arm in `poll`, and `server_lines`.

## Rules

- Call `/upstream/<model>` only for models that `/running` reports as `ready`. llama-swap loads a model on any `/upstream` request, so polling an unloaded one can evict the model someone is using.
- A failing backend is normal, because models unload between two requests. Drop that model's data and carry on. Only a failing llama-swap endpoint sets `ServerState::error`.
- `/api/events` never ends. Read up to the first `inflight` snapshot, then disconnect.
- Rates come from the difference between two polls. Reset them when the slot's task changes or a counter goes down.
- Give new response fields `#[serde(default)]` unless llama-swap-top is useless without them. Server versions differ in what they send.
- llama-swap and llama.cpp share no request ID. Requests pair with slots by age, oldest with oldest.
- A `ponytail:` comment marks a deliberate shortcut and names its limit. Update or remove it when you change that code.
- Fixtures are recorded from real servers and the repository is public. Replace prompts, host names, user paths and IP addresses (use `10.0.0.x`).
- Update README.md when a row, endpoint or option changes.
