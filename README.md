# tplink-easy-smart

A Rust library and independent protocol reference for TP-Link Easy Smart switches,
under development. [Issue #1](https://github.com/chrisbennight/tplink-easy-smart-rs/issues/1)
tracks coverage across firmware and utility versions.

The [UDP client](docs/transport.md) supports discovery, reads, static
sessions, changes with readback, configuration downloads and
[maintenance actions](docs/transport.md#maintenance-actions). Supply the
static protocol key to `Client::bind` from your own configuration, including
for initial protected setup. Use an isolated management network. Choose a
[session profile](docs/transport.md#protected-sessions) and
[native offer format](docs/transport.md#native-provider) explicitly.
The [device profiles](docs/profiles.md) describe the
utility's screen choices. [Firmware transfers](docs/firmware.md) for the [utility profiles](docs/firmware-profiles.md) are experimental. Native device checks are pending.

See the [protocol reference](docs/protocol.md) for offline encoders,
field layouts and open operations. Run `cargo test --doc` to exercise
the [reply example](src/lib.rs).

Run `cargo run --locked --example native` for an [offline example](examples/native.rs).
For UDP, use a Tokio 1 runtime with networking and timers enabled.
A current-thread `#[tokio::main(flavor = "current_thread")]` application
needs Tokio features `rt`, `macros`, `net` and `time`. See
[third-party notices](THIRD-PARTY-NOTICES.md) for attribution.

## Python

The [Python bindings](python/README.md) handle discovery, polling, and port and PoE control. Releases include Linux wheels for Alpine and glibc on x86_64 and aarch64.

## Local checks

Install [rustup](https://rustup.rs/). Cargo uses the toolchain selected by
`rust-toolchain.toml`. Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```
