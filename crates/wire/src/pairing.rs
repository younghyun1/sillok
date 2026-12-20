//! Short, public verification strings shared independently of the relay.
//! Neither form authorizes enrollment. The signed roster and addressed grant do that.

use crate::{Error, Result, directory::Address};
use data_encoding::BASE64URL_NOPAD;
use uuid::Uuid;

/// Address and pin for an out-of-band comparison with the relay's recipient key.
pub struct Recipient<'a> {
    pub address: Address,
    pub fingerprint: &'a str,
}

/// The signature is checked against this issuer and membership digest.
pub struct Approval<'a> {
    pub stream: Uuid,
    pub issuer: &'a str,
    pub pin: &'a str,
}

impl<'a> Recipient<'a> {
    /// A text form suitable for QR codes. No custom URL handler is involved.
    pub fn code(&self) -> String {
        format!(
            "sillok2/device/{}/{}/{}",
            self.address.account, self.address.device, self.fingerprint
        )
    }

    /// Parse without accepting truncated or mixed-purpose codes.
    pub fn parse(text: &'a str) -> Result<Self> {
        let mut parts = text.trim().split('/');
        if parts.next() != Some("sillok2") || parts.next() != Some("device") {
            return Err(Error::Invalid);
        }
        let account = match identifier(parts.next()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let device = match identifier(parts.next()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let fingerprint = match fingerprint(parts.next()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if parts.next().is_some() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            address: Address { account, device },
            fingerprint,
        })
    }
}

impl<'a> Approval<'a> {
    /// A code always refers to the membership at admission, even after a subsequent rekey.
    pub fn code(&self) -> String {
        format!("sillok2/grant/{}/{}/{}", self.stream, self.issuer, self.pin)
    }

    /// Validate the digest encoding and length before presenting a confirmation.
    pub fn parse(text: &'a str) -> Result<Self> {
        let mut parts = text.trim().split('/');
        if parts.next() != Some("sillok2") || parts.next() != Some("grant") {
            return Err(Error::Invalid);
        }
        let stream = match identifier(parts.next()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let issuer = match fingerprint(parts.next()) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let pin = match parts.next() {
            Some(s)
                if s.len() == 43
                    && BASE64URL_NOPAD.decode_len(s.len()) == Ok(32)
                    && BASE64URL_NOPAD.decode(s.as_bytes()).is_ok() =>
            {
                s
            }
            _ => return Err(Error::Invalid),
        };
        if parts.next().is_some() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            stream,
            issuer,
            pin,
        })
    }
}

/// The full 32-byte lowercase fingerprint is required.
fn fingerprint(raw: Option<&str>) -> Result<&str> {
    match raw {
        Some(s)
            if s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) =>
        {
            Ok(s)
        }
        _ => Err(Error::Invalid),
    }
}

/// Require the displayed, hyphenated UUID.
fn identifier(raw: Option<&str>) -> Result<Uuid> {
    let Some(raw) = raw.filter(|s| s.len() == 36) else {
        return Err(Error::Invalid);
    };
    match Uuid::parse_str(raw) {
        Ok(id) if !id.is_nil() => Ok(id),
        _ => Err(Error::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_codes_are_purpose_separated() -> Result<()> {
        let fingerprint = "ab".repeat(32);
        let pin = BASE64URL_NOPAD.encode(&[4; 32]);
        let device = Uuid::from_u128(10);
        let recipient = Recipient {
            address: Address {
                device,
                account: Uuid::from_u128(11),
            },
            fingerprint: &fingerprint,
        }
        .code();
        let approval = Approval {
            issuer: &fingerprint,
            pin: &pin,
            stream: Uuid::from_u128(22),
        }
        .code();
        let decoded = match Recipient::parse(&recipient) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(decoded.address.device, device);
        let consent = match Approval::parse(&approval) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        assert_eq!(consent.pin, pin);
        assert!(Recipient::parse(&approval).is_err());
        assert!(Approval::parse(&recipient).is_err());
        assert!(Approval::parse(&format!("{approval}/")).is_err());
        Ok(())
    }
}
