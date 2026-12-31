//! Version 1 stores one authenticated XChaCha20-Poly1305 envelope in sites.toml.
//! The site list is public but bound to the envelope to prevent redirection.
use std::collections::HashMap;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::config::{self, Paths, Site};

pub type Passwords = HashMap<String, Zeroizing<String>>;
pub type Salt = [u8; 16];

const INVALID: &str = "Could not open saved passwords. Check the master password and sites.toml.";

// This public, shared key only obscures passwords. It is not a device secret.
const BUILT_IN: [u8; 32] = *b"eFTiPi built-in password key v1!";

#[derive(Serialize, Deserialize)]
pub struct Security {
    version: u8,
    salt: Option<Salt>,
    nonce: [u8; 24],
    ciphertext: String,
}

pub struct Key {
    salt: Option<Salt>,
    bytes: Zeroizing<[u8; 32]>,
}

impl Key {
    pub fn embedded() -> Self {
        Self {
            salt: None,
            bytes: Zeroizing::new(BUILT_IN),
        }
    }

    pub fn derive(password: &str, salt: Option<Salt>) -> Result<Self, String> {
        let salt = match salt {
            Some(salt) => salt,
            None => random()?,
        };
        let mut bytes = Zeroizing::new([0; 32]);
        // These parameters are part of the v1 file format.
        let params = Params::new(64 * 1024, 3, 4, Some(32)).expect("valid Argon2 parameters");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), &salt, &mut *bytes)
            .map_err(|_| "Could not derive the encryption key.")?;
        Ok(Self {
            salt: Some(salt),
            bytes,
        })
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.bytes).into())
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| "Could not obtain secure random bytes.")?;
    Ok(bytes)
}

fn associated_data(sites: &[Site]) -> Result<Vec<u8>, String> {
    // Keep the v1 encoding independent of future display-only Site fields.
    let endpoints: Vec<_> = sites
        .iter()
        .map(|s| {
            (
                &s.id,
                &s.host,
                s.port,
                &s.user,
                s.protocol,
                s.encryption,
                s.logon,
                &s.key_file,
                &s.jump_host,
                &s.region,
                &s.aws_profile,
            )
        })
        .collect();
    serde_json::to_vec(&("eftipi-sites-v1", endpoints)).map_err(|_| INVALID.into())
}

impl Security {
    fn seal(sites: &[Site], passwords: &Passwords, key: &Key) -> Result<Self, String> {
        let nonce = random()?;
        let bytes = Zeroizing::new(
            serde_json::to_vec(passwords).map_err(|_| "Could not encode passwords.")?,
        );
        let encrypted = key
            .cipher()
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: &bytes,
                    aad: &associated_data(sites)?,
                },
            )
            .map_err(|_| "Could not encrypt passwords.")?;
        Ok(Self {
            version: 1,
            salt: key.salt,
            nonce,
            ciphertext: STANDARD.encode(encrypted),
        })
    }

    fn open(&self, sites: &[Site], key: &Key) -> Result<Passwords, String> {
        if self.version != 1 || key.salt != self.salt {
            return Err(INVALID.into());
        }
        let encrypted = STANDARD.decode(&self.ciphertext).map_err(|_| INVALID)?;
        let bytes = Zeroizing::new(
            key.cipher()
                .decrypt(
                    (&self.nonce).into(),
                    Payload {
                        msg: &encrypted,
                        aad: &associated_data(sites)?,
                    },
                )
                .map_err(|_| INVALID)?,
        );
        serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
    }
}

pub struct Vault {
    security: Option<Security>,
    key: Option<Key>,
    load_error: Option<String>,
}

impl Vault {
    pub fn new(security: Option<Security>, load_error: Option<String>) -> Self {
        let key = security
            .as_ref()
            .and_then(|s| s.salt)
            .is_none()
            .then(Key::embedded);
        Self {
            security,
            key,
            load_error,
        }
    }

    pub fn salt(&self) -> Option<Salt> {
        self.security.as_ref().and_then(|s| s.salt)
    }

    pub fn locked(&self) -> bool {
        self.key.is_none()
    }

    pub fn unlock(&mut self, sites: &[Site], key: Key) -> Result<(), String> {
        self.security.as_ref().ok_or(INVALID)?.open(sites, &key)?;
        self.key = Some(key);
        Ok(())
    }

    pub fn read(&self, sites: &[Site]) -> Result<Passwords, String> {
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        match &self.security {
            None => Ok(Passwords::new()),
            Some(security) => security.open(sites, self.key.as_ref().ok_or(INVALID)?),
        }
    }

    pub fn save(
        &mut self,
        paths: Option<&Paths>,
        sites: &[Site],
        passwords: &Passwords,
        replacement: Option<Key>,
    ) -> Result<(), String> {
        if let Some(error) = &self.load_error {
            return Err(error.clone());
        }
        let key = replacement.as_ref().or(self.key.as_ref()).ok_or(INVALID)?;
        let security = Security::seal(sites, passwords, key)?;
        if let Some(paths) = paths {
            config::save_sites(paths, sites, &security)?;
        }
        self.security = Some(security);
        if let Some(key) = replacement {
            self.key = Some(key);
        }
        Ok(())
    }
}

// Portable files use a fresh passphrase and authenticate the entire site list.
// Keep the format separate from the local sites.toml password envelope.
#[derive(Serialize, Deserialize)]
pub struct SiteArchive {
    eftipi_sites: u8,
    salt: Salt,
    nonce: [u8; 24],
    ciphertext: String,
}

impl SiteArchive {
    const AAD: &'static [u8] = b"eftipi-site-export-v1";

    pub fn write(
        path: &std::path::Path,
        sites: &[Site],
        passwords: &Passwords,
        key: &Key,
    ) -> Result<(), String> {
        let salt = key.salt.ok_or("An export password is required.")?;
        let nonce = random()?;
        let bytes = Zeroizing::new(
            serde_json::to_vec(&(sites, passwords)).map_err(|_| "Could not encode sites.")?,
        );
        let encrypted = key
            .cipher()
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: &bytes,
                    aad: Self::AAD,
                },
            )
            .map_err(|_| "Could not encrypt sites.")?;
        let archive = Self {
            eftipi_sites: 1,
            salt,
            nonce,
            ciphertext: STANDARD.encode(encrypted),
        };
        let data = serde_json::to_vec(&archive).map_err(|_| "Could not encode the export file.")?;
        config::write_private(path, &data).map_err(|e| format!("Could not export sites: {e}"))
    }

    pub fn read(path: &std::path::Path) -> Result<Self, String> {
        let data =
            std::fs::read(path).map_err(|e| format!("Could not read the export file: {e}"))?;
        let archive: Self =
            serde_json::from_slice(&data).map_err(|_| "Invalid eFTiPi sites file.")?;
        if archive.eftipi_sites != 1 {
            return Err("Unsupported eFTiPi sites file version.".into());
        }
        Ok(archive)
    }

    pub fn salt(&self) -> Salt {
        self.salt
    }

    pub fn open(&self, key: &Key) -> Result<(Vec<Site>, Passwords), String> {
        let encrypted = STANDARD
            .decode(&self.ciphertext)
            .map_err(|_| "Invalid eFTiPi sites file.")?;
        let bytes = Zeroizing::new(
            key.cipher()
                .decrypt(
                    (&self.nonce).into(),
                    Payload {
                        msg: &encrypted,
                        aad: Self::AAD,
                    },
                )
                .map_err(|_| "Incorrect export password or damaged file.")?,
        );
        serde_json::from_slice(&bytes).map_err(|_| "Invalid eFTiPi site data.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn sites_survive_mode_changes_and_failed_saves() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: dir.path().into(),
            data_dir: dir.path().into(),
        };
        let file = dir.path().join("sites.toml");
        let sites = vec![Site {
            host: "example.invalid".into(),
            ..Site::default()
        }];
        let id = &sites[0].id;
        let saved = Passwords::from([(id.clone(), Zeroizing::new("sample credential".into()))]);
        let reload = || {
            let disk = config::load_sites(&paths).unwrap();
            assert_eq!(disk.sites, sites);
            Vault::new(disk.security, None)
        };
        let mut vault = Vault::new(None, None);
        vault.save(Some(&paths), &sites, &saved, None).unwrap();
        let embedded = fs::read_to_string(&file).unwrap();
        assert!(!embedded.contains("sample credential"));
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(reload().read(&sites).unwrap()[id].as_str() == "sample credential");

        let key = Key::derive("first example", None).unwrap();
        vault.save(Some(&paths), &sites, &saved, Some(key)).unwrap();
        let protected = fs::read_to_string(&file).unwrap();
        assert!(!protected.contains("sample credential") && !protected.contains("first example"));
        let mut vault = reload();
        assert!(vault.locked() && vault.read(&sites).is_err());
        let wrong = Key::derive("wrong example", vault.salt()).unwrap();
        assert!(vault.unlock(&sites, wrong).is_err());
        assert!(vault.locked());
        let correct = Key::derive("first example", vault.salt()).unwrap();
        vault.unlock(&sites, correct).unwrap();
        let bad = Paths {
            config_dir: file.clone(),
            data_dir: dir.path().into(),
        };
        assert!(
            vault
                .save(Some(&bad), &sites, &saved, Some(Key::embedded()))
                .is_err()
        );
        assert!(vault.salt().is_some());
        assert!(fs::read_to_string(&file).unwrap() == protected);
        let replacement = Key::derive("second example", None).unwrap();
        vault
            .save(
                Some(&paths),
                &sites,
                &vault.read(&sites).unwrap(),
                Some(replacement),
            )
            .unwrap();
        let mut vault = reload();
        let key = Key::derive("second example", vault.salt()).unwrap();
        vault.unlock(&sites, key).unwrap();
        vault
            .save(
                Some(&paths),
                &sites,
                &vault.read(&sites).unwrap(),
                Some(Key::embedded()),
            )
            .unwrap();
        assert!(reload().read(&sites).unwrap()[id].as_str() == "sample credential");
    }

    #[test]
    fn reject_corrupt_passwords_and_changed_endpoints() {
        let mut sites = vec![Site::default()];
        let key = Key::embedded();
        let mut security = Security::seal(&sites, &Passwords::new(), &key).unwrap();
        sites[0].host = "different.invalid".into();
        assert!(security.open(&sites, &key).is_err());
        sites[0].host.clear();
        security.nonce[0] ^= 1;
        assert!(security.open(&sites, &key).is_err());
    }
}
