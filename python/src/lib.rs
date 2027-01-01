//! Blocking Python calls over the Easy Smart client. The core owns the protocol.

mod types;

use easy_smart::{
    DecodeError, ReadReply, Reading, Record,
    client::{
        Acknowledgement, Action, Client, Device, Error, NativeProtection, OfferFormat, Packet,
        Session, TokenlessReader,
    },
    maintenance::CableTest,
    poe,
    switching::{self, Switching},
    system,
};
use pyo3::{
    create_exception,
    exceptions::{PyException, PyValueError},
    prelude::*,
};
use std::{
    ffi::CString,
    fmt::Display,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Mutex, PoisonError},
    time::Duration,
};
use types::{
    CableResult, Counters, Limit, PoeBudget, PoePort, PoeRecoveryPort, Port, SPEEDS, Snapshot,
    SwitchInfo,
};

create_exception!(tplink_easy_smart, EasySmartError, PyException);
create_exception!(tplink_easy_smart, SwitchTimeoutError, EasySmartError);
create_exception!(tplink_easy_smart, LoginError, EasySmartError);
create_exception!(tplink_easy_smart, UnconfirmedError, EasySmartError);

fn invalid(error: impl Display) -> PyErr {
    PyValueError::new_err(error.to_string())
}

fn failure(error: Error) -> PyErr {
    let message = error.to_string();
    match error {
        Error::Timeout => SwitchTimeoutError::new_err(message),
        Error::Unconfirmed(inner) => {
            let status = match *inner {
                Error::Reply(DecodeError::DeviceError(code)) => Some(code),
                _ => None,
            };
            let error = UnconfirmedError::new_err(message);
            Python::attach(|py| error.value(py).setattr("status", status))
                .err()
                .unwrap_or(error)
        }
        Error::Io(e) if e.kind() == io::ErrorKind::InvalidInput => invalid(message),
        _ => EasySmartError::new_err(message),
    }
}

fn decode(error: DecodeError) -> PyErr {
    failure(Error::Reply(error))
}

fn login_failure(error: Error) -> PyErr {
    match error {
        // Session setup changes no settings, so a lost reply is a plain timeout.
        Error::Unconfirmed(inner) => login_failure(*inner),
        Error::Reply(DecodeError::DeviceError(_)) => LoginError::new_err(error.to_string()),
        other => failure(other),
    }
}

fn mac(text: &str) -> PyResult<[u8; 6]> {
    text.split(':')
        .map(|part| u8::from_str_radix(part, 16).ok())
        .collect::<Option<Vec<_>>>()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| invalid("expected a MAC address such as 02:00:00:00:00:01"))
}

fn endpoint(ip: &str, port: u16) -> PyResult<SocketAddrV4> {
    Ok(SocketAddrV4::new(ip.parse().map_err(invalid)?, port))
}

fn seconds(value: f64) -> PyResult<Duration> {
    Duration::try_from_secs_f64(value).map_err(invalid)
}

fn deciwatts(watts: f64) -> PyResult<u16> {
    let value = (watts * 10.0).round();
    if !(0.0..=f64::from(u16::MAX)).contains(&value) {
        return Err(invalid("power is out of range"));
    }
    Ok(value as u16)
}

/// Run one call to completion without the GIL. Calls share a UDP port, so
/// they take turns. Every socket closes before the next call starts.
fn blocking<T: Send>(
    py: Python<'_>,
    work: impl AsyncFnOnce() -> PyResult<T> + Send,
) -> PyResult<T> {
    static TURN: Mutex<()> = Mutex::new(());
    py.detach(|| {
        // The lock guards no data, so a panic in another call leaves nothing to repair.
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(work())
    })
}

#[derive(Clone, Copy)]
enum Mode {
    Static,
    Token(OfferFormat),
    Tokenless(OfferFormat),
}

/// One open session and the client it belongs to.
struct Link<'a> {
    client: Client<'a>,
    session: Session<'a>,
    device: Device,
    wait: Duration,
    restarting: bool,
}

impl Link<'_> {
    async fn read(&mut self, selector: Record<'_>) -> Result<Packet, Error> {
        self.session
            .read(&mut self.client, &[selector], self.wait)
            .await
    }

    async fn ports(&mut self) -> Result<Vec<Port>, Error> {
        let packet = self.read(switching::Query::Ports.record()).await?;
        let mut snapshot = Snapshot::default();
        snapshot
            .add(&packet.reply().map_err(Error::Reply)?)
            .map_err(Error::Reply)?;
        Ok(snapshot.ports)
    }

    async fn change(
        &mut self,
        records: &[Record<'_>],
        selector: Record<'_>,
        verify: impl FnOnce(&ReadReply<'_>) -> Result<bool, DecodeError>,
    ) -> PyResult<()> {
        self.session
            .change(&mut self.client, records, &[selector], self.wait, verify)
            .await
            .map_err(failure)
    }

    async fn change_poe(&mut self, change: Result<poe::Change, poe::ChangeError>) -> PyResult<()> {
        let change = change.map_err(invalid)?;
        self.change(&[change.record()], change.selector(), |r| change.matches(r))
            .await
    }

    async fn action(&mut self, action: Action<'_>, wait: Duration) -> PyResult<Acknowledgement> {
        self.session
            .action(&mut self.client, action, wait)
            .await
            .map_err(failure)
    }

    /// Read a table and pick one row from it.
    async fn row<T>(
        &mut self,
        selector: Record<'_>,
        missing: &'static str,
        mut pick: impl FnMut(Reading<'_>) -> Option<T>,
    ) -> PyResult<T> {
        let packet = self.read(selector).await.map_err(failure)?;
        for record in packet.reply().map_err(decode)?.records {
            let reading = record.reading().map_err(decode)?;
            if let Some(row) = pick(reading) {
                return Ok(row);
            }
        }
        Err(invalid(missing))
    }

    /// Use the current settings of one Ethernet port.
    async fn port<T>(&mut self, port: u8, take: impl Fn(Switching<'_>) -> T) -> PyResult<T> {
        let selector = switching::Query::Ports.record();
        self.row(selector, "the switch has no such port", |reading| {
            let Reading::Switching(current @ Switching::Port { port: row, .. }) = reading else {
                return None;
            };
            (row == port).then(|| take(current))
        })
        .await
    }
}

/// Tables a switch may lack. A read of 4000 returns the packet counters.
const OPTIONAL: [u16; 5] = [
    poe::Query::Power as u16,
    poe::Query::Recovery as u16,
    poe::Query::Extend as u16,
    0x4000,
    system::Query::Led as u16,
];

#[pyclass(frozen)]
struct Switch {
    local: SocketAddrV4,
    host: [u8; 6],
    key: Vec<u8>,
    device: Device,
    username: CString,
    password: CString,
    mode: Mode,
    wait: Duration,
    /// Which optional tables answered the first complete read.
    present: Mutex<Option<[bool; OPTIONAL.len()]>>,
}

impl Switch {
    async fn open(&self) -> PyResult<Link<'_>> {
        let mut client =
            Client::bind(self.local, self.host, &self.key).map_err(|e| failure(e.into()))?;
        let (device, wait) = (self.device, self.wait);
        let (user, password) = (self.username.as_c_str(), self.password.as_c_str());
        let session = match self.mode {
            Mode::Static => Session::login(&mut client, device, user, password, wait).await,
            Mode::Token(offer) => {
                let provider = NativeProtection::new(offer).map_err(failure)?;
                Session::login_protected(&mut client, device, user, password, provider, wait).await
            }
            Mode::Tokenless(offer) => {
                let provider = NativeProtection::new(offer).map_err(failure)?;
                TokenlessReader::open(&mut client, device, provider, wait)
                    .await
                    .map(|reader| reader.with_credentials(user, password))
            }
        }
        .map_err(login_failure)?;
        Ok(Link {
            client,
            session,
            device,
            wait,
            restarting: false,
        })
    }

    fn run<T: Send>(
        &self,
        py: Python<'_>,
        work: impl AsyncFnOnce(&mut Link<'_>) -> PyResult<T> + Send,
    ) -> PyResult<T> {
        blocking(py, async || {
            let mut link = self.open().await?;
            let result = work(&mut link).await;
            if matches!(self.mode, Mode::Token(_)) && !link.restarting {
                // The switch ignores older tools until this session is cleared.
                // A failure here must not replace a known result, and the next
                // call starts a new session anyway. The core refuses to clear
                // while a change is unconfirmed.
                let _ = link
                    .session
                    .clear_device_session(&mut link.client, link.wait)
                    .await;
            }
            result
        })
    }

    async fn snapshot(&self, link: &mut Link<'_>) -> Result<Snapshot, Error> {
        let identity = link.read(system::Query::Information.record()).await?;
        let mut snapshot = Snapshot {
            info: types::info(link.device, &identity.reply().map_err(Error::Reply)?),
            ports: link.ports().await?,
            ..Default::default()
        };

        let known = *self.present.lock().unwrap_or_else(PoisonError::into_inner);
        let mut present = known.unwrap_or_default();
        let mut silent = false;
        for (kind, present) in OPTIONAL.into_iter().zip(&mut present) {
            let selector = Record { kind, value: &[] };
            if known.is_some() && !*present {
                continue;
            }
            let mut result = link.read(selector).await;
            if known.is_none() {
                if matches!(result, Err(Error::Timeout)) {
                    result = link.read(selector).await;
                }
                match result {
                    Err(Error::Timeout) => {
                        silent = true;
                        continue;
                    }
                    Err(Error::Reply(DecodeError::DeviceError(_))) => continue,
                    _ => (),
                }
            }
            let packet = result?;
            let reply = packet.reply().map_err(Error::Reply)?;
            *present = snapshot.add(&reply).map_err(Error::Reply)? > 0;
        }
        if silent {
            // Tell a missing table from a switch that stopped answering.
            link.ports().await?;
        }
        if known.is_none() {
            *self.present.lock().unwrap_or_else(PoisonError::into_inner) = Some(present);
        }
        Ok(snapshot)
    }
}

#[pymethods]
impl Switch {
    #[new]
    #[pyo3(signature = (address, mac, *, interface, interface_mac, static_key, username, password,
        session, offer=None, timeout=3.0, port=29808, local_port=29809))]
    #[expect(clippy::too_many_arguments, reason = "keyword arguments in Python")]
    fn new(
        address: &str,
        mac: &str,
        interface: &str,
        interface_mac: &str,
        static_key: &[u8],
        username: &str,
        password: &str,
        session: &str,
        offer: Option<&str>,
        timeout: f64,
        port: u16,
        local_port: u16,
    ) -> PyResult<Self> {
        let offer = match offer {
            None => None,
            Some("go-short") => Some(OfferFormat::GoShort),
            Some("fixed-short") => Some(OfferFormat::FixedShort),
            Some("fixed-long") => Some(OfferFormat::FixedLong),
            Some(_) => return Err(invalid("unknown offer")),
        };
        let mode = match (session, offer) {
            ("static", None) => Mode::Static,
            ("token", Some(offer)) => Mode::Token(offer),
            ("tokenless", Some(offer)) => Mode::Tokenless(offer),
            _ => {
                return Err(invalid(
                    "session is static without an offer, or token or tokenless with one",
                ));
            }
        };
        Ok(Self {
            local: endpoint(interface, local_port)?,
            host: self::mac(interface_mac)?,
            key: static_key.to_vec(),
            device: Device {
                address: endpoint(address, port)?,
                mac: self::mac(mac)?,
            },
            username: CString::new(username).map_err(invalid)?,
            password: CString::new(password).map_err(invalid)?,
            mode,
            wait: seconds(timeout)?,
            present: Mutex::new(None),
        })
    }

    fn check_login(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, async |link| {
            // The other session types logged in when this call opened one.
            if matches!(self.mode, Mode::Tokenless(_)) {
                link.session
                    .check_credentials(&mut link.client, link.wait)
                    .await
                    .map_err(login_failure)?;
            }
            Ok(())
        })
    }

    fn read(&self, py: Python<'_>) -> PyResult<Snapshot> {
        self.run(py, async |link| self.snapshot(link).await.map_err(failure))
    }

    #[pyo3(signature = (port, *, enabled=None, speed=None, flow_control=None))]
    fn set_port(
        &self,
        py: Python<'_>,
        port: u8,
        enabled: Option<bool>,
        speed: Option<&str>,
        flow_control: Option<bool>,
    ) -> PyResult<()> {
        let speed = speed
            .map(|name| {
                let known = SPEEDS.iter().find(|row| row.1 == name);
                known
                    .map(|row| row.0)
                    .ok_or_else(|| invalid("unknown speed"))
            })
            .transpose()?;
        let update = switching::PortUpdate {
            enabled,
            speed,
            flow: flow_control,
        };
        self.run(py, async |link| {
            let change = link
                .port(port, |row| switching::Change::update_port(row, update))
                .await?
                .map_err(invalid)?;
            link.change(&change.records(), change.selector(), |r| change.matches(r))
                .await
        })
    }

    #[pyo3(signature = (port, *, enabled=None, priority=None, limit_w=None))]
    fn set_poe_port(
        &self,
        py: Python<'_>,
        port: u8,
        enabled: Option<bool>,
        priority: Option<&str>,
        limit_w: Option<Limit>,
    ) -> PyResult<()> {
        let update = poe::PortUpdate {
            enabled,
            priority: match priority {
                None => None,
                Some("high") => Some(poe::Priority::High),
                Some("middle") => Some(poe::Priority::Middle),
                Some("low") => Some(poe::Priority::Low),
                Some(_) => return Err(invalid("priority is high, middle or low")),
            },
            limit: match limit_w {
                None => None,
                Some(Limit::Watts(watts)) => Some(poe::Limit::Deciwatts(deciwatts(watts)?)),
                Some(Limit::Word(word)) if word == "auto" => Some(poe::Limit::Automatic),
                Some(Limit::Word(_)) => return Err(invalid("the limit is in watts or auto")),
            },
        };
        self.run(py, async |link| {
            let current = link
                .row(
                    poe::Query::Power.record(),
                    "the switch has no such PoE port",
                    |reading| reading.power().filter(|row| row.port == port),
                )
                .await?;
            link.change_poe(poe::Change::port(current, update)).await
        })
    }

    fn set_poe_budget(&self, py: Python<'_>, limit_w: f64) -> PyResult<()> {
        let limit = deciwatts(limit_w)?;
        self.run(py, async |link| {
            let change = link
                .row(
                    poe::Query::Power.record(),
                    "the switch reports no PoE budget",
                    |reading| {
                        matches!(reading, Reading::Budget { .. })
                            .then(|| poe::Change::budget(reading, limit))
                    },
                )
                .await?;
            link.change_poe(change).await
        })
    }

    fn set_poe_recovery(&self, py: Python<'_>, enabled: bool) -> PyResult<()> {
        self.run(py, async |link| {
            link.change_poe(Ok(poe::Change::recovery(enabled))).await
        })
    }

    #[pyo3(signature = (port, *, enabled=None, target=None, startup_s=None, interval_s=None,
        failure_threshold=None, break_s=None))]
    #[expect(clippy::too_many_arguments, reason = "keyword arguments in Python")]
    fn set_poe_recovery_port(
        &self,
        py: Python<'_>,
        port: u8,
        enabled: Option<bool>,
        target: Option<&str>,
        startup_s: Option<u16>,
        interval_s: Option<u16>,
        failure_threshold: Option<u16>,
        break_s: Option<u16>,
    ) -> PyResult<()> {
        let update = poe::RecoveryUpdate {
            target: target
                .map(|ip| ip.parse::<Ipv4Addr>().map_err(invalid))
                .transpose()?,
            startup_secs: startup_s,
            interval_secs: interval_s,
            failure_threshold,
            break_secs: break_s,
            enabled,
        };
        self.run(py, async |link| {
            let current = link
                .row(
                    poe::Query::Recovery.record(),
                    "the switch has no such PoE recovery port",
                    |reading| match reading {
                        Reading::PortRecovery(row) if row.port == port => Some(row),
                        _ => None,
                    },
                )
                .await?;
            link.change_poe(poe::Change::port_recovery(current, update))
                .await
        })
    }

    fn set_poe_extended(&self, py: Python<'_>, port: u8, enabled: bool) -> PyResult<()> {
        self.run(py, async |link| {
            link.change_poe(poe::Change::extend(port, enabled)).await
        })
    }

    fn set_led(&self, py: Python<'_>, enabled: bool) -> PyResult<()> {
        self.run(py, async |link| {
            let change = system::Change::led(enabled);
            link.change(&change.records(), change.selector(), |r| change.matches(r))
                .await
        })
    }

    #[pyo3(signature = (*, save))]
    fn restart(&self, py: Python<'_>, save: bool) -> PyResult<()> {
        self.run(py, async |link| {
            link.restarting = true;
            let action = Action::Reboot {
                save_settings: save,
            };
            link.action(action, link.wait).await.map(drop)
        })
    }

    fn clear_counters(&self, py: Python<'_>) -> PyResult<()> {
        self.run(py, async |link| {
            link.action(Action::ClearStatistics, link.wait)
                .await
                .map(drop)
        })
    }

    fn cable_test(&self, py: Python<'_>, port: u8) -> PyResult<CableResult> {
        self.run(py, async |link| {
            link.port(port, |_| ()).await?;
            let test = CableTest::new(port, port).ok_or_else(|| invalid("invalid port"))?;
            // TP-Link's own utility waits this long for a result.
            let wait = link.wait.max(Duration::from_secs(7));
            match link.action(Action::CableTest(&test), wait).await? {
                Acknowledgement::Cable(result) => Ok(CableResult {
                    port: result.port,
                    condition: types::name(result.condition),
                    distance: (result.distance != -1).then_some(result.distance),
                }),
                _ => Err(EasySmartError::new_err("missing cable result")),
            }
        })
    }
}

#[pyfunction]
#[pyo3(signature = (interface, interface_mac, static_key, broadcast, *, window=3.0, port=29808,
    local_port=29809))]
#[expect(clippy::too_many_arguments, reason = "keyword arguments in Python")]
fn discover(
    py: Python<'_>,
    interface: &str,
    interface_mac: &str,
    static_key: &[u8],
    broadcast: &str,
    window: f64,
    port: u16,
    local_port: u16,
) -> PyResult<Vec<SwitchInfo>> {
    let local = endpoint(interface, local_port)?;
    let host = mac(interface_mac)?;
    let broadcast = endpoint(broadcast, port)?;
    let window = seconds(window)?;
    blocking(py, async || {
        let mut client = Client::bind(local, host, static_key).map_err(|e| failure(e.into()))?;
        let mut found = Vec::new();
        client
            .discover(broadcast, window, |packet| {
                if let Ok(reply) = packet.reply() {
                    let info = types::info(packet.device, &reply);
                    if !found.contains(&info) {
                        found.push(info);
                    }
                }
            })
            .await
            .map_err(failure)?;
        Ok(found)
    })
}

#[pymodule(name = "tplink_easy_smart")]
mod module {
    #[pymodule_export]
    use super::{
        CableResult, Counters, EasySmartError, LoginError, PoeBudget, PoePort, PoeRecoveryPort,
        Port, Snapshot, Switch, SwitchInfo, SwitchTimeoutError, UnconfirmedError, discover,
    };
}
