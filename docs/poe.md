# PoE records, draft 1

This profile covers record values before packet assembly. It follows the
[Easy Smart Configuration Utility 1.3.20.0](https://static.tp-link.com/upload/software/2025/202504/20250408/Easy%20Smart%20Configuration%20Utility%20v1.3.20.0.exe.zip)
classes `PoeConfigBean`, `poeRecoveryBean`, `poeExtendBean`, their controllers and
row formatters. The [utility guide](https://static.tp-link.com/upload/manual/2025/202510/20251023/1910013735_Easy%20Smart%20Configuration%20Utility_UG_1022.pdf)
describes the counters and recovery behavior. The
[TL-SG1428PE V3.0 firmware](https://www.tp-link.com/us/support/download/tl-sg1428pe/)
1.0.0 Build 20221012 Rel.50168 web interface corroborates the
[power codes and units](protocol.md#poe-budget-3500-and-port-readings-3600).
Native UDP behavior, availability by model, error replies and persistence
remain unverified. The examples are synthetic.

## Tables

All types are hexadecimal. Each read uses one empty value. Global records
can accompany port rows. Do not infer a disabled setting from an absent row.
Check which features and ports the model offers before preparing changes.
Port numbers start at 1. All two-byte fields are unsigned, big-endian.
Switches use one byte for a flag, 0 for disabled and 1 for enabled.

| Read selector | Reply types | Change type and value |
|---|---|---|
| 3600 | 3500 budget, 3600 power by port | 3500 budget limit in deciwatts, two bytes |
| 3600 | same | 3600 port, permission, priority, two-byte limit |
| 3800 | 3700 global recovery, 3800 recovery by port | 3700 global enable flag |
| 3800 | same | 3800 port recovery settings below |
| 3900 | 3900 port and extend flag | 3900 port and extend flag |

A budget change must fit the minimum and maximum reported by 3500. Priority
is 0 high, 1 middle or 2 low. Port limits are 1–300 deciwatts or 330 for
automatic. A class preset and a manual limit of the same wattage have the
same encoding. The detected device field separately uses 330 for class 0.
PoE permission, power delivery and Ethernet link state are independent.
For example, an enabled port can report no current and delivery state 0.
Lowering a power limit or changing priority can interrupt connected devices.

## Port recovery

| Offset in reply | Width | Field | Change value |
|---|---|---|---|
| 0 | 1 | Port | Same |
| 1 | 4 | Ping target in IPv4 network order | Same |
| 5 | 2 | Startup delay in seconds | 30–600 |
| 7 | 2 | Ping interval in seconds | 10–120 |
| 9 | 2 | Failure threshold | 1–10 |
| 11 | 2 | Break time in seconds | 3–120 |
| 13 | 2 | Consecutive ping failures | Omit |
| 15 | 2 | Reboot count | Omit |
| 17 | 2 | Total pings | Omit |
| 19 | 1 | Per-port recovery enable flag | Move to offset 13 |

The utility guide describes three reset rules. A ping reply or powered
device reboot clears consecutive failures. The reboot count and total
pings each reset after reaching 9999 or when the switch restarts. Treat
these as separate counters when calculating changes between samples.

The utility shows 0.0.0.0 as unset. For supplied addresses, it rejects
first octets of 0, 127, or 224–255, along with a zero last octet. The
library allows a zero last octet since that address can be a usable host on
some subnets. It enforces the other target and timing limits only on fields
being changed and sends everything else back exactly as the switch reported
it. Setting the target to 0.0.0.0 clears it while recovery is off on that
port. We haven't tested that on a switch, so the read after the change
confirms the result. You need a target to turn recovery on. The utility
also allows blank timing fields, while the library always sends complete
settings instead of making assumptions about how a device handles a blank
field.

Recovery requires both flags. Check every enabled port before enabling it
globally. The target must be the powered device on the selected port. A
wrong address can cause repeated power cycling. Disable recovery while
upgrading the powered device.

## Worked change and verification

Change port 24's ping interval from 30 to 120 seconds, keeping target
192.0.2.154, startup delay 600 seconds, threshold 5, break time 10 seconds
and recovery enabled. These examples include the type and length.

```text
3800 0014 18 c000029a 0258 001e 0005 000a 0002 0103 03e8 01
3800 000e 18 c000029a 0258 0078 0005 000a 01
```

The first record is the original reply. The second is the change. Use a
fresh row and serialize changes per switch to avoid overwriting another
editor's work. The record format has no conditional write. After a change,
read the table again and require exactly one corresponding row on the
same switch. Compare all configuration fields, ignoring counters and
measurements. A missing, repeated, malformed or different row cannot
confirm success. Do not automatically resend an uncertain change.
The [Rust example](../src/poe.rs) builds a priority change without sending it.
