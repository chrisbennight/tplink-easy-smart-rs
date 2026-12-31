# Working on tplink-easy-smart

- Keep wire decoding independent of network access. Use synthetic or sanitized
  fixtures in CI. Keep vendor binaries and raw captures out of the repository.
- Record model, firmware, source and observed behavior when documenting a
  protocol variant. Distinguish a utility implementation from a verified reply.
- Run the [local checks](README.md#local-checks). Commit Cargo.lock changes
  alongside dependency changes.
