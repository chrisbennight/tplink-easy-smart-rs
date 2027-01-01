# tplink-easy-smart

`tplink-easy-smart` lets you monitor and control TP-Link Easy Smart switches over your local network from either Rust or Python. It speaks the same UDP protocol as TP-Link's own Easy Smart Configuration Utility. That means your program can read port counters, run a cable test, update a VLAN, or turn off a PoE port directly, without opening the utility or the switch's web page.

## What it can do

| Area | In Rust | In Python |
| --- | --- | --- |
| **Finding switches** | Locate switches with broadcast discovery, or find a switch again by its MAC address after its IP address changes | Discovery |
| **Ports** | Read link state, speed, flow control, and good and bad packet counters. Turn ports on or off and configure speed and flow control | Same |
| **Cable tests** | Test a single port to detect an open, shorted, or crossed cable | Same |
| **Switching** | 802.1Q, port-based, and MTU VLANs, PVIDs (the default VLAN of each port), link aggregation, port mirroring, QoS, bandwidth limits, storm control, IGMP snooping, and loop prevention | Not available |
| **PoE** | Read per-port power, voltage, current, class, and status, plus the total budget. Set power, priority, limits, extended range, and auto-recovery | Same |
| **The switch itself** | Model, firmware, name, IP settings, management VLAN, and LEDs | Read model, firmware, name, and IP settings. Read and set LEDs |
| **Configuration files** | Download and restore configuration files | Not available |
| **Maintenance** | Save settings, restart, clear counters, factory reset, and replace the login | Restart and clear counters |
| **Firmware** | Single and batch upgrades, [experimental](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/firmware.md) | Not available |

The features a particular switch supports depend on its model and firmware.

### Changes are checked

Every setting change follows a straightforward pattern: the library sends the update once, reads the setting back from the switch, and compares the two. If the reply is lost or does not match what you sent, you get an "unconfirmed" error, and nothing is retried behind your back. When you change the switch's IP address, you find it again by its MAC address and verify the change there. Maintenance actions such as a restart work differently, as they only report that the switch accepted the request.

### Online and offline

In Rust, changing settings is split into two steps. First, typed builders assemble the change without touching the network. Then `Session::change` sends it and checks the result. The record encoders and decoders also work on their own, which comes in handy for tests and for replies you have already unpacked. Looking up a [device profile](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/profiles.md), validating a firmware file, and comparing two configuration downloads are offline only.

## Install

This library is not published on crates.io or PyPI. You can download it from the [releases page](https://github.com/chrisbennight/tplink-easy-smart-rs/releases).

### Rust

Download and unpack the released crate inside your project:

```sh
curl -fLO https://github.com/chrisbennight/tplink-easy-smart-rs/releases/download/v0.2.1/tplink-easy-smart-0.2.1.crate
mkdir -p vendor
tar -xzf tplink-easy-smart-0.2.1.crate -C vendor
```

Then add the crate and Tokio to your `Cargo.toml`:

```toml
[dependencies]
tplink-easy-smart = { path = "vendor/tplink-easy-smart-0.2.1" }
tokio = { version = "1", features = ["macros", "net", "rt", "time"] }
```

A Cargo `git` dependency does not work at the moment. This repository uses SHA-256 commit hashes, and current Cargo versions cannot fetch them.

### Python

The Python package requires Python 3.14 or newer on Linux, for either x86_64 or aarch64. Choose the `manylinux` wheel for glibc systems such as Debian, or the `musllinux` wheel for Alpine:

```sh
pip install https://github.com/chrisbennight/tplink-easy-smart-rs/releases/download/v0.2.1/tplink_easy_smart-0.2.1-cp314-abi3-manylinux_2_28_x86_64.whl
```

## Examples

Both examples require the protocol's static key. The library does not include it, so you need to supply it yourself. In the examples below, it is read from an environment variable. Replace the addresses and login credentials with your own before running them.

### Rust

This example reads the packet counters for each port and then turns on loop prevention:

```rust
use std::{env, error::Error, time::Duration};
use tplink_easy_smart::{
    Reading, Record,
    client::{Client, Device, Session},
    switching::Change,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let wait = Duration::from_secs(3);
    let key = env::var("EASY_SMART_KEY")?;

    // The address and MAC of this computer's interface facing the switch.
    let interface = "192.0.2.20:29809".parse()?;
    let mut client = Client::bind(interface, [2, 0, 0, 0, 0, 1], key.as_bytes())?;

    let switch = Device {
        address: "192.0.2.10:29808".parse()?,
        mac: [2, 0, 0, 0, 0, 2],
    };
    let mut session =
        Session::login(&mut client, switch, c"admin", c"example-password", wait).await?;

    // Record type 4000 holds the packet counters, one row per port.
    let counters = Record {
        kind: 0x4000,
        value: &[],
    };
    let packet = session.read(&mut client, &[counters], wait).await?;
    for record in packet.reply()?.records {
        if let Reading::Ethernet {
            port,
            tx_good,
            rx_good,
            rx_bad,
            ..
        } = record.reading()?
        {
            println!("port {port}: {tx_good} sent, {rx_good} received, {rx_bad} bad");
        }
    }

    // Send one change, read it back, and fail unless the switch reports it.
    let change = Change::loop_prevention(true);
    let (records, readback) = (change.records(), [change.selector()]);
    session
        .change(&mut client, &records, &readback, wait, |reply| {
            change.matches(reply)
        })
        .await?;
    println!("loop prevention is on");
    Ok(())
}
```

When run against a simulated three-port switch, it prints:

```text
port 1: 48210 sent, 51877 received, 0 bad
port 2: 9034 sent, 8120 received, 17 bad
port 3: 0 sent, 0 received, 0 bad
loop prevention is on
```

You can find this program in [`examples/switch.rs`](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/examples/switch.rs), so CI compiles it. To try the library without a switch at all, run `cargo run --locked --example native`, which [encrypts and decrypts a packet offline](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/examples/native.rs).

### Python

This script checks every port's link state, runs a cable test, and updates a port:

```python
import os

from tplink_easy_smart import Switch

switch = Switch(
    "192.0.2.10",
    "02:00:00:00:00:02",
    interface="192.0.2.20",
    interface_mac="02:00:00:00:00:01",
    static_key=os.environ["EASY_SMART_KEY"].encode(),
    username="admin",
    password="example-password",
    session="static",
)

for port in switch.read().ports:
    print(f"port {port.port}: {port.link}")

result = switch.cable_test(3)
print(f"cable on port 3: {result.condition}")

switch.set_port(3, speed="auto", flow_control=True)
```

For PoE, error handling, and details on how calls behave, see the [Python guide](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/python/README.md).

## Before you connect

- **Same network segment.** Switches may reply by broadcast, so run your program on the same network segment as the switch. Traffic uses UDP ports 29808 and 29809. See the [network requirements](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md#network-requirements) for details. Because the protocol's encryption is weak, keep it on an isolated management network.
- **Pick a session type.** Different firmware versions log in differently. You choose the session type explicitly, and the library never guesses or switches between them. The [session notes](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md#protected-sessions) list which firmware each type is known from.

| Session | Rust | Python |
| --- | --- | --- |
| Static, the older login | `Session::login` | `session="static"` |
| Protected, with a token | `Session::login_protected` | `session="token"` |
| Protected, without a token | `TokenlessReader::open` | `session="tokenless"` |

Using either protected type requires an offer format to define the layout of the key exchange message. In Rust, pass an `OfferFormat` into `NativeProtection::new`; in Python, set `offer` to `"go-short"`, `"fixed-short"`, or `"fixed-long"`. See the [format table](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md#native-provider) to find out which project each option comes from.

## Status

Direct reads over a static session have worked on a physical TL-SG1428PE (hardware 3.0, firmware 1.0.0 Build 20221012 Rel.50168). As far as we know, discovery by broadcast, setting changes, and the protected sessions have not been confirmed on a physical switch. Those parts are tested against simulated switches and follow TP-Link's utility and other open-source clients. Firmware transfers are experimental. [Issue #1](https://github.com/chrisbennight/tplink-easy-smart-rs/issues/1) tracks hardware coverage, and results from other models are welcome there.

## Other projects

Several other projects speak this same UDP protocol, and one of them may be a better fit for what you need.

| Project | Language | Good at |
| --- | --- | --- |
| [escp-go](https://github.com/davidlukac/escp-go) | Go | Reads and changes verified on a physical TL-SG108E V6, rules that block risky changes, a fake switch for your tests, and detailed [protocol notes](https://github.com/davidlukac/escp-go/blob/main/PROTOCOL.md) |
| [terraform-provider-tplinkeasysmart](https://github.com/davidlukac/terraform-provider-tplinkeasysmart) | Go, used from Terraform or OpenTofu | Managing switch settings as code, built on escp-go |
| [tplink-escp](https://github.com/1-TB/TPLinkSwitchLibrary) | TypeScript | Node.js programs with broad coverage, including PoE and cable tests, tested on a physical TL-SG1024DE V7 |
| [smrt](https://github.com/philippechataignon/smrt) | Python | Reading settings and editing 802.1Q VLANs from the command line, using the older login |
| [tplink-easysmart](https://github.com/markpash/tplink-easysmart) | Go and Perl | Research into the TL-SG108E V6, its firmware format, and recovery, along with a Go client and command-line tool |

This library is a good fit if you want:

- **Rust and Python from a single codebase**, with typed readings and setting changes.
- **Wide feature coverage.** PoE, cable tests, configuration restore, and firmware transfers are all included. By comparison, escp-go leaves out configuration restore and firmware transfers on purpose.
- **Setting changes checked for you.** With escp-go, reading most settings back is left to your program, although its Terraform provider handles that for you.
- **No hidden retries or fallbacks.** Each change is sent once over the session type you chose. By contrast, escp-go can repeat a change that gets no answer, and tplink-escp can try several session types for you, which may be just what you want.

If you have a TL-SG108E V6 and want changes already proven on hardware, start with escp-go or its Terraform provider.

## Documentation

- [Connections, sessions, and changes](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md)
- [Protocol reference](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/protocol.md), including its evidence and open questions
- Settings: [switching](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/switching.md), [PoE](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/poe.md), [the switch itself](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/system.md), and [the login](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/account.md)
- [Maintenance, cable tests, and configuration files](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/maintenance.md)
- [Device profiles](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/profiles.md), [firmware transfers](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/firmware.md), and [firmware profiles](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/firmware-profiles.md)

To browse the Rust API documentation locally, run `cargo doc --open` in a checkout. For Python, see the [type file](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/python/tplink_easy_smart.pyi).

## Local checks

Install [rustup](https://rustup.rs/). Cargo picks up the toolchain specified in `rust-toolchain.toml`. Run these checks from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
```

## License and credits

Licensed under [MIT](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/LICENSE). The protected session code is adapted from escp-go and uses public parameters published by tplink-escp. Full details are in the [third-party notices](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/THIRD-PARTY-NOTICES.md).

This is an independent project and is not affiliated with TP-Link.
