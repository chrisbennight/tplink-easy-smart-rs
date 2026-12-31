# tplink-easy-smart

A Rust library and independent protocol reference for TP-Link Easy Smart switches,
under development. [Issue #1](https://github.com/chrisbennight/tplink-easy-smart-rs/issues/1)
tracks coverage across firmware and utility versions.

## Local checks

Install [rustup](https://rustup.rs/). Cargo uses the toolchain selected by
`rust-toolchain.toml`. Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```
