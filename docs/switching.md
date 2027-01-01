# Switching records

The [framing reference](protocol.md#framing) defines the envelope. Types below
are hexadecimal. Each field is one byte unless a width follows in parentheses.
Multi-byte numbers are big-endian. Port 1 is the low bit in a 32-bit port
mask. Keep unknown codes and report absent rows separately from zero values.

These layouts follow the [community protocol notes](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md#settings-tlvs)
for TL-SG108E V6 builds 20230218 and 20250710. The
[second client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
reports testing on TL-SG1024DE V7 build 20230616 and parses the optional
management records for port-based and tagged VLANs. In the
[utility](protocol.md#evidence), `VlanMTUBean` requests 2000 and accepts
2204 and 2205 with the reply. This is client evidence. Our checks are
synthetic. Verify each device separately.

Request one type with an empty value per read. A table can repeat its type
once per row. A switch may supply additional types with that reply. For
example, 1100 can include 1102, 2100 can include 2101 and 2102, and 2201
can include 2200 and 2203. Request group entries and PVIDs separately.

| Type | Read value in order |
|---|---|
| 1000 | Port, enabled, aggregation group (0 for none), configured and actual [speed](protocol.md#ethernet-statistics-4000), configured and actual flow control |
| 1100, 1102 | IGMP snooping and report suppression flags respectively |
| 1101 | Zero or more groups per record, each with IPv4 address (4), VLAN ID (2), member mask (4) |
| 1200 | Aggregation group, member mask (4) |
| 2000 | MTU VLAN enabled, uplink port |
| 2100, 2102 | Port-based VLAN mode and group limit respectively |
| 2101 | Group ID, member mask (4) |
| 2200, 2203 | 802.1Q mode and table capacity respectively |
| 2201 | VLAN ID (2), member mask (4), tagged mask (4), name bytes to first NUL or end |
| 2202 | Port, default VLAN ID (2) for untagged ingress, also called PVID |
| 2204, 2205 | MTU VLAN management enabled and management port mask (4) respectively |
| 2206, 2207 | Port-based management enabled and management port mask (4) respectively |
| 2208, 2209 | Tagged management enabled and management VLAN ID (2) respectively |
| 3000 | Quality of service mode, 0 port priority, 1 802.1p, 2 DSCP or DSCP and 802.1p by model |
| 3001 | Port, traffic priority (0–3) |
| 3100, 3101 | Ingress or egress port, flag, rate in kbps (4), zero for unlimited |
| 3200 | Port, flag, unknown unicast, multicast, broadcast, rate in kbps (4) |
| 4100 | Enabled, mirror destination, ingress source mask (4), egress source mask (4) |
| 4300 | Loop prevention enabled |

The Go client treats the flag byte of rate reads as reserved. The second client
uses it as an enable flag. Preserve it without inferring a common policy. The
[Go IGMP reader](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/igmp.go)
accepts several ten-byte groups in one record.

For example, the synthetic record `2201 000c 012c 00000005 00000004 7800`
describes VLAN 300 named x with ports 1 and 3 as members. Only port 3 is
tagged. Check membership before interpreting a tag bit.

## Utility variants

In utility 1.3.20.0 the SG1016DE VLAN controllers use the shared MTU,
port-based and tagged beans. They request 2000, 2100 and 2200 respectively.
Check the replies for optional management settings (2204–2209). The
SG108E QoS screen uses the common controller. It requests 3000 and 3001
separately and uses code 2 for either DSCP label according to switch type.
These client paths do not establish which firmware supports each setting.

## Ethernet and multicast changes

The single-flag IGMP layout comes from the [utility controllers](profiles.md#switching-variants)
for TL-SG1016DE and TL-SG1024DE 1.0. The other SET layouts follow the TL-SG108E V6 [community measurements](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md#settings-tlvs).
The Rust `Change` constructors prepare records for one request. Check the
device's ports, group limits and management path before writing. Compare a
fresh reply with `matches` even after a successful acknowledgement. A
missing or repeated target leaves the change unverified.

| SET | Value and readback |
|---|---|
| 1000 | Port, enabled, 0, configured speed, 0, configured flow control, 0. Compare only the selected port's three configured fields. |
| 1200 | Group and member mask. Remove with mask zero. Verify the mask for this group. |
| 4100 | Same as read. The destination must be outside both source masks and can lose normal connectivity. Ten zero bytes disable mirroring. |
| 1100 | For a snooping-only screen, send just this flag and compare it on readback. |
| 1100 + 1102 | For a screen with report suppression, send both flags in one SET. Request 1100 and compare both flags. |
| 4300 | One loop prevention flag, read back separately. |

For example, `1000 0007 08010001000100` enables port 8 with automatic
negotiation and flow control. The measured profile keeps flow control only
with auto or 1000 Mbps full duplex. It refuses half duplex on an aggregated
port. Group 1 takes two to four ports from 1–4 and group 2 from 5–8 on
that profile. Other devices need separate checks.

`Change::update_port` starts from a fresh port row and sends any omitted
settings back as reported, even if they have codes the library doesn't
recognize. Picking a fixed speed below 1000 without specifying flow control
turns flow control off. If you explicitly request flow control at those
speeds, it gets sent, and if the switch drops it, the read after the change
reports a mismatch.

### Aggregation and mirror restrictions

For devices following the [utility guide](https://www.tp-link.com/us/document/13823/)
page 35, use `Change::utility_aggregation` and `Change::utility_mirror`.
A link aggregation group (LAG) takes two to four members. Before creating
or updating it, read 4100 and exclude the mirror destination and both
source masks. A zero mask removes the group without this check. Before
enabling a mirror, read 1000 and check that each selected port has group
zero. Always use current replies from the SET target and serialize writers.

The guide recommends configuring aggregation first and matching both
ends for port count, speed, duplex, flow control and QoS. Check the
specific switch for group ranges. The lower-level `aggregation` and
`mirror` encoders leave profile constraints to the caller.

## Traffic changes

The [TL-SG108E V6 notes](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md#settings-tlvs)
report that priority writes can succeed without effect outside port mode.
Send 3000 separately to change modes. In mode 0 send one 3001 record
per port in a single SET. Use the same layouts as reads. Supply the device's
port count and fresh replies for both mode and priorities. Preserve all
untouched rows and verify the entire requested table.

Send each 3100, 3101 or 3200 record separately. Use the read layout with
flag 1 when enabled and 0 when disabled. Rates are multiples of 64 kbps
up to 1,000,000 on this profile. A zero rate removes the limit. Select
one or more storm traffic classes only when the rate is nonzero. For
example, `3200 0009 030100000100000200` limits broadcasts on port 3 to
512 kbps.

On both measured builds a nonzero ingress limit silently clears storm
control on the same port and vice versa. Require a fresh, uniquely disabled
row from the other table before enabling either. Egress is independent.
The Rust verifier requires matching flags as well as rates. A device
that reports a reserved flag differently leaves the change unverified.
Before sending a SET, check that each input reply's switch MAC matches
the target switch. The offline records contain no address. A disabled
row from another switch can hide an active limit on this one.
Coordinate writers externally. A concurrent edit between read and SET
can still be lost.

## VLAN changes

A mode change can erase other VLAN tables or cut off management. Verify
the management path and have a recovery plan before sending any of these
records. Use fresh tables from the target switch. Serialize writers.
Recheck PVIDs, management access and persistence separately after a change.

The [TL-SG108E V6 measurements](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md#settings-tlvs)
report mutually exclusive modes. On build 20250710 enabling 802.1Q
restored VLAN 1 with all ports untagged and each PVID set to 1.
Re-enabling port mode discarded the tagged table. The
[TL-SG1024DE V7 client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
sends one 802.1Q VLAN per SET. Keep every port in at least one VLAN.
The [utility](protocol.md#evidence) builds the optional management
settings separately. Support varies, including no reply on the SG108E
profile.

| SET | Encoding and verification |
|---|---|
| 2000 | MTU VLAN flag and uplink. Send uplink 1 when disabling. |
| 2100, 2200 | Port-based or tagged mode respectively. One flag per SET. |
| 2101 | Group ID and member mask. Zero mask removes a group. Query 2100. Assigned ports leave their old group. Removed ports return to group 1. |
| 2201 | As read, with NUL after the name. Both masks zero and empty name delete a VLAN. Query 2201. |
| 2202 | Port and PVID as read. One record per edited port in one SET. Verify each unique port. |
| 2204–2209 | Send one flag, mask or VLAN ID as read. Query 2000 for MTU, 2100 for port-based or 2208 for tagged management. |

The [utility guide](https://www.tp-link.com/us/document/13823/) (pp. 54, 56–58)
protects VLAN 1 in both modes. Keep at least one member in port group 1.
In tagged mode, a port may leave VLAN 1 only if another VLAN covers it.
The guide describes automatic reassignment to VLAN 1. To avoid relying
on this across models, explicitly add replacement membership first.

The offline group and tagged edits require an active mode, row limit
and at least one membership row. The caller must supply the complete
table. Check its combined port mask against the device inventory. The
code cannot detect a missing row from an uncounted snapshot.
It compares the resulting table with
the expected rows, including all surviving rows on deletion. Port group
1 receives unassigned ports. Edit groups 2 through the reported maximum.
Use tagged VLAN IDs 1–4094 and names of up to ten ASCII letters, digits,
hyphens or underscores. Tag only member ports. For example,
`2201 000b 012c 00000000 00000000 00` removes VLAN 300. The client must
first check whether management or a PVID depends on it.
