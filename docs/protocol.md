# Easy Smart switch protocol reference, draft 0.2

This document describes unpacked read and discovery replies. See the
[UDP transport](transport.md) for static discovery, sessions, reads,
verified changes, [backup fragments](transport.md#configuration-downloads)
and [maintenance actions](transport.md#maintenance-actions).
[Protected sessions](transport.md#protected-sessions) accept the [native provider](transport.md#native-provider) or a custom implementation.
A type identifies a setting or table. The operation determines how to interpret its value.

## Evidence

- **Community.** [escp-go at b1cdc4a](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md)
  describes framing and settings on TL-SG108E V6 builds 20230218 and 20250710.
  Its [compatibility notes](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/README.md#compatibility)
  leave earlier login variants open.
- **Utility.** Static inspection of [Easy Smart Configuration Utility 1.3.20.0](https://static.tp-link.com/upload/software/2025/202504/20250408/Easy%20Smart%20Configuration%20Utility%20v1.3.20.0.exe.zip)
  found TL-SG1428PE 3.0 in `SwitchType`. The Java classes
  `PoeConfigBean`, `PoeConfigController` and `transfer.TLV` give request
  types, field order and byte order. The [utility guide](https://static.tp-link.com/upload/manual/2025/202510/20251023/1910013735_Easy%20Smart%20Configuration%20Utility_UG_1022.pdf)
  describes user operations. A screen or batch workflow can use several messages.
- **Firmware.** [TL-SG1428PE 3.0, 1.0.0 Build 20221012 Rel.50168](https://www.tp-link.com/us/support/download/tl-sg1428pe/)
  contains HTTP and TSDP service names. Its web display function `printSpanStr`
  supplies the power units and codes below. Web observations confirm separate
  administrative and delivery states. Native UDP behavior on this build still
  needs verification.

## Framing

The utility and community client use UDP 29808 at the switch and 29809 at
the client. The utility’s `transfer.PacketHead` and the [community packet codec](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/internal/wire/packet.go)
use a 32-byte header. All multibyte fields use big-endian order.

| Offset | Bytes | Read and discovery replies |
|---|---|---|
| 0 | 1 | Version 1 |
| 1 | 1 | Operation 2 replies to both discovery (0) and read (1) |
| 2 | 6 | Switch MAC address |
| 8 | 6 | Host MAC address |
| 14 | 2 | Request sequence |
| 16 | 4 | Signed device status, zero for success |
| 20 | 2 | Unpacked packet length including header and end marker, excluding padding |
| 22 | 2 | Fragment field |
| 24 | 8 | Left uninterpreted by the read decoder |

Match the sequence and, for a known device, its switch MAC before attributing a
result. For discovery the responder can vary. Check the network source separately.
A successful reply may contain only the end marker after the header.

The utility labels offset 22 “fragment offset”. The community client observed
a 1 when more backup packets followed and 0 on the last packet. Reject nonzero
values for single-packet operations. Zero alone cannot distinguish a final
fragment from a complete reply. Keep multipart operations such as backup separate.

A type-length-value record (TLV) has a two-byte type, a two-byte unsigned
value length and exactly that many value bytes.
Preserve repeated types in order, including unknown records.
A final empty record of type `ffff` ends the payload. A partial header or
value, missing marker, nonempty marker or data after the marker is a framing
error. A known type with a different length needs a separate layout.

## Interpreting status

Keep the signed status from a matched, well-formed reply with the operation,
record types and firmware version. For example, `ff ff ff fe` at offset 16
means −2. The [community observations](#evidence) on TL-SG108E V6 include
these refusals. Status numbers are decimal and record types are hexadecimal.

| Request | Status | Observed condition |
|---|---|---|
| GET 000b | −2 | Direct management VLAN query on this model |
| GET 1100, 1102 and 1101 together | 1 | Multiple types in one query |
| SET 1200 | 4 or 7415 | Member outside the group's port range or a single member, respectively |
| SET 1200 | 7205 or 7206 | Member is the mirror destination or a mirrored source, respectively |
| SET 2101 | 7503 | Port group 9 on an eight-port device |
| SET 2201 | 7505 | Adding a VLAN when the table already contained 32 entries |

Codes 4 and 7503 occurred with valid credentials. Neither a rejection nor a
timeout reliably distinguishes session expiry from another login. The
[utility guide](#evidence) describes a return to the home screen after
more than 600 idle seconds. This establishes only client behavior.
[ErrSwitchInUse](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/errors.go)
is a local check in the Go client. Avoid clearing sessions or repeating a
write based on these signals. Follow the [post-send checks](transport.md#static-sessions-and-verified-changes).

## Operation inventory

Types are hexadecimal. The sources above describe candidate operations,
including variants across devices. **Decoded** means a synthetic read fixture
passes. The [transport](transport.md) has loopback tests. Native hardware
checks for reads, writes, limits, errors and persistence are pending.
Open entries make no claim about device support.

| Family | Types or workflow | Read status | Change or action to verify |
|---|---|---|---|
| System | Discovery, identity, capabilities, sessions | [Discovery and static login tested on loopback](transport.md#static-sessions-and-verified-changes), [utility profiles](profiles.md) | [Account replacement](transport.md#account-replacement) tested on loopback. [Token and tokenless exchanges](transport.md#protected-sessions) tested with the native provider on loopback. Release requires the protected token profile. Hardware compatibility remains unverified. |
| Device | 0001–000f | [Decoded](system.md) | [Offline changes](system.md#change-records) for name, address, DHCP, management VLAN and LED. [Manual save](transport.md#maintenance-actions) awaits acknowledgement. Persistence is unverified. |
| Ethernet | 1000, 1200, 4100 | [Decoded](switching.md) | [SET records and readback](switching.md#ethernet-and-multicast-changes) for ports, flow control, aggregation and mirroring |
| Statistics | 4000 | Decoded | [Clear counters](maintenance.md) separately from polling |
| Multicast and loops | 1100–1102, 4300 | [Decoded](switching.md) | [SET records and readback](switching.md#ethernet-and-multicast-changes) for IGMP, report suppression and loop prevention |
| VLAN | 2000, 2100–2102, 2200–2209 | [Decoded](switching.md) | [Offline SET and readback](switching.md#vlan-changes) for modes, membership, tags, PVIDs and management |
| Traffic | 3000–3001, 3100–3101, 3200 | [Decoded](switching.md) | [Offline SET and readback](switching.md#traffic-changes) for QoS, priority, bandwidth and storm control |
| Power over Ethernet (PoE) | 3500, 3600 | [Decoded](poe.md) | Budget, port enablement, priority and limit encoded offline |
| PoE recovery and extend | 3700, 3800, 3900 | [Decoded](poe.md) | Global and per-port recovery and extended range encoded offline |
| Maintenance | 0300, 0301, 0305, 0500, 0900, 4200 | [Backup fragments and cable results decoded](maintenance.md) | [Maintenance actions](transport.md#maintenance-actions) with matched acknowledgements. Device effects remain unverified. |
| Firmware | 0600 and HTTP upload | Identity and build checked on loopback | [Single and serial batch firmware upgrades](firmware.md) across the [utility profiles](firmware-profiles.md). Hardware validation remains open. |

Use the [device profiles](profiles.md) and [switching variants](switching.md#utility-variants)
to distinguish SG1016DE VLAN and SG108E QoS workflows. Record the model,
revision, firmware, utility version, direction and result for each hardware check.

## Ethernet statistics (4000)

Each 19-byte value starts with one byte each for port, administrative state
and link speed code. Four unsigned 32-bit packet counts start at offsets
3, 7, 11 and 15 for transmitted good, transmitted bad, received good and
received bad packets respectively. On the community profile, state 1 means
enabled. Link codes 0–6 denote down, automatic, 10 Mbps half and full duplex,
100 Mbps half and full duplex, and 1 Gbps full duplex, in order.

In Monitoring, the [utility guide](#evidence) says frames longer than
1518 bytes and shorter than 10000 bytes can count as both good and bad.
Adding the counters can overcount traffic. Start a fresh baseline after
a [clear](maintenance.md) or unexplained decrease. A decrease alone cannot
distinguish a reset from 32-bit wraparound.

## PoE budget (3500) and port readings (3600)

The utility requests 3600 and accepts both types in the reply. Independent
3500 reads remain unverified. A 10-byte budget holds five two-byte values
in tenths of a watt, in order of limit, minimum, maximum, used and remaining.

| Port value offset | Bytes | Meaning on the firmware profile |
|---|---|---|
| 0 | 1 | Port number |
| 1 | 1 | PoE permission, 0 disabled or 1 enabled |
| 2 | 1 | Priority, 0 high, 1 middle or 2 low |
| 3 | 2 | Configured power limit code |
| 5 | 2 | Delivered power in tenths of a watt |
| 7 | 2 | Current in milliamps |
| 9 | 2 | Voltage in tenths of a volt |
| 11 | 2 | Detected device class code |
| 13 | 1 | Delivery state |

Both class fields use 40, 70, 154 and 300 for classes 1–4. Code 330 means
automatic in the limit field and class 0 in the device field. The web UI
showed no class for 331 on idle ports. Delivery states 0–9 mean off, starting,
on, overload, short circuit, nonstandard device, high voltage, low voltage,
hardware fault and overtemperature. Preserve unknown codes. An enabled port
can be idle.

### Worked example

Synthetic 68-byte reply to sequence 7, with a two-line header, two records
and the end marker. Values are hexadecimal.

```text
01 02 020000000001 020000000002 0007
00000000 0044 0000 0000000000000000
3500 000a 09c4 000a 09c4 005b 0969
3600 000e 18 01 02 012c 0025 0045 021c 014a 02
ffff 0000
```

The budget is 250 W with 9.1 W used and 240.9 W remaining. Port 24 has low
priority and a class 4 limit. It delivers 3.7 W at 54.0 V and 69 mA to a
class 0 device.
