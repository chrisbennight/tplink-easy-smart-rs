# UDP transport

`client::Client` requires a Tokio runtime with networking and timers. Call
`Client::bind` with UDP port 29809 and the IPv4 address of the interface
facing the switches, and supply that interface's MAC address along with the
static protocol key bytes from your own configuration (no key is included in
this crate). RC4 is only there for legacy compatibility and gives no
integrity protection, so use an isolated management LAN.

`discover` sends one request to an explicit subnet broadcast address on port
29808. It calls the supplied function for each valid successful response from
that port until the deadline. Keep the callback short and deduplicate by MAC
if needed. A quiet window succeeds without calling the function.

For a known device, call `read` with its IPv4 endpoint, MAC and requested
records. The client checks the source IP and port, MAC, sequence and
[reply framing](protocol.md#framing). Use `packet.reply()?.records` to read
the values. A matching switch error or malformed reply ends the read.

## Network requirements

Even when a request goes straight to a switch, the reply can still be sent
to `255.255.255.255` on port 29809. Because Linux does not deliver those
broadcasts to a socket bound to a single interface address, the client
listens on all local IPv4 addresses. The address given to `Client::bind`
still identifies the interface and is used by firmware upload for its web
connection.

Because the OS picks the source address for every outgoing request, a host
with multiple addresses on the same subnet might send from a different
address than the one passed to `Client::bind`.

Only one client on a host can use a given port, even if different interfaces
are specified. A single client can serve multiple switches in turn.

These broadcasts do not cross routers. Either run the client on the same
network segment as the switch or use a UDP broadcast relay between them. A
relay has to forward port 29808 for discovery and port 29809 for replies,
and it must keep the source address and port intact because the client
checks them. No relay has been tested with these switches. Containers need
either host networking or an interface on the switch's segment.

## Request format and limits

Use the 32-byte reply header layout with operation 0 for discovery or 1 for
a read. Set the switch MAC to zero for discovery. Include the host MAC,
sequence and total length. Other header fields start at zero. Append the request
records in order and the empty end marker. Discovery has just the marker.
The IPv4 UDP payload limit is 65,507 bytes. Apply static RC4 to the whole
packet with a fresh stream per datagram.

The [Go client](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md)
reports delayed discovery responses mistaken for reads on TL-SG108E V6.
The [TypeScript client](https://github.com/1-TB/TPLinkSwitchLibrary/tree/c008d8100134a0c8f4446c12b552d6893cd2df2c)
also tracks sequences on TL-SG1024DE V7 build 20230616. This client uses
0–999 for reads and changes and 1000–1999 for discovery. It discards up to 64 queued replies
before sending so unrelated traffic cannot delay the request indefinitely.
It serializes requests on the socket. An old reply can still match after
sequence reuse if it arrives late or survives the bounded drain. The time
budget covers draining, sending and receiving. Dropping a future ends the wait. Nothing retries.

Loopback tests use temporary keys and ports. Hardware compatibility, replies
from alternate ports and protected sessions remain unverified. A device may
require a login before it accepts a read.

## Static sessions and verified changes

The [SG1024DE V7 client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
uses this sequence in legacy mode. Its [packet codec](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/protocol.ts)
and the utility’s `PacketHead` place a two-byte token at offset 26.

1. Start with token zero. Read an empty record of type `0901`. Use the token
   returned in the header of each successful reply for the next request.
2. Send operation 3 with records `0200` and `0202` for the username and
   password. The reference client uses UTF-8 with a trailing NUL for each.
   Expect operation 4, matching device and sequence, a zero status and valid
   record framing.
3. For a settings change, repeat the token read and send the credentials
   followed by the settings in one operation 3 packet. After acknowledgement,
   read the relevant settings with operation 1 and compare their values.

`Session::login` borrows the NUL-terminated credential bytes and sends
them unchanged. Supply UTF-8 for this profile. Keep each session with
its device and use the same client for subsequent calls. Sessions can take
turns on that client. A different client is rejected before transmission.
Dropping a session releases local state without sending a command that could
clear another client’s session.

`Session::change` expects a readback selector and a comparison function.
Use it for settings readable at the same endpoint. A post-send failure is
`Unconfirmed`, including a mismatch or error reported by the switch. After
a failure or cancellation check `pending_change()`. When true, inspect the
state before starting a fresh session. Further changes on the uncertain
session are blocked. The library never resends a change or infers expiry
from silence.

## Protected sessions

Choose a profile explicitly. A release date, screen inventory or timeout
cannot identify the login sequence. [TP-Link](https://www.tp-link.com/us/support/download/tl-sg1428pe/v3/)
reports a management protocol change in TL-SG1428PE V3 build 20230220.
The session profiles for 20221012, 20230220 and 20230619 remain unknown.

| Entry point | Setup reply | Read and SET behavior |
|---|---|---|
| `Session::login` | No setup | Static login and token refresh |
| `Session::login_protected` | Static | Protected login and token refresh |
| `TokenlessReader::open` | Protected | One protected GET selector. Credentials travel with SET. |

Both protected profiles send a static operation 3 with one nonempty
`0210` record and require a matched operation 4 with status 4098.
A timeout after transmission leaves setup unconfirmed. Never switch
profiles automatically. Use exclusive access throughout the session.

### Token profile

On TL-SG1024DE V7 build 20230616 the [reference client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
reports that a setup acknowledgement can arrive even when the device
ignores subsequent protected packets. Only use a profile known to work
on the target. Reserve exclusive access. Setup and release can affect
other clients and a failed login can leave the switch locked.

1. Pass a fresh `SessionProtection` provider to `Session::login_protected`.
   Rust expects static setup and release replies for this profile.
   The [reference transport](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/transport.ts)
   tries both envelopes, so actual reply protection needs confirmation.
2. The provider transforms each complete subsequent packet in place.
   The library requires a successful protected `0901` token read before
   sending the login fields. It never retries or falls back to static login.
3. `clear_device_session` consumes the session. Inspect pending changes
   first. A pending change or failed protected token check prevents release.
   The library then sends a static empty `0210` and expects status 4098.
   Ownership can change between the check and release. A lost reply leaves
   the outcome unknown. Failure, cancellation and dropping a session never
   trigger automatic release.

### Tokenless profile

The [Go protocol notes](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md)
report that TL-SG108E V6 builds 20230218 and 20250710 protect the setup
reply immediately. The [Go session](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/session.go)
prepares the provider before receiving it. Although the notes describe
standalone login, the [request code](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/request.go)
can proceed directly to GET or an authenticated SET.

Use `TokenlessReader::open` with a fresh provider. After setup, request
one selector per operation 1 without credentials. Operation 2 must return
status 0. Call `with_credentials` to attach the username and password
locally. Account acceptance remains unknown until a credentialed request.
Operation 3 includes the NUL-terminated `0200` and `0202` fields before
the requested changes. Expect operation 4 with status 0 and verify a
settings change with a separate read. No automatic `0901` request is sent.
Leave header bytes 26 and 27 zero regardless of the previous reply.

`Session::check_credentials` sends only the `0200` and `0202` fields in
operation 3 and expects operation 4 back with status 0, without changing
any settings. This login step comes from the [Go client's protocol notes](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md) for TL-SG108E V6 builds
20230218 and 20250710, and we haven't verified it on a switch.

Account replacement and remote release are unsupported on this profile.
Drop the local handle. Displacement can look like a timeout. Inspect any
uncertain change separately before proceeding.
Run `cargo test --locked --test client tokenless` to exercise this path
on loopback and `cargo test --locked --doc` for the [read example](../src/client/session.rs).

### Native provider

`NativeProtection::new` prepares one offer locally. The client still needs
the caller's static protocol key for discovery and setup. Create a fresh
provider for every attempt, match the session entry point to the build
and choose the offer format independently. Other implementations of
`SessionProtection` remain supported.

| OfferFormat | Value length | Advertised count | Reference |
|---|---:|---|---|
| GoShort | 10 bytes | Significant words, minimum one | [escp-go v0.11.0](https://github.com/davidlukac/escp-go/blob/283f1d2ec339b8ed798af5087d821b45ad27dad4/internal/wire/crypto.go) |
| FixedShort | 10 bytes | 4 | [tplink-escp 0.3.0](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/session.ts) |
| FixedLong | 130 bytes | 64 | Same TypeScript client |

The value of `0210` starts with zero and a count of 16-bit words.
The public operation uses the reference profile's fixed device parameter.
The resulting bytes are little-endian and occupy the full field even
when Go reports fewer significant words. The library generates temporary
alphanumeric material from the operating system and uses RustCrypto
for the legacy public-key operation. The packet transform follows the
[attributed Go implementation](../THIRD-PARTY-NOTICES.md) and starts
afresh for each datagram. Keep offers, packet contents and credentials
out of logs. The provider clears its owned state on drop. This legacy
protocol provides no message integrity.

Run `cargo run --locked --example native` for a local packet round trip.
The [native tests](../src/client/native.rs) compare bytes with independent
fixtures. To reproduce them, use the synthetic byte sequence 0 through 7
as test input in each reference. This input is outside the production
alphabet. For the TypeScript API use one character per byte. Compare
`rsaEncryptSessionKey` for both parameter sizes and `sessionRC4` over each
complete packet. Go's `RSASessionTLV` and `RC4Session` agreed on the short
offer and both packets. All-zero synthetic input distinguishes the two
short count conventions.

The packets use version 1, host MAC `02:00:00:00:00:01`, switch MAC
`02:00:00:00:00:02`, sequence 3 and zero optional fields. The first is
a 40-byte operation 1 GET with an empty `1000` record. The second is a
36-byte operation 4 acknowledgement with status 4098 and no values.
The [loopback tests](../tests/client.rs) separately interleave token and
tokenless changes. These comparisons establish client behavior only.

## Configuration downloads

The [Go backup request](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/backup.go)
and [SG1024DE export path](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
carry an empty `0300` record after the credentials in operation 3. Although
the request uses the change opcode, the switch returns configuration data.
Some devices require protected sessions. The static path needs hardware
verification.

`Session::backup` sends once. Match each operation 4 packet to the same
sequence and device. As in [the Go receiver](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/transport.go),
join the `0300` values within each packet in order. The callback receives
one nonempty fragment per packet. A nonzero field at offset 22 means more
packets follow. A zero ends this attempt. One deadline covers the transfer.

A final packet cannot prove that earlier packets arrived in order or at all.
Keep attempts separate. A delayed reply can match after sequence reuse.
Discard partial output on error or cancellation.
Check fragment and file lengths against the device profile and compare
independent downloads before trusting the data. Keep backup bytes out of logs.

## Maintenance actions

Use `Session::action` to send one [maintenance request](maintenance.md).
It refreshes the token when the profile uses one, sends operation 3
and waits for one operation 4 reply.
`Acknowledgement::Accepted` confirms receipt only. Inspect the resulting
state separately. Cable tests return the result for the requested port.
A missing or invalid result leaves the action unconfirmed. After transmission,
the same cancellation and uncertainty rules apply as for settings changes.

`Action::Restore` checks the profile, file and supplied device metadata and
requires the target MAC to match the current session. It sends one UDP
datagram. The network may fragment large datagrams. Hardware delivery and
recovery still need lab tests. `Action::Save` and `Action::FactoryReset` require
a [payload profile](maintenance.md#save-and-reset-variants). Check device
support and plan for local recovery.

The ordinary change API rejects account, session-control and maintenance
records because their effects cannot be checked as ordinary settings.
Backup has its own multipart receive path. [Firmware transfer](firmware.md) uses its own identity and session checks.

## Account replacement

`Session::replace_credentials` refreshes the token and sends exactly the
[four account records](account.md) supplied by the replacement builder.
The operation consumes the old session, even on cancellation. Choose a
compatible profile and prepare local recovery. Treat a lost reply or
cancellation after transmission as an uncertain result. Confirm access
with a new session after acknowledgement. The client never retries the
change or switches between credential sets.
