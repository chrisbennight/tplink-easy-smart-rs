# Identity and device settings

[Evidence](protocol.md#evidence) comes from the utility's SystemInfoBean,
SystemIpSetBean and LED screen, and community observations on TL-SG108E V6.
The Rust system module decodes synthetic replies and builds changes offline.
Native support, limits and persistence still need testing for each firmware.

## Read records

Types are hexadecimal. Integers use big-endian order. Flags use one byte,
with zero for off and one for on. Keep unknown codes. Missing fields mean
unknown, including when a screen does not apply to a model.

| Type | Value |
|---|---|
| 0001, 0002 | Model and device description, respectively. Read bytes up to the first NUL or end of record. |
| 0003 | Six MAC address bytes |
| 0004, 0005, 0006 | IPv4 address, mask and gateway, four octets each |
| 0007, 0008 | Firmware and hardware text, same format as model |
| 0009 | DHCP flag |
| 000a | One-byte port count |
| 000b | Two-byte management VLAN ID |
| 000c, 000d, 000e | LED, automatic save and factory default flags |
| 000f | Four-byte flash type code |

Send an empty GET record of type 0002 for system information or 0009 for
IP settings. The first can return identity and address fields. The second can
return 0004–0006, 0009 and 000b. Fields present during discovery may be
absent on a direct read. Separate selectors for port count, LED and automatic
save use their own types. Direct 000b returned status -2 on the community
device. Prefer the grouped IP read on models supporting management VLANs.

## Change records

Send one ordered SET bundle for the selected screen. Choose the profile from
known device support before writing. Serialize access and refresh the settings
immediately beforehand. These requests have no known conditional update.

- **Information** uses 0002, 0009, 0004, 0005, 0006. Append a NUL to the
  description. The utility accepts 1–32 ASCII letters, digits or hyphens
  with no leading or trailing hyphen. Keep the description on address changes
  and the addressing settings on renames. Include current address bytes for
  DHCP. Community build 20250710 reports status 3 for incomplete bundles.
- **Management VLAN** uses 0009, 0004, 0005, 0006, 000b. For DHCP send zeros
  in all three IPv4 fields. Retain the current VLAN when changing the address.
  For a VLAN change keep the current addressing mode and any static settings.
  Use an existing VLAN from 1 through 4094 with a working management path.
- **LED** uses 000c with a single flag byte.

The Rust builders conservatively require a contiguous nonzero mask, a unicast
host address and either a zero gateway or another host on the same subnet.
They exclude network and broadcast addresses on subnets larger than two
addresses. Device restrictions may differ. The IP screen interprets status 6,
9 and 10 as invalid address, mask and gateway respectively. It also recognizes
7516 for a missing VLAN, 7517 for a conflict with MTU VLAN mode and 7518 for
a missing matching port VLAN ID.

Read the same screen again to check all written settings. An address or VLAN
change may disconnect management. Rediscover the same MAC on the intended
network before verification. DHCP can take time and may return different IPv4
fields. The comparator expects DHCP enabled and a unicast address, without
establishing a lease or testing persistence. Treat lost replies or failed
verification as uncertain and avoid replaying the write.

## Recovering after an address change

If a change loses its acknowledgement or the old endpoint disappears, do
not send it again. Bind a client to the intended interface on the new
management network. Use [Client::rediscover](../src/client.rs) with that
network's broadcast address and the original MAC. It sends one discovery
and waits for the full window. Repeated replies from one endpoint count
once. Silence or conflicting endpoints leave the outcome unknown.

Discovery is a hint on a trusted network. Before using credentials,
confirm the new endpoint independently. For devices requiring a session,
log in there and use `Session::read`. Otherwise use `Client::read` as in
the Rust example. Read `desired.selector()` and pass the endpoint IP and
fresh reply to `desired.matches_at`. Both the original switch MAC and
the reported IP must match in addition to the intended settings. This
does not clear a pending change in the old session or prove persistence.
