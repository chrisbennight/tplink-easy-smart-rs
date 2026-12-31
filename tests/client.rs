//! All datagrams stay on ephemeral loopback sockets. The simulated switch
//! checks the request bytes independently of the crate's packet writer.
use rc4::{KeyInit, Rc4, StreamCipher};
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};
use tplink_easy_smart::{
    DecodeError, Record,
    client::{Client, Device, Error},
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
            device: Device {
                address,
                mac: SWITCH,
            },
        }
    }

    async fn request(&self, discovery: bool) -> (SocketAddr, Vec<u8>) {
        let mut packet = vec![0; 1024];
        let (n, client) = timeout(WAIT, self.socket.recv_from(&mut packet))
            .await
            .unwrap()
            .unwrap();
        packet.truncate(n);
        Rc4::new_from_slice(&self.key)
            .unwrap()
            .apply_keystream(&mut packet);
        assert_eq!(&packet[8..14], &HOST);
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
        assert_eq!(&packet[20..22], &(n as u16).to_be_bytes());
        packet[1] = 2;
        packet[2..8].copy_from_slice(&SWITCH);
        (client, packet)
    }

    async fn reply(&self, client: SocketAddr, packet: &[u8]) {
        let mut bytes = packet.to_vec();
        Rc4::new_from_slice(&self.key)
            .unwrap()
            .apply_keystream(&mut bytes);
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

#[tokio::test]
async fn cancelled_read_and_foreign_replies_cannot_answer_next_request() {
    let peer = Peer::new().await;
    let mut client = Client::bind(LOCAL, HOST, &peer.key).unwrap();
    let (addr, mut stale) = tokio::select! {
        _ = client.read(peer.device, READ, WAIT) => panic!("first request ended early"),
        first = peer.request(false) => first,
    };
    stale[19] = 8;
    // Simulate an old queued reply whose sequence is about to be reused.
    let first = u16::from_be_bytes([stale[14], stale[15]]);
    let mut queued = stale.clone();
    queued[14..16].copy_from_slice(&((first + 1) % 1000).to_be_bytes());
    peer.reply(addr, &queued).await;
    let (result, ()) = tokio::join!(client.read(peer.device, READ, WAIT), async {
        let (addr, mut p) = peer.request(false).await;
        assert_eq!(queued[14..16], p[14..16]);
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
