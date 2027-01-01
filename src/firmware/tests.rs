use super::*;
use std::net::SocketAddr;
use std::{ffi::CString, net::SocketAddrV4};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
};

const OLD: &str = "1.0.0 Build 20221012 Rel.50168";
const NEW: &str = "1.0.0 Build 20230619 Rel.64001";
const WAIT: Duration = Duration::from_secs(60);
const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];
// Inert layout fixture. No vendor code or valid firmware integrity fields.
const DATA: &[u8] = b"test\x00\x00\x00\x03\x05xxx\x28PE\x03abc";
fn release() -> Release<'static> {
    Release {
        hardware: HARDWARE,
        build: NEW,
        sha256: Sha256::digest(DATA).into(),
    }
}
fn fixture() -> Image<'static> {
    Image::validate(release(), "demo.bin", DATA).unwrap()
}

#[test]
fn reject_untrusted_inputs() {
    for (name, data) in [
        ("demo.bin", b"abc".as_slice()),
        ("bad/name.bin", DATA),
        ("../demo.bin", &[0; 32]),
        ("demo.zip", &[0; 20]),
        ("bad\r\n.bin", &[0; 18]),
        ("demo.bin", &[0; 32]),
    ] {
        let release = Release {
            hardware: HARDWARE,
            build: NEW,
            sha256: Sha256::digest(data).into(),
        };
        assert!(matches!(
            Image::validate(release, name, data),
            Err(Error::Image)
        ));
    }
    let mut modified = DATA.to_vec();
    *modified.last_mut().unwrap() ^= 1;
    assert!(Image::validate(release(), "demo.bin", &modified).is_err());
    for offset in [4, 8, 12] {
        let mut changed = DATA.to_vec();
        changed[offset] ^= 1;
        let metadata = Release {
            sha256: Sha256::digest(&changed).into(),
            ..release()
        };
        assert!(Image::validate(metadata, "demo.bin", &changed).is_err());
    }
    assert!(!full_build("1.0.0"));
    let target = target();
    let mut incompatible = target;
    incompatible
        .device
        .address
        .set_ip(Ipv4Addr::new(127, 0, 0, 2));
    incompatible.device.mac[5] += 1;
    incompatible.hardware = "TL-SG1428PE 3.6";
    assert!(Upgrade::batch(fixture(), vec![target, incompatible]).is_err());
    assert!(Upgrade::batch(fixture(), vec![target, target]).is_err());
    assert!(WebSession::new(target.device, "").is_err());
    assert!(WebSession::new(target.device, "x=\r\n").is_err());
}
fn target() -> Target<'static> {
    Target {
        device: Device {
            address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 29808),
            mac: MAC,
        },
        hardware: HARDWARE,
        running: OLD,
    }
}

#[test]
fn response_grammar() {
    assert_eq!(
        http::classify(r#"var tip = ""; if (true) tip="Failed to erase/write flash memory!";"#),
        Err(Error::Reported(Failure::Flash))
    );
    for body in [r#"var tip = "";"#, r#"<script>tip="";</script>"#] {
        assert_eq!(http::classify(body), Ok(()))
    }
    for body in [
        r#"var tip = "Invalid image! Please double check!";"#,
        r#"var tip;tip="Invalid image! Please double check!";</script>"#,
        r#"tip="";tip="Invalid image! Please double check!";"#,
    ] {
        assert_eq!(
            http::classify(body),
            Err(Error::Reported(Failure::InvalidImage))
        );
    }
    for body in [
        "",
        r#"tip="";tip="";"#,
        r#"var tip=""; /* tip="Failed to erase/write flash memory!"; */"#,
        r#"<script>var tip=""; /* tip="Failed to erase/write flash memory!"; */</script>"#,
        r#"<!-- <script>var tip = "";</script> -->"#,
        r#"<script type="text/plain">tip="";</script>"#,
        r#"tip="";<form action="logon.cgi">"#,
        r#"other_tip="";"#,
        r#"if (true) tip="";"#,
        r#"if (false) { tip=""; }"#,
        r#"<script>if (false)
tip="";</script>"#,
        r#"tip=""; if (true) tip="unknown";"#,
        r#"tip="unknown";"#,
        r#"tip="unfinished"#,
    ] {
        assert_eq!(http::classify(body), Err(Error::Unconfirmed));
    }
    assert_eq!(http::multipart(&fixture(), "-----offline").len(), 166);
}

struct Peer {
    udp: UdpSocket,
    tcp: TcpListener,
    device: Device,
    key: [u8; 32],
    secret: [CString; 2],
    wrong_host: bool,
}
impl Peer {
    async fn new() -> Self {
        let udp = UdpSocket::bind(LOCAL).await.unwrap();
        let SocketAddr::V4(address) = udp.local_addr().unwrap() else {
            unreachable!()
        };
        let tcp = TcpListener::bind(LOCAL).await.unwrap();
        let mut key = [0; 32];
        getrandom::fill(&mut key).unwrap();
        Self {
            udp,
            tcp,
            key,
            device: Device { address, mac: MAC },
            wrong_host: false,
            secret: std::array::from_fn(|_| {
                CString::new(getrandom::u64().unwrap().to_string()).unwrap()
            }),
        }
    }

    fn web(&self) -> WebSession {
        let mut web =
            WebSession::new(self.device, &format!("id={}", getrandom::u64().unwrap())).unwrap();
        web.port = self.tcp.local_addr().unwrap().port();
        web
    }

    async fn step(&self, token: u16, auth: bool, kind: Option<u16>, response: &[u8], status: i32) {
        let mut p = vec![0; 8192];
        let (n, sender) = self.udp.recv_from(&mut p).await.unwrap();
        p.truncate(n);
        crate::wire::apply_static(&self.key, &mut p).unwrap();
        assert_eq!(p[1], if auth { 3 } else { 1 });
        assert_eq!(&p[2..8], self.device.mac);
        assert!(p[26..28] == token.to_be_bytes());
        let mut body = &p[32..];
        if auth {
            for (kind, field) in [0x200u16, 0x202].into_iter().zip(&self.secret) {
                let value = field.as_bytes_with_nul();
                assert!(body.starts_with(&kind.to_be_bytes()) && body[4..].starts_with(value));
                body = &body[4 + value.len()..];
            }
        }
        if let Some(kind) = kind {
            assert!(body[..2] == kind.to_be_bytes() && body[2..4] == [0, 0]);
            body = &body[4..];
        }
        assert!(body == [255, 255, 0, 0]);
        p.truncate(32);
        p[1] += 1;
        if self.wrong_host && kind == Some(0x600) {
            p[8] ^= 1;
        }
        p[16..20].copy_from_slice(&status.to_be_bytes());
        p[26..28].copy_from_slice(&(token + 1).to_be_bytes());
        p.extend(response);
        p.extend([255, 255, 0, 0]);
        let size = p.len() as u16;
        p[20..22].copy_from_slice(&size.to_be_bytes());
        crate::wire::apply_static(&self.key, &mut p).unwrap();
        self.udp.send_to(&p, sender).await.unwrap();
    }

    async fn login(&self, client: &mut Client<'_>) -> Session<'_> {
        let (session, ()) = tokio::join!(
            Session::login(client, self.device, &self.secret[0], &self.secret[1], WAIT),
            async {
                self.step(0, false, Some(0x901), &[], 0).await;
                self.step(1, true, None, &[], 0).await;
            }
        );
        session.unwrap()
    }

    async fn rediscover(&mut self, client: &mut Client<'_>) {
        // Linux routes the whole 127/8 range to loopback. Other platforms
        // may require explicit aliases, so exercise discovery in place there.
        let previous = self.device;
        let moved = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 3), previous.address.port());
        let destination = match UdpSocket::bind(moved).await {
            Ok(socket) => {
                self.udp = socket;
                moved
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrNotAvailable
                    && !cfg!(target_os = "linux") =>
            {
                previous.address
            }
            Err(e) => panic!("loopback peer unavailable: {e}"),
        };
        let (result, ()) = tokio::join!(
            client.rediscover(destination, previous.mac, Duration::from_millis(150)),
            async {
                let mut p = [0u8; 36];
                let (n, source) = self.udp.recv_from(&mut p).await.unwrap();
                assert_eq!(n, 36);
                crate::wire::apply_static(&self.key, &mut p).unwrap();
                assert_eq!(p[1], 0);
                p[1] = 2;
                p[2..8].copy_from_slice(&previous.mac);
                crate::wire::apply_static(&self.key, &mut p).unwrap();
                self.udp.send_to(&p, source).await.unwrap();
            }
        );
        self.device = result.unwrap();
        assert_eq!(self.device.address, destination);
    }

    async fn information(&self, build: &str) {
        let mut data = Vec::new();
        for (kind, bytes) in [
            (3u16, MAC.as_slice()),
            (4, &self.device.address.ip().octets()),
            (5, &[255, 0, 0, 0]),
            (7, build.as_bytes()),
            (8, HARDWARE.as_bytes()),
        ] {
            data.extend(kind.to_be_bytes());
            data.extend((bytes.len() as u16).to_be_bytes());
            data.extend(bytes);
        }
        self.step(2, false, Some(2), &data, 0).await;
    }

    async fn prepare(&self, ack: i32) {
        self.information(OLD).await;
        let info = format!(
            r#"<script>var info_ds = {{ macStr:["02-00-00-00-00-02"],hardwareStr:["{HARDWARE}"],firmwareStr:["{OLD}"] }};</script>"#
        );
        self.http(false, 200, &info).await;
        self.step(3, false, Some(0x901), &[], 0).await;
        self.step(4, true, Some(0x600), &[], ack).await;
    }

    async fn http(&self, upload: bool, status: u16, body: &str) {
        let (mut stream, addr) = self.tcp.accept().await.unwrap();
        assert!(addr.ip().is_loopback());
        let mut data = Vec::new();
        while !data.ends_with(b"\r\n\r\n") {
            data.push(stream.read_u8().await.unwrap());
            assert!(data.len() < 8192)
        }
        let headers = std::str::from_utf8(&data).unwrap();
        assert!(headers.contains("\r\ncookie: "));
        if upload {
            assert!(headers.starts_with("POST /httpupg.cgi?cmd=fw_upgrade HTTP/1.1\r\n"));
            assert!(!headers.contains("transfer-encoding"));
            let boundary = headers
                .split_once("boundary=")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap();
            let len = headers
                .split_once("content-length: ")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut payload = vec![0; len];
            stream.read_exact(&mut payload).await.unwrap();
            assert_eq!(payload, http::multipart(&fixture(), boundary));
        } else {
            assert!(headers.starts_with("GET /SystemInfoRpm.htm HTTP/1.1\r\n"))
        }
        if status != 0 {
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    }
}

async fn scenario(status: u16, ack: i32, response: &str, expected: Outcome) {
    let mut peer = Peer::new().await;
    peer.wrong_host = status == 1;
    let key = peer.key;
    let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &key).unwrap();
    let mut second = target();
    second.device.address.set_ip(Ipv4Addr::new(127, 0, 0, 2));
    second.device.mac[5] = 3;
    let mut plan = Upgrade::batch(fixture(), vec![target(), second]).unwrap();
    // Substitute ephemeral ports after checking the production profile.
    plan.targets[0].device = peer.device;
    let mut session = peer.login(&mut client).await;
    assert_eq!(
        plan.upload_next(&mut client, &mut session, peer.web(), DELAY + UPLOAD_WINDOW)
            .await,
        Err(Error::Deadline)
    );
    assert!(!session.pending_change());
    assert_eq!(plan.outcomes(), [Outcome::Ready, Outcome::Ready]);
    let mut wrong = peer.web();
    wrong.device = second.device;
    assert_eq!(
        plan.upload_next(&mut client, &mut session, wrong, WAIT)
            .await,
        Err(Error::Target)
    );
    let (result, ()) = tokio::join!(
        plan.upload_next(&mut client, &mut session, peer.web(), WAIT),
        async {
            peer.prepare(ack).await;
            if ack == 0 && !peer.wrong_host {
                peer.http(true, status, response).await
            }
        }
    );
    if ack != 0 {
        assert_eq!(result, Err(Error::Status(ack)))
    }
    assert_eq!(result.is_ok(), expected == Outcome::AwaitingVerification);
    assert_eq!(plan.outcomes(), [expected, Outcome::Ready]);
    assert_eq!(
        plan.upload_next(&mut client, &mut session, peer.web(), WAIT)
            .await,
        Err(Error::State)
    );
    assert!(session.pending_change());
    if expected == Outcome::AwaitingVerification || status == 0 {
        drop(session);
        peer.rediscover(&mut client).await;
        let mut other = Peer::new().await;
        other.device.mac[5] = 4;
        let mut other_client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &other.key).unwrap();
        let mut unrelated = other.login(&mut other_client).await;
        assert_eq!(
            plan.verify(&mut other_client, &mut unrelated, WAIT).await,
            Err(Error::Target)
        );
        for build in [OLD, NEW] {
            let mut fresh = peer.login(&mut client).await;
            let (result, ()) = tokio::join!(
                plan.verify(&mut client, &mut fresh, WAIT),
                peer.information(build)
            );
            assert_eq!(result.is_ok(), build == NEW);
        }
        assert_eq!(plan.outcomes(), [Outcome::Verified, Outcome::Ready]);
    }
}

#[tokio::test]
async fn transfer_and_recovery() {
    tokio::time::timeout(Duration::from_secs(10), async {
        scenario(200, 0, r#"var tip = "";"#, Outcome::AwaitingVerification).await;
        scenario(
            200,
            0,
            r#"tip="Invalid image! Please double check!";"#,
            Outcome::Reported(Failure::InvalidImage),
        )
        .await;
        scenario(500, 0, "", Outcome::Unconfirmed).await;
        scenario(0, 0, "", Outcome::Unconfirmed).await;
        scenario(1, 0, "", Outcome::Unconfirmed).await;
        scenario(200, 11, "", Outcome::Unconfirmed).await;
    })
    .await
    .unwrap();
}

#[test]
fn narrow_web_profile() {
    let info = format!(
        r#"<script>var info_ds = {{
descriStr:[
"TL-SG1428PE"
],
macStr:[
"02:00:00:00:00:02"
],
firmwareStr:[
"{OLD}"
],
hardwareStr:[
"{HARDWARE}"
]
}};</script><a>Change password</a>"#
    );
    let mac = "02-00-00-00-00-02";
    assert!(http::identity(&info, mac, OLD));
    let commented = info
        .replace("macStr:", "/* example, macStr:")
        .replace("};", "*/ };");
    assert!(!http::identity(&commented, mac, OLD));
    assert!(!http::identity(
        &info.replace("macStr:", "macStr:[\"duplicate\"],macStr:"),
        mac,
        OLD
    ));
    assert!(http::identity(
        &info.replace("TL-SG1428PE\"", "TL-SG1428PE, office\""),
        mac,
        OLD
    ));
    let variant = info
        .replace(
            "<script>",
            "<SCRIPT type='text/javascript'>\nvar previous=1;\n",
        )
        .replace("</script>", "</SCRIPT>");
    assert!(http::identity(&variant, mac, OLD));
    assert!(!http::identity(
        &info.replace("<script>", r#"<script type="text/plain">"#),
        mac,
        OLD
    ));
    assert!(!http::identity(
        &info.replace("<script>", "<script>//"),
        mac,
        OLD
    ));
    assert!(!http::identity(&format!("<!-- {info} -->"), mac, OLD));
    assert!(!http::identity(
        &format!("<template>{info}</template>"),
        mac,
        OLD
    ));
    assert!(!http::identity(
        &info.replace("<script>", "<script>/*"),
        mac,
        OLD
    ));
    assert!(!http::identity(&info, mac, NEW));
    assert!(!http::identity(&info, "02-00-00-00-00-03", OLD));
    assert!(!http::identity(
        &format!("{info}<form action='logon.cgi'>"),
        mac,
        OLD
    ));
}

#[tokio::test]
async fn identical_build_remains_uncertain() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let peer = Peer::new().await;
        let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &peer.key).unwrap();
        let mut plan = Upgrade::single(
            fixture(),
            Target {
                running: NEW,
                ..target()
            },
        )
        .unwrap();
        plan.targets[0].device = peer.device;
        plan.outcomes[0] = Outcome::AwaitingVerification;
        let mut fresh = peer.login(&mut client).await;
        let (result, ()) = tokio::join!(
            plan.verify(&mut client, &mut fresh, WAIT),
            peer.information(NEW)
        );
        assert_eq!(result, Err(Error::Unconfirmed));
        assert_eq!(plan.outcomes(), [Outcome::Unconfirmed]);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancellation_after_ack_never_schedules_an_upload() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let peer=Peer::new().await;
        let mut client=Client::bind(LOCAL,[2,0,0,0,0,1],&peer.key).unwrap();
        let mut plan=Upgrade::single(fixture(),target()).unwrap();
        plan.targets[0].device=peer.device;
        let mut session=peer.login(&mut client).await;
        let acknowledged=plan.acknowledged.clone();
        tokio::select! {
          _=plan.upload_next(&mut client,&mut session,peer.web(),WAIT)=>panic!("unexpected completion"),
          _=async {peer.prepare(0).await; acknowledged.notified().await}=>{}
        }
        assert!(session.pending_change());
        assert_eq!(plan.outcomes(), [Outcome::Unconfirmed]);
        assert_eq!(plan.upload_next(&mut client,&mut session,peer.web(),WAIT).await,Err(Error::State));
        assert!(tokio::time::timeout(DELAY*3,peer.tcp.accept()).await.is_err());
    }).await.unwrap();
}

#[tokio::test]
async fn native_read_errors_keep_their_meaning() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let peer = Peer::new().await;
        let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &peer.key).unwrap();
        let mut plan = Upgrade::single(fixture(), target()).unwrap();
        plan.targets[0].device = peer.device;
        let mut session = peer.login(&mut client).await;
        let (result, ()) = tokio::join!(
            plan.upload_next(&mut client, &mut session, peer.web(), WAIT),
            peer.step(2, false, Some(2), &[], 7)
        );
        assert_eq!(result, Err(Error::Status(7)));
        assert_eq!(plan.outcomes(), [Outcome::Ready]);
        plan.outcomes[0] = Outcome::Unconfirmed;
        let mut fresh = peer.login(&mut client).await;
        let result = plan
            .verify(&mut client, &mut fresh, Duration::from_millis(50))
            .await;
        assert_eq!(result, Err(Error::Deadline));
        assert_eq!(plan.outcomes(), [Outcome::Unconfirmed]);
    })
    .await
    .unwrap();
}
