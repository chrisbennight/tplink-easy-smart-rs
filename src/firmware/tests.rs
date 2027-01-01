use super::*;
use std::net::SocketAddr;
use std::{ffi::CString, net::SocketAddrV4};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
};

const HARDWARE: &str = "TL-SG1428PE 3.0";
const OLD: &str = "1.0.0 Build 20221012 Rel.50168";
const NEW: &str = "1.0.0 Build 20230619 Rel.64001";
const WAIT: Duration = Duration::from_secs(60);
const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];
// Inert three-byte payload, with CRC of the zero-padded utility buffer.
const DATA: &[u8] = b"\x2d\xb5\xfb\xda\x00\x00\x00\x03\x05xxx\x28PE\x03abc";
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
    assert!(!full_build("1.0.0", Profile::lookup(HARDWARE).unwrap()));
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
    hardware: &'static str,
    workflow: Workflow,
    tokenless: bool,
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
            hardware: HARDWARE,
            workflow: Workflow::Single,
            tokenless: false,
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
        let setup = kind == Some(0x210);
        assert_eq!(p[1], if auth || setup { 3 } else { 1 });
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
        if setup {
            assert!(body.starts_with(&[2, 16, 0, 1, 1]));
            body = &body[5..];
        } else if let Some(kind) = kind {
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
        if self.tokenless {
            let (reader, ()) = tokio::join!(
                crate::client::TokenlessReader::open(
                    client,
                    self.device,
                    FixtureProtection(self.key),
                    WAIT
                ),
                self.step(0, false, Some(0x210), &[], 4098)
            );
            return reader
                .unwrap()
                .with_credentials(&self.secret[0], &self.secret[1]);
        }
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

    fn fields(&self, build: &str, mask: [u8; 4]) -> Vec<u8> {
        let mut data = Vec::new();
        for (kind, bytes) in [
            (3u16, MAC.as_slice()),
            (4, &self.device.address.ip().octets()),
            (5, &mask),
            (7, build.as_bytes()),
            (8, self.hardware.as_bytes()),
        ] {
            data.extend(kind.to_be_bytes());
            data.extend((bytes.len() as u16).to_be_bytes());
            data.extend(bytes);
        }
        data
    }

    async fn information(&self, build: &str) {
        let data = self.fields(build, [255, 0, 0, 0]);
        self.step(if self.tokenless { 0 } else { 2 }, false, Some(2), &data, 0)
            .await;
    }

    async fn prepare(&self, ack: i32) {
        self.information(OLD).await;
        self.http(false, 200, &self.web_info(OLD)).await;
        if !self.tokenless {
            self.step(3, false, Some(0x901), &[], 0).await;
        }
        self.step(
            if self.tokenless { 0 } else { 4 },
            true,
            Some(0x600),
            &[],
            ack,
        )
        .await;
    }

    fn web_info(&self, build: &str) -> String {
        let hardware = self.hardware;
        if Profile::lookup(hardware).unwrap().single == Format::Legacy {
            return format!(
                r#"<body><table class="BORDER" width="400"><span class="NORMAL" id="sp_macaddress">02-00-00-00-00-02</span>
            <span class="NORMAL" id="sp_firewareversion">{build}</span>
            <span class="NORMAL" id="sp_hardwareversion">{hardware}</span></table></body>"#
            );
        }
        format!(
            r#"<script>var info_ds = {{ macStr:["02-00-00-00-00-02"],hardwareStr:["{hardware}"],firmwareStr:["{build}"] }};</script>"#
        )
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
            let profile = Profile::lookup(self.hardware).unwrap();
            let path = profile.path();
            assert!(headers.starts_with(&format!("POST {path} HTTP/1.1\r\n")));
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
            let data = layout(profile, self.workflow);
            let expected = validated(profile, self.workflow, &data).unwrap();
            assert_eq!(payload, http::multipart(&expected, boundary));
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
    let identity =
        |body: &str, mac: &str, running: &str| http::identity(body, mac, HARDWARE, running);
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
    assert!(identity(&info, mac, OLD));
    let commented = info
        .replace("macStr:", "/* example, macStr:")
        .replace("};", "*/ };");
    assert!(!identity(&commented, mac, OLD));
    assert!(!identity(
        &info.replace("macStr:", "macStr:[\"duplicate\"],macStr:"),
        mac,
        OLD
    ));
    assert!(identity(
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
    assert!(identity(&variant, mac, OLD));
    assert!(!identity(
        &info.replace("<script>", r#"<script type="text/plain">"#),
        mac,
        OLD
    ));
    assert!(!identity(&info.replace("<script>", "<script>//"), mac, OLD));
    assert!(!identity(&format!("<!-- {info} -->"), mac, OLD));
    assert!(!identity(&format!("<template>{info}</template>"), mac, OLD));
    assert!(!identity(&info.replace("<script>", "<script>/*"), mac, OLD));
    assert!(!identity(&info, mac, NEW));
    assert!(!identity(&info, "02-00-00-00-00-03", OLD));
    assert!(!identity(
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

// Exercise the tokenless transport contract with the same temporary key
// as the simulated peer. No vendor protection parameters are required.
struct FixtureProtection([u8; 32]);
impl crate::client::SessionProtection for FixtureProtection {
    fn setup_value(&self) -> &[u8] {
        &[1]
    }
    fn transform(&self, packet: &mut [u8]) -> bool {
        crate::wire::apply_static(&self.0, packet).is_ok()
    }
}

// Tiny data-only layouts for the three validators. Never use on a switch.
fn layout(profile: &Profile, workflow: Workflow) -> Vec<u8> {
    match profile.format(workflow) {
        Format::Legacy => {
            let mut d = vec![0; 64];
            d[..4].copy_from_slice(if profile.hardware.ends_with(" 1.0") {
                b"UMHD"
            } else {
                b"UMH2"
            });
            d[4..20].copy_from_slice(b"0000000300000000");
            d[20..31].copy_from_slice(&profile.hardware.as_bytes()[..11]);
            d.extend(b"abc");
            d
        }
        Format::Header16 => {
            let mut d = DATA.to_vec();
            d[12..16].copy_from_slice(&profile.tag.unwrap().to_be_bytes());
            if profile.hardware.starts_with("TL-SG116E") {
                d[8] |= 8
            }
            d
        }
        Format::Header20 => {
            let mut d = vec![0; 20];
            d[..4].copy_from_slice(&profile.tag.unwrap().to_be_bytes());
            d[7] = 3;
            let sum: u32 = d.iter().copied().map(u32::from).sum();
            d[8..12].copy_from_slice(&sum.to_be_bytes());
            d.extend(b"abc");
            d
        }
    }
}

fn validated<'a>(
    profile: &Profile,
    workflow: Workflow,
    data: &'a [u8],
) -> Result<Image<'a>, Error> {
    let metadata = Release {
        hardware: profile.hardware,
        build: NEW,
        sha256: Sha256::digest(data).into(),
    };
    Image::validate_for(workflow, metadata, "demo.bin", data)
}

#[test]
fn controller_table_and_file_validation() {
    assert_eq!(PROFILES.len(), 72);
    let mut labels = std::collections::HashSet::new();
    for profile in PROFILES {
        assert!(labels.insert(profile.hardware));
        let legacy = matches!(
            profile.hardware,
            "TL-SG1016DE 1.0" | "TL-SG1016DE 2.0" | "TL-SG1024DE 1.0" | "TL-SG1024DE 2.0"
        );
        assert_eq!(
            profile.path(),
            if legacy {
                "/fupgrade.cgi"
            } else {
                "/httpupg.cgi?cmd=fw_upgrade"
            }
        );
        assert_eq!(profile.single == Format::Legacy, legacy);
        if profile.hardware.starts_with("TL-SG1210MPE ") {
            assert_eq!(profile.single, Format::Header20);
            assert_eq!(profile.batch, Format::Header16);
        }
        assert!(crate::profile::Profile::lookup(profile.hardware.as_bytes(), None).is_some());
        assert_eq!(
            profile.single != profile.batch,
            profile.hardware.starts_with("TL-SG1210MPE ")
        );
        for workflow in [Workflow::Single, Workflow::Batch] {
            let mut bytes = layout(profile, workflow);
            let image = validated(profile, workflow, &bytes).unwrap();
            let target = Target {
                hardware: profile.hardware,
                ..target()
            };
            let result = match workflow {
                Workflow::Single => Upgrade::batch(image, vec![target]),
                Workflow::Batch => Upgrade::single(image, target),
            };
            assert_eq!(result.is_ok(), profile.single == profile.batch);
            drop(result);
            bytes[0] ^= 1;
            assert!(validated(profile, workflow, &bytes).is_err());
            bytes[0] ^= 1;
            bytes.pop();
            assert!(validated(profile, workflow, &bytes).is_err());
        }
    }
    assert!(Profile::lookup("TL-SG1428PE 3.6").is_none());
}

#[test]
fn legacy_build_and_loader() {
    let p = Profile::lookup("TL-SG1016DE 1.0").unwrap();
    assert_eq!(p.path(), "/fupgrade.cgi");
    assert!(!full_build("1.0.0 Build 130307 Rel.42", p));
    assert!(!full_build("1.0.0 Build 20131022 Rel.42", p));
    assert!(full_build("1.0.1 Build 131023 Rel.42", p));
    let mut loader = layout(p, Workflow::Single);
    loader[31..38].copy_from_slice(b"-loader");
    assert!(validated(p, Workflow::Single, &loader).is_err());
    let mut invalid = layout(p, Workflow::Single);
    invalid[24] ^= 1;
    assert!(validated(p, Workflow::Single, &invalid).is_err());
    let mut plan_target = target();
    plan_target.hardware = p.hardware;
    plan_target.running = "1.0.0 Build 130307 Rel.8";
    let data = layout(p, Workflow::Single);
    assert!(Upgrade::single(validated(p, Workflow::Single, &data).unwrap(), plan_target).is_err());
}

#[test]
fn checksum_windows_and_discovery_flags() {
    let p = Profile::lookup("TL-SG116E 1.0").unwrap();
    let mut data = layout(p, Workflow::Single);
    data[8] = 1;
    let image = validated(p, Workflow::Single, &data).unwrap();
    assert!(image.needs_discovery());
    let mut reply = ReadReply {
        switch_mac: MAC,
        host_mac: [0; 6],
        sequence: 0,
        records: vec![],
    };
    assert_eq!(image.compatible(&reply), Err(Error::Target));
    reply.records.push(crate::Record {
        kind: 15,
        value: &[0, 0, 0, 1],
    });
    assert!(image.compatible(&reply).is_ok());
    reply.records.push(crate::Record {
        kind: 14,
        value: &[0],
    });
    assert_eq!(image.compatible(&reply), Err(Error::Image));
    reply.records.clear();
    let flash = 1_835_008u32.to_be_bytes();
    reply.records.push(crate::Record {
        kind: 15,
        value: &flash,
    });
    assert_eq!(image.compatible(&reply), Err(Error::Image));
    data.resize(16 + 1_015_808, 0);
    *data.last_mut().unwrap() = 1;
    data[4..8].copy_from_slice(&1_015_808u32.to_be_bytes());
    assert!(validated(p, Workflow::Single, &data).is_ok());
    data.push(0);
    data[4..8].copy_from_slice(&1_015_809u32.to_be_bytes());
    assert!(validated(p, Workflow::Single, &data).is_err());
    let p = Profile::lookup("TL-SG108E 6.0").unwrap();
    let mut bytes = layout(p, Workflow::Single);
    bytes[19] ^= 1;
    assert!(validated(p, Workflow::Single, &bytes).is_err());
}

#[tokio::test]
async fn distinct_controller_paths_on_loopback() {
    tokio::time::timeout(Duration::from_secs(10), async {
        for (label, workflow) in [
            ("TL-SG1016DE 1.0", Workflow::Single),
            ("TL-SG1024DE 2.0", Workflow::Batch),
            ("TL-SG108E 6.0", Workflow::Single),
            ("TL-SG1210MPE 3.0", Workflow::Single),
            ("TL-SG1210MPE 3.0", Workflow::Batch),
            ("TL-SG105E 5.0", Workflow::Batch),
        ] {
            let mut peer = Peer::new().await;
            peer.hardware = label;
            peer.workflow = workflow;
            peer.tokenless = label == "TL-SG108E 6.0";
            let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &peer.key).unwrap();
            let profile = Profile::lookup(label).unwrap();
            let bytes = layout(profile, workflow);
            let image = validated(profile, workflow, &bytes).unwrap();
            let target = Target {
                hardware: label,
                ..target()
            };
            let mut plan = match workflow {
                Workflow::Single => Upgrade::single(image, target),
                Workflow::Batch => Upgrade::batch(image, vec![target]),
            }
            .unwrap();
            plan.targets[0].device = peer.device;
            let mut session = peer.login(&mut client).await;
            let (result, ()) = tokio::join!(
                plan.upload_next(&mut client, &mut session, peer.web(), WAIT),
                async {
                    peer.prepare(0).await;
                    peer.http(true, 200, r#"var tip = "";"#).await;
                }
            );
            result.unwrap();
            let mut fresh = peer.login(&mut client).await;
            if peer.tokenless {
                assert_eq!(
                    plan.verify(&mut client, &mut fresh, WAIT).await,
                    Err(Error::WebSession)
                );
            }
            let (result, ()) = tokio::join!(
                plan.verify_with_web(&mut client, &mut fresh, peer.web(), WAIT),
                async {
                    peer.information(NEW).await;
                    peer.http(false, 200, &peer.web_info(NEW)).await;
                }
            );
            result.unwrap();
            assert_eq!(plan.outcomes(), [Outcome::Verified]);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn conditional_flags_stop_before_web_or_preparation() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut peer = Peer::new().await;
        peer.hardware = "TL-SG116E 1.0";
        for (mask, expected) in [
            ([255, 0, 0, 0], Error::Image),
            ([255, 255, 0, 0], Error::Target),
        ] {
            let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &peer.key).unwrap();
            let profile = Profile::lookup(peer.hardware).unwrap();
            let mut data = layout(profile, Workflow::Single);
            data[8] = 1;
            let image = validated(profile, Workflow::Single, &data).unwrap();
            let mut plan = Upgrade::single(
                image,
                Target {
                    hardware: peer.hardware,
                    ..target()
                },
            )
            .unwrap();
            plan.targets[0].device = peer.device;
            let mut session = peer.login(&mut client).await;
            let (result, ()) = tokio::join!(
                plan.upload_next(&mut client, &mut session, peer.web(), WAIT),
                async {
                    peer.information(OLD).await;
                    let mut request = [0; 36];
                    let (n, src) = peer.udp.recv_from(&mut request).await.unwrap();
                    assert_eq!(n, 36);
                    crate::wire::apply_static(&peer.key, &mut request).unwrap();
                    assert_eq!(request[1], 0);
                    let mut response = request[..32].to_vec();
                    response[1] = 2;
                    response[2..8].copy_from_slice(&MAC);
                    response.extend(peer.fields(OLD, mask));
                    response.extend([0, 14, 0, 1, 0, 0, 15, 0, 4, 0, 28, 0, 0, 255, 255, 0, 0]);
                    let len = response.len() as u16;
                    response[20..22].copy_from_slice(&len.to_be_bytes());
                    crate::wire::apply_static(&peer.key, &mut response).unwrap();
                    peer.udp.send_to(&response, src).await.unwrap();
                }
            );
            assert_eq!(result, Err(expected));
            assert!(!session.pending_change());
            assert_eq!(plan.outcomes(), [Outcome::Ready]);
            assert!(
                tokio::time::timeout(Duration::from_millis(20), peer.tcp.accept())
                    .await
                    .is_err()
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn legacy_web_preflight_rejects_placeholders_before_preparation() {
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut peer = Peer::new().await;
        peer.hardware = "TL-SG1016DE 2.0";
        let mut client = Client::bind(LOCAL, [2, 0, 0, 0, 0, 1], &peer.key).unwrap();
        let profile = Profile::lookup(peer.hardware).unwrap();
        let bytes = layout(profile, Workflow::Single);
        let image = validated(profile, Workflow::Single, &bytes).unwrap();
        let target = Target {
            hardware: peer.hardware,
            ..target()
        };
        let mut plan = Upgrade::single(image, target).unwrap();
        plan.targets[0].device = peer.device;
        let mut session = peer.login(&mut client).await;
        let second = format!("{}{}", peer.web_info(OLD), peer.web_info(NEW));
        assert!(!http::legacy_identity(&second, "02-00-00-00-00-02", target));
        let empty = peer.web_info(" ");
        let (result, ()) = tokio::join!(
            plan.upload_next(&mut client, &mut session, peer.web(), WAIT),
            async {
                peer.information(OLD).await;
                peer.http(false, 200, &empty).await
            }
        );
        assert_eq!(result, Err(Error::WebSession));
        assert!(!session.pending_change());
        assert_eq!(plan.outcomes(), [Outcome::Ready]);
    })
    .await
    .unwrap();
}
