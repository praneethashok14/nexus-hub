//! The host's TLS identity: a local certificate authority (created once, kept in the data
//! folder) and a short-lived server certificate signed by it for the current addresses.
//!
//! Devices can trust the CA once (`/nexus-ca.crt`, `/nexus-ca.mobileconfig`); after that
//! the browser accepts every server certificate the host makes, even when its IP changes.

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, SanType,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, RwLock};

pub struct Ca {
    key: KeyPair,
    cn: String,
    pub der: Vec<u8>,
    pub pem: String,
}

impl Ca {
    /// Loads the CA from `dir`, or creates it.
    pub fn load_or_create(dir: &Path, host_name: &str) -> Result<Ca, String> {
        let (kp, cp, np) = (dir.join("ca.key.pem"), dir.join("ca.pem"), dir.join("ca.name"));
        if let (Ok(k), Ok(c), Ok(n)) = (std::fs::read_to_string(&kp), std::fs::read_to_string(&cp), std::fs::read_to_string(&np)) {
            let key = KeyPair::from_pem(&k).map_err(|e| format!("CA key: {e}"))?;
            let der = pem_to_der(&c).ok_or("CA certificate is not valid PEM")?;
            return Ok(Ca { key, cn: n.trim().to_string(), der, pem: c });
        }
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let cn = format!("NEXUS Virtual Desktop CA ({})", host_name.chars().take(40).collect::<String>());
        let mut p = ca_params(&cn);
        let (y, m, d) = ymd_days_from_now(-1);
        p.not_before = rcgen::date_time_ymd(y, m, d);
        let (y, m, d) = ymd_days_from_now(3650);
        p.not_after = rcgen::date_time_ymd(y, m, d);
        p.serial_number = Some(random_serial());
        let cert = p.self_signed(&key).map_err(|e| e.to_string())?;
        let pem = cert.pem();
        super::store::write_private(&kp, key.serialize_pem().as_bytes())?;
        super::store::write_private(&cp, pem.as_bytes())?;
        super::store::write_private(&np, cn.as_bytes())?;
        log::info!("created a new certificate authority: {cn}");
        Ok(Ca { key, cn, der: cert.der().to_vec(), pem })
    }

    /// SHA-256 of the CA certificate, as "AB CD EF …".
    pub fn fingerprint(&self) -> String {
        Sha256::digest(&self.der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
    }

    /// A server certificate for `ips` and `names`, valid 397 days (Apple's limit for
    /// trusted server certificates is 398).
    pub fn issue_server(&self, ips: &[IpAddr], names: &[String]) -> Result<Arc<CertifiedKey>, String> {
        let issuer = Issuer::new(ca_params(&self.cn), &self.key);
        let mut p = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, names.first().cloned().unwrap_or_else(|| "NEXUS Virtual Desktop".into()));
        p.distinguished_name = dn;
        let mut sans = Vec::new();
        for n in names {
            sans.push(SanType::DnsName(n.clone().try_into().map_err(|e| format!("{e}"))?));
        }
        for ip in ips {
            sans.push(SanType::IpAddress(*ip));
        }
        p.subject_alt_names = sans;
        p.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment];
        p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let (y, m, d) = ymd_days_from_now(-1);
        p.not_before = rcgen::date_time_ymd(y, m, d);
        let (y, m, d) = ymd_days_from_now(396);
        p.not_after = rcgen::date_time_ymd(y, m, d);
        p.serial_number = Some(random_serial());
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let cert = p.signed_by(&key, &issuer).map_err(|e| e.to_string())?;
        let pk = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let signer = rustls::crypto::aws_lc_rs::sign::any_supported_type(&pk).map_err(|e| e.to_string())?;
        let chain = vec![cert.der().clone(), CertificateDer::from(self.der.clone())];
        Ok(Arc::new(CertifiedKey::new(chain, signer)))
    }

    /// An iOS / iPadOS / macOS configuration profile that installs the CA.
    pub fn mobileconfig(&self, host_name: &str) -> String {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&self.der);
        let wrapped: Vec<String> = b64.as_bytes().chunks(64).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
        let fp = Sha256::digest(&self.der);
        let ident = fp.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>();
        let esc = xml_escape(host_name);
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key><string>nexus-ca.cer</string>
      <key>PayloadContent</key>
      <data>
{data}
      </data>
      <key>PayloadDescription</key><string>Lets this device check that it is talking to NEXUS on {esc}.</string>
      <key>PayloadDisplayName</key><string>{cn}</string>
      <key>PayloadIdentifier</key><string>io.github.praneethashok14.nexus.vd.ca.{ident}</string>
      <key>PayloadType</key><string>com.apple.security.root</string>
      <key>PayloadUUID</key><string>{u1}</string>
      <key>PayloadVersion</key><integer>1</integer>
    </dict>
  </array>
  <key>PayloadDisplayName</key><string>NEXUS Virtual Desktop ({esc})</string>
  <key>PayloadIdentifier</key><string>io.github.praneethashok14.nexus.vd.{ident}</string>
  <key>PayloadRemovalDisallowed</key><false/>
  <key>PayloadType</key><string>Configuration</string>
  <key>PayloadUUID</key><string>{u2}</string>
  <key>PayloadVersion</key><integer>1</integer>
</dict>
</plist>
"#,
            data = wrapped.join("\n"),
            cn = xml_escape(&self.cn),
            u1 = uuid_from(&fp[0..16]),
            u2 = uuid_from(&fp[16..32]),
        )
    }
}

fn ca_params(cn: &str) -> CertificateParams {
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, cn);
    dn.push(DnType::OrganizationName, "NEXUS Hub");
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    p
}

/// Serves whatever server certificate is current; swapped when addresses change.
#[derive(Debug)]
pub struct Resolver(pub RwLock<Arc<CertifiedKey>>);

impl ResolvesServerCert for Resolver {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.read().unwrap().clone())
    }
}

pub fn server_config(resolver: Arc<Resolver>) -> Result<rustls::ServerConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(cfg)
}

fn pem_to_der(pem: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()
}

fn random_serial() -> rcgen::SerialNumber {
    let mut b = [0u8; 16];
    super::random_bytes(&mut b);
    b[0] &= 0x7f;
    rcgen::SerialNumber::from_slice(&b)
}

fn uuid_from(b: &[u8]) -> String {
    let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// (year, month, day) of today plus `days` (UTC).
pub fn ymd_days_from_now(days: i64) -> (i32, u8, u8) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    civil_from_days(now / 86400 + days)
}

/// Howard Hinnant's days → civil date.
fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20819), (2027, 1, 1));
        assert_eq!(civil_from_days(11016), (2000, 2, 29));
    }

    #[test]
    fn ca_survives_reload_and_signs() {
        let dir = std::env::temp_dir().join(format!("nvd-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = Ca::load_or_create(&dir, "testhost").unwrap();
        let b = Ca::load_or_create(&dir, "testhost").unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(a.fingerprint().len(), 32 * 3 - 1);
        let ck = b.issue_server(&["192.168.1.5".parse().unwrap()], &["testhost-nexus.local".into(), "localhost".into()]).unwrap();
        assert_eq!(ck.cert.len(), 2);
        assert!(a.mobileconfig("testhost").contains("com.apple.security.root"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
