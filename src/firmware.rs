//! Single and serial firmware transfers for the listed Easy Smart hardware revisions.
//!
//! Experimental. Use only on isolated, authorized equipment. See the
//! [operation guide](https://github.com/chrisbennight/tplink-easy-smart-rs/blob/main/docs/firmware.md).
//! The caller verifies vendor provenance, release prerequisites, region,
//! maintenance window, backup, stable power and authorization for each device.
//!
//! Build a plan once. Keep it across timeouts and inspect its outcomes before
//! taking any further action. Supply a fresh session for verification.
//!
//! ```
//! use tplink_easy_smart::{client::{Client, Session}, firmware::*};
//! use std::time::Duration;
//!
//! fn plan<'a>(file: &'a [u8], trusted: Release<'a>, approved: Vec<Target<'a>>)
//!     -> Result<Upgrade<'a>, Error> {
//!     let image = Image::validate_for(Workflow::Batch, trusted, "upgrade.bin", file)?;
//!     Upgrade::batch(image, approved)
//! }
//!
//! async fn submit(plan: &mut Upgrade<'_>, client: &mut Client<'_>,
//!     native: &mut Session<'_>, web: WebSession) -> Result<(), Error> {
//!     plan.upload_next(client, native, web, Duration::from_secs(120)).await
//! }
//!
//! async fn after_reboot(plan: &mut Upgrade<'_>, client: &mut Client<'_>,
//!     fresh: &mut Session<'_>) -> Result<(), Error> {
//!     plan.verify(client, fresh, Duration::from_secs(10)).await
//! }
//! ```
use crate::{
    ReadReply, Reading,
    client::{Client, Device, Session},
    system::{Query, System},
};
use sha2::{Digest, Sha256};
use std::{net::Ipv4Addr, time::Duration};
use tokio::time::{Instant, timeout_at};

mod http;
mod profiles;
pub use http::WebSession;
pub use profiles::{Format, PROFILES, Profile, Workflow};
#[cfg(test)]
mod tests;

// Keep a connection and a response window beyond the sender's initial wait.
const UPLOAD_WINDOW: Duration = Duration::from_secs(30);

#[cfg(not(test))]
const DELAY: Duration = Duration::from_secs(15);
#[cfg(test)]
const DELAY: Duration = Duration::from_millis(10);

/// Caller-trusted release information from an independent source. Use the
/// SHA-256 of the complete extracted file. Never derive trust from that file.
pub struct Release<'a> {
    pub hardware: &'a str,
    pub build: &'a str,
    pub sha256: [u8; 32],
}

/// Immutable file bound to one approved release.
pub struct Image<'a> {
    bytes: &'a [u8],
    name: &'a str,
    profile: &'static Profile,
    format: Format,
    build: &'a str,
}

fn full_build(s: &str, profile: &Profile) -> bool {
    let Some((version, rest)) = s.split_once(" Build ") else {
        return false;
    };
    let Some((date, release)) = rest.split_once(" Rel.") else {
        return false;
    };
    let numeric = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    if profile.single == Format::Legacy && profile.hardware.ends_with(" 1.0") {
        // The V1 guide requires browser migration before this build.
        let date = if date.len() == 6 {
            format!("20{date}")
        } else {
            date.to_owned()
        };
        if date.as_str() < "20131023" {
            return false;
        }
    }
    version.split('.').count() == 3
        && version.split('.').all(numeric)
        && numeric(date)
        && (date.len() == 8 || profile.single == Format::Legacy && date.len() == 6)
        && numeric(release)
}

impl<'a> Image<'a> {
    /// Check the single-switch layout and whole-file digest. This also
    /// works for a batch when both controllers expect the same layout.
    pub fn validate(release: Release<'a>, name: &'a str, bytes: &'a [u8]) -> Result<Self, Error> {
        Self::validate_for(Workflow::Single, release, name, bytes)
    }

    /// Use the controller associated with the intended transfer. Optional
    /// device-dependent flags are checked at submission against discovery.
    pub fn validate_for(
        workflow: Workflow,
        release: Release<'a>,
        name: &'a str,
        bytes: &'a [u8],
    ) -> Result<Self, Error> {
        let profile = Profile::lookup(release.hardware).ok_or(Error::Image)?;
        let format = profile.format(workflow);
        if !full_build(release.build, profile)
            || name.len() > 63
            || name.len() <= 4
            || !name.ends_with(".bin")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" _-.()[]".contains(&b))
            || Sha256::digest(bytes)[..] != release.sha256
        {
            return Err(Error::Image);
        }
        profile.validate(format, bytes)?;
        Ok(Self {
            profile,
            format,
            bytes,
            name,
            build: release.build,
        })
    }
}

/// One operator-approved switch and its expected current full build.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub device: Device,
    pub hardware: &'a str,
    pub running: &'a str,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Failure {
    InvalidImage,
    InvalidImageWritten,
    Flash,
    AlreadyUpgrading,
}

/// Results stay in the order supplied, including when a future is dropped.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Outcome {
    Ready,
    Unconfirmed,
    Reported(Failure),
    AwaitingVerification,
    Verified,
}

/// Errors never include a file, session, packet or response body.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum Error {
    Image,
    Target,
    WebSession,
    Native,
    Status(i32),
    Http,
    Deadline,
    State,
    Unconfirmed,
    Reported(Failure),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "firmware upgrade: {self:?}")
    }
}
impl std::error::Error for Error {}

fn native(error: crate::client::Error) -> Error {
    use crate::client::Error as ClientError;
    match error {
        ClientError::Unconfirmed(inner) => native(*inner),
        ClientError::Reply(crate::DecodeError::DeviceError(status)) => Error::Status(status),
        ClientError::Timeout => Error::Deadline,
        _ => Error::Native,
    }
}

/// One file, one active target. No background task or automatic retry.
pub struct Upgrade<'a> {
    image: Image<'a>,
    targets: Vec<Target<'a>>,
    outcomes: Vec<Outcome>,
    index: usize,
    #[cfg(test)]
    acknowledged: std::sync::Arc<tokio::sync::Notify>,
}

impl<'a> Upgrade<'a> {
    pub fn single(image: Image<'a>, target: Target<'a>) -> Result<Self, Error> {
        Self::plan(Workflow::Single, image, vec![target])
    }

    pub fn batch(image: Image<'a>, targets: Vec<Target<'a>>) -> Result<Self, Error> {
        Self::plan(Workflow::Batch, image, targets)
    }

    fn plan(workflow: Workflow, image: Image<'a>, targets: Vec<Target<'a>>) -> Result<Self, Error> {
        if image.profile.format(workflow) != image.format {
            return Err(Error::Image);
        }
        let mut macs = std::collections::HashSet::new();
        let mut ips = std::collections::HashSet::new();
        if targets.is_empty()
            || targets.iter().any(|t| {
                let d = t.device;
                let ip = *d.address.ip();
                d.address.port() != 29808
                    || d.mac == [0; 6]
                    || d.mac[0] & 1 != 0
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    || ip.is_broadcast()
                    || t.hardware != image.profile.hardware
                    || !full_build(t.running, image.profile)
                    || !macs.insert(d.mac)
                    || !ips.insert(ip)
            })
        {
            return Err(Error::Target);
        }
        Ok(Self {
            image,
            outcomes: vec![Outcome::Ready; targets.len()],
            targets,
            index: 0,
            #[cfg(test)]
            acknowledged: Default::default(),
        })
    }

    pub fn outcomes(&self) -> &[Outcome] {
        &self.outcomes
    }

    /// Confirm the active target and submit once. A successful return still
    /// requires verification. Inspect outcomes after any error or cancellation.
    pub async fn upload_next(
        &mut self,
        client: &mut Client<'_>,
        session: &mut Session<'_>,
        web: WebSession,
        timeout: Duration,
    ) -> Result<(), Error> {
        if self.outcomes.get(self.index) != Some(&Outcome::Ready) {
            return Err(Error::State);
        }
        let target = self.targets[self.index];
        if web.device != target.device
            || target.device
                != session
                    .firmware_device(target.hardware)
                    .map_err(|_| Error::State)?
        {
            return Err(Error::Target);
        }
        let end = Instant::now().checked_add(timeout).ok_or(Error::Deadline)?;
        let prepare_by = end
            .checked_sub(DELAY + UPLOAD_WINDOW)
            .ok_or(Error::Deadline)?;
        if Instant::now() >= prepare_by {
            return Err(Error::Deadline);
        }
        timeout_at(end, async {
            let local = client.firmware_interface().map_err(|_| Error::Target)?;
            let upload = web.multipart(&self.image)?;
            let mask = check(client, session, target, local, timeout).await?;
            self.image.check_flags(client, target, local, mask).await?;
            web.probe(local, target).await?;
            if Instant::now() >= prepare_by {
                return Err(Error::Deadline);
            }
            let outcome = &mut self.outcomes[self.index];
            *outcome = Outcome::Unconfirmed;
            if let Err(err) = session
                .prepare_firmware(client, target.hardware, prepare_by)
                .await
            {
                if !session.pending_change() {
                    *outcome = Outcome::Ready;
                }
                return Err(native(err));
            }
            #[cfg(test)]
            self.acknowledged.notify_one();
            tokio::time::sleep(DELAY).await;
            if Instant::now() >= end {
                return Err(Error::Deadline);
            }
            match web.upload(local, upload).await {
                Ok(()) => {
                    *outcome = Outcome::AwaitingVerification;
                    Ok(())
                }
                Err(Error::Reported(failure)) => {
                    *outcome = Outcome::Reported(failure);
                    Err(Error::Reported(failure))
                }
                Err(err) => Err(err),
            }
        })
        .await
        .map_err(|_| Error::Deadline)?
    }

    /// After observing reboot and rediscovering by MAC, provide a fresh login.
    /// A lost response can be reconciled by an exact change of build. An
    /// explicit failure or identical build requires independent assessment.
    pub async fn verify(
        &mut self,
        client: &mut Client<'_>,
        session: &mut Session<'_>,
        timeout: Duration,
    ) -> Result<(), Error> {
        self.verify_inner(client, session, None, timeout).await
    }

    /// A tokenless protected read does not prove account access. Supply a
    /// newly authorized web session as well for that profile.
    pub async fn verify_with_web(
        &mut self,
        client: &mut Client<'_>,
        session: &mut Session<'_>,
        web: WebSession,
        timeout: Duration,
    ) -> Result<(), Error> {
        self.verify_inner(client, session, Some(web), timeout).await
    }

    async fn verify_inner(
        &mut self,
        client: &mut Client<'_>,
        session: &mut Session<'_>,
        web: Option<WebSession>,
        timeout: Duration,
    ) -> Result<(), Error> {
        if !matches!(
            self.outcomes.get(self.index),
            Some(Outcome::Unconfirmed | Outcome::AwaitingVerification)
        ) {
            return Err(Error::State);
        }
        let previous = self.targets[self.index];
        let device = session
            .firmware_device(previous.hardware)
            .map_err(|_| Error::State)?;
        if web.is_none() && !session.firmware_login_confirmed() {
            return Err(Error::WebSession);
        }
        if web.as_ref().is_some_and(|w| w.device != device) {
            return Err(Error::Target);
        }
        if device.mac != previous.device.mac
            || device.address.port() != previous.device.address.port()
        {
            return Err(Error::Target);
        }
        let local = client.firmware_interface().map_err(|_| Error::Target)?;
        let target = Target {
            device,
            hardware: previous.hardware,
            running: self.image.build,
        };
        let end = Instant::now().checked_add(timeout).ok_or(Error::Deadline)?;
        timeout_at(end, async {
            check(client, session, target, local, timeout).await?;
            if let Some(web) = web {
                web.probe(local, target).await?;
            }
            Ok::<(), Error>(())
        })
        .await
        .map_err(|_| Error::Deadline)??;
        if self.image.build == previous.running {
            self.outcomes[self.index] = Outcome::Unconfirmed;
            return Err(Error::Unconfirmed);
        }
        self.outcomes[self.index] = Outcome::Verified;
        self.index += 1;
        Ok(())
    }
}

async fn check(
    client: &mut Client<'_>,
    session: &mut Session<'_>,
    target: Target<'_>,
    local: Ipv4Addr,
    timeout: Duration,
) -> Result<u32, Error> {
    if session.pending_change() {
        return Err(Error::State);
    }
    let packet = session
        .read(client, &[Query::Information.record()], timeout)
        .await
        .map_err(native)?;
    let reply = packet.reply().map_err(|_| Error::Native)?;
    identity(&reply, target, local)
}

fn identity(reply: &ReadReply<'_>, target: Target<'_>, local: Ipv4Addr) -> Result<u32, Error> {
    let field = |kind| {
        let mut rows = reply.records.iter().filter(|r| r.kind == kind);
        let first = rows.next().ok_or(Error::Target)?;
        if rows.next().is_some() {
            return Err(Error::Target);
        }
        first.reading().map_err(|_| Error::Native)
    };
    let ip = *target.device.address.ip();
    let Reading::System(System::Netmask(mask)) = field(5)? else {
        return Err(Error::Target);
    };
    let mask = u32::from(mask);
    if mask == 0
        || mask.leading_ones() != mask.count_ones()
        || (u32::from(ip) ^ u32::from(local)) & mask != 0
        || field(3)? != Reading::System(System::Mac(target.device.mac))
        || field(4)? != Reading::System(System::Address(ip))
        || field(7)? != Reading::System(System::Firmware(target.running.as_bytes()))
        || field(8)? != Reading::System(System::Hardware(target.hardware.as_bytes()))
    {
        return Err(Error::Target);
    }
    Ok(mask)
}

impl Image<'_> {
    fn needs_discovery(&self) -> bool {
        self.format == Format::Header16 && (self.bytes[8] & 4 == 0 || self.flash_sensitive())
    }

    fn flash_sensitive(&self) -> bool {
        matches!(self.profile.hardware, "TL-SG116E 1.0" | "TL-SG116E 1.20")
            && self.bytes[8] & 8 == 0
    }

    // In a complete discovery response, presence of 000e selects the
    // character set. The value itself is the factory-default flag.
    fn compatible(&self, reply: &ReadReply<'_>) -> Result<(), Error> {
        let mut flash = None;
        let mut charset = false;
        for row in &reply.records {
            match row.kind {
                14 if !charset && row.value.len() == 1 => charset = true,
                15 if flash.is_none() => {
                    flash = Some(u32::from_be_bytes(
                        row.value.try_into().map_err(|_| Error::Target)?,
                    ))
                }
                14 | 15 => return Err(Error::Target),
                _ => {}
            }
        }
        if self.flash_sensitive() && flash.is_none() {
            return Err(Error::Target);
        }
        if charset && self.bytes[8] & 4 == 0 || self.flash_sensitive() && flash == Some(1_835_008) {
            return Err(Error::Image);
        }
        Ok(())
    }

    async fn check_flags(
        &self,
        client: &mut Client<'_>,
        target: Target<'_>,
        local: Ipv4Addr,
        mask: u32,
    ) -> Result<(), Error> {
        if !self.needs_discovery() {
            return Ok(());
        }
        let mut observed = None;
        client
            .discover(target.device.address, Duration::from_secs(1), |packet| {
                let read = || {
                    if packet.device != target.device || observed.is_some() {
                        return Err(Error::Target);
                    }
                    let reply = packet.reply().map_err(|_| Error::Native)?;
                    if identity(&reply, target, local)? != mask {
                        return Err(Error::Target);
                    }
                    self.compatible(&reply)
                };
                observed = Some(read());
            })
            .await
            .map_err(native)?;
        observed.ok_or(Error::Target)?
    }
}
