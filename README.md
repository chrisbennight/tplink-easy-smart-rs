# tplink-easy-smart

A Rust library and independent protocol reference for TP-Link Easy Smart switches,
under development. [Issue #1](https://github.com/chrisbennight/tplink-easy-smart-rs/issues/1)
tracks coverage across firmware and utility versions.

The [UDP client](docs/transport.md) supports discovery, reads, static
sessions, changes with readback, configuration downloads and
[maintenance actions](docs/transport.md#maintenance-actions). Supply the
static protocol key. [Protected sessions](docs/transport.md#protected-sessions)
with or without a token require a caller-supplied provider. The crate includes no native
provider for the proprietary packet format. The [device profiles](docs/profiles.md) describe the
utility's screen choices. [Firmware transfers](docs/firmware.md) for TL-SG1428PE 3.0 are experimental. Native device checks are pending.

See the [protocol reference](docs/protocol.md) for offline encoders,
field layouts and open operations. Run `cargo test --doc` to exercise
the [reply example](src/lib.rs).

## Local checks

Install [rustup](https://rustup.rs/). Cargo uses the toolchain selected by
`rust-toolchain.toml`. Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```
