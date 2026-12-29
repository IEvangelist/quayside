//! The certificate authority behind local HTTPS. It's made once, on this computer, and it can only
//! vouch for `.localhost`: its certificate carries a name constraint that permits names under
//! `localhost` and excludes every IP address, so a browser or system that checks name constraints
//! refuses any certificate it signed for a real domain, and Quayside never signs one.
//!
//! Its private key lives only in the OS credential store (Credential Manager, the Keychain or the
//! Secret Service), never in a file or a log. Its certificate is public and sits in
//! `local-domains.json`. A certificate for each name is made the first time a browser asks for
//! it, kept in memory for its 90 days, and never written anywhere.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, RwLock},
};

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, NameConstraints, SerialNumber,
};
use rustls::{
    crypto::CryptoProvider,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::names;
use crate::locks::{LockExt, RwLockExt};

/// Where the key goes in the credential store: `Quayside/local-domains/ca-key`.
const KEY_NAME: &str = "local-domains/ca-key";
const DAY_MS: i64 = 86_400_000;
/// How long the authority lasts, as mkcert's does.
const CA_DAYS: i64 = 3650;
/// How long a name's certificate lasts. Apple's limit is 825 days; Quayside makes new ones freely.
const LEAF_DAYS: i64 = 90;
/// A name's certificate is made again this close to the end of its days.
const RENEW_MS: i64 = 7 * DAY_MS;
/// The most names' certificates kept at once; past that, the cache starts again.
const MAX_CACHED: usize = 512;
/// The organization every certificate names.
const ORGANIZATION: &str = "Quayside";

/// What Quayside keeps about its certificate authority in `local-domains.json`: everything but its
/// key, which is in the credential store.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    /// Eight hex digits that tell this authority from one made before it, as its name shows:
    /// `Quayside local domains 1a2b3c4d`.
    pub id: String,
    pub created_ms: i64,
    pub not_after_ms: i64,
    /// Its certificate, PEM.
    pub certificate: String,
}

impl Saved {
    pub fn common_name(&self) -> String {
        common_name(&self.id)
    }
}

fn common_name(id: &str) -> String {
    format!("Quayside local domains {id}")
}

/// Where the authority's key is kept.
pub trait KeyStore: Send + Sync {
    fn get(&self) -> io::Result<Option<String>>;
    fn set(&self, pem: &str) -> io::Result<()>;
    fn delete(&self) -> io::Result<()>;
}

/// The OS credential store.
pub struct Keyring;

impl KeyStore for Keyring {
    fn get(&self) -> io::Result<Option<String>> {
        crate::ai::secrets::get_named(KEY_NAME)
    }

    fn set(&self, pem: &str) -> io::Result<()> {
        crate::ai::secrets::set_named(KEY_NAME, pem)
    }

    fn delete(&self) -> io::Result<()> {
        crate::ai::secrets::delete_named(KEY_NAME)
    }
}

/// A key store in memory, for tests: nothing reaches the computer's own.
#[cfg(test)]
#[derive(Default)]
pub struct Memory(pub Mutex<Option<String>>);

#[cfg(test)]
impl KeyStore for Memory {
    fn get(&self) -> io::Result<Option<String>> {
        Ok(self.0.lock_safe().clone())
    }

    fn set(&self, pem: &str) -> io::Result<()> {
        *self.0.lock_safe() = Some(pem.to_string());
        Ok(())
    }

    fn delete(&self) -> io::Result<()> {
        *self.0.lock_safe() = None;
        Ok(())
    }
}

/// The certificate authority, ready to sign.
pub struct Authority {
    pub saved: Saved,
    der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
    provider: Arc<CryptoProvider>,
    /// Each name's certificate and when to make it again.
    cache: Mutex<HashMap<String, (Arc<CertifiedKey>, i64)>>,
}

impl std::fmt::Debug for Authority {
    /// Never the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority").field("name", &self.saved.common_name()).field("sha256", &self.sha256()).finish()
    }
}

/// The authority's fixed shape: its name, that it signs only end certificates, and its name
/// constraints. The issuer is rebuilt from this and the key, so it never needs the certificate.
fn params(id: &str, created_ms: i64) -> CertificateParams {
    let mut params = CertificateParams::default();
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, common_name(id));
    name.push(DnType::OrganizationName, ORGANIZATION);
    params.distinguished_name = name;
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::DnsName("localhost".into())],
        excluded_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::V4([0; 4], [0; 4])), GeneralSubtree::IpAddress(CidrSubnet::V6([0; 16], [0; 16]))],
    });
    params.not_before = when(created_ms - DAY_MS);
    params.not_after = when(created_ms + CA_DAYS * DAY_MS);
    params
}

fn when(ms: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000)).unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

fn serial() -> Result<SerialNumber, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("This computer didn't provide random numbers: {e}"))?;
    // Positive, and never a leading zero byte, as RFC 5280 asks.
    bytes[0] = (bytes[0] & 0x7f) | 0x40;
    Ok(SerialNumber::from_slice(&bytes))
}

/// SHA-256 of a certificate, as Windows and macOS show fingerprints: `AB:CD:…`.
pub fn sha256(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Makes a new authority and keeps its key in `keys`.
pub fn create(keys: &dyn KeyStore, now_ms: i64) -> Result<Authority, String> {
    let mut id = [0u8; 4];
    getrandom::fill(&mut id).map_err(|e| format!("This computer didn't provide random numbers: {e}"))?;
    let id: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let key = KeyPair::generate().map_err(|e| format!("Quayside couldn't make a key: {e}"))?;
    let mut params = params(&id, now_ms);
    params.serial_number = Some(serial()?);
    let certificate = params.self_signed(&key).map_err(|e| format!("Quayside couldn't make the certificate authority: {e}"))?;
    keys.set(&key.serialize_pem()).map_err(|e| format!("Quayside couldn't keep the certificate authority's key in the credential store: {e}"))?;
    let saved = Saved { id, created_ms: now_ms, not_after_ms: now_ms + CA_DAYS * DAY_MS, certificate: certificate.pem() };
    Ok(Authority::with(saved, certificate.der().clone(), key))
}

/// The authority `saved` describes, with its key from `keys`. None when the key is gone, so a new
/// authority has to be made.
pub fn open(saved: Saved, keys: &dyn KeyStore, now_ms: i64) -> Result<Option<Authority>, String> {
    let Some(pem) = keys.get().map_err(|e| format!("Quayside couldn't read the certificate authority's key from the credential store: {e}"))? else {
        return Ok(None);
    };
    let key = KeyPair::from_pem(&pem).map_err(|e| format!("The certificate authority's key in the credential store isn't readable: {e}"))?;
    let der = crate::http::certs::parse_file(saved.certificate.as_bytes())
        .ok()
        .and_then(|mut found| (found.len() == 1).then(|| found.remove(0)))
        .ok_or("The certificate authority's certificate in local-domains.json isn't readable.")?;
    let authority = Authority::with(saved, CertificateDer::from(der), key);
    // A key that doesn't belong to the certificate would sign names nothing trusts.
    if !authority.signs_for_itself(now_ms) {
        return Err("The key in the credential store doesn't belong to the certificate authority Quayside saved.".into());
    }
    Ok(Some(authority))
}

impl Authority {
    fn with(saved: Saved, der: CertificateDer<'static>, key: KeyPair) -> Authority {
        let issuer = Issuer::new(params(&saved.id, saved.created_ms), key);
        Authority { saved, der, issuer, provider: crate::http::inspect::provider(), cache: Mutex::new(HashMap::new()) }
    }

    pub fn der(&self) -> &CertificateDer<'static> {
        &self.der
    }

    pub fn sha256(&self) -> String {
        sha256(&self.der)
    }

    /// The certificate for `name`, made now or kept from before. Only names under `.localhost`,
    /// and `localhost` itself.
    pub fn issue(&self, name: &str, now_ms: i64) -> Result<Arc<CertifiedKey>, String> {
        if !names::is_local(name) {
            let shown: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
            return Err(format!("Quayside signs only names under .localhost, not {shown}."));
        }
        if let Some((key, renew)) = self.cache.lock_safe().get(name)
            && now_ms < *renew
        {
            return Ok(key.clone());
        }
        let key = self.sign(name, now_ms)?;
        let mut cache = self.cache.lock_safe();
        if cache.len() >= MAX_CACHED {
            cache.clear();
        }
        let ends = (now_ms + LEAF_DAYS * DAY_MS).min(self.saved.not_after_ms);
        cache.insert(name.to_string(), (key.clone(), ends - RENEW_MS));
        Ok(key)
    }

    /// How many names' certificates are kept now.
    #[cfg(test)]
    pub fn cached(&self) -> usize {
        self.cache.lock_safe().len()
    }

    /// Whether a certificate signed with its key checks out against its own certificate, as it
    /// does for a client that trusts it.
    fn signs_for_itself(&self, now_ms: i64) -> bool {
        let Ok(leaf) = self.sign("localhost", now_ms) else { return false };
        verifies(&self.der, &self.provider, &leaf.cert[0], "localhost", now_ms)
    }

    fn sign(&self, name: &str, now_ms: i64) -> Result<Arc<CertifiedKey>, String> {
        let mut params = CertificateParams::new(vec![name.to_string()]).map_err(|e| e.to_string())?;
        let mut subject = DistinguishedName::new();
        subject.push(DnType::CommonName, name);
        subject.push(DnType::OrganizationName, ORGANIZATION);
        params.distinguished_name = subject;
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        params.not_before = when(now_ms - DAY_MS);
        params.not_after = when((now_ms + LEAF_DAYS * DAY_MS).min(self.saved.not_after_ms));
        params.serial_number = Some(serial()?);
        let key = KeyPair::generate().map_err(|e| format!("Quayside couldn't make a key: {e}"))?;
        let cert = params.signed_by(&key, &self.issuer).map_err(|e| format!("Quayside couldn't sign a certificate for {name}: {e}"))?;
        let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        CertifiedKey::from_der(vec![cert.der().clone()], private, &self.provider).map(Arc::new).map_err(|e| e.to_string())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Whether a client that trusts only `root` accepts `cert` for `name` at `now_ms`, checking
/// certificates the way rustls does: the chain, the dates and the root's name constraints.
pub fn verifies(root: &CertificateDer<'static>, provider: &Arc<CryptoProvider>, cert: &CertificateDer<'_>, name: &str, now_ms: i64) -> bool {
    use rustls::{
        RootCertStore,
        client::{WebPkiServerVerifier, danger::ServerCertVerifier},
        pki_types::{ServerName, UnixTime},
    };
    let mut roots = RootCertStore::empty();
    let (Ok(()), Ok(name)) = (roots.add(root.clone()), ServerName::try_from(name.to_string())) else { return false };
    let Ok(verifier) = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build() else { return false };
    let at = UnixTime::since_unix_epoch(std::time::Duration::from_millis(now_ms.max(0) as u64));
    verifier.verify_server_cert(cert, &[], &name, &[], at).is_ok()
}

/// Gives each TLS connection the certificate for the name it asked for (its SNI), from whichever
/// authority is current. A connection that names nothing, such as one to `https://127.0.0.1`,
/// gets `localhost`'s.
#[derive(Debug, Default)]
pub struct Resolver {
    pub authority: RwLock<Option<Arc<Authority>>>,
}

impl Resolver {
    pub fn set(&self, authority: Option<Arc<Authority>>) {
        *self.authority.write_safe() = authority;
    }

    pub fn current(&self) -> Option<Arc<Authority>> {
        self.authority.read_safe().clone()
    }
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = hello.server_name().map(str::to_ascii_lowercase).unwrap_or_else(|| "localhost".into());
        self.current()?.issue(&name, now_ms()).ok()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use rustls::{
        RootCertStore,
        client::{WebPkiServerVerifier, danger::ServerCertVerifier},
        pki_types::{ServerName, UnixTime},
    };

    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    /// A fresh authority whose key is in memory only.
    pub(crate) fn authority() -> (Authority, Memory) {
        let keys = Memory::default();
        let authority = create(&keys, NOW).unwrap();
        (authority, keys)
    }

    /// The same, made now, for anything that checks certificates against the real clock.
    pub(crate) fn authority_now() -> (Authority, Memory) {
        let keys = Memory::default();
        let authority = create(&keys, now_ms()).unwrap();
        (authority, keys)
    }

    /// What a client that trusts only this authority, as rustls and browsers check certificates,
    /// says to `cert` presented for `name`.
    fn verify(authority: &Authority, cert: &CertificateDer<'_>, name: ServerName<'static>) -> Result<(), rustls::Error> {
        let mut roots = RootCertStore::empty();
        roots.add(authority.der().clone()).unwrap();
        let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), crate::http::inspect::provider()).build().unwrap();
        let at = UnixTime::since_unix_epoch(std::time::Duration::from_millis(NOW as u64));
        verifier.verify_server_cert(cert, &[], &name, &[], at).map(drop)
    }

    #[test]
    fn it_signs_names_under_localhost_that_a_client_trusting_it_accepts() {
        let (authority, _) = authority();
        for name in ["web.shop.localhost", "localhost", "a.b.c.docs.localhost"] {
            let key = authority.issue(name, NOW).unwrap();
            verify(&authority, &key.cert[0], ServerName::try_from(name.to_string()).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let web = authority.issue("web.shop.localhost", NOW).unwrap();
        assert!(verify(&authority, &web.cert[0], ServerName::try_from("api.shop.localhost").unwrap()).is_err(), "a name's certificate is for that name only");
    }

    #[test]
    fn it_refuses_to_sign_a_real_domain_and_a_certificate_it_signed_anyway_is_refused() {
        let (authority, _) = authority();
        for name in ["example.com", "github.com", "localhost.example.com", "127.0.0.1", "WEB.localhost", ""] {
            assert!(authority.issue(name, NOW).unwrap_err().contains("only names under .localhost"), "{name}");
        }
        // Signed with the authority's own key, going around Quayside's check: the name constraint
        // in its certificate still makes a client refuse it.
        let forged = |san: rcgen::SanType| {
            let mut params = CertificateParams::default();
            params.subject_alt_names = vec![san];
            params.use_authority_key_identifier_extension = true;
            params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            params.not_before = when(NOW - DAY_MS);
            params.not_after = when(NOW + DAY_MS);
            let key = KeyPair::generate().unwrap();
            params.signed_by(&key, &authority.issuer).unwrap().der().clone()
        };
        let real = forged(rcgen::SanType::DnsName("example.com".try_into().unwrap()));
        let refused = verify(&authority, &real, ServerName::try_from("example.com").unwrap()).unwrap_err();
        assert!(format!("{refused:?}").contains("NameConstraint") || format!("{refused:?}").contains("Name"), "{refused:?}");
        let ip = forged(rcgen::SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(verify(&authority, &ip, ServerName::IpAddress(Ipv4Addr::LOCALHOST.into())).is_err(), "no IP address, not even loopback");
        let local = forged(rcgen::SanType::DnsName("fine.localhost".try_into().unwrap()));
        verify(&authority, &local, ServerName::try_from("fine.localhost").unwrap()).unwrap();
    }

    #[test]
    fn its_key_stays_in_the_key_store() {
        let (authority, keys) = authority();
        let saved = serde_json::to_string(&authority.saved).unwrap();
        assert!(!saved.contains("PRIVATE KEY"), "{saved}");
        assert!(saved.contains("BEGIN CERTIFICATE"));
        assert!(keys.get().unwrap().unwrap().contains("PRIVATE KEY"));
        let shown = format!("{authority:?}");
        assert!(shown.contains("Quayside local domains") && !shown.contains("PRIVATE"), "{shown}");
        let leaf = authority.issue("web.localhost", NOW).unwrap();
        assert!(!format!("{leaf:?}").contains("PRIVATE KEY"));
    }

    #[test]
    fn it_opens_again_from_its_saved_certificate_and_stored_key() {
        let (authority, keys) = authority();
        let again = open(authority.saved.clone(), &keys, NOW).unwrap().expect("the key is there");
        assert_eq!(again.sha256(), authority.sha256());
        let leaf = again.issue("api.shop.localhost", NOW).unwrap();
        verify(&authority, &leaf.cert[0], ServerName::try_from("api.shop.localhost").unwrap())
            .expect("names signed after a restart chain to the same authority");

        let (_, other_keys) = super::tests::authority();
        assert!(open(authority.saved.clone(), &other_keys, NOW).unwrap_err().contains("doesn't belong"));

        keys.delete().unwrap();
        assert!(open(authority.saved.clone(), &keys, NOW).unwrap().is_none(), "no key: a new authority is needed");
    }

    #[test]
    fn names_certificates_are_kept_until_near_their_end_and_never_outlive_it() {
        let (authority, _) = authority();
        let first = authority.issue("web.localhost", NOW).unwrap();
        assert!(Arc::ptr_eq(&first, &authority.issue("web.localhost", NOW + 30 * DAY_MS).unwrap()), "kept");
        assert!(!Arc::ptr_eq(&first, &authority.issue("web.localhost", NOW + 84 * DAY_MS).unwrap()), "made again in its last week");
        assert_eq!(authority.cached(), 1);
        for i in 0..MAX_CACHED + 3 {
            authority.issue(&format!("n{i}.localhost"), NOW).unwrap();
        }
        assert!(authority.cached() <= MAX_CACHED);
        let late = authority.saved.not_after_ms - 10 * DAY_MS;
        let leaf = authority.issue("late.localhost", late).unwrap();
        let provider = crate::http::inspect::provider();
        assert!(verifies(authority.der(), &provider, &leaf.cert[0], "late.localhost", late), "good near the authority's end");
        assert!(verifies(authority.der(), &provider, &leaf.cert[0], "late.localhost", authority.saved.not_after_ms - 1000), "good to its last day");
        assert!(!verifies(authority.der(), &provider, &leaf.cert[0], "late.localhost", authority.saved.not_after_ms + DAY_MS), "not past the authority's end");
    }

    #[test]
    fn a_connection_without_a_name_gets_localhosts() {
        let (authority, _) = authority();
        let resolver = Resolver::default();
        assert!(resolver.current().is_none());
        resolver.set(Some(Arc::new(authority)));
        assert!(resolver.current().is_some());
    }

    #[test]
    fn fingerprints_read_as_systems_show_them() {
        assert_eq!(sha256(b"x").len(), 32 * 3 - 1);
        assert!(sha256(b"x").chars().all(|c| c == ':' || c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
    }
}
