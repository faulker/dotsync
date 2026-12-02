//! macOS Keychain access for target secrets (generic passwords).

use crate::{Error, Result};
use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

/// `errSecItemNotFound`
const NOT_FOUND: i32 = -25300;

/// A Keychain service namespace; the account is the target id.
#[derive(Debug, Clone)]
pub struct Keychain {
    /// Keychain service name.
    pub service: String,
}

impl Default for Keychain {
    /// The production service, `dotsync`.
    fn default() -> Self {
        Keychain { service: "dotsync".to_string() }
    }
}

impl Keychain {
    /// A keychain using a custom service (tests use a throwaway one).
    pub fn with_service(service: &str) -> Self {
        Keychain { service: service.to_string() }
    }

    /// Wraps a Keychain error.
    fn err(&self, account: &str, e: security_framework::base::Error) -> Error {
        Error::Keychain(format!("{} / {account}: {e}", self.service))
    }

    /// Stores or replaces the secret for `account`.
    pub fn set(&self, account: &str, secret: &str) -> Result<()> {
        set_generic_password(&self.service, account, secret.as_bytes()).map_err(|e| self.err(account, e))
    }

    /// Reads the secret for `account`; `None` when absent.
    pub fn get(&self, account: &str) -> Result<Option<String>> {
        match get_generic_password(&self.service, account) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| Error::Keychain(format!("{} / {account}: secret is not UTF-8", self.service))),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(self.err(account, e)),
        }
    }

    /// Deletes the secret for `account`; a missing item is fine.
    pub fn delete(&self, account: &str) -> Result<()> {
        match delete_generic_password(&self.service, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(self.err(account, e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// set/get/overwrite/delete against a throwaway service, cleaned up after.
    #[test]
    fn round_trip() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let kc = Keychain::with_service(&format!("dotsync-test-{}-{nanos}", std::process::id()));
        let result = (|| -> Result<()> {
            assert_eq!(kc.get("acct")?, None);
            kc.set("acct", "s3cret")?;
            assert_eq!(kc.get("acct")?.as_deref(), Some("s3cret"));
            kc.set("acct", "changed")?;
            assert_eq!(kc.get("acct")?.as_deref(), Some("changed"));
            Ok(())
        })();
        kc.delete("acct").unwrap();
        assert_eq!(kc.get("acct").unwrap(), None);
        result.unwrap();
    }
}
