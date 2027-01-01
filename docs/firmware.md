# Firmware transfers

Experimental, tested with isolated loopback peers only. No hardware upgrade,
session coexistence or recovery has been verified. Start with
`cargo test --lib firmware` for the simulated transfer and
`cargo test --doc firmware` for the [API example](../src/firmware.rs).
The test calls `Client::rediscover` before logging in again. Linux CI moves
the peer to a different loopback IPv4 address. Platforms without a second
loopback address exercise rediscovery at the original address.

## Supported profiles

The [firmware profile reference](firmware-profiles.md) covers all hardware
labels in utility 1.3.20.0. It separates controller choices from observed
files, receiver behavior and unresolved compatibility. Run
`cargo run --locked --example firmware` to list them without networking.

| Operation | Library support | Limits |
|---|---|---|
| Single | `Upgrade::single` | One trusted file matching the exact hardware label |
| Batch | `Upgrade::batch` | Same file, declared hardware checked for all targets, unique MACs and IPv4 addresses. Advance only after each target verifies. |
| Authorization | Caller supplies a [native session](transport.md) and `WebSession` | Choose the appropriate profile for the running build. Tokenless is limited to TL-SG108E 6.0. |
| Preparation | Empty 0600 in authenticated SET | No standalone preparation. No file bytes in UDP. |
| Transfer | One fixed-length multipart POST | No resume, redirects, alternate routes, progress polling or automatic retry |
| Verification | New authenticated read by MAC and full build after reboot | Same-build reinstallation cannot be proved. Recovery is manual. |

`Image::validate` uses the single-switch validator. Use
`Image::validate_for(Workflow::Batch, ...)` for batch plans, including
one-row batches. On TL-SG1210MPE the utility selects 20 bytes for single
and 16 bytes for batch. The plan checks the chosen format again before
accepting any targets. Different labels cannot share one batch even if
their tags coincide.

## Files and release metadata

For example, on TL-SG1428PE(UN) V3 follow the [vendor guide](https://static.tp-link.com/upload/manual/2025/202510/20251023/1910013735_Easy%20Smart%20Configuration%20Utility_UG_1022.pdf)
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
maximum) and the [selected layout](firmware-profiles.md#validation).
Never edit an image to pass. For example, to repeat the offline check for
the extracted TL-SG116E V1 application using its measured digest, run

```sh
cargo run --locked --example firmware -- single 'TL-SG116E 1.0' \
  '1.0.0 Build 20180523 Rel.52122' \
  ace50c984970610d72ecd3849685b0793f00720631c1ee44650ec66c8a8b99b1 \
  < 'TL-SG116Ev1_en_1.0.0_[20180523-rel52122]_up.bin'
```

The [offline example](../examples/firmware.rs) uses `upgrade.bin` as
the upload name. It checks file data only. No switch is contacted.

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
   cookie will survive preparation. The 20221012 V3 image references
   `info_ds.macStr`, `hardwareStr` and `firmwareStr`. Its static HTML includes
   unrelated placeholder values. We accept an object of unique field names
   with one double-quoted string in each array, exact build spacing and hyphen
   or colon MACs. Comments, escapes or expressions inside the object stop
   preflight. The probe reads data only and never executes scripts.
   The [integration fixture](https://github.com/Aohzan/hass-tplink-easysmartswitch/blob/d7727ea43676941f3f6d25892d10652b618ff141/tests/test_tplink.py)
   illustrates the colon form on a different model. Live V3 formatting is unconfirmed.
   [Legacy devices](firmware-profiles.md#legacy-migration-and-identity)
   require a different web identity check.
5. The library requires a zero-status operation 4 acknowledgement from the
   expected endpoint matching sequence and both MACs. This includes a
   conservative host echo requirement. It waits 15 seconds as in the sender,
   reserving another 30 seconds for upload. It sends one
   POST to the profile’s fixed path with the complete unchanged binary in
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

### Tokenless verification

On [TL-SG108E 6.0](transport.md#tokenless-profile), a tokenless read proves
access to the protected channel only. Attach credentials before submission.
The web probe is mandatory. The 0600 SET includes the credentials and
requires the matched acknowledgement before upload. After reboot, supply
a fresh native session and new host-bound web session to `verify_with_web`.
Both identities and the intended build must match. Plain `verify` rejects
tokenless sessions. No automatic session clear or fallback occurs.
