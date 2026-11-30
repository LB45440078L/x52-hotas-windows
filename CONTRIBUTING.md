# Contributing

## Building and testing

Prerequisites: Rust (stable, MSVC toolchain), Visual Studio Build Tools with the
C++ workload and the Windows 10/11 SDK, Node.js 20+ (only for the Tauri CLI).

```bash
cargo build --workspace          # everything except the bundle
cargo test -p x52-core           # unit tests, no device needed
cargo run -p x52-cli -- status   # talk to a running service
```

Live hardware tests are opt-in:

```bash
X52_TEST_HARDWARE=1 cargo test -p x52-core --test hardware -- --nocapture
```

## Commits

[Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`,
`docs:`, `test:`, `refactor:`, `build:`, `chore:`. One logical change per
commit; the body explains *why*, not what.

## Code style

- `cargo fmt` and `cargo clippy -- -D warnings` must be clean.
- `// SPDX-License-Identifier: BSD-3-Clause` header on every source file.
- Keep `x52-core` free of Windows-only APIs where a platform-neutral path is
  possible: it holds the protocol, the profile model and the engine, which must
  stay unit-testable without a device.
- `unsafe` is confined to the `win` modules and must carry a `// SAFETY:`
  comment explaining the invariant.

## Protocol changes

Read `docs/PROTOCOL.md` first. Two rules learned the hard way on the Linux side:

1. MFD appends need a gap between transfers on Logitech firmware; never remove
   the pacing in the transport.
2. A control transfer returning success only means the USB stack accepted the
   packet. Verify against a real unit before claiming it works.

## Architecture rules

- Only `x52-service` touches hardware. The GUI and CLI go through the IPC client.
- Input injection happens in the user session (`x52-gui`), never in the service:
  Session 0 isolation means `SendInput` from the service would be a no-op.
- Anything that changes hardware behaviour belongs behind the `Transport` trait so
  it can be asserted with a recording transport in tests.
