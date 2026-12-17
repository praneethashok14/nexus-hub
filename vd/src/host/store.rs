//! Trusted devices and the host's identity, kept in `~/.local/share/nexus/vd/`
//! (folder 0700, files 0600). Device secrets are never stored, only their SHA-256.

use serde::{Deserialize, Serialize};
use crate::proto::{Layout, LayoutEntry};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub form: String,
    /// Hex SHA-256 of the device secret.
    pub secret_hash: String,
    pub paired_at: i64,
    pub last_seen: i64,
    pub last_address: String,
    #[serde(default)]
    pub caps: Value,
    /// May view the screen without asking each time.
    #[serde(default)]
    pub allow_view: bool,
    /// May control this computer while it shows a screen.
    #[serde(default)]
    pub allow_input: bool,
    /// Where it goes as an extra display.
    #[serde(default)]
    pub placement: crate::proto::Placement,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    host_id: String,
    devices: Vec<Device>,
}

pub struct Store {
    path: PathBuf,
    pub host_id: String,
    pub devices: Vec<Device>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store, String> {
        let path = dir.join("devices.json");
        let f: File = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => File::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut s = Store { path, host_id: f.host_id, devices: f.devices };
        if s.host_id.is_empty() {
            s.host_id = super::random_id(12);
            s.save()?;
        }
        Ok(s)
    }

    pub fn save(&self) -> Result<(), String> {
        let f = File { host_id: self.host_id.clone(), devices: self.devices.clone() };
        let json = serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?;
        write_private(&self.path, &json)
    }

    pub fn get(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.id == id)
    }

    /// Checks a device's secret in constant time.
    pub fn verify(&self, id: &str, secret: &str) -> bool {
        let Some(d) = self.get(id) else {
            // same amount of work as a real check
            let _ = hash_secret(secret);
            return false;
        };
        ct_eq(hash_secret(secret).as_bytes(), d.secret_hash.as_bytes())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let n = self.devices.len();
        self.devices.retain(|d| d.id != id);
        n != self.devices.len()
    }
}

pub fn hash_secret(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Serialize, Deserialize, Default)]
struct LayoutFile {
    layouts: Vec<Layout>,
    active: Option<String>,
}

/// Saved layouts, in `layouts.json`.
pub struct Layouts {
    path: PathBuf,
    pub layouts: Vec<Layout>,
    pub active: Option<String>,
}

impl Layouts {
    pub fn open(dir: &Path) -> Result<Layouts, String> {
        let path = dir.join("layouts.json");
        let f: LayoutFile = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LayoutFile::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Layouts { path, layouts: f.layouts, active: f.active })
    }

    pub fn save(&self) -> Result<(), String> {
        let f = LayoutFile { layouts: self.layouts.clone(), active: self.active.clone() };
        let json = serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?;
        write_private(&self.path, &json)
    }

    pub fn get(&self, id: &str) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.id == id)
    }

    /// The active layout's entry for a device.
    pub fn active_entry(&self, device: &str) -> Option<LayoutEntry> {
        let l = self.get(self.active.as_deref()?)?;
        l.entries.iter().find(|e| e.device == device).cloned()
    }
}

/// Writes a file readable only by this user, replacing it atomically.
pub fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Creates `dir` (and parents) with mode 0700 for the last part.
pub fn private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_persist_and_verify() {
        let dir = std::env::temp_dir().join(format!("nvd-store-{}", std::process::id()));
        private_dir(&dir).unwrap();
        let mut s = Store::open(&dir).unwrap();
        let host = s.host_id.clone();
        s.devices.push(Device {
            id: "d1".into(),
            name: "iPad".into(),
            platform: "iPadOS".into(),
            form: "tablet".into(),
            secret_hash: hash_secret("s3cret"),
            paired_at: 1,
            last_seen: 1,
            last_address: "192.168.1.9".into(),
            caps: Value::Null,
            allow_view: false,
            allow_input: false,
            placement: Default::default(),
        });
        s.save().unwrap();
        let s = Store::open(&dir).unwrap();
        assert_eq!(s.host_id, host);
        assert!(s.verify("d1", "s3cret"));
        assert!(!s.verify("d1", "s3creT"));
        assert!(!s.verify("d2", "s3cret"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("devices.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }
}
