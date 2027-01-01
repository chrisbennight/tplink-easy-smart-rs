use super::{
    Acknowledgement, Action, Client, Device, Error, Packet, ReplyKind, Scope, SessionProtection,
    deadline,
};
use crate::{DecodeError, ReadReply, Record, account::Replacement, wire};
use std::{ffi::CStr, io, sync::Arc, time::Duration};
use tokio::time::Instant;

const TOKEN: Record<'static> = Record {
    kind: 0x0901,
    value: &[],
};

fn check_owner(owner: &Arc<()>, client: &Client<'_>) -> Result<(), Error> {
    if !Arc::ptr_eq(owner, &client.identity) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "session belongs to another client",
        )
        .into());
    }
    Ok(())
}

fn offer(provider: &dyn SessionProtection) -> io::Result<&[u8]> {
    let value = provider.setup_value();
    if value.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty session offer",
        ));
    }
    Ok(value)
}

// The request is always static. On SG108E V6 the reply is already
// protected, so select its envelope before the first receive.
async fn control(
    client: &mut Client<'_>,
    device: Device,
    value: &[u8],
    reply: Scope<'_>,
    end: Instant,
) -> Result<u16, Error> {
    let request = Scope {
        token: reply.token,
        protection: None,
    };
    let seq = client
        .send(
            device.address,
            Some(device.mac),
            &[Record {
                kind: 0x0210,
                value,
            }],
            request,
            true,
            end,
        )
        .await?;
    let packet = client
        .receive(
            device.address,
            Some(device.mac),
            seq,
            ReplyKind::SessionControl,
            reply,
            end,
        )
        .await
        .map_err(Error::unconfirmed)?
        .ok_or_else(|| Error::Timeout.unconfirmed())?;
    Ok(packet.token())
}

/// Protected read access on the tokenless SG108E V6 profile.
/// Setup can displace another client. Arrange exclusive access first.
/// Dropping this handle releases only local state.
///
/// ```
/// use std::time::Duration;
/// use tplink_easy_smart::{switching::Query, client::{Client, Device, Error, Packet,
///     SessionProtection, TokenlessReader}};
///
/// async fn read_ports(client: &mut Client<'_>, device: Device,
///     provider: impl SessionProtection) -> Result<Packet, Error> {
///     let wait = Duration::from_secs(3);
///     let mut reader = TokenlessReader::open(client, device, provider, wait).await?;
///     reader.read(client, Query::Ports.record(), wait).await
/// }
/// ```
pub struct TokenlessReader<'a> {
    owner: Arc<()>,
    device: Device,
    provider: Box<dyn SessionProtection + 'a>,
}

impl<'a> TokenlessReader<'a> {
    /// Send a single setup offer and require a protected acknowledgement.
    /// Failure after transmission may leave the device locked.
    pub async fn open(
        client: &mut Client<'_>,
        device: Device,
        provider: impl SessionProtection + 'a,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let end = deadline(timeout)?;
        let scope = Scope {
            token: 0,
            protection: Some(&provider),
        };
        control(client, device, offer(&provider)?, scope, end).await?;
        Ok(Self {
            owner: Arc::clone(&client.identity),
            device,
            provider: Box::new(provider),
        })
    }

    /// Read one selector without sending account fields.
    pub async fn read(
        &mut self,
        client: &mut Client<'_>,
        selector: Record<'_>,
        timeout: Duration,
    ) -> Result<Packet, Error> {
        check_owner(&self.owner, client)?;
        let scope = Scope {
            token: 0,
            protection: Some(self.provider.as_ref()),
        };
        client
            .get(self.device, &[selector], scope, deadline(timeout)?)
            .await
    }

    /// Attach credentials for subsequent SET requests. This sends no
    /// login and makes no claim about account acceptance.
    pub fn with_credentials<'b>(self, username: &'b CStr, password: &'b CStr) -> Session<'b>
    where
        'a: 'b,
    {
        Session {
            owner: self.owner,
            device: self.device,
            username,
            password,
            token: None,
            protection: Some(self.provider),
            pending: false,
        }
    }
}

/// A device-bound session. The caller owns both NUL-terminated
/// credential strings. Dropping this value only releases local state.
pub struct Session<'a> {
    owner: Arc<()>,
    device: Device,
    username: &'a CStr,
    password: &'a CStr,
    // None means this profile never requests or echoes a token.
    token: Option<u16>,
    protection: Option<Box<dyn SessionProtection + 'a>>,
    pending: bool,
}

impl<'a> Session<'a> {
    /// Use the static login sequence only on a compatible device.
    /// Credential bytes are sent unchanged, including the final NUL. Supply
    /// UTF-8 for the SG1024DE V7 reference profile.
    /// Token retrieval and login share a deadline. Neither is retried.
    pub async fn login(
        client: &mut Client<'_>,
        device: Device,
        username: &'a CStr,
        password: &'a CStr,
        timeout: Duration,
    ) -> Result<Self, Error> {
        Self::start(client, device, username, password, None, deadline(timeout)?).await
    }

    /// Set up a protected session with static control replies and a token. The setup
    /// may displace another client. Arrange exclusive access before use.
    /// Only a successful protected token read permits credential transmission.
    /// Failure or cancellation can leave the device locked. No automatic
    /// clear, fallback or retry is attempted.
    pub async fn login_protected(
        client: &mut Client<'_>,
        device: Device,
        username: &'a CStr,
        password: &'a CStr,
        provider: impl SessionProtection + 'a,
        timeout: Duration,
    ) -> Result<Self, Error> {
        Self::start(
            client,
            device,
            username,
            password,
            Some(Box::new(provider)),
            deadline(timeout)?,
        )
        .await
    }

    async fn start(
        client: &mut Client<'_>,
        device: Device,
        username: &'a CStr,
        password: &'a CStr,
        protection: Option<Box<dyn SessionProtection + 'a>>,
        end: Instant,
    ) -> Result<Self, Error> {
        let mut session = Self {
            owner: Arc::clone(&client.identity),
            device,
            username,
            password,
            token: Some(0),
            protection: None,
            pending: false,
        };
        let credentials = session.credentials();
        if let Some(provider) = protection {
            wire::validate(&credentials)?;
            let value = offer(provider.as_ref())?;
            session.token = Some(control(client, device, value, session.scope(), end).await?);
            session.protection = Some(provider);
        }
        session.submit_credentials(client, end).await?;
        Ok(session)
    }

    async fn submit_credentials(
        &mut self,
        client: &mut Client<'_>,
        end: Instant,
    ) -> Result<(), Error> {
        let seq = self.send(client, &self.credentials(), end).await?;
        self.next(client, seq, ReplyKind::Ack, end).await?;
        Ok(())
    }

    /// Send only the credentials and wait for the switch to accept them.
    /// This changes no settings. The tokenless profile has no other login step.
    pub async fn check_credentials(
        &mut self,
        client: &mut Client<'_>,
        timeout: Duration,
    ) -> Result<(), Error> {
        self.submit_credentials(client, deadline(timeout)?).await
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            token: self.token.unwrap_or_default(),
            protection: self.protection.as_deref(),
        }
    }

    /// Explicitly clear the device's protected session. Exclusive access
    /// is required. The protected token check and clear are separate
    /// requests, so another client could take over in between.
    /// This consumes the local session even on error. Inspect any pending
    /// change first. A pending change prevents sending the clear request.
    /// Static and tokenless sessions have no supported remote release.
    /// Drop them locally.
    pub async fn clear_device_session(
        mut self,
        client: &mut Client<'_>,
        timeout: Duration,
    ) -> Result<(), Error> {
        let end = deadline(timeout)?;
        if self.pending {
            return Err(Error::PendingChange);
        }
        self.require_token_profile()?;
        if self.protection.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no protected session").into());
        }
        self.get(client, &[TOKEN], end).await?;
        self.protection = None;
        control(client, self.device, &[], self.scope(), end).await?;
        Ok(())
    }

    fn require_token_profile(&self) -> io::Result<()> {
        if self.token.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "operation is unverified for the tokenless profile",
            ));
        }
        Ok(())
    }

    fn credentials(&self) -> [Record<'a>; 2] {
        [(0x0200, self.username), (0x0202, self.password)].map(|(kind, field)| Record {
            kind,
            value: field.to_bytes_with_nul(),
        })
    }

    /// Replace the account once using the SG1024DE V7 reference format.
    /// The tokenless profile does not support this operation.
    /// This consumes the old session, including on cancellation or failure.
    /// Arrange recovery first. Confirm an acknowledgement with a fresh login.
    /// If interrupted after transmission, treat the outcome as unknown.
    pub async fn replace_credentials(
        mut self,
        client: &mut Client<'_>,
        replacement: &Replacement<'_>,
        timeout: Duration,
    ) -> Result<Acknowledgement, Error> {
        self.require_token_profile()?;
        let records = replacement.records(self.username, self.password);
        self.submit_request(client, &records, deadline(timeout)?)
            .await?;
        Ok(Acknowledgement::Accepted)
    }

    pub async fn read(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        timeout: Duration,
    ) -> Result<Packet, Error> {
        self.get(client, records, deadline(timeout)?).await
    }

    /// Request one configuration download. Each callback receives one
    /// packet’s configuration bytes in arrival order. Keep them confidential.
    ///
    /// Success means a final packet arrived. There are no packet numbers,
    /// so validate the complete file separately before use. Discard partial
    /// data on error or cancellation. Use a fresh buffer for each attempt.
    /// After sequence reuse a delayed packet can still match.
    pub async fn backup(
        &mut self,
        client: &mut Client<'_>,
        timeout: Duration,
        mut receive: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<(), Error> {
        let end = deadline(timeout)?;
        let [user, password] = self.credentials();
        let request = [
            user,
            password,
            Record {
                kind: 0x0300,
                value: &[],
            },
        ];
        let seq = self.send(client, &request, end).await?;
        loop {
            let packet = self.next(client, seq, ReplyKind::Backup, end).await?;
            let mut fragment = Vec::new();
            for record in crate::records(&packet.bytes[32..]) {
                let record = record.map_err(Error::Reply)?;
                if record.kind == 0x0300 {
                    fragment.extend_from_slice(record.value);
                }
            }
            if fragment.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "missing configuration bytes",
                )
                .into());
            }
            receive(&fragment)?;
            if packet.bytes[22..24] == [0, 0] {
                return Ok(());
            }
        }
    }

    /// True until settings are verified or a maintenance request is
    /// acknowledged. Cancellation after transmission leaves this set.
    /// Reads remain available for inspection.
    pub fn pending_change(&self) -> bool {
        self.pending
    }

    /// Send one deliberate maintenance request. Some actions can interrupt
    /// service or erase settings. Verify effects separately even after a
    /// successful acknowledgement. Never automatically repeat an action.
    pub async fn action(
        &mut self,
        client: &mut Client<'_>,
        action: Action<'_>,
        timeout: Duration,
    ) -> Result<Acknowledgement, Error> {
        let end = deadline(timeout)?;
        let record = action.record(self.device.mac)?;
        let packet = self.submit(client, &[record], end).await?;
        let ack = action
            .acknowledgement(&packet)
            .map_err(Error::unconfirmed)?;
        self.pending = false;
        Ok(ack)
    }

    /// Send one authenticated settings change and check its effects with
    /// a fresh read. Only use this for settings readable at the same endpoint.
    /// If verification fails or the operation is cancelled after transmission,
    /// inspect the device and establish a fresh session before changing it again.
    ///
    /// ```
    /// use std::time::Duration;
    /// use tplink_easy_smart::{client::{Client, Error, Session}, switching::Change};
    ///
    /// async fn apply(session: &mut Session<'_>, client: &mut Client<'_>, desired: &Change)
    ///     -> Result<(), Error>
    /// {
    ///     session.change(client, &desired.records(), &[desired.selector()],
    ///         Duration::from_secs(3), |reply| desired.matches(reply)).await
    /// }
    /// ```
    pub async fn change(
        &mut self,
        client: &mut Client<'_>,
        changes: &[Record<'_>],
        readback: &[Record<'_>],
        timeout: Duration,
        verify: impl FnOnce(&ReadReply<'_>) -> Result<bool, DecodeError>,
    ) -> Result<(), Error> {
        let end = deadline(timeout)?;
        if changes.is_empty() || readback.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a change and a readback are required",
            )
            .into());
        }
        // Credentials, session control and maintenance have distinct SET
        // semantics. A readback callback cannot make them ordinary settings.
        if changes.iter().any(|r| {
            matches!(r.kind, 0x0200..=0x0203 | 0x0210 | 0x0901)
                || matches!(
                    r.kind,
                    0x0300 | 0x0301 | 0x0305 | 0x0500 | 0x0600 | 0x0900 | 0x4000 | 0x4200
                )
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved action or account record",
            )
            .into());
        }
        self.validate_read(readback)?;
        self.submit(client, changes, end).await?;
        let result = async {
            let packet = self.get(client, readback, end).await?;
            let reply = packet.reply().map_err(Error::Reply)?;
            if !verify(&reply).map_err(Error::Reply)? {
                return Err(Error::VerificationMismatch);
            }
            Ok(())
        }
        .await;
        result.map_err(Error::unconfirmed)?;
        self.pending = false;
        Ok(())
    }

    async fn submit(
        &mut self,
        client: &mut Client<'_>,
        changes: &[Record<'_>],
        end: Instant,
    ) -> Result<Packet, Error> {
        wire::validate(changes)?;
        let records = [self.credentials().as_slice(), changes].concat();
        self.submit_request(client, &records, end).await
    }

    // An account replacement supplies the complete operation 3 payload.
    // Only ordinary actions and settings need the login fields prepended.
    async fn submit_request(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        end: Instant,
    ) -> Result<Packet, Error> {
        if self.pending {
            return Err(Error::PendingChange);
        }
        let seq = self.send(client, records, end).await?;
        // The send succeeded. Record the uncertainty before the next await.
        self.pending = true;
        self.next(client, seq, ReplyKind::Ack, end)
            .await
            .map_err(Error::unconfirmed)
    }

    fn validate_read(&self, records: &[Record<'_>]) -> io::Result<()> {
        if self.token.is_none() && records.len() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "this profile requires one selector per read",
            ));
        }
        wire::validate(records)?;
        Ok(())
    }

    async fn get(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        end: Instant,
    ) -> Result<Packet, Error> {
        check_owner(&self.owner, client)?;
        self.validate_read(records)?;
        let packet = client.get(self.device, records, self.scope(), end).await?;
        self.token = self.token.map(|_| packet.token());
        Ok(packet)
    }

    async fn send(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        end: Instant,
    ) -> Result<u16, Error> {
        wire::validate(records)?;
        if self.token.is_some() {
            self.get(client, &[TOKEN], end).await?;
        } else {
            check_owner(&self.owner, client)?;
        }
        client
            .send(
                self.device.address,
                Some(self.device.mac),
                records,
                self.scope(),
                true,
                end,
            )
            .await
    }

    async fn next(
        &mut self,
        client: &mut Client<'_>,
        seq: u16,
        kind: ReplyKind,
        end: Instant,
    ) -> Result<Packet, Error> {
        let packet = client
            .receive(
                self.device.address,
                Some(self.device.mac),
                seq,
                kind,
                self.scope(),
                end,
            )
            .await?
            .ok_or(Error::Timeout)?;
        self.token = self.token.map(|_| packet.token());
        Ok(packet)
    }
}

impl Session<'_> {
    pub(crate) fn firmware_login_confirmed(&self) -> bool {
        self.token.is_some()
    }

    pub(crate) fn firmware_device(&self, hardware: &str) -> io::Result<Device> {
        if hardware != "TL-SG108E 6.0" {
            self.require_token_profile()?;
        }
        Ok(self.device)
    }

    pub(crate) async fn prepare_firmware(
        &mut self,
        client: &mut Client<'_>,
        hardware: &str,
        end: Instant,
    ) -> Result<(), Error> {
        self.firmware_device(hardware)?;
        let acknowledgement = self
            .submit(
                client,
                &[Record {
                    kind: 0x0600,
                    value: &[],
                }],
                end,
            )
            .await?;
        // For the irreversible handoff also require the echoed client MAC.
        if acknowledgement.bytes[8..14] != client.host {
            return Err(Error::VerificationMismatch);
        }
        // Leave this session pending. Verification requires a fresh login.
        Ok(())
    }
}

impl Client<'_> {
    pub(crate) fn firmware_interface(&self) -> std::net::Ipv4Addr {
        self.interface
    }
}
