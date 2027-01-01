//! All datagrams stay on ephemeral loopback sockets. The simulated switch
//! checks the request bytes independently of the crate's packet writer.
use rc4::{KeyInit, Rc4, StreamCipher};
use std::{
    ffi::CString,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};
use tplink_easy_smart::{
    DecodeError, Record,
    account::Replacement,
    client::{
        Acknowledgement, Action, Client, Device, Error, NativeProtection, OfferFormat, Session,
        SessionProtection, TokenlessReader,
    },
    maintenance::{BackupProfile, CableTest, Condition, RestoreDevice},
    switching::Change,
};

const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
const HOST: [u8; 6] = [2, 0, 0, 0, 0, 1];
const SWITCH: [u8; 6] = [2, 0, 0, 0, 0, 2];
const WAIT: Duration = Duration::from_secs(2);
const READ: &[Record<'_>] = &[Record {
    kind: 0x3600,
    value: &[],
}];

struct Peer {
    socket: UdpSocket,
    key: [u8; 32],
    native: Option<Arc<NativeProtection>>,
    device: Device,
}

impl Peer {
    async fn new() -> Self {
        let socket = UdpSocket::bind(LOCAL).await.unwrap();
        let SocketAddr::V4(address) = socket.local_addr().unwrap() else {
            unreachable!()
        };
        let mut key = [0; 32];
        getrandom::fill(&mut key).unwrap();
        Self {
            socket,
            key,
            native: None,
            device: Device {
                address,
                mac: SWITCH,
            },
        }
    }

    fn transform(&self, packet: &mut [u8]) {
        if let Some(native) = &self.native {
            assert!(native.transform(packet));
        } else {
            Rc4::new_from_slice(&self.key)
                .unwrap()
                .apply_keystream(packet);
        }
    }

    async fn receive(&self) -> (SocketAddr, Vec<u8>) {
        let mut packet = vec![0; 8192];
        let (n, client) = timeout(WAIT, self.socket.recv_from(&mut packet))
            .await
            .unwrap()
            .unwrap();
        packet.truncate(n);
        self.transform(&mut packet);
        assert_eq!(&packet[8..14], &HOST);
        assert_eq!(&packet[20..22], &(n as u16).to_be_bytes());
        (client, packet)
    }

    async fn request(&self, discovery: bool) -> (SocketAddr, Vec<u8>) {
        let (client, mut packet) = self.receive().await;
        let seq = u16::from_be_bytes([packet[14], packet[15]]);
        if discovery {
            assert!((1000..2000).contains(&seq));
            assert_eq!(&packet[..8], &[1, 0, 0, 0, 0, 0, 0, 0]);
            assert_eq!(&packet[32..], &[255, 255, 0, 0]);
        } else {
            assert!(seq < 1000);
            assert_eq!(&packet[..2], &[1, 1]);
            assert_eq!(&packet[2..8], &SWITCH);
            assert_eq!(&packet[32..], &[0x36, 0, 0, 0, 255, 255, 0, 0]);
        }
        packet[1] = 2;
        packet[2..8].copy_from_slice(&SWITCH);
        (client, packet)
    }

    async fn reply(&self, client: SocketAddr, packet: &[u8]) {
        let mut bytes = packet.to_vec();
        self.transform(&mut bytes);
        self.socket.send_to(&bytes, client).await.unwrap();
    }
}

#[tokio::test]
async fn discovery_delivers_multiple_switches_and_skips_incomplete_replies() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let mut found = Vec::new();
    let (result, ()) = tokio::join!(
        client.discover(peer.device.address, Duration::from_millis(250), |p| {
            found.push(p.device.mac);
        }),
        async {
            let (addr, mut p) = peer.request(true).await;
            peer.reply(addr, &p[..15]).await;
            peer.reply(addr, &p).await;
            p[7] = 3;
            peer.reply(addr, &p).await;
        }
    );
    result.unwrap();
    assert_eq!(found, [SWITCH, [2, 0, 0, 0, 0, 3]]);
}

// Linux delivers 127.255.255.255 like any interface broadcast address.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn broadcast_replies_reach_discovery_and_reads() {
    let peer = Peer::new().await;
    peer.socket.set_broadcast(true).unwrap();
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let broadcast = |client: SocketAddr| (Ipv4Addr::new(127, 255, 255, 255), client.port()).into();
    let mut found = Vec::new();
    let (result, ()) = tokio::join!(
        client.discover(peer.device.address, Duration::from_millis(250), |p| {
            found.push(p.device);
        }),
        async {
            let (addr, p) = peer.request(true).await;
            peer.reply(broadcast(addr), &p).await;
        }
    );
    result.unwrap();
    assert_eq!(found, [peer.device]);
    let (result, ()) = tokio::join!(client.read(peer.device, READ, WAIT), async {
        let (addr, p) = peer.request(false).await;
        peer.reply(broadcast(addr), &p).await;
    });
    assert_eq!(result.unwrap().device, peer.device);
}

#[tokio::test]
async fn rediscovery_waits_for_the_requested_mac_and_accepts_duplicate_replies() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let window = Duration::from_millis(250);
    let (result, ()) = tokio::join!(
        client.rediscover(peer.device.address, SWITCH, window),
        async {
            let (addr, mut reply) = peer.request(true).await;
            reply[7] = 3;
            peer.reply(addr, &reply).await;
            reply[7] = SWITCH[5];
            peer.reply(addr, &reply).await;
            peer.reply(addr, &reply).await;
        }
    );
    assert_eq!(result.unwrap(), peer.device);
    let (result, ()) = tokio::join!(
        client.rediscover(peer.device.address, [4; 6], window),
        async {
            let (addr, reply) = peer.request(true).await;
            peer.reply(addr, &reply).await;
        }
    );
    assert!(matches!(result, Err(Error::Timeout)));
}

#[tokio::test]
async fn cancelled_read_and_foreign_replies_cannot_answer_next_request() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let (_, mut stale) = tokio::select! {
        _ = client.read(peer.device, READ, WAIT) => panic!("first request ended early"),
        first = peer.request(false) => first,
    };
    stale[19] = 8;
    let (result, ()) = tokio::join!(client.read(peer.device, READ, WAIT), async {
        let (addr, mut p) = peer.request(false).await;
        assert_ne!(stale[14..16], p[14..16]);
        peer.reply(addr, &stale).await;
        p[19] = 7;
        p[7] = 3;
        peer.reply(addr, &p).await;
        p[7] = 2;
        let mut foreign = Peer::new().await;
        foreign.key = peer.key;
        foreign.reply(addr, &p).await;
        p[19] = 0;
        peer.reply(addr, &p).await;
    });
    let packet = result.unwrap();
    assert_eq!(packet.device, peer.device);
    assert_eq!(packet.reply().unwrap().records, READ);
}

#[tokio::test]
async fn rejects_invalid_records_and_distinguishes_timeout_from_device_failure() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    for bad in [
        Record {
            kind: 0xffff,
            value: &[],
        },
        Record {
            kind: 1,
            value: &[0; 65_535],
        },
    ] {
        let result = client.read(peer.device, &[bad], WAIT).await;
        assert!(
            matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput)
        );
    }
    assert!(matches!(
        client.read(peer.device, READ, Duration::ZERO).await,
        Err(Error::Timeout)
    ));
    let (result, ()) = tokio::join!(client.read(peer.device, READ, WAIT), async {
        let (addr, mut p) = peer.request(false).await;
        p[19] = 5;
        peer.reply(addr, &p).await;
    });
    assert!(matches!(
        result,
        Err(Error::Reply(DecodeError::DeviceError(5)))
    ));
    let (result, _) = tokio::join!(
        client.read(peer.device, READ, Duration::from_millis(100)),
        peer.request(false),
    );
    assert!(matches!(result, Err(Error::Timeout)));
}

#[tokio::test]
async fn a_ready_reply_cannot_extend_a_suspended_read() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let window = Duration::from_millis(100);
    let read = client.read(peer.device, READ, window);
    tokio::pin!(read);
    let (addr, packet) = tokio::select! {
        _ = &mut read => panic!("read ended before receiving the request"),
        request = peer.request(false) => request,
    };
    peer.reply(addr, &packet).await;
    // Leave both the reply and timer ready before polling the read again.
    tokio::time::sleep(window).await;
    assert!(matches!(read.await, Err(Error::Timeout)));
}

// The device changes its token with every response. Validate the credential
// framing without printing credential bytes on assertion failures.
impl Peer {
    async fn step(
        &self,
        token: u16,
        request: &[u8],
        response: &[u8],
        auth: Option<&[CString; 2]>,
        status: i32,
    ) {
        let (addr, mut packet) = self.check_request(token, request, auth).await;
        packet[16..20].copy_from_slice(&status.to_be_bytes());
        packet.extend(response);
        packet.extend([255, 255, 0, 0]);
        let len = packet.len() as u16;
        packet[20..22].copy_from_slice(&len.to_be_bytes());
        self.reply(addr, &packet).await;
    }

    async fn check_request(
        &self,
        token: u16,
        request: &[u8],
        auth: Option<&[CString; 2]>,
    ) -> (SocketAddr, Vec<u8>) {
        let (addr, mut packet) = self.receive().await;
        assert_eq!(packet[1], if auth.is_some() { 3 } else { 1 });
        assert_eq!(&packet[2..8], &self.device.mac);
        assert!(packet[26..28] == token.to_be_bytes());
        let mut body = &packet[32..];
        if let Some(secret) = auth {
            for (kind, value) in [(0x0200u16, &secret[0]), (0x0202, &secret[1])] {
                let value = value.to_bytes_with_nul();
                assert!(body[..2] == kind.to_be_bytes());
                assert!(body[2..4] == (value.len() as u16).to_be_bytes());
                assert!(body[4..].starts_with(value));
                body = &body[4 + value.len()..];
            }
        }
        assert!(body.starts_with(request) && body[request.len()..] == [255, 255, 0, 0]);
        packet.truncate(32);
        packet[1] += 1;
        packet[26..28].copy_from_slice(&(token + 1).to_be_bytes());
        (addr, packet)
    }

    async fn login<'a>(
        &self,
        client: &mut Client<'_>,
        secret: &'a [CString; 2],
        status: i32,
    ) -> Result<Session<'a>, Error> {
        let (result, ()) = tokio::join!(
            Session::login(client, self.device, &secret[0], &secret[1], WAIT),
            async {
                self.step(0, TOKEN, &[], None, 0).await;
                self.step(1, &[], &[], Some(secret), status).await;
            }
        );
        result
    }
}

fn ephemeral() -> [CString; 2] {
    std::array::from_fn(|_| CString::new(getrandom::u64().unwrap().to_string()).unwrap())
}

const TOKEN: &[u8] = &[9, 1, 0, 0];
const SELECT: &[u8] = &[0x43, 0, 0, 0];
const SET: &[u8] = &[0x43, 0, 0, 1, 1];
const DISABLED: &[u8] = &[0x43, 0, 0, 1, 0];

#[tokio::test]
async fn authenticated_changes_need_a_matching_readback() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    assert!(matches!(
        peer.login(&mut client, &secret, 5).await,
        Err(Error::Reply(DecodeError::DeviceError(5)))
    ));
    let mut session = peer.login(&mut client, &secret, 0).await.unwrap();
    let desired = Change::loop_prevention(true);
    let writes = desired.records();
    let readback = [desired.selector()];
    let mut other = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let result = session
        .change(&mut other, &writes, &readback, WAIT, |r| desired.matches(r))
        .await;
    assert!(matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput));
    for (token, reply) in [(2, SET), (5, DISABLED)] {
        let (result, ()) = tokio::join!(
            session.change(&mut client, &writes, &readback, WAIT, |r| desired
                .matches(r)),
            async {
                peer.step(token, TOKEN, &[], None, 0).await;
                peer.step(token + 1, SET, &[], Some(&secret), 0).await;
                peer.step(token + 2, SELECT, reply, None, 0).await;
            }
        );
        if reply == SET {
            result.unwrap();
            assert!(!session.pending_change());
        } else {
            assert!(
                matches!(result, Err(Error::Unconfirmed(e)) if matches!(*e,Error::VerificationMismatch))
            );
            assert!(session.pending_change());
        }
    }
}

#[tokio::test]
async fn dropping_a_sent_change_blocks_an_implicit_retry_but_allows_inspection() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    let mut session = peer.login(&mut client, &secret, 0).await.unwrap();
    let desired = Change::loop_prevention(true);
    let writes = desired.records();
    let readback = [desired.selector()];
    tokio::select! {
        _ = session.change(&mut client, &writes, &readback, WAIT, |_| Ok(true)) => panic!("no acknowledgement sent"),
        _ = async {
            peer.step(2, TOKEN, &[], None, 0).await;
            let (_, packet) = peer.receive().await;
            assert_eq!(packet[1], 3);
        } => {}
    }
    assert!(session.pending_change());
    assert!(matches!(
        session
            .change(&mut client, &writes, &readback, WAIT, |_| Ok(true))
            .await,
        Err(Error::PendingChange)
    ));
    let (packet, ()) = tokio::join!(
        session.read(&mut client, &readback, WAIT),
        peer.step(3, SELECT, SET, None, 0)
    );
    assert!(desired.matches(&packet.unwrap().reply().unwrap()).unwrap());
}

#[tokio::test]
async fn interleaved_sessions_keep_tokens_on_their_own_devices() {
    let first = Peer::new().await;
    let mut second = Peer::new().await;
    second.device.mac[5] = 3;
    second.key = first.key;
    let mut client = Client::bind(LOCAL, HOST, &first.key).unwrap();
    let secrets = [ephemeral(), ephemeral()];
    let mut a = first.login(&mut client, &secrets[0], 0).await.unwrap();
    let mut b = second.login(&mut client, &secrets[1], 0).await.unwrap();
    let readback = [Change::loop_prevention(true).selector()];
    for (session, peer, token) in [(&mut a, &first, 2), (&mut b, &second, 2)] {
        let (result, ()) = tokio::join!(
            session.read(&mut client, &readback, WAIT),
            peer.step(token, SELECT, SET, None, 0)
        );
        assert_eq!(result.unwrap().device, peer.device);
    }
}

#[tokio::test]
async fn backup_preserves_packet_boundaries_and_requires_the_final_packet() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    let mut session = peer.login(&mut client, &secret, 0).await.unwrap();
    for (token, complete) in [(2, true), (4, false)] {
        let mut fragments = Vec::new();
        let (result, ()) = tokio::join!(
            session.backup(&mut client, Duration::from_millis(250), |part| {
                fragments.push(part.to_vec());
                Ok(())
            }),
            async {
                peer.step(token, TOKEN, &[], None, 0).await;
                let (addr, header) = peer
                    .check_request(token + 1, &[3, 0, 0, 0], Some(&secret))
                    .await;
                let mut first = header.clone();
                first[23] = 1;
                first.extend([3, 0, 0, 2, 1, 2, 3, 0, 0, 1, 3, 255, 255, 0, 0]);
                first[20..22].copy_from_slice(&47u16.to_be_bytes());
                peer.reply(addr, &first).await;
                if complete {
                    let mut last = header;
                    last.extend([3, 0, 0, 1, 4, 255, 255, 0, 0]);
                    last[20..22].copy_from_slice(&41u16.to_be_bytes());
                    peer.reply(addr, &last).await;
                }
            }
        );
        if complete {
            result.unwrap();
            assert_eq!(fragments, [vec![1, 2, 3], vec![4]]);
        } else {
            assert!(matches!(result, Err(Error::Timeout)));
            assert_eq!(fragments, [vec![1, 2, 3]]);
        }
    }
}

#[tokio::test]
async fn reserved_records_require_a_separate_action() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    let mut session = peer.login(&mut client, &secret, 0).await.unwrap();
    for kind in [
        0x0202, 0x0210, 0x0300, 0x0301, 0x0500, 0x0600, 0x4000, 0x4200,
    ] {
        let writes = [READ[0], Record { kind, value: &[] }];
        let result = session
            .change(&mut client, &writes, READ, WAIT, |_| Ok(true))
            .await;
        assert!(
            matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput)
        );
    }
    let test = CableTest::new(3, 8).unwrap();
    let (ack, ()) = tokio::join!(
        session.action(&mut client, Action::CableTest(&test), WAIT),
        async {
            peer.step(2, TOKEN, &[], None, 0).await;
            peer.step(
                3,
                &[0x42, 0, 0, 6, 3, 1, 0, 0, 0, 0],
                &[0x42, 0, 0, 6, 3, 2, 0, 0, 0, 26],
                Some(&secret),
                0,
            )
            .await;
        }
    );
    let Acknowledgement::Cable(result) = ack.unwrap() else {
        panic!("missing cable result")
    };
    assert_eq!(result.condition, Condition::Open);
    assert_eq!(result.distance, 26);
}

#[tokio::test]
async fn restore_checks_session_target_and_sends_one_file_record() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    let mut session = peer.login(&mut client, &secret, 0).await.unwrap();
    let mut file = [0; 2258];
    file[..4].copy_from_slice(&[0x23, 0x89, 0x23, 0x89]);
    let restore = |mac| {
        let identity = RestoreDevice {
            mac,
            model: b"test",
            hardware: b"6",
            firmware: b"synthetic",
        };
        Action::Restore {
            profile: BackupProfile::SG108E_V6,
            file: &file,
            source: identity,
            target: identity,
        }
    };
    let mismatch = session.action(&mut client, restore([4; 6]), WAIT).await;
    assert!(matches!(mismatch, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput));
    let (ack, ()) = tokio::join!(session.action(&mut client, restore(SWITCH), WAIT), async {
        peer.step(2, TOKEN, &[], None, 0).await;
        let mut request = vec![3, 1, 8, 0xd2];
        request.extend(file);
        peer.step(3, &request, &[], Some(&secret), 0).await;
    });
    assert_eq!(ack.unwrap(), Acknowledgement::Accepted);
}

#[tokio::test]
async fn replacement_sends_the_complete_account_bundle_once() {
    for acknowledged in [true, false] {
        let peer = Peer::new().await;
        let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
        let current = ephemeral();
        let new = ephemeral();
        let replacement = Replacement::new(&new[0], &new[1]).unwrap();
        let session = peer.login(&mut client, &current, 0).await.unwrap();
        let (result, ()) = tokio::join!(
            session.replace_credentials(&mut client, &replacement, Duration::from_millis(250)),
            async {
                peer.step(2, TOKEN, &[], None, 0).await;
                let (addr, mut packet) = peer.receive().await;
                assert_eq!(packet[1], 3);
                assert!(packet[26..28] == 3u16.to_be_bytes());
                let mut body = &packet[32..];
                for (kind, field) in (0x0200u16..=0x0203).zip(current.iter().chain(&new)) {
                    let value = field.as_bytes_with_nul();
                    assert!(body[..2] == kind.to_be_bytes());
                    assert!(body[2..4] == (value.len() as u16).to_be_bytes());
                    assert!(body[4..].starts_with(value));
                    body = &body[4 + value.len()..];
                }
                assert!(body == [255, 255, 0, 0]);
                if acknowledged {
                    packet.truncate(32);
                    packet[1] = 4;
                    packet[20..22].copy_from_slice(&36u16.to_be_bytes());
                    packet.extend([255, 255, 0, 0]);
                    peer.reply(addr, &packet).await;
                }
            }
        );
        // Catch duplicate sends, including retries during the lost reply.
        peer.assert_quiet().await;
        if acknowledged {
            assert_eq!(result.unwrap(), Acknowledgement::Accepted);
        } else {
            assert!(
                matches!(result, Err(Error::Unconfirmed(cause)) if matches!(*cause, Error::Timeout))
            );
        }
    }
}

// Two independent streams stand in for two different envelopes. This only
// checks routing and the provider contract, never a proprietary cipher.
struct TestProvider {
    offer: &'static [u8],
    key: Option<[u8; 32]>,
}

impl SessionProtection for TestProvider {
    fn setup_value(&self) -> &[u8] {
        self.offer
    }

    fn transform(&self, packet: &mut [u8]) -> bool {
        let Some(key) = self.key else { return false };
        Rc4::new_from_slice(&key).unwrap().apply_keystream(packet);
        true
    }
}

// A synthetic 10-byte value matches the reference provider's short profile.
const OFFER: &[u8] = &[0; 10];

impl Peer {
    async fn control(&self, token: u16, value: &[u8], status: i32) {
        let (addr, packet) = self.control_reply(token, value, status).await;
        self.reply(addr, &packet).await;
    }

    async fn control_reply(&self, token: u16, value: &[u8], status: i32) -> (SocketAddr, Vec<u8>) {
        let (addr, mut packet) = self.receive().await;
        assert_eq!(packet[1], 3);
        assert!(packet[26..28] == token.to_be_bytes());
        assert!(packet[32..36] == [2, 16, 0, value.len() as u8]);
        assert!(packet[36..].starts_with(value));
        assert!(packet[36 + value.len()..] == [255, 255, 0, 0]);
        packet.truncate(32);
        packet[1] = 4;
        packet[16..20].copy_from_slice(&status.to_be_bytes());
        packet[20..22].copy_from_slice(&36u16.to_be_bytes());
        packet[26..28].copy_from_slice(&(token + 1).to_be_bytes());
        packet.extend([255, 255, 0, 0]);
        (addr, packet)
    }

    async fn tokenless(&mut self, client: &mut Client<'_>) -> TokenlessReader<'static> {
        let mut key = [0; 32];
        getrandom::fill(&mut key).unwrap();
        let provider = TestProvider {
            offer: OFFER,
            key: Some(key),
        };
        let device = self.device;
        let (reader, ()) = tokio::join!(
            TokenlessReader::open(client, device, provider, WAIT),
            async {
                let (addr, packet) = self.control_reply(0, OFFER, 4098).await;
                self.key = key;
                self.reply(addr, &packet).await;
            }
        );
        reader.unwrap()
    }

    async fn assert_quiet(&self) {
        let mut byte = [0; 1];
        let receive = self.socket.recv_from(&mut byte);
        assert!(timeout(Duration::from_millis(50), receive).await.is_err());
    }
}

#[tokio::test]
async fn protected_data_between_static_setup_and_explicit_clear() {
    for (offer, status) in [(OFFER, 0), (&[0; 130][..], 8)] {
        let mut peer = Peer::new().await;
        let static_key = peer.key;
        let mut key = [0; 32];
        getrandom::fill(&mut key).unwrap();
        let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
        let secret = ephemeral();
        let provider = TestProvider {
            offer,
            key: Some(key),
        };
        let device = peer.device;
        let (result, ()) = tokio::join!(
            async {
                let mut session = Session::login_protected(
                    &mut client,
                    device,
                    &secret[0],
                    &secret[1],
                    provider,
                    WAIT,
                )
                .await
                .unwrap();
                session.read(&mut client, READ, WAIT).await.unwrap();
                session.clear_device_session(&mut client, WAIT).await
            },
            async {
                peer.control(0, offer, 4098).await;
                peer.key = key;
                peer.step(1, TOKEN, &[], None, 0).await;
                peer.step(2, &[], &[], Some(&secret), 0).await;
                peer.step(3, &[0x36, 0, 0, 0], &[], None, 0).await;
                peer.step(4, TOKEN, &[], None, status).await;
                if status == 0 {
                    peer.key = static_key;
                    peer.control(5, &[], 4098).await;
                }
            }
        );
        if status == 0 {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(Error::Reply(DecodeError::DeviceError(8)))
            ));
            peer.assert_quiet().await;
        }
    }
}

#[tokio::test]
async fn rejected_setup_or_provider_failure_stops_before_credentials() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let secret = ephemeral();
    for (offer, status) in [(&[][..], 0), (OFFER, 0), (OFFER, 4098)] {
        let provider = TestProvider { offer, key: None };
        let (result, ()) = tokio::join!(
            Session::login_protected(
                &mut client,
                peer.device,
                &secret[0],
                &secret[1],
                provider,
                WAIT
            ),
            async {
                if !offer.is_empty() {
                    peer.control(0, offer, status).await;
                }
            }
        );
        if offer.is_empty() {
            assert!(
                matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput)
            );
        } else if status == 0 {
            assert!(
                matches!(result, Err(Error::Unconfirmed(e)) if matches!(*e, Error::Reply(DecodeError::UnexpectedSessionStatus(0))))
            );
        } else {
            assert!(matches!(result, Err(Error::ProtectionFailed)));
        }
        peer.assert_quiet().await;
    }
}

#[tokio::test]
async fn setup_ack_without_a_successful_token_read_never_sends_credentials_or_clear() {
    let mut peer = Peer::new().await;
    let static_key = peer.key;
    let mut key = [0; 32];
    getrandom::fill(&mut key).unwrap();
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let secret = ephemeral();
    let provider = TestProvider {
        offer: OFFER,
        key: Some(key),
    };
    let device = peer.device;
    let (result, ()) = tokio::join!(
        Session::login_protected(&mut client, device, &secret[0], &secret[1], provider, WAIT),
        async {
            peer.control(0, OFFER, 4098).await;
            peer.key = key;
            peer.step(1, TOKEN, &[], None, 4098).await;
        }
    );
    assert!(matches!(
        result,
        Err(Error::Reply(DecodeError::DeviceError(4098)))
    ));
    peer.assert_quiet().await;
}

#[tokio::test]
async fn tokenless_profile_requires_the_correct_protected_setup_reply() {
    let mut peer = Peer::new().await;
    let static_key = peer.key;
    let mut key = [0; 32];
    getrandom::fill(&mut key).unwrap();
    let provider = TestProvider {
        offer: OFFER,
        key: Some(key),
    };
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let device = peer.device;
    let (result, ()) = tokio::join!(
        TokenlessReader::open(&mut client, device, provider, WAIT),
        async {
            let (addr, mut packet) = peer.control_reply(0, OFFER, 4098).await;
            // Neither a static success nor an old protected success can
            // override the matching protected rejection.
            peer.reply(addr, &packet).await;
            peer.key = key;
            packet[15] ^= 1;
            peer.reply(addr, &packet).await;
            packet[15] ^= 1;
            packet[16..20].copy_from_slice(&0i32.to_be_bytes());
            peer.reply(addr, &packet).await;
        }
    );
    assert!(
        matches!(result, Err(Error::Unconfirmed(e)) if matches!(*e, Error::Reply(DecodeError::UnexpectedSessionStatus(0))))
    );
    peer.assert_quiet().await;
}

#[tokio::test]
async fn tokenless_reads_and_verified_writes_share_the_original_channel() {
    let mut peer = Peer::new().await;
    let static_key = peer.key;
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let mut other = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let mut reader = peer.tokenless(&mut client).await;
    let desired = Change::loop_prevention(true);
    let writes = desired.records();
    let readback = [desired.selector()];
    assert!(
        matches!(reader.read(&mut other, readback[0], WAIT).await, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput)
    );
    let (result, ()) = tokio::join!(
        reader.read(&mut client, readback[0], WAIT),
        peer.step(0, SELECT, DISABLED, None, 0)
    );
    assert!(!desired.matches(&result.unwrap().reply().unwrap()).unwrap());
    let secret = ephemeral();
    let mut session = reader.with_credentials(&secret[0], &secret[1]);
    for (socket, selectors) in [
        (&mut other, readback.as_slice()),
        (&mut client, &[readback[0]; 2][..]),
    ] {
        let result = session
            .change(socket, &writes, selectors, WAIT, |_| Ok(true))
            .await;
        assert!(
            matches!(result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidInput)
        );
    }
    // Every synthetic reply contains a nonzero token. Ignore it on this profile.
    let (result, ()) = tokio::join!(
        session.change(&mut client, &writes, &readback, WAIT, |r| desired
            .matches(r)),
        async {
            peer.step(0, SET, &[], Some(&secret), 0).await;
            peer.step(0, SELECT, SET, None, 0).await;
        }
    );
    result.unwrap();
    assert!(
        matches!(session.clear_device_session(&mut client, WAIT).await, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::Unsupported)
    );
    peer.assert_quiet().await;
}

#[tokio::test]
async fn tokenless_credentials_can_be_checked_without_a_change() {
    let mut peer = Peer::new().await;
    let static_key = peer.key;
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let secret = ephemeral();
    let reader = peer.tokenless(&mut client).await;
    let mut session = reader.with_credentials(&secret[0], &secret[1]);
    for status in [1, 0] {
        let (result, ()) = tokio::join!(
            session.check_credentials(&mut client, WAIT),
            peer.step(0, &[], &[], Some(&secret), status)
        );
        match status {
            0 => result.unwrap(),
            _ => assert!(matches!(
                result,
                Err(Error::Reply(DecodeError::DeviceError(1)))
            )),
        }
        assert!(!session.pending_change());
    }
}

#[tokio::test]
async fn tokenless_cancelled_write_and_displaced_session_do_not_trigger_replay() {
    let mut peer = Peer::new().await;
    let static_key = peer.key;
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let secret = ephemeral();
    let mut session = peer
        .tokenless(&mut client)
        .await
        .with_credentials(&secret[0], &secret[1]);
    let desired = Change::loop_prevention(true);
    let writes = desired.records();
    let readback = [desired.selector()];
    tokio::select! {
        _ = session.change(&mut client, &writes, &readback, WAIT, |_| Ok(true)) => panic!("no acknowledgement sent"),
        _ = peer.check_request(0, SET, Some(&secret)) => {}
    }
    assert!(session.pending_change());
    assert!(matches!(
        session
            .change(&mut client, &writes, &readback, WAIT, |_| Ok(true))
            .await,
        Err(Error::PendingChange)
    ));
    let (result, ()) = tokio::join!(
        session.read(&mut client, &readback, Duration::from_millis(250)),
        async {
            let (addr, mut packet) = peer.check_request(0, SELECT, None).await;
            // A different client has replaced the session on the switch.
            getrandom::fill(&mut peer.key).unwrap();
            packet.extend(SET);
            packet.extend([255, 255, 0, 0]);
            let len = packet.len() as u16;
            packet[20..22].copy_from_slice(&len.to_be_bytes());
            peer.reply(addr, &packet).await;
        }
    );
    assert!(matches!(result, Err(Error::Timeout)));
    assert!(session.pending_change());
    peer.assert_quiet().await;
}

// A loopback peer shares only its own provider with its client. Independent
// byte fixtures in client::native check the provider separately.
struct Shared(Arc<NativeProtection>);

impl SessionProtection for Shared {
    fn setup_value(&self) -> &[u8] {
        self.0.setup_value()
    }
    fn transform(&self, packet: &mut [u8]) -> bool {
        self.0.transform(packet)
    }
}

#[tokio::test]
async fn native_sessions_interleave_both_profiles_and_verify_changes() {
    let mut first = Peer::new().await;
    let mut second = Peer::new().await;
    second.key = first.key;
    second.device.mac[5] = 3;
    let static_key = first.key;
    let mut client = Client::bind(LOCAL, HOST, &static_key).unwrap();
    let secrets = [ephemeral(), ephemeral()];
    let a = Arc::new(NativeProtection::new(OfferFormat::GoShort).unwrap());
    let b = Arc::new(NativeProtection::new(OfferFormat::FixedLong).unwrap());
    let (reader, ()) = tokio::join!(
        TokenlessReader::open(&mut client, first.device, Shared(a.clone()), WAIT),
        async {
            let (addr, ack) = first.control_reply(0, a.setup_value(), 4098).await;
            first.native = Some(a);
            first.reply(addr, &ack).await;
        }
    );
    let mut tokenless = reader
        .unwrap()
        .with_credentials(&secrets[0][0], &secrets[0][1]);
    let (session, ()) = tokio::join!(
        Session::login_protected(
            &mut client,
            second.device,
            &secrets[1][0],
            &secrets[1][1],
            Shared(b.clone()),
            WAIT
        ),
        async {
            second.control(0, b.setup_value(), 4098).await;
            second.native = Some(b);
            second.step(1, TOKEN, &[], None, 0).await;
            second.step(2, &[], &[], Some(&secrets[1]), 0).await;
        }
    );
    let mut token = session.unwrap();
    let desired = Change::loop_prevention(true);
    let writes = desired.records();
    let readback = [desired.selector()];
    for (session, peer, secret, refresh) in [
        (&mut tokenless, &first, &secrets[0], false),
        (&mut token, &second, &secrets[1], true),
    ] {
        let (result, ()) = tokio::join!(
            session.change(&mut client, &writes, &readback, WAIT, |reply| desired
                .matches(reply)),
            async {
                if refresh {
                    peer.step(3, TOKEN, &[], None, 0).await;
                }
                peer.step(if refresh { 4 } else { 0 }, SET, &[], Some(secret), 0)
                    .await;
                peer.step(if refresh { 5 } else { 0 }, SELECT, SET, None, 0)
                    .await;
            }
        );
        result.unwrap();
        assert!(!session.pending_change());
    }

    // Interrupt one device after send. The other session remains usable.
    tokio::select! {
        _ = tokenless.change(&mut client, &writes, &readback, WAIT, |_| Ok(true)) => panic!("no acknowledgement sent"),
        _ = first.check_request(0, SET, Some(&secrets[0])) => {}
    }
    assert!(tokenless.pending_change());
    let (result, ()) = tokio::join!(
        token.read(&mut client, &readback, WAIT),
        second.step(6, SELECT, &[], None, 8)
    );
    assert!(matches!(
        result,
        Err(Error::Reply(DecodeError::DeviceError(8)))
    ));
    first.assert_quiet().await;
    second.assert_quiet().await;
}
