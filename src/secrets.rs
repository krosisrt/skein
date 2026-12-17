//! Secrets in the OS keychain only, never in a file (D8, DESIGN §8): macOS Keychain, the
//! Secret Service on Linux (GNOME Keyring, KWallet). Entries live under the service "skein" and
//! a name the user picks; skein's files hold only the name.
//!
//! Without a keychain (a Linux machine with no Secret Service), [`Keychain::available`] says why
//! and secrets are off; nothing falls back to a file.

use crate::macros::is_secret_name;

/// The keychain service every skein entry is under.
pub const SERVICE: &str = "skein";

/// Where secrets are kept. The OS keychain in the app; a map in tests.
pub trait Store: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// The OS keychain.
#[derive(Default)]
pub struct Keychain;

impl Keychain {
    fn entry(name: &str) -> Result<keyring::Entry, String> {
        if !is_secret_name(name) {
            return Err(format!("{name:?} is not a secret name (letters, digits, . _ - @)"));
        }
        keyring::Entry::new(SERVICE, name).map_err(|e| e.to_string())
    }

    /// Whether the keychain can be used: reading an entry that does not exist must say so,
    /// not fail.
    pub fn available(&self) -> Result<(), String> {
        match Self::entry("skein-probe")?.get_password() {
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("the keychain is not available: {e}")),
        }
    }
}

impl Store for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        match Self::entry(name)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if value.is_empty() {
            return Err("an empty secret".into());
        }
        Self::entry(name)?.set_password(value).map_err(|e| e.to_string())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        match Self::entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// A store in memory, for tests.
#[derive(Default)]
pub struct MemoryStore(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl Store for MemoryStore {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_before_the_keychain_is_touched() {
        assert!(Keychain.get("two words").unwrap_err().contains("not a secret name"));
        assert!(Keychain.set("", "x").is_err());
    }

    #[test]
    fn memory_store() {
        let s = MemoryStore::default();
        assert_eq!(s.get("a").unwrap(), None);
        s.set("a", "1").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("1"));
        s.delete("a").unwrap();
        assert_eq!(s.get("a").unwrap(), None);
    }
}
