use super::{Device, Error, Failure, Format, Image, Ipv4Addr, Profile, Target};
use http_body_util::{BodyExt, Full};
use hyper::{
    Request,
    body::Bytes,
    client::conn::http1,
    header::{CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, HeaderValue},
};
use hyper_util::rt::TokioIo;
use std::net::SocketAddrV4;
use tokio::net::TcpSocket;

type Message = Request<Full<Bytes>>;

/// Host-scoped Cookie header from the caller's authorized web login.
/// Never supply Set-Cookie attributes. The session is consumed on submission.
pub struct WebSession {
    pub(super) device: Device,
    cookie: HeaderValue,
    #[cfg(test)]
    pub(super) port: u16,
}

impl WebSession {
    pub fn new(device: Device, cookie: &str) -> Result<Self, Error> {
        if cookie.len()>4096 || !cookie.is_ascii() || cookie.split(';').any(|part| {
            !matches!(part.trim().split_once('='), Some((k,v)) if !k.is_empty() && !v.is_empty())
        }) { return Err(Error::WebSession) }
        let mut cookie = HeaderValue::from_str(cookie).map_err(|_| Error::WebSession)?;
        cookie.set_sensitive(true);
        Ok(Self {
            device,
            cookie,
            #[cfg(test)]
            port: 80,
        })
    }

    fn request(&self, path: &str) -> hyper::http::request::Builder {
        Request::builder()
            .uri(path)
            .header(HOST, self.device.address.ip().to_string())
            .header(COOKIE, self.cookie.clone())
            .header(CONNECTION, "close")
    }

    pub(super) fn multipart(&self, image: &Image<'_>) -> Result<Message, Error> {
        let boundary = format!("-----{:016x}", getrandom::u64().map_err(|_| Error::Http)?);
        if image
            .bytes
            .windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
        {
            return Err(Error::Image);
        }
        let body = multipart(image, &boundary);
        self.request(image.profile.path())
            .method("POST")
            .header(
                CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .header(CONTENT_LENGTH, body.len())
            .body(Full::new(body.into()))
            .map_err(|_| Error::Http)
    }

    pub(super) async fn probe(&self, local: Ipv4Addr, target: Target<'_>) -> Result<(), Error> {
        let req = self
            .request("/SystemInfoRpm.htm")
            .body(Full::default())
            .map_err(|_| Error::Http)?;
        let body = self.exchange(local, req).await?;
        let mac = self.device.mac.map(|v| format!("{v:02X}")).join("-");
        let profile = Profile::lookup(target.hardware).ok_or(Error::Target)?;
        let matches = if profile.single == Format::Legacy {
            legacy_identity(&body, &mac, target)
        } else {
            identity(&body, &mac, target.hardware, target.running)
        };
        if !matches {
            return Err(Error::WebSession);
        }
        Ok(())
    }

    pub(super) async fn upload(&self, local: Ipv4Addr, req: Message) -> Result<(), Error> {
        classify(&self.exchange(local, req).await?)
    }

    // One connection to the exact IPv4 address. No pooling, proxy, redirect,
    // credential forwarding, or detached driver that survives cancellation.
    async fn exchange(&self, local: Ipv4Addr, req: Message) -> Result<String, Error> {
        #[cfg(not(test))]
        let port = 80;
        #[cfg(test)]
        let port = self.port;
        let socket = TcpSocket::new_v4().map_err(|_| Error::Http)?;
        socket
            .bind(SocketAddrV4::new(local, 0).into())
            .map_err(|_| Error::Http)?;
        let stream = socket
            .connect(SocketAddrV4::new(*self.device.address.ip(), port).into())
            .await
            .map_err(|_| Error::Http)?;
        let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| Error::Http)?;
        let read = async {
            let mut response = sender.send_request(req).await.map_err(|_| Error::Http)?;
            if !response.status().is_success() {
                return Err(Error::Http);
            }
            let mut data = Vec::new();
            while let Some(frame) = response.body_mut().frame().await {
                let bytes = frame
                    .map_err(|_| Error::Http)?
                    .into_data()
                    .map_err(|_| Error::Http)?;
                if data.len() + bytes.len() > 65536 {
                    return Err(Error::Http);
                }
                data.extend_from_slice(&bytes);
            }
            String::from_utf8(data).map_err(|_| Error::Http)
        };
        tokio::pin!(read);
        tokio::select! {
            result=&mut read => result,
            _=conn => read.await,
        }
    }
}

pub(super) fn multipart(image: &Image<'_>, boundary: &str) -> Vec<u8> {
    let mut bytes=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"firmware\"; filename=\"{}\"\r\nContent-Type:application/octet-stream\r\n\r\n",image.name).into_bytes();
    bytes.extend_from_slice(image.bytes);
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    bytes
}

fn login(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("logon.cgi")
        || lower.contains("login.htm")
        || lower.contains("type=\"password\"")
        || lower.contains("type=password")
}

// Accept only the narrow inline script forms used for switch data.
// Return the code before the field without evaluating any page content.
fn script_prefix(prefix: &str) -> Option<&str> {
    let before = prefix.to_ascii_lowercase();
    let (attributes, code) = match before.rsplit_once("<script") {
        Some((_, script)) => script.split_once('>')?,
        None if !before.contains('<') => ("", before.as_str()),
        None => return None,
    };
    if !matches!(
        attributes.trim(),
        "" | "type=text/javascript"
            | "type='text/javascript'"
            | r#"type="text/javascript""#
            | "language=javascript"
            | r#"language="javascript""#
    ) {
        return None;
    }
    let inactive = [
        ("<!--", "-->"),
        ("/*", "*/"),
        ("<template", "</template>"),
        ("<textarea", "</textarea>"),
        ("<noscript", "</noscript>"),
    ];
    if inactive.iter().any(|(open, close)| {
        before
            .rsplit_once(open)
            .is_some_and(|(_, rest)| !rest.contains(close))
    }) || code.contains("</script>")
        || code
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.contains("//"))
    {
        return None;
    }
    Some(&prefix[prefix.len() - code.len()..])
}

// Parse the complete data object. A value is a single double-quoted
// string in brackets. Treat comments, escapes and expressions as unknown.
fn information(body: &str) -> Option<std::collections::HashMap<&str, &str>> {
    let (prefix, tail) = body.split_once("var info_ds")?;
    let code = script_prefix(prefix)?.trim_end();
    if !prefix.contains('<')
        || !(code.is_empty() || code.ends_with(';'))
        || tail.contains("var info_ds")
        || login(body)
    {
        return None;
    }
    let end = tail.to_ascii_lowercase().find("</script>")?;
    let mut data = tail[..end]
        .trim_start()
        .strip_prefix('=')?
        .trim_start()
        .strip_prefix('{')?
        .trim_start();
    let mut fields = std::collections::HashMap::new();
    loop {
        let (key, rest) = data.split_once(':')?;
        let key = key.trim_end();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        let (value, rest) = rest
            .trim_start()
            .strip_prefix('[')?
            .trim_start()
            .strip_prefix('"')?
            .split_once('"')?;
        if value.contains(['\\', '\n', '\r']) || fields.insert(key, value).is_some() {
            return None;
        }
        let rest = rest.trim_start().strip_prefix(']')?.trim_start();
        if let Some(after) = rest.strip_prefix('}') {
            let after = after.trim_start();
            return (after.is_empty() || after.starts_with(';')).then_some(fields);
        }
        data = rest.strip_prefix(',')?.trim_start();
    }
}

// The legacy SystemInfoRpm template contains empty display spans. Require
// actual values in all three. Blank templates never establish web access.
pub(super) fn legacy_identity(body: &str, mac: &str, target: Target<'_>) -> bool {
    let Some((_, content)) = body.split_once("<body>") else {
        return false;
    };
    let Some((_, table)) = content.split_once(r#"<table class="BORDER" width="400">"#) else {
        return false;
    };
    let Some((table, _)) = table.split_once("</table>") else {
        return false;
    };
    let markup = content.to_ascii_lowercase();
    if login(body)
        || ["<!--", "<template", "<textarea", "<noscript", "<script"]
            .iter()
            .any(|part| markup.contains(part))
    {
        return false;
    }
    let span = |name: &str| {
        let marker = format!(r#"<span class="NORMAL" id="{name}">"#);
        let (_, rest) = table.split_once(&marker)?;
        if body.matches(name).count() != 1 {
            return None;
        }
        Some(rest.split_once("</span>")?.0.trim())
    };
    span("sp_macaddress").is_some_and(|s| {
        s.eq_ignore_ascii_case(mac) || s.eq_ignore_ascii_case(&mac.replace('-', ":"))
    }) && span("sp_firewareversion") == Some(target.running)
        && span("sp_hardwareversion") == Some(target.hardware)
}

pub(super) fn identity(body: &str, mac: &str, hardware: &str, running: &str) -> bool {
    let Some(fields) = information(body) else {
        return false;
    };
    fields.get("macStr").is_some_and(|s| {
        s.eq_ignore_ascii_case(mac) || s.eq_ignore_ascii_case(&mac.replace('-', ":"))
    }) && fields.get("hardwareStr") == Some(&hardware)
        && fields.get("firmwareStr") == Some(&running)
}

pub(super) fn classify(body: &str) -> Result<(), Error> {
    use Failure::*;
    let errors = [
        ("Invalid image! Please double check!", InvalidImage),
        (
            "Invalid image has been written! Please upgrade a correct image immediately!",
            InvalidImageWritten,
        ),
        ("Failed to erase/write flash memory!", Flash),
        (
            "An upgrade has been already started (by someone else)!",
            AlreadyUpgrading,
        ),
    ];
    let mut accepted = false;
    let mut ambiguous = login(body);
    for (pos, _) in body.match_indices("tip") {
        if body[..pos].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$')) {
            continue;
        }
        let tail = body[pos + 3..].trim_start_matches([' ', '\t']);
        if tail.starts_with(';') {
            continue;
        }
        let Some((value, after)) = tail
            .strip_prefix('=')
            .and_then(|v| v.trim_start_matches([' ', '\t']).strip_prefix('"'))
            .and_then(|v| v.split_once('"'))
        else {
            ambiguous = true;
            continue;
        };
        if !after.trim_start_matches([' ', '\t']).starts_with(';') {
            ambiguous = true;
            continue;
        }
        let Some(code) = script_prefix(&body[..pos]) else {
            ambiguous = true;
            continue;
        };
        if let Some((_, reason)) = errors.iter().find(|(s, _)| *s == value) {
            return Err(Error::Reported(*reason));
        }
        // Only the first statement of the body or a script can indicate
        // acceptance. Conditional failures still matter anywhere.
        let prefix = code.trim_end();
        let start = prefix
            .strip_suffix("var tip;")
            .or_else(|| prefix.strip_suffix("var"))
            .unwrap_or(prefix)
            .trim_end();
        ambiguous |= accepted || !value.is_empty() || !start.is_empty();
        accepted = true;
    }
    if accepted && !ambiguous {
        Ok(())
    } else {
        Err(Error::Unconfirmed)
    }
}
