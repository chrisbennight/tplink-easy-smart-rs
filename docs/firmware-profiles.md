# Firmware profile reference

The [Easy Smart Configuration Utility 1.3.20.0](https://static.tp-link.com/upload/software/2025/202504/20250408/Easy%20Smart%20Configuration%20Utility%20v1.3.20.0.exe.zip)
uses the exact hardware label for each row. This table maps `SwitchType`
through the independent switches in `SystemUpgrade` and
`SwitchBatchUpgradeController`. The four-byte tags come from the application’s
model map. Never select hardware from a tag alone. Some revisions share one.

These are **sender choices**. The table does not establish that a particular
running firmware has web management, that its login survives preparation or
that it accepts the file. See the [operator workflow](firmware.md#operator-workflow)
before any submission. The [Rust table](../src/firmware/profiles.rs) and
`cargo run --locked --example firmware` expose the choices offline.

## Controller choices

Both workflows use `/fupgrade.cgi` for Legacy and
`/httpupg.cgi?cmd=fw_upgrade` for 16 and 20. Numbers in the workflow
columns are header sizes in bytes. The final column is the utility’s
**local animation** in seconds after receiving the upload response.
`Tempest` waits about 15 seconds before sending the file for every row.
`From.Z` sets the final timer based on model. Never use the animation to
infer progress, schedule a retry or confirm recovery.

| Hardware label | Tag in hex | Single | Batch | Animation seconds |
|---|---|---|---|---|
| TL-SG1024DE 1.0 | none | Legacy | Legacy | 20 |
| TL-SG1024DE 2.0 | none | Legacy | Legacy | 40 |
| TL-SG1024DE 3.0 | `24444503` | 16 | 16 | 70 |
| TL-SG1024DE 4.0 | `24444504` | 16 | 16 | 70 |
| TL-SG1024DE 4.20 | `24444524` | 16 | 16 | 70 |
| TL-SG1024DE 6.0 | `24444506` | 16 | 16 | 70 |
| TL-SG1024DE 7.0 | `24444507` | 16 | 16 | 70 |
| TL-SG1016DE 1.0 | none | Legacy | Legacy | 20 |
| TL-SG1016DE 2.0 | none | Legacy | Legacy | 40 |
| TL-SG1016DE 3.0 | `16444503` | 16 | 16 | 70 |
| TL-SG1016DE 4.0 | `16444504` | 16 | 16 | 70 |
| TL-SG1016DE 4.20 | `16444524` | 16 | 16 | 70 |
| TL-SG1016DE 6.0 | `16444506` | 16 | 16 | 70 |
| TL-SG1016DE 7.0 | `16444507` | 16 | 16 | 70 |
| TL-SG116E 1.0 | `01164501` | 16 | 16 | 70 |
| TL-SG116E 1.20 | `01164501` | 16 | 16 | 70 |
| TL-SG116E 2.0 | `01164502` | 16 | 16 | 70 |
| TL-SG116E 2.20 | `01164522` | 16 | 16 | 70 |
| TL-SG616E 2.20 | `06164522` | 16 | 16 | 70 |
| TL-SG1218MPE 1.0 | `184d5001` | 16 | 16 | 70 |
| TL-SG1218MPE 2.0 | `184d5002` | 16 | 16 | 70 |
| TL-SG1218MPE 3.20 | `184d5023` | 16 | 16 | 70 |
| TL-SG1218MPE 4.0 | `184d5004` | 16 | 16 | 70 |
| TL-SG1218MPE 4.20 | `184d5024` | 16 | 16 | 70 |
| TL-SG1218MPE 5.0 | `184d5005` | 16 | 16 | 70 |
| TL-SG1428PE 1.0 | `28504501` | 16 | 16 | 70 |
| TL-SG1428PE 1.20 | `28504521` | 16 | 16 | 70 |
| TL-SG1428PE 2.0 | `28504502` | 16 | 16 | 70 |
| TL-SG1428PE 2.20 | `28504522` | 16 | 16 | 70 |
| TL-SG1428PE 3.0 | `28504503` | 16 | 16 | 70 |
| TL-SG1016PE 1.0 | `16504501` | 16 | 16 | 70 |
| TL-SG1016PE 2.0 | `16504502` | 16 | 16 | 70 |
| TL-SG1016PE 3.0 | `16504503` | 16 | 16 | 70 |
| TL-SG1016PE 3.20 | `16504503` | 16 | 16 | 70 |
| TL-SG1016PE 4.0 | `16504504` | 16 | 16 | 70 |
| TL-SG1016PE 5.0 | `16504505` | 16 | 16 | 70 |
| TL-SG1016PE 5.20 | `16504525` | 16 | 16 | 70 |
| TL-SG1016PE 6.0 | `16504506` | 16 | 16 | 70 |
| TL-SG108E 1.0 | `12345678` | 20 | 20 | 20 |
| TL-SG108E 2.0 | `12341082` | 20 | 20 | 40 |
| TL-SG108E 3.0 | `12341082` | 20 | 20 | 40 |
| TL-SG108E 4.0 | `12341084` | 20 | 20 | 40 |
| TL-SG108E 5.0 | `12341085` | 20 | 20 | 40 |
| TL-SG108E 6.0 | `12341086` | 20 | 20 | 40 |
| TL-SG608E 6.0 | `12346086` | 20 | 20 | 40 |
| TL-RP108GE 1.0 | `47451081` | 20 | 20 | 40 |
| TL-SG105E 1.0 | `12345105` | 20 | 20 | 20 |
| TL-SG105E 2.0 | `12341052` | 20 | 20 | 40 |
| TL-SG105E 3.0 | `12341053` | 20 | 20 | 40 |
| TL-SG105E 4.0 | `12341054` | 20 | 20 | 40 |
| TL-SG105E 5.0 | `12341055` | 20 | 20 | 40 |
| TL-SG605E 5.0 | `12346055` | 20 | 20 | 40 |
| TL-SG105PE 1.0 | `50451051` | 20 | 20 | 40 |
| TL-SG105PE 2.0 | `50451052` | 20 | 20 | 40 |
| TL-SG105MPE 1.0 | `4d501051` | 20 | 20 | 40 |
| TL-SG108PE 1.0 | `50451081` | 20 | 20 | 40 |
| TL-SG108PE 2.0 | `50451081` | 20 | 20 | 40 |
| TL-SG108PE 3.0 | `50451083` | 20 | 20 | 40 |
| TL-SG108PE 4.0 | `50451084` | 20 | 20 | 40 |
| TL-SG108PE 4.20 | `50451284` | 20 | 20 | 40 |
| TL-SG108PE 5.0 | `50451085` | 20 | 20 | 40 |
| TL-SG1210MPE 1.0 | `50451211` | 20 | 16 | 40 |
| TL-SG1210MPE 2.0 | `50451212` | 20 | 16 | 40 |
| TL-SG1210MPE 3.0 | `50451213` | 20 | 16 | 40 |
| DS116GE 1.0 | `01164701` | 16 | 16 | 70 |
| DS1016GE 1.0 | `16004701` | 16 | 16 | 70 |
| DS1024GE 1.0 | `24004701` | 16 | 16 | 70 |
| DS105GE 1.0 | `05004701` | 20 | 20 | 40 |
| DS108GE 1.0 | `08004701` | 20 | 20 | 40 |
| RP108GE 1.20 | `47450812` | 20 | 20 | 40 |
| RP108GE 1.30 | `47450813` | 20 | 20 | 40 |
| RP108GE 2.0 | `47450820` | 20 | 20 | 40 |

## Validation

Every file must be the operator-approved extracted application image.
Provide an independent trusted SHA-256 digest for the entire binary, exact
hardware label and target build. The profile checks supplement this trust
boundary. Offsets are zero-based. Binary integers are big-endian.

- **16 bytes.** The payload length at offset 4 must equal file length minus
  16 and be between 1 and 1015808. The tag starts at 12. Bit 0 at offset 8
  must be set. The IEEE CRC-32 at offset 0 covers a 1011696-byte buffer.
  The sender reads payload bytes into a zero-initialized array and checks
  the entire array, so the library pads short input with zeros **for the CRC
  only** and ignores excess bytes **only for this calculation**. The digest
  and upload include the original file unchanged.
- **20 bytes.** Tag at 0, payload length at 4 equal to file length minus 20,
  and unsigned byte sum at 8 over bytes 0–7 and 12–19. The utility reads
  a signed 32-bit length. The library requires a positive payload and applies
  no 16-byte profile limit here.
- **Legacy.** The controller skips its header checks. The Rust client
  additionally requires the observed 64-byte application wrapper. Its first
  four ASCII bytes are `UMHD` for V1 or `UMH2` for V2. Bytes 4–11 hold the
  payload size in ASCII hex, followed by eight more hex characters. The
  exact NUL-terminated product at 20 excludes the separate `-loader` image.
  No meaning is assigned to the second hex field.

### Conditional 16-byte flags

`SwitchDiscoveryBean` initializes the character-set selector and flash type
to zero. Presence of record 000e sets the selector to one even when the
record value is zero. The selector requires bit 2 at offset 8. For TL-SG116E
1.0 and 1.20 only, a flash type of 1835008 in 000f requires bit 3.

When either applicable bit is absent, `upload_next` requests one fresh
discovery at the device address before the web probe. It requires a single
matching reply with the same MAC, address, subnet and full hardware and
firmware identity. Missing 000e in that response follows the utility’s
selector default. When bit 3 matters the library also requires an explicit
000f. The utility's default zero does not prove a missing flash type is
compatible. Missing, duplicate, malformed or conflicting evidence stops
preparation. No alternative profile is tried.

### Legacy migration and identity

[The V1 utility guide, section 2.3](https://static.tp-link.com/resources/document/TL-SG1016DE_V1_User_Guide_Easy_Smart_Configuration_Utility.pdf#page=10)
describes manual browser migration for software before Build 20131023.
The browser’s Ready action reboots the switch into the upgrade screen,
then the application upgrade reboots it again. Loader maintenance is
a separate optional action. The Rust API rejects pre-migration V1 builds
both as source and destination. It does not automate browser migration or
upload loaders. Six-digit dates are accepted only for legacy hardware and
interpreted as 20YYMMDD for this comparison. Verification still compares
the exact full build string.

Both V1 archives contain an application and a loader. All four inspected
application templates contain a System Info table with initially blank
`sp_macaddress`, `sp_firewareversion` and `sp_hardwareversion` spans.
No `info_ds` object appeared in these images. The legacy probe requires
all three values populated in the corresponding table and matching the
native target. Blank templates fail. We have not observed a live rendering
or the cookie handoff to the loader. The V1 loader form specifies the
`firmware` part and `fupgrade.cgi`.

## Official package comparisons

The following files were inspected offline. Each comparison applies only
to the specified archive. Synthetic tests also exercise all declared routes.

| TP-Link package | Evidence |
|---|---|
| [TL-SG1016DE V1](https://static.tp-link.com/resources/software/TL-SG1016DE_V1_131023.zip) and [TL-SG1024DE V1](https://static.tp-link.com/resources/software/TL-SG1024DE_V1_131023.zip) | Application and loader have different model names in the UMHD wrapper. |
| [TL-SG1016DE V2](https://static.tp-link.com/res/down/soft/TL-SG1016DE_v2_20151218.zip) and [TL-SG1024DE V2](https://static.tp-link.com/res/down/soft/TL-SG1024DE_v2_20151221.zip) | Both 729948-byte UMH2 applications passed both offline workflows. |
| [TL-SG116E V1](https://static.tp-link.com/2018/201811/20181107/TL-SG116E_V1_20180523.zip) | Flags 01. The 1012324-byte file stores CRC `518cb47f`, matching the zero-padded calculation. The unpadded payload gives `876e61b8`. Both offline workflows passed. Device flash eligibility remains separate. |
| [TL-SG1016PE V2](https://static.tp-link.com/2020/202001/20200119/TL-SG1016PEv2.0_20191218.zip) | Same short payload size, flags 0d and matching zero-padded CRC `b75a7d63`. |
| [TL-SG1428PE V3](firmware.md#files-and-release-metadata) | 1013324-byte application. The 20221012 CRC matches the fixed window, excluding the tail from CRC only. Both offline workflows passed. |
| [TL-SG108E V6](https://static.tp-link.com/upload/firmware/2023/202302/20230220/TL-SG108E%28UN%29%206.0_1.0.0_20230218.zip) | 1110868-byte application with 20-byte header, matching tag and byte sum. Both offline workflows passed. |
| [TL-SG1210MPE V2](https://static.tp-link.com/2021/202103/20210312/TL-SG1210MPE_V2_20210210.zip) and [V3](https://static.tp-link.com/upload/firmware/2023/202308/20230818/TL-SG1210MPE%28UN%29_v3.0_1.0.0_Build%2020230721.zip) | Both files have 20-byte headers. Rust accepted V3 in single mode and rejected it in batch mode. No compatible 16-byte batch file was established. |
| [TL-SG108E V1](https://static.tp-link.com/resources/software/TL-SG108E_V1_141017.zip) | 20-byte header, matching tag and byte sum. No matching web form or identity strings were found. Without verified web access the library cannot prepare an upgrade. |

Never convert an image between layouts or infer support from a neighboring
revision. Firmware and loader binaries are excluded from the repository.
