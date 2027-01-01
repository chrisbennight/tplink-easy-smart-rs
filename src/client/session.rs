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

/// A device-bound session. The caller owns both NUL-terminated
/// credential strings. Dropping this value only releases local state.
pub struct Session<'a> {
    owner: Arc<()>,
    device: Device,
    username: &'a CStr,
    password: &'a CStr,
    token: u16,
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

    /// Set up a fresh protected session on a compatible switch. The setup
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
            token: 0,
            protection: None,
            pending: false,
        };
        let credentials = session.credentials();
        if let Some(provider) = protection {
            wire::validate(&credentials)?;
            let offer = provider.setup_value();
            if offer.is_empty() {
                return Err(
                    io::Error::new(io::ErrorKind::InvalidInput, "empty session offer").into(),
                );
            }
            session.control(client, offer, end).await?;
            session.protection = Some(provider);
        }
        let seq = session.send(client, &credentials, end).await?;
        session.next(client, seq, ReplyKind::Ack, end).await?;
        Ok(session)
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            token: self.token,
            protection: self.protection.as_deref(),
        }
    }

    /// Explicitly clear the device's protected session. Exclusive access
    /// is required. The protected token check and clear are separate
    /// requests, so another client could take over in between.
    /// This consumes the local session even on error. Inspect any pending
    /// change first. A pending change prevents sending the clear request.
    /// Static sessions have no remote release. Drop them locally.
    pub async fn clear_device_session(
        mut self,
        client: &mut Client<'_>,
        timeout: Duration,
    ) -> Result<(), Error> {
        let end = deadline(timeout)?;
        if self.pending {
            return Err(Error::PendingChange);
        }
        if self.protection.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no protected session").into());
        }
        self.get(client, &[TOKEN], end).await?;
        self.protection = None;
        self.control(client, &[], end).await
    }

    // Setup and clear share a static envelope and a special success status.
    async fn control(
        &mut self,
        client: &mut Client<'_>,
        value: &[u8],
        end: Instant,
    ) -> Result<(), Error> {
        let seq = client
            .send(
                self.device.address,
                Some(self.device.mac),
                &[Record {
                    kind: 0x0210,
                    value,
                }],
                self.scope(),
                true,
                end,
            )
            .await?;
        self.next(client, seq, ReplyKind::SessionControl, end)
            .await
            .map_err(Error::unconfirmed)?;
        Ok(())
    }

    fn credentials(&self) -> [Record<'a>; 2] {
        [(0x0200, self.username), (0x0202, self.password)].map(|(kind, field)| Record {
            kind,
            value: field.to_bytes_with_nul(),
        })
    }

    /// Replace the account once using the SG1024DE V7 reference format.
    /// This consumes the old session, including on cancellation or failure.
    /// Arrange recovery first. Confirm an acknowledgement with a fresh login.
    /// If interrupted after transmission, treat the outcome as unknown.
    pub async fn replace_credentials(
        mut self,
        client: &mut Client<'_>,
        replacement: &Replacement<'_>,
        timeout: Duration,
    ) -> Result<Acknowledgement, Error> {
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
        wire::validate(readback)?;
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

    async fn get(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        end: Instant,
    ) -> Result<Packet, Error> {
        // After setup, bind token requests to the session's
        // original socket even when two networks use the same addresses.
        if !Arc::ptr_eq(&self.owner, &client.identity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "session belongs to another client",
            )
            .into());
        }
        let packet = client.get(self.device, records, self.scope(), end).await?;
        self.token = u16::from_be_bytes([packet.bytes[26], packet.bytes[27]]);
        Ok(packet)
    }

    async fn send(
        &mut self,
        client: &mut Client<'_>,
        records: &[Record<'_>],
        end: Instant,
    ) -> Result<u16, Error> {
        wire::validate(records)?;
        self.get(client, &[TOKEN], end).await?;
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
        self.token = u16::from_be_bytes([packet.bytes[26], packet.bytes[27]]);
        Ok(packet)
    }
}
