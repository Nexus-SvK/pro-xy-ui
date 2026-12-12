//! Root CA and per-host leaf certificate generation for HTTPS decryption.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256,
};
use rustls::crypto::ring::sign::any_supported_type;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

const MAX_CACHED_CERTS: usize = 512;

pub fn ca_dir(home: &Path) -> PathBuf {
    home.join(".pro-xy-ca")
}

pub fn ca_cert_path(home: &Path) -> PathBuf {
    ca_dir(home).join("ca.crt")
}

pub fn ca_key_path(home: &Path) -> PathBuf {
    ca_dir(home).join("ca.key")
}

/// Root CA that signs short-lived leaf certificates on demand for intercepted HTTPS hosts.
pub struct CertAuthority {
    issuer: Issuer<'static, KeyPair>,
    ca_cert_der: CertificateDer<'static>,
    ca_cert_pem: String,
    cache: Mutex<HashMap<String, Arc<CertifiedKey>>>,
}

impl std::fmt::Debug for CertAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertAuthority").finish_non_exhaustive()
    }
}

impl CertAuthority {
    /// Loads the CA from `home/.pro-xy-ca/`, or generates and saves a new one if missing.
    pub fn load_or_create(home: &Path) -> Result<Self, String> {
        let cert_path = ca_cert_path(home);
        let key_path = ca_key_path(home);
        if cert_path.is_file() && key_path.is_file() {
            let cert_pem = std::fs::read_to_string(&cert_path)
                .map_err(|e| format!("{}: {e}", cert_path.display()))?;
            let key_pem = std::fs::read_to_string(&key_path)
                .map_err(|e| format!("{}: {e}", key_path.display()))?;
            return Self::from_pem(&cert_pem, &key_pem);
        }

        let (cert_pem, key_pem) = generate_ca_pem()?;
        let dir = ca_dir(home);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(&cert_path, &cert_pem)
            .map_err(|e| format!("{}: {e}", cert_path.display()))?;
        write_private_key(&key_path, &key_pem)?;
        Self::from_pem(&cert_pem, &key_pem)
    }

    pub fn from_pem(cert_pem: &str, key_pem: &str) -> Result<Self, String> {
        let key_pair = KeyPair::from_pem(key_pem).map_err(|e| format!("Invalid CA key: {e}"))?;
        let issuer = Issuer::from_ca_cert_pem(cert_pem, key_pair)
            .map_err(|e| format!("Invalid CA cert: {e}"))?;
        let pem = pem_cert_to_der(cert_pem)?;
        Ok(Self {
            issuer,
            ca_cert_der: pem,
            ca_cert_pem: cert_pem.to_owned(),
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn ca_cert_pem(&self) -> &str {
        &self.ca_cert_pem
    }

    pub fn ca_cert_der(&self) -> &CertificateDer<'static> {
        &self.ca_cert_der
    }

    /// Returns a cached or newly signed leaf certificate for `host` (DNS name or IP).
    pub fn cert_for(&self, host: &str) -> Result<Arc<CertifiedKey>, String> {
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cert) = cache.get(host) {
                return Ok(Arc::clone(cert));
            }
        }

        let certified = Arc::new(self.sign_leaf(host)?);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_CACHED_CERTS {
            cache.clear();
        }
        cache.insert(host.to_owned(), Arc::clone(&certified));
        Ok(certified)
    }

    fn sign_leaf(&self, host: &str) -> Result<CertifiedKey, String> {
        let mut params = CertificateParams::new(vec![host.to_owned()])
            .map_err(|e| format!("Invalid host name \"{host}\": {e}"))?;
        params.distinguished_name.push(DnType::CommonName, host);
        params.use_authority_key_identifier_extension = true;
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

        let now = SystemTime::now();
        params.not_before = (now - Duration::from_secs(24 * 3600)).into();
        // Browsers reject leaf certs valid for more than 398 days.
        params.not_after = (now + Duration::from_secs(365 * 24 * 3600)).into();

        let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| format!("Key generation failed: {e}"))?;
        let leaf_cert = params
            .signed_by(&leaf_key, &self.issuer)
            .map_err(|e| format!("Signing cert for {host} failed: {e}"))?;

        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
        let signing_key =
            any_supported_type(&key_der).map_err(|e| format!("Unsupported leaf key: {e}"))?;
        Ok(CertifiedKey::new(
            vec![leaf_cert.der().clone(), self.ca_cert_der.clone()],
            signing_key,
        ))
    }

    /// Builds a `rustls::ServerConfig` that presents a matching leaf certificate for `fallback_host`
    /// (or the client's SNI when present) and speaks HTTP/1.1.
    pub fn server_config(self: &Arc<Self>, fallback_host: &str) -> Arc<rustls::ServerConfig> {
        #[allow(deprecated)] // workspace uses ring via hyper-rustls
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let resolver = Arc::new(DynamicCertResolver {
            ca: Arc::clone(self),
            fallback_host: fallback_host.to_owned(),
        });
        let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("INFALLIBLE: ring supports default TLS versions")
            .with_no_client_auth()
            .with_cert_resolver(resolver);
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(cfg)
    }
}

#[derive(Debug)]
struct DynamicCertResolver {
    ca: Arc<CertAuthority>,
    fallback_host: String,
}

impl ResolvesServerCert for DynamicCertResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let host = client_hello.server_name().unwrap_or(&self.fallback_host);
        self.ca.cert_for(host).ok()
    }
}

fn generate_ca_pem() -> Result<(String, String), String> {
    let mut params =
        CertificateParams::new(Vec::new()).map_err(|e| format!("CA params failed: {e}"))?;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params
        .distinguished_name
        .push(DnType::CommonName, "pro-xy Root CA");
    params
        .distinguished_name
        .push(DnType::OrganizationName, "pro-xy");

    let now = SystemTime::now();
    params.not_before = (now - Duration::from_secs(24 * 3600)).into();
    params.not_after = (now + Duration::from_secs(10 * 365 * 24 * 3600)).into();

    let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("CA key generation failed: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("CA self-signing failed: {e}"))?;
    Ok((cert.pem(), key_pair.serialize_pem()))
}

fn pem_cert_to_der(cert_pem: &str) -> Result<CertificateDer<'static>, String> {
    let mut reader = std::io::Cursor::new(cert_pem.as_bytes());
    let mut certs = Vec::new();
    let mut in_block = false;
    let mut b64 = String::new();
    for line in std::io::BufRead::lines(&mut reader) {
        let line = line.map_err(|e| e.to_string())?;
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_block = true;
            b64.clear();
        } else if trimmed == "-----END CERTIFICATE-----" {
            in_block = false;
            certs.push(base64_decode(&b64)?);
        } else if in_block {
            b64.push_str(trimmed);
        }
    }
    certs
        .into_iter()
        .next()
        .map(CertificateDer::from)
        .ok_or_else(|| "No certificate found in CA PEM".to_owned())
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut val = 0u32;
    let mut bits = -8i32;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let d = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("Invalid base64 in CA certificate".to_owned()),
        };
        val = (val << 6) | u32::from(d);
        bits += 6;
        if bits >= 0 {
            out.push(((val >> bits) & 0xff) as u8);
            bits -= 8;
        }
    }
    Ok(out)
}

fn write_private_key(path: &Path, key_pem: &str) -> Result<(), String> {
    std::fs::write(path, key_pem).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_loads_and_signs_leaf_certs() {
        let dir = tempfile::tempdir().unwrap();
        let ca = CertAuthority::load_or_create(dir.path()).unwrap();
        assert!(ca_cert_path(dir.path()).is_file());
        assert!(ca_key_path(dir.path()).is_file());
        assert!(ca.ca_cert_pem().contains("BEGIN CERTIFICATE"));

        // Second call loads the same CA from disk.
        let ca2 = CertAuthority::load_or_create(dir.path()).unwrap();
        assert_eq!(ca.ca_cert_pem(), ca2.ca_cert_pem());

        let leaf1 = ca2.cert_for("example.com").unwrap();
        let leaf2 = ca2.cert_for("example.com").unwrap();
        assert!(Arc::ptr_eq(&leaf1, &leaf2), "leaf cert should be cached");

        let ip_leaf = ca2.cert_for("127.0.0.1").unwrap();
        assert_eq!(ip_leaf.cert.len(), 2);
    }
}
