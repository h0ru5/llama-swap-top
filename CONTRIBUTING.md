# Contributing

Bug reports and pull requests are welcome. For a larger change, such as a new backend, open an issue first so we can agree on what it should show.

## Bug reports

Include the output of `llama-swap-top --version`, your llama-swap version, and the backend involved (llama.cpp, vLLM, ComfyUI, Strata).

If a row looks wrong, the raw response helps most, for example:

```sh
curl http://localhost:8000/running
curl http://localhost:8000/upstream/<model>/slots
```

These responses can contain prompts, IP addresses, file paths and API keys passed on a command line. Remove them before you post.

## Pull requests

You need Rust 1.88 or newer. CI runs these checks, and they should pass locally first:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

A change in behavior needs a test. The tests run offline, so you don't need a llama-swap server:

- `tests/core.rs` covers parsing and rendering. It draws the UI into a buffer and checks the text.
- `tests/poll.rs` polls a fake llama-swap on a local port.
- `tests/cli.rs` runs the binary.

Fixtures in `tests/fixtures/` are responses recorded from real servers. If you add one, replace prompts, host names, user paths and IP addresses first.

[AGENTS.md](AGENTS.md) describes the code layout and the rules that are easy to break. It is written for coding agents but is just as useful to people.

## Releases

For maintainers: set `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, commit, then push a matching tag such as `v0.2.0`. The release workflow builds the binaries and creates the GitHub release.

## License

Contributions are licensed under the [MIT License](LICENSE).
