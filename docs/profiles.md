# Device profiles

The [utility](protocol.md#evidence) version 1.3.20.0 lists the following
hardware names in `SwitchType`. These are client labels. Match the exact
revision before choosing a workflow. A similar name, a missing reply or
a model absent from the table leaves support unknown. Firmware, region
and the connected switch can change which operations work.

| Model | Hardware revisions in the utility |
|---|---|
| TL-SG1016DE, TL-SG1024DE | 1.0, 2.0, 3.0, 4.0, 4.20, 6.0, 7.0 |
| TL-SG116E | 1.0, 1.20, 2.0, 2.20 |
| TL-SG616E | 2.20 |
| TL-SG1218MPE | 1.0, 2.0, 3.20, 4.0, 4.20, 5.0 |
| TL-SG1428PE | 1.0, 1.20, 2.0, 2.20, 3.0 |
| TL-SG1016PE | 1.0, 2.0, 3.0, 3.20, 4.0, 5.0, 5.20, 6.0 |
| TL-SG108E | 1.0, 2.0, 3.0, 4.0, 5.0, 6.0 |
| TL-SG608E | 6.0 |
| TL-SG105E | 1.0, 2.0, 3.0, 4.0, 5.0 |
| TL-SG605E | 5.0 |
| TL-SG105PE | 1.0, 2.0 |
| TL-SG105MPE | 1.0 |
| TL-SG108PE | 1.0, 2.0, 3.0, 4.0, 4.20, 5.0 |
| TL-SG1210MPE | 1.0, 2.0, 3.0 |
| DS105GE, DS108GE, DS116GE, DS1016GE, DS1024GE, TL-RP108GE | 1.0 |
| RP108GE | 1.20, 1.30, 2.0 |

## Switching variants

`IgmpSnoopingController` and its SG108E variant build a single snooping
flag (1100). Their `WithSuppress` counterparts also build a report
suppression flag (1102). Compare the [utility guide](https://www.tp-link.com/us/document/13823/)
page 34 and the [record layouts](switching.md#ethernet-and-multicast-changes).
Do not infer the flag layout from a partial read.

The SG105E, SG108E and SG108EP mirror controllers use the same 4100
request and ten-byte reply. The SG1016DE and SG108E port settings
controllers build 1000. Both trunk controllers build 1200, with the
SG108E variant also checking MTU VLAN status. See the [VLAN and QoS
variants](switching.md#utility-variants). Keep client-side checks
separate from [device measurements](switching.md).

## Choosing a layout

`profile::Profile::lookup` uses the complete label, such as
`TL-SG1428PE 3.0`. The mapping follows the utility's `SwitchType` dispatch
to the page lists in `com.tplink.smb.easySmartUtility.This`. It describes
which screens the utility constructs. Visibility and device support need
separate checks. The [system](system.md#read-records) records carry the
hardware and firmware texts. Keep the original spelling and revision.

- TL-SG1016DE and TL-SG1024DE 1.0 use snooping alone. The remaining
  listed profiles include report suppression.
- On TL-SG1016DE and TL-SG1024DE 7.0, firmware text containing `1.0.2` selects the
  SG1016DE management VLAN screens. Missing firmware leaves this unknown.
- The SG10XE family of cable test and PVID screens appears on the listed
  five- and eight-port models, RP108GE variants and TL-SG1210MPE.
- TL-SG1016PE 1.0 and TL-SG1218MPE 1.0 use PoE configuration alone.
  TL-SG1016PE 2.0 adds recovery and includes extend starting at build
  20200420. A missing build leaves extend unknown. The remaining
  TL-SG1016PE and TL-SG1218MPE revisions and all listed TL-SG1428PE
  revisions have all three screens.
- All listed TL-SG105PE, TL-SG105MPE and TL-SG1210MPE revisions and
  TL-SG108PE from 3.0 use recovery and extend screens. The page lists
  for TL-SG108PE 1.0 and 2.0 contain no PoE screen. Do not use this to
  rule out hardware functions.
