# Switching read records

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
| 3000 | Quality of service mode, 0 port priority, 1 802.1p, 2 DSCP and 802.1p |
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
