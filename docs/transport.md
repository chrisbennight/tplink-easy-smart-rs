# UDP discovery and reads

Use `client::Client` in a Tokio runtime with networking and timers. Bind one
client per interface to its IPv4 address and UDP port 29809. Supply that
interface’s MAC address and the static protocol key bytes from your own
configuration. The crate includes no key. RC4 is a legacy compatibility
requirement with no integrity protection. Use an isolated management LAN.

`discover` sends one request to an explicit subnet broadcast address on port
29808. It calls the supplied function for each valid successful response from
that port until the deadline. Keep the callback short and deduplicate by MAC
if needed. A quiet window succeeds without calling the function.

For a known device, call `read` with its IPv4 endpoint, MAC and requested
records. The client checks the source IP and port, MAC, sequence and
[reply framing](protocol.md#framing). Use `packet.reply()?.records` to read
the values. A matching switch error or malformed reply ends the read.

## Request format and limits

Use the 32-byte reply header layout with operation 0 for discovery or 1 for
a read. Set the switch MAC to zero for discovery. Include the host MAC,
sequence and total length. Other header fields are zero. Append the request
records in order and the empty end marker. Discovery has just the marker.
The IPv4 UDP payload limit is 65,507 bytes. Apply static RC4 to the whole
packet with a fresh stream per datagram.

The [Go client](https://github.com/davidlukac/escp-go/blob/b1cdc4aefc0262572bda1e894aec94c850627653/PROTOCOL.md)
reports delayed discovery responses mistaken for reads on TL-SG108E V6.
The [TypeScript client](https://github.com/1-TB/TPLinkSwitchLibrary/tree/c008d8100134a0c8f4446c12b552d6893cd2df2c)
also tracks sequences on TL-SG1024DE V7 build 20230616. This client uses
0–999 for reads and 1000–1999 for discovery. It discards up to 64 queued replies
before sending so unrelated traffic cannot delay the request indefinitely.
It serializes requests on the socket. An old reply can still match after
sequence reuse if it arrives late or survives the bounded drain. The time budget covers draining,
sending and receiving. Dropping a future ends the wait. Nothing retries.

Loopback tests use temporary keys and ports. Hardware compatibility, replies
from alternate ports, session protection and multipart operations remain
unverified. A device may require a login before it accepts a read.
