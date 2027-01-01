//! Exact hardware names and upgrade choices in utility 1.3.20.0.
use super::Error;

/// Select the controller explicitly, even for a one-row batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workflow {
    Single,
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// The old controller has no header check. Independent file trust is mandatory.
    Legacy,
    /// Four-byte tag at offset twelve, flags and a fixed CRC window.
    Header16,
    /// Four-byte tag at offset zero and a header byte sum.
    Header20,
}
use Format::*;

/// Sender choices. These do not establish receiver compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Profile {
    pub hardware: &'static str,
    pub tag: Option<u32>,
    pub single: Format,
    pub batch: Format,
    /// Utility animation after reading the upload response, never a reboot deadline.
    pub progress_seconds: u8,
}

impl Profile {
    pub fn lookup(hardware: &str) -> Option<&'static Self> {
        PROFILES.iter().find(|profile| profile.hardware == hardware)
    }

    pub fn format(&self, workflow: Workflow) -> Format {
        match workflow {
            Workflow::Single => self.single,
            Workflow::Batch => self.batch,
        }
    }

    /// Both controllers choose the same path for each known label.
    pub fn path(&self) -> &'static str {
        if self.single == Legacy {
            "/fupgrade.cgi"
        } else {
            "/httpupg.cgi?cmd=fw_upgrade"
        }
    }

    // All inspected legacy applications have a 64-byte wrapper. Some
    // archives also contain a loader with a longer model name.
    fn legacy(&self, bytes: &[u8]) -> Result<(), Error> {
        let (model, revision) = self.hardware.split_once(' ').ok_or(Error::Image)?;
        let marker = if revision == "1.0" { b"UMHD" } else { b"UMH2" };
        if bytes.len() <= 64
            || !bytes.starts_with(marker)
            || &bytes[20..31] != model.as_bytes()
            || bytes[31] != 0
            || !bytes[4..20].iter().all(u8::is_ascii_hexdigit)
        {
            return Err(Error::Image);
        }
        let length = std::str::from_utf8(&bytes[4..12]).map_err(|_| Error::Image)?;
        if usize::from_str_radix(length, 16) != Ok(bytes.len() - 64) {
            return Err(Error::Image);
        }
        Ok(())
    }

    pub(super) fn validate(&self, format: Format, bytes: &[u8]) -> Result<(), Error> {
        let header = match format {
            Legacy => return self.legacy(bytes),
            Header16 => 16,
            Header20 => 20,
        };
        // The utility converts the big-endian length to a signed Java int.
        if bytes.len() <= header
            || bytes.len() - header > i32::MAX as usize
            || bytes[4..8] != ((bytes.len() - header) as u32).to_be_bytes()
        {
            return Err(Error::Image);
        }
        let tag = self.tag.ok_or(Error::Image)?.to_be_bytes();
        if format == Header20 {
            let sum: u32 = bytes[..8]
                .iter()
                .chain(&bytes[12..20])
                .map(|b| u32::from(*b))
                .sum();
            if bytes[..4] != tag || bytes[8..12] != sum.to_be_bytes() {
                return Err(Error::Image);
            }
        } else {
            let payload = &bytes[16..];
            if bytes[12..16] != tag
                || bytes[8] & 1 == 0
                || payload.len() > 1_015_808
                || bytes[..4] != payload_crc(payload).to_be_bytes()
            {
                return Err(Error::Image);
            }
        }
        Ok(())
    }
}

fn payload_crc(payload: &[u8]) -> u32 {
    // Java reads into a zero-initialized buffer and checks the entire buffer.
    // The independently trusted SHA-256 always covers the complete file.
    const WINDOW: usize = 1_011_696;
    let mut crc = crc32fast::Hasher::new();
    let count = payload.len().min(WINDOW);
    crc.update(&payload[..count]);
    let mut missing = WINDOW - count;
    while missing > 0 {
        let n = missing.min(4096);
        crc.update(&[0; 4096][..n]);
        missing -= n;
    }
    crc.finalize()
}

const fn entry(
    hardware: &'static str,
    tag: Option<u32>,
    single: Format,
    batch: Format,
    progress_seconds: u8,
) -> Profile {
    Profile {
        hardware,
        tag,
        single,
        batch,
        progress_seconds,
    }
}

/// Match by label, never by tag alone. Several revisions share a tag.
#[rustfmt::skip]
pub static PROFILES:&[Profile]=&[
    entry("TL-SG1024DE 1.0", None, Legacy, Legacy, 20),
    entry("TL-SG1024DE 2.0", None, Legacy, Legacy, 40),
    entry("TL-SG1024DE 3.0", Some(0x2444_4503), Header16, Header16, 70),
    entry("TL-SG1024DE 4.0", Some(0x2444_4504), Header16, Header16, 70),
    entry("TL-SG1024DE 4.20", Some(0x2444_4524), Header16, Header16, 70),
    entry("TL-SG1024DE 6.0", Some(0x2444_4506), Header16, Header16, 70),
    entry("TL-SG1024DE 7.0", Some(0x2444_4507), Header16, Header16, 70),
    entry("TL-SG1016DE 1.0", None, Legacy, Legacy, 20),
    entry("TL-SG1016DE 2.0", None, Legacy, Legacy, 40),
    entry("TL-SG1016DE 3.0", Some(0x1644_4503), Header16, Header16, 70),
    entry("TL-SG1016DE 4.0", Some(0x1644_4504), Header16, Header16, 70),
    entry("TL-SG1016DE 4.20", Some(0x1644_4524), Header16, Header16, 70),
    entry("TL-SG1016DE 6.0", Some(0x1644_4506), Header16, Header16, 70),
    entry("TL-SG1016DE 7.0", Some(0x1644_4507), Header16, Header16, 70),
    entry("TL-SG116E 1.0", Some(0x0116_4501), Header16, Header16, 70),
    entry("TL-SG116E 1.20", Some(0x0116_4501), Header16, Header16, 70),
    entry("TL-SG116E 2.0", Some(0x0116_4502), Header16, Header16, 70),
    entry("TL-SG116E 2.20", Some(0x0116_4522), Header16, Header16, 70),
    entry("TL-SG616E 2.20", Some(0x0616_4522), Header16, Header16, 70),
    entry("TL-SG1218MPE 1.0", Some(0x184d_5001), Header16, Header16, 70),
    entry("TL-SG1218MPE 2.0", Some(0x184d_5002), Header16, Header16, 70),
    entry("TL-SG1218MPE 3.20", Some(0x184d_5023), Header16, Header16, 70),
    entry("TL-SG1218MPE 4.0", Some(0x184d_5004), Header16, Header16, 70),
    entry("TL-SG1218MPE 4.20", Some(0x184d_5024), Header16, Header16, 70),
    entry("TL-SG1218MPE 5.0", Some(0x184d_5005), Header16, Header16, 70),
    entry("TL-SG1428PE 1.0", Some(0x2850_4501), Header16, Header16, 70),
    entry("TL-SG1428PE 1.20", Some(0x2850_4521), Header16, Header16, 70),
    entry("TL-SG1428PE 2.0", Some(0x2850_4502), Header16, Header16, 70),
    entry("TL-SG1428PE 2.20", Some(0x2850_4522), Header16, Header16, 70),
    entry("TL-SG1428PE 3.0", Some(0x2850_4503), Header16, Header16, 70),
    entry("TL-SG1016PE 1.0", Some(0x1650_4501), Header16, Header16, 70),
    entry("TL-SG1016PE 2.0", Some(0x1650_4502), Header16, Header16, 70),
    entry("TL-SG1016PE 3.0", Some(0x1650_4503), Header16, Header16, 70),
    entry("TL-SG1016PE 3.20", Some(0x1650_4503), Header16, Header16, 70),
    entry("TL-SG1016PE 4.0", Some(0x1650_4504), Header16, Header16, 70),
    entry("TL-SG1016PE 5.0", Some(0x1650_4505), Header16, Header16, 70),
    entry("TL-SG1016PE 5.20", Some(0x1650_4525), Header16, Header16, 70),
    entry("TL-SG1016PE 6.0", Some(0x1650_4506), Header16, Header16, 70),
    entry("TL-SG108E 1.0", Some(0x1234_5678), Header20, Header20, 20),
    entry("TL-SG108E 2.0", Some(0x1234_1082), Header20, Header20, 40),
    entry("TL-SG108E 3.0", Some(0x1234_1082), Header20, Header20, 40),
    entry("TL-SG108E 4.0", Some(0x1234_1084), Header20, Header20, 40),
    entry("TL-SG108E 5.0", Some(0x1234_1085), Header20, Header20, 40),
    entry("TL-SG108E 6.0", Some(0x1234_1086), Header20, Header20, 40),
    entry("TL-SG608E 6.0", Some(0x1234_6086), Header20, Header20, 40),
    entry("TL-RP108GE 1.0", Some(0x4745_1081), Header20, Header20, 40),
    entry("TL-SG105E 1.0", Some(0x1234_5105), Header20, Header20, 20),
    entry("TL-SG105E 2.0", Some(0x1234_1052), Header20, Header20, 40),
    entry("TL-SG105E 3.0", Some(0x1234_1053), Header20, Header20, 40),
    entry("TL-SG105E 4.0", Some(0x1234_1054), Header20, Header20, 40),
    entry("TL-SG105E 5.0", Some(0x1234_1055), Header20, Header20, 40),
    entry("TL-SG605E 5.0", Some(0x1234_6055), Header20, Header20, 40),
    entry("TL-SG105PE 1.0", Some(0x5045_1051), Header20, Header20, 40),
    entry("TL-SG105PE 2.0", Some(0x5045_1052), Header20, Header20, 40),
    entry("TL-SG105MPE 1.0", Some(0x4d50_1051), Header20, Header20, 40),
    entry("TL-SG108PE 1.0", Some(0x5045_1081), Header20, Header20, 40),
    entry("TL-SG108PE 2.0", Some(0x5045_1081), Header20, Header20, 40),
    entry("TL-SG108PE 3.0", Some(0x5045_1083), Header20, Header20, 40),
    entry("TL-SG108PE 4.0", Some(0x5045_1084), Header20, Header20, 40),
    entry("TL-SG108PE 4.20", Some(0x5045_1284), Header20, Header20, 40),
    entry("TL-SG108PE 5.0", Some(0x5045_1085), Header20, Header20, 40),
    entry("TL-SG1210MPE 1.0", Some(0x5045_1211), Header20, Header16, 40),
    entry("TL-SG1210MPE 2.0", Some(0x5045_1212), Header20, Header16, 40),
    entry("TL-SG1210MPE 3.0", Some(0x5045_1213), Header20, Header16, 40),
    entry("DS116GE 1.0", Some(0x0116_4701), Header16, Header16, 70),
    entry("DS1016GE 1.0", Some(0x1600_4701), Header16, Header16, 70),
    entry("DS1024GE 1.0", Some(0x2400_4701), Header16, Header16, 70),
    entry("DS105GE 1.0", Some(0x0500_4701), Header20, Header20, 40),
    entry("DS108GE 1.0", Some(0x0800_4701), Header20, Header20, 40),
    entry("RP108GE 1.20", Some(0x4745_0812), Header20, Header20, 40),
    entry("RP108GE 1.30", Some(0x4745_0813), Header20, Header20, 40),
    entry("RP108GE 2.0", Some(0x4745_0820), Header20, Header20, 40),
];
