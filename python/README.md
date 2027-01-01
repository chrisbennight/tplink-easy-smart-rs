# tplink-easy-smart for Python

Synchronous Python bindings around the Rust library in this repo for reading and controlling TP-Link Easy Smart switches. Built for a Home Assistant integration that polls port and PoE status.

## Install

Linux wheels for x86_64 and aarch64 are attached to each [release](https://github.com/chrisbennight/tplink-easy-smart-rs/releases). They require Python 3.14 or newer. Grab the `musllinux` wheel for Alpine (including Home Assistant containers), or `manylinux` for glibc systems. This package is not on PyPI.

```sh
pip install https://github.com/chrisbennight/tplink-easy-smart-rs/releases/download/v0.2.1/tplink_easy_smart-0.2.1-cp314-abi3-musllinux_1_2_x86_64.whl
```

## Read PoE status

```python
from tplink_easy_smart import Switch

switch = Switch(
    "192.0.2.10",
    "02:00:00:00:00:02",
    interface="192.0.2.20",
    interface_mac="02:00:00:00:00:01",
    static_key=protocol_key,
    username="admin",
    password=password,
    session="static",
)

snapshot = switch.read()
for port in snapshot.poe_ports or []:
    print(port.port, port.enabled, port.status, port.power_w)

switch.set_poe_port(3, enabled=False)
```

You have to supply your own protocol key—none is shipped with this package. You also need to pick the `session` type (`static`, `token`, or `tokenless`) and pass an `offer` for the latter two. Check the [session notes](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md#protected-sessions) to see which firmware expects what; the library will not try to guess. If you don't have the switch's MAC address handy, `discover()` will list switches on the network.

See the [type file](tplink_easy_smart.pyi) for every method and field.

## How calls behave

- Every call opens a socket and session, does its work, and closes them when done. The GIL is released while waiting, and calls within the same process take turns because they share a UDP port.
- If a switch doesn't have a table, that field is `None`. Because the first `read()` checks which tables exist, it can be slower. The `Switch` instance remembers what it finds, so create a new one if you want it to check again.
- Once that first read is done, a table that answered before going silent raises `SwitchTimeoutError`.
- Settings that share a record are read first so any you leave out are kept. Switch-wide PoE recovery on/off, extended range, and the LED have nothing else to keep, so they are sent directly. Every setting change is sent once and read back. `SwitchTimeoutError` on a change means it was never sent; `UnconfirmedError` means the switch may or may not have applied it, so call `read()` to check. If the switch refused the change, `status` holds the code.
- Choosing a fixed 10 or 100 Mbps speed without setting flow control turns flow control off.
- `LoginError` means the switch rejected the login. In a tokenless session, reads don't test the password, so call `check_login()` to test it without changing anything. Otherwise, a wrong password won't show up until the first change, as an `UnconfirmedError` with a `status`.

## Limits

- Everything here is based on protocol research and simulated switches; PoE over UDP hasn't been confirmed on real hardware.
- Switches count packets rather than bytes, so traffic in Mbps is not available.
- The protocol's protection is weak, so only use it on a trusted management network.
- The client needs to be on the same network segment as the switch or behind a UDP broadcast relay—see the [network requirements](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/transport.md#network-requirements).
- Only one program on a host can use UDP port 29809 at a time.
- If token session setup succeeds and the login is then refused, the switch may ignore older tools until the next successful call or a restart.

## License

MIT. Each wheel includes a `licenses` folder with the license texts for this package, the Rust packages and standard library compiled into it, and (in `musllinux` wheels) the Zig and LLVM code linked in.
