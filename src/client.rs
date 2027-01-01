//! ESCP over IPv4 UDP.
//! Supply the protocol key separately. RC4 provides no integrity or peer
//! authentication. Use this legacy protocol only on a trusted management LAN.

use crate::{
    DecodeError, ReadReply, Record,
    wire::{self, ReplyKind},
};
use std::{
    fmt, io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    time::{Instant, timeout_at},
};

mod action;
mod native;
mod session;
pub use action::{Acknowledgement, Action};
pub use native::{NativeProtection, OfferFormat};
pub use session::{Session, TokenlessReader};

/// A fresh provider for one protected session. See [NativeProtection].
/// Keep its internal state private and clear it on drop. The provider
/// owns that cleanup. Avoid logging packet data or credentials.
pub trait SessionProtection: Send + Sync {
    /// The nonempty value of record 0210 prepared for this device profile.
    fn setup_value(&self) -> &[u8];

    /// Transform one whole datagram in place in either direction. Start
    /// fresh for each packet. Return false on failure to stop the operation.
    /// This must complete promptly and must never transmit packets.
    fn transform(&self, packet: &mut [u8]) -> bool;
}

#[derive(Clone, Copy, Default)]
struct Scope<'a> {
    token: u16,
    protection: Option<&'a dyn SessionProtection>,
}

impl Scope<'_> {
    fn apply(self, static_key: &[u8], packet: &mut [u8]) -> Result<(), Error> {
        match self.protection {
            Some(provider) if !provider.transform(packet) => Err(Error::ProtectionFailed),
            Some(_) => Ok(()),
            None => Ok(wire::apply_static(static_key, packet)?),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub address: SocketAddrV4,
    pub mac: [u8; 6],
}

/// Owned reply storage. Record values borrow this packet.
pub struct Packet {
    pub device: Device,
    sequence: u16,
    bytes: Vec<u8>,
}

impl Packet {
    fn token(&self) -> u16 {
        u16::from_be_bytes([self.bytes[26], self.bytes[27]])
    }

    pub fn reply(&self) -> Result<ReadReply<'_>, DecodeError> {
        ReadReply::parse(&self.bytes, self.sequence, Some(self.device.mac))
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Io(io::Error),
    Reply(DecodeError),
    Timeout,
    /// The switch may have applied the change. Inspect its state before proceeding.
    Unconfirmed(Box<Error>),
    /// This session still has a change with an unknown outcome.
    PendingChange,
    VerificationMismatch,
    /// More than one UDP endpoint responded with the requested switch MAC.
    AmbiguousDevice,
    ProtectionFailed,
}

impl Error {
    fn unconfirmed(self) -> Self {
        Self::Unconfirmed(Box::new(self))
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Reply(error) => error.fmt(f),
            Self::Unconfirmed(error) => write!(f, "change unconfirmed ({error})"),
            Self::PendingChange => {
                f.write_str("inspect the pending change before starting a new session")
            }
            Self::VerificationMismatch => {
                f.write_str("readback differs from the requested settings")
            }
            Self::AmbiguousDevice => f.write_str("multiple endpoints reported the switch MAC"),
            Self::ProtectionFailed => f.write_str("session provider failed"),
            Self::Timeout => f.write_str("ESCP request timed out"),
        }
    }
}

impl std::error::Error for Error {}

/// A single socket shared by sequential requests to one or more switches.
/// Dropping an operation cancels its wait. There are no retries or background tasks.
pub struct Client<'a> {
    identity: Arc<()>,
    interface: Ipv4Addr,
    socket: UdpSocket,
    drain: std::net::UdpSocket,
    host: [u8; 6],
    key: &'a [u8],
    counter: u16,
    buffer: Vec<u8>,
}

impl<'a> Client<'a> {
    /// Identify the local interface by its address, normally with client port 29809.
    /// The socket listens on that port on every local IPv4 address.
    pub fn bind(local: SocketAddrV4, host: [u8; 6], static_key: &'a [u8]) -> io::Result<Self> {
        if local.ip().is_unspecified() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "select an IPv4 interface address",
            ));
        }
        wire::apply_static(static_key, &mut [])?;
        // Tokio can report WouldBlock until the reactor signals readiness,
        // even when a stale packet is queued. Drain the same socket directly.
        // Switches can answer to 255.255.255.255, which Linux does not deliver
        // to a socket bound to one interface address.
        let drain = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, local.port()))?;
        drain.set_nonblocking(true)?;
        drain.set_broadcast(true)?;
        let socket = UdpSocket::from_std(drain.try_clone()?)?;
        let counter = getrandom::u32().map_err(io::Error::other)? % 1000;
        Ok(Self {
            identity: Arc::new(()),
            interface: *local.ip(),
            socket,
            drain,
            host,
            key: static_key,
            counter: counter as u16,
            buffer: vec![0; 65_535],
        })
    }

    /// Send one discovery to the chosen broadcast address (normally port 29808).
    /// Deliver matching responses from that port, including duplicates, until
    /// the window ends. The callback should return promptly.
    pub async fn discover(
        &mut self,
        broadcast: SocketAddrV4,
        window: Duration,
        mut receive: impl FnMut(Packet),
    ) -> Result<(), Error> {
        let deadline = deadline(window)?;
        let sequence = self
            .send(broadcast, None, &[], Scope::default(), false, deadline)
            .await?;
        while let Some(packet) = self
            .receive(
                broadcast,
                None,
                sequence,
                ReplyKind::Read,
                Scope::default(),
                deadline,
            )
            .await?
        {
            receive(packet);
        }
        Ok(())
    }

    /// Locate a previous switch after an address or management VLAN change.
    /// Wait for the full discovery window to detect conflicting endpoints.
    /// This sends no SET. Verify the returned device with a fresh read.
    ///
    /// For a switch that accepts reads without a session, inspect the result
    /// of a previous change without sending it again.
    ///
    /// ```
    /// use std::{net::SocketAddrV4, time::Duration};
    /// use tplink_easy_smart::{client::{Client, Device, Error}, system::Change};
    ///
    /// async fn inspect(client: &mut Client<'_>, previous: Device,
    ///     broadcast: SocketAddrV4, desired: &Change) -> Result<Device, Error> {
    ///     let wait = Duration::from_secs(2);
    ///     let device = client.rediscover(broadcast, previous.mac, wait).await?;
    ///     let packet = client.read(device, &[desired.selector()], wait).await?;
    ///     let reply = packet.reply().map_err(Error::Reply)?;
    ///     if desired.matches_at(*device.address.ip(), &reply).map_err(Error::Reply)? {
    ///         Ok(device)
    ///     } else {
    ///         Err(Error::VerificationMismatch)
    ///     }
    /// }
    /// ```
    pub async fn rediscover(
        &mut self,
        broadcast: SocketAddrV4,
        mac: [u8; 6],
        window: Duration,
    ) -> Result<Device, Error> {
        let mut found = None;
        let mut ambiguous = false;
        self.discover(broadcast, window, |packet| {
            if packet.device.mac == mac {
                ambiguous |= found.is_some_and(|previous| previous != packet.device);
                found = Some(packet.device);
            }
        })
        .await?;
        if ambiguous {
            return Err(Error::AmbiguousDevice);
        }
        found.ok_or(Error::Timeout)
    }

    /// Send one GET on a device accepting the static envelope. A device may
    /// require a session or credentials for the requested records.
    pub async fn read(
        &mut self,
        device: Device,
        records: &[Record<'_>],
        timeout: Duration,
    ) -> Result<Packet, Error> {
        self.get(device, records, Scope::default(), deadline(timeout)?)
            .await
    }

    async fn get(
        &mut self,
        device: Device,
        records: &[Record<'_>],
        scope: Scope<'_>,
        deadline: Instant,
    ) -> Result<Packet, Error> {
        let sequence = self
            .send(
                device.address,
                Some(device.mac),
                records,
                scope,
                false,
                deadline,
            )
            .await?;
        self.receive(
            device.address,
            Some(device.mac),
            sequence,
            ReplyKind::Read,
            scope,
            deadline,
        )
        .await?
        .ok_or(Error::Timeout)
    }

    async fn send(
        &mut self,
        destination: SocketAddrV4,
        mac: Option<[u8; 6]>,
        records: &[Record<'_>],
        scope: Scope<'_>,
        write: bool,
        deadline: Instant,
    ) -> Result<u16, Error> {
        // Discovery and GET share a reply code. Keep their sequences disjoint.
        self.counter = (self.counter + 1) % 1000;
        let sequence = if mac.is_some() {
            self.counter
        } else {
            self.counter + 1000
        };
        let mut bytes = wire::request(mac, self.host, sequence, records, scope.token, write)?;
        scope.apply(self.key, &mut bytes)?;
        // Discard queued replies before sequence reuse. Like escp-go, stop
        // after 64 packets so unrelated traffic cannot starve the send.
        for _ in 0..64 {
            match self.drain.recv_from(&mut self.buffer) {
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e.into()),
            }
        }
        loop {
            timeout_at(deadline, self.socket.writable())
                .await
                .map_err(|_| Error::Timeout)??;
            // Tokio may report readiness first when both futures are ready.
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            match self.socket.try_send_to(&bytes, destination.into()) {
                Ok(_) => return Ok(sequence),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    async fn receive(
        &mut self,
        destination: SocketAddrV4,
        mac: Option<[u8; 6]>,
        sequence: u16,
        kind: ReplyKind,
        scope: Scope<'_>,
        deadline: Instant,
    ) -> Result<Option<Packet>, Error> {
        while Instant::now() < deadline {
            let Ok(result) = timeout_at(deadline, self.socket.recv_from(&mut self.buffer)).await
            else {
                break;
            };
            if Instant::now() >= deadline {
                break;
            }
            let (length, source) = result?;
            let SocketAddr::V4(address) = source else {
                continue;
            };
            if address.port() != destination.port() || (mac.is_some() && address != destination) {
                continue;
            }
            if length < 16 {
                continue;
            }
            let bytes = &mut self.buffer[..length];
            scope.apply(self.key, bytes)?;
            if bytes[..2] != [1, kind.operation()]
                || bytes[14..16] != sequence.to_be_bytes()
                || mac.is_some_and(|m| bytes[2..8] != m)
            {
                continue;
            }
            match ReadReply::parse_for(bytes, sequence, mac, kind) {
                Ok(reply) => {
                    let device = Device {
                        address,
                        mac: reply.switch_mac,
                    };
                    return Ok(Some(Packet {
                        device,
                        sequence,
                        bytes: bytes.to_vec(),
                    }));
                }
                Err(error) if mac.is_some() => return Err(Error::Reply(error)),
                Err(_) => continue,
            }
        }
        Ok(None)
    }
}

fn deadline(duration: Duration) -> io::Result<Instant> {
    Instant::now()
        .checked_add(duration)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid time window"))
}

#[cfg(test)]
#[tokio::test]
async fn discards_reply_queued_before_sequence_reuse() {
    let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
    let peer = UdpSocket::bind(local).await.unwrap();
    let SocketAddr::V4(address) = peer.local_addr().unwrap() else {
        unreachable!()
    };
    let mut key = [0; 32];
    getrandom::fill(&mut key).unwrap();
    let mut client = Client::bind(local, [2; 6], &key).unwrap();
    let seq = (client.counter + 1) % 1000;
    let mac = Some([4; 6]);
    let mut reply = wire::request(mac, client.host, seq, &[], 0, false).unwrap();
    reply[1] = 2;
    wire::apply_static(&key, &mut reply).unwrap();
    let port = client.socket.local_addr().unwrap().port();
    peer.send_to(&reply, (Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();

    // A completed UDP send does not guarantee delivery, even on loopback.
    let end = Instant::now() + Duration::from_secs(2);
    let mut head = [0; 64];
    timeout_at(end, client.socket.peek_from(&mut head))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        client
            .send(address, mac, &[], Scope::default(), false, end)
            .await
            .unwrap(),
        seq
    );
    assert_eq!(
        client.drain.peek_from(&mut head).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}
