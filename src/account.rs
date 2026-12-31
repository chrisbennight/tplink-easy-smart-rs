//! Account replacement records for the SG1024DE V7 reference client.
//!
//! This offline builder borrows caller-owned strings. The resulting records
//! contain sensitive bytes. Keep them out of logs and release them promptly.
//! A change can interrupt management access. Check device support and arrange
//! local recovery before using this profile.

use crate::Record;
use std::{ffi::CStr, io};

/// The new account settings. This type deliberately omits debug formatting.
pub struct Replacement<'a> {
    username: &'a CStr,
    password: &'a CStr,
}

impl<'a> Replacement<'a> {
    /// Require nonempty UTF-8 settings. Model-specific length limits and
    /// password policies still require independent confirmation.
    pub fn new(username: &'a CStr, password: &'a CStr) -> io::Result<Self> {
        for field in [username, password] {
            if field.is_empty()
                || field.to_str().is_err()
                || field.to_bytes_with_nul().len() > u16::MAX as usize
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid replacement account field",
                ));
            }
        }
        Ok(Self { username, password })
    }

    /// Build the entire operation 3 record list. Use the current session's
    /// original inputs. Do not prepend the normal login records or pass the
    /// result to a settings change method that adds them automatically.
    /// Validate the complete packet size in the transport before sending.
    pub fn records<'b>(
        &'b self,
        current_username: &'b CStr,
        current_password: &'b CStr,
    ) -> [Record<'b>; 4] {
        [
            (0x0200, current_username),
            (0x0201, current_password),
            (0x0202, self.username),
            (0x0203, self.password),
        ]
        .map(|(kind, field)| Record {
            kind,
            value: field.to_bytes_with_nul(),
        })
    }
}
