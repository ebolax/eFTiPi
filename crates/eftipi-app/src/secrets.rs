//! Site passwords and key passphrases in the OS keychain, never in files.
//! Tests use only an in-memory store, even when access fails.

use crate::config::{Logon, Site};

#[cfg(not(test))]
fn entry(site: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("eftipi", site)
}

#[cfg(test)]
thread_local! {
    static TEST_STORE: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
    pub(crate) static DENY_ACCESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const READ_ERROR: &str =
    "Keychain access was canceled or failed. The saved password was not changed.";

/// Only a missing entry means that there is no saved password.
pub fn load(site: &str) -> Result<Option<String>, String> {
    #[cfg(test)]
    let result = if DENY_ACCESS.get() {
        Err(keyring::Error::NoDefaultStore)
    } else {
        TEST_STORE.with_borrow(|store| store.get(site).cloned().ok_or(keyring::Error::NoEntry))
    };
    #[cfg(not(test))]
    let result = entry(site).and_then(|e| e.get_password());
    match result {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(READ_ERROR.into()),
    }
}

/// Resolve a password only when an action needs it, before changing tabs or saving.
pub fn resolve(site: &Site, supplied: Option<String>) -> Result<Option<String>, String> {
    if !matches!(site.logon, Logon::Normal | Logon::KeyFile) {
        return Ok(None);
    }
    if supplied.is_some() {
        return Ok(supplied);
    }
    Ok(Some(load(&site.id)?.unwrap_or_default()))
}

pub fn store(site: &str, secret: &str) -> Result<(), String> {
    if secret.is_empty() {
        return forget(site);
    }
    #[cfg(test)]
    {
        if DENY_ACCESS.get() {
            return Err("Keychain write denied".into());
        }
        TEST_STORE.with_borrow_mut(|store| store.insert(site.to_owned(), secret.to_owned()));
        Ok(())
    }
    #[cfg(not(test))]
    entry(site)
        .and_then(|e| e.set_password(secret))
        .map_err(|_| "Could not save the password in Keychain.".into())
}

pub fn forget(site: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        if DENY_ACCESS.get() {
            return Err("Keychain deletion denied".into());
        }
        TEST_STORE.with_borrow_mut(|store| store.remove(site));
        Ok(())
    }
    #[cfg(not(test))]
    match entry(site).and_then(|e| e.delete_credential()) {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Could not remove the password from Keychain.".into()),
    }
}
