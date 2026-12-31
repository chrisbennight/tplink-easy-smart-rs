# Maintenance and diagnostics

The [utility](protocol.md#evidence) builds the following SET records. The
Rust maintenance module builds actions offline and decodes synthetic cable
results and backup fragments. Native support, delivery of large requests,
errors, completion and persistence still need testing on isolated hardware.

These operations are separate from ordinary GET polling. Send a single action
only after checking the device, model, firmware and management path. Plan for
an outage and local recovery. Match the response to the request and switch.
An acknowledgement alone cannot establish the resulting device state.
After a timeout, cancellation or lost connection, check the actual state
before deciding what to do. Never automatically repeat a disruptive action.

| Type (hex) | SET value | Action and evidence from utility 1.3.20.0 |
|---|---|---|
| 0900 | Empty | Save settings, ConfigSaveButton. Check persistence separately from the automatic save flag. |
| 4000 | Empty | Clear statistics, PortStatisticsBean. GET with the same type polls counters. Read again to check the new baseline. |
| 0305 | One byte, 1 to save or 0 to skip saving | Restart, SystemReboot. Rediscover by MAC and compare settings. |
| 0500 | Empty | Factory reset, SystemReset. Expect loss of settings and check identity and defaults on the recovery network. |
| 4200 | Six bytes | Cable test, CableTestBean and CableTestBeanForSG10XE |
| 0300 | Empty | Request a configuration download, SystemConfigBean |
| 0301 | Configuration file bytes | Restore settings, SystemConfigBean. Rediscover and check settings afterwards. |
| 0600 | Empty | Begin firmware upgrade, SystemUpgradeBean and SwitchBatchUpgradeBean. The subsequent transfer and progress workflow remains open. The library does not start upgrades. |

## Save and reset variants

The utility uses empty SET values for both 0900 and 0500. The
[TPLinkSwitchLibrary client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
uses a single byte 01 for [the same types](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/types.ts).
Its [project notes](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/README.md)
report TL-SG1024DE V7.0 firmware 1.0.0 Build 20230616 Rel.34205.
This establishes two client encodings. It does not establish which versions
accept either form or whether both actions were exercised on this build.

The offline builders and session actions require an explicit
`ActionProfile::Utility` or `ActionProfile::SwitchLibrary` selection.
Check device support beforehand. Never try a destructive action to determine
which form works or automatically switch profiles after a lost reply.

The [utility guide](protocol.md#evidence) describes immediate saving on
Apply. The [automatic save flag](system.md#read-records), a successful
manual save acknowledgement and a matching readback provide different
evidence. None alone proves that a setting survives a restart. In an
isolated lab, record the setting and save mode, restart without requesting
another save, rediscover by MAC and compare the same setting. Record
power-loss tests separately. Restore and factory reset both trigger
automatic restarts and replace the previous configuration.

## Cable tests

The utility tests one port at a time. The request bytes are the one-based
port, 01 and four zeros. Confirm the port supports the diagnostic first.
The SG10XE controller sets a 7000 ms wait. Expect a possible link interruption.

The reply value carries a port byte, a condition byte and a signed four-byte
big-endian distance. Code 0 means no result, 1 normal, 2 open, 3 short,
4 open and short, and 5 cross cable. Preserve unknown codes and raw distances.
SG10XE treats -1 as unavailable. Distance units still need confirmation.
For example, a request value of `03 01 00 00 00 00` selects port 3. The
synthetic reply `03 02 00 00 00 1a` reports an open circuit and raw distance
26. Reject missing, repeated, malformed or wrong-port results.

## Configuration files

The [community observations](protocol.md#evidence) on TL-SG108E V6 describe
a 2258-byte file starting with `23 89 23 89`. The first packet contributes
1400 bytes and sets the fragment field to one. The last contributes 858 and
clears it. Other builds require independent confirmation of these values.

For each download, check packet framing and completion in the transport.
The [transport](transport.md) concatenates the 0300 values within each packet.
Pass a callback to `Session::backup` that calls `Backup::push` once
per packet in arrival order. Start a fresh assembler for each attempt using
the expected profile and source MAC. Discard it after any error or timeout.
Call `Backup::confirm` on two independently completed downloads. It checks
the supplied MAC, profile, file sizes and equality. This can catch missing
or inconsistent data. It cannot identify identical corruption in both copies
or prove the file's origin. Never stitch fragments across requests.

Protect the file and its source MAC, model, hardware and firmware metadata.
Keep the contents out of logs. A later process can pass saved bytes to
`BackupProfile::restore` with the recorded source and fresh target identity.
The library requires an exact identity and version match as a precaution.
Device restrictions may differ. It also checks the selected profile's length
and prefix, and the 8000-byte maximum enforced by SystemConfigController's
file chooser. This limit applies to restore input only. These checks rely on
trusted metadata. Verify that the file is genuine and compatible before use.
The record builder leaves any transport fragmentation to separate work.
