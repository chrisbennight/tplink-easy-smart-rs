# Firmware transfers

Experimental, tested with isolated loopback peers only. No hardware upgrade,
session coexistence or recovery has been verified. Start with
`cargo test --lib firmware` for the simulated transfer and
`cargo test --doc firmware` for the [API example](../src/firmware.rs).
The test calls `Client::rediscover` before logging in again. Linux CI moves
the peer to a different loopback IPv4 address. Platforms without a second
loopback address exercise rediscovery at the original address.

## Supported profile

The [Easy Smart Configuration Utility 1.3.20.0](https://static.tp-link.com/upload/software/2025/202504/20250408/Easy%20Smart%20Configuration%20Utility%20v1.3.20.0.exe.zip)
single and batch controllers select the same route for TL-SG1428PE(UN) V3.
The inspected images contain the corresponding web form. This evidence
establishes an expected exchange. It cannot confirm a particular live response.

| Operation | Library support | Limits |
|---|---|---|
| Single | `Upgrade::single` | One file and exact hardware label `TL-SG1428PE 3.0` |
| Batch | `Upgrade::batch` | Same file, declared hardware checked for all targets, unique MACs and IPv4 addresses. Advance only after each target verifies. |
| Authorization | Caller supplies [native token session](transport.md) and `WebSession` | Static or protected token profile as independently established for the running build. Tokenless sessions refused. |
| Preparation | Empty 0600 in authenticated SET | No standalone preparation. No file bytes in UDP. |
| Transfer | One fixed-length multipart POST | No resume, redirects, alternate routes, progress polling or automatic retry |
| Verification | New authenticated read by MAC and full build after reboot | Same-build reinstallation cannot be proved. Recovery is manual. |

The older TL-SG1016DE and TL-SG1024DE V1/V2 path `/fupgrade.cgi`, the
20-byte image layout and other hardware are unsupported. The utility even
uses different validators for single and batch TL-SG1210MPE upgrades.
Do not infer compatibility from a shared URL.

## Files and release metadata

Follow the [vendor guide](https://static.tp-link.com/upload/manual/2025/202510/20251023/1910013735_Easy%20Smart%20Configuration%20Utility_UG_1022.pdf)
and [regional release instructions](https://www.tp-link.com/us/support/download/tl-sg1428pe/v3/).
Confirm exact hardware, region, allowed upgrade path and vendor integrity
checks independently. Supply trusted `Release` metadata including the SHA-256
of the extracted file. Computing the expected digest from an untrusted
download would defeat the check. The library cannot establish vendor
authenticity, region or build from the header alone.

Measured examples for version 1.0.0 follow. Each ZIP contained one PDF and
one 1013324-byte binary. These digests are measurements, not vendor signatures.
The library accepts future releases meeting the same profile.

| Build and release | ZIP bytes | Extracted binary SHA-256 |
|---|---:|---|
| [20221012 Rel.50168](https://static.tp-link.com/upload/firmware/2022/202210/20221026/TL-SG1428PE%28UN%29%203.0_1.0.0%20Build%2020221012.zip) | 535254 | `6a3f8d601a8f86fdabff274564be841f35813f4ea8ba581149769bfadc69ade2` |
| [20230220 Rel.72826](https://static.tp-link.com/upload/firmware/2023/202302/20230221/TL-SG1428PE%28UN%29_3.0_1.0.0_20230220.zip) | 1046146 | `29539dc850555d31a51de782bda9f0129a7d425eb9a1eb8e7e61da2bb5123460` |
| [20230619 Rel.64001](https://static.tp-link.com/upload/firmware/2023/202307/20230724/TL-SG1428PE%28UN%29%203.0_1.0.0%20Build%2020230619.zip) | 535419 | `5ccb6290abddebf0b51602fbb58229b293506cfb7dd49712eb85f871ea85708e` |

The vendor lists a management protocol change in 20230220. Neither date
nor filename chooses a native session. Check compatibility again after reboot.
Release notes mentioning V3.6 do not establish this mapping for V3.6.

`Image::validate` borrows immutable bytes and checks the complete digest,
full build syntax, simple ASCII basename ending in lowercase `.bin` (63 bytes
maximum) and 16-byte layout. At offset 4 the big-endian payload length must
equal file length minus 16 and be in 1 through 1015808. Bytes 12 through 15
must be hex `28 50 45 03`. Byte 8 must have bits 0 and 2 set. The utility
tests bit 2 conditionally on the discovery character set. We require both
observed flags because the selector is unknown. Never edit an image to pass.

## Operator workflow

1. Arrange a wired, isolated maintenance network, uninterrupted power,
   a backup and independent recovery access. Confirm authorization and
   outage impact for each switch. Plain HTTP exposes the session and image.
   Bind the native client to the selected IPv4 interface, normally UDP 29809.
2. Prepare a `Target` per switch with MAC, IPv4 address, UDP 29808, hardware
   and complete current version such as `1.0.0 Build 20221012 Rel.50168`.
   Check all targets and the trusted file before submitting the plan.
3. Obtain a fresh authorized web login for this address. Supply only the
   host-scoped Cookie header value to `WebSession::new`. The single controller
   records Set-Cookie from `/logon.cgi`. No equivalent capture was seen in the
   batch helper, which does not establish that cookies are optional. The
   library requires a separate working session per target. Never log cookies,
   credentials or images. No web credential is forwarded to the native client.
4. Supply the corresponding native session. Allow substantially more than
   45 seconds for `upload_next`. The library checks native identity, address,
   subnet and build, then requests `/SystemInfoRpm.htm` on TCP 80 from the
   same local IP. The probe checks access and identity. It cannot prove the
   cookie will survive preparation. The October image references
   `info_ds.macStr`, `hardwareStr` and `firmwareStr`. Its static HTML includes
   unrelated placeholder values. We accept an object of unique field names
   with one double-quoted string in each array, exact build spacing and hyphen
   or colon MACs. Comments, escapes or expressions inside the object stop
   preflight. The probe reads data only and never executes scripts.
   The [integration fixture](https://github.com/Aohzan/hass-tplink-easysmartswitch/blob/d7727ea43676941f3f6d25892d10652b618ff141/tests/test_tplink.py)
   illustrates the colon form on a different model. Live V3 formatting is unconfirmed.
5. The library requires a zero-status operation 4 acknowledgement from the
   expected endpoint matching sequence and both MACs. This includes a
   conservative host echo requirement. It waits 15 seconds as in the sender,
   reserving another 30 seconds for upload. It sends one
   `/httpupg.cgi?cmd=fw_upgrade` POST with the complete unchanged binary in
   the `firmware` part. Utility progress uses local timers. Keep power on.
6. Inspect `outcomes()` in target order even after cancellation. Retain the
   plan and record the attempt across process restarts. Recreating the plan
   would discard protection against replay.

| Result | What to do |
|---|---|
| Ready | No preparation sent. Resolve any preflight error first. |
| Reported | Stop on invalid image, written-image warning, flash failure or another upgrade. Assess vendor recovery immediately for write errors. |
| Unconfirmed | Stop on cancellation, lost acknowledgement, HTTP failure, login page, malformed or ambiguous response. Inspect device state. Do not resend. |
| AwaitingVerification | HTTP success and one empty `tip` assignment are provisional. Wait for reboot. |
| Verified | Fresh authenticated identity and intended full build confirmed a change. Compare settings, uplinks and PoE before advancing. |

The bounded 64 KiB response parser handles both `var tip = "";` and compact
`tip="Invalid image! Please double check!";`. Native `Error::Status` preserves
the numeric result without guessing the reason. After reboot, rediscover
by MAC, reauthenticate at the current address and call `verify` for provisional
or uncertain transfers. A different address is acceptable. A mismatched
identity or build cannot advance the batch. If access does not return, follow
vendor recovery guidance for the exact revision. Never automatically reset,
power-cycle, reflash or downgrade.
