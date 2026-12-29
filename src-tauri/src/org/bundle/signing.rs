//! Signing offline bundles. A signed bundle carries `manifest.json.sig`: an Ed25519 signature over
//! `manifest.json` exactly as the zip stores it, with the public key that checks it. The manifest
//! holds each item's SHA-256, so the signature covers everything in the bundle.
//!
//! An organization names the public key its bundles must be signed with in `bundles.publicKey`.
//! With it set, a bundle installs only when its signature checks out with that key, and that's
//! checked before any item is read. Without it, the review says whether a bundle is signed, and by
//! which key, but trusts neither.
//!
//! Keys are in the forms OpenSSL writes (`openssl genpkey -algorithm ed25519`): a PKCS#8 private
//! key and an SPKI public key, in PEM. `quayside bundle key` makes a pair.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use aws_lc_rs::signature::{ED25519, Ed25519KeyPair, KeyPair, VerificationAlgorithm};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The policy key.
pub const KEY: &str = "bundles.publicKey";
/// Where the signature is in the zip.
pub const FILE: &str = "manifest.json.sig";
/// An Ed25519 key's SPKI DER is this, then the key's 32 bytes.
const SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
/// A key file is a few hundred bytes; anything bigger isn't one.
const MAX_KEY_FILE: u64 = 64 << 10;

const PUBLIC_FORMS: &str = "an Ed25519 public key in PEM, the base64 line from one, or the full path of a .pem or .pub file";

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// What `manifest.json.sig` holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub algorithm: String,
    /// The public key that checks it, as the base64 of its SPKI DER. It says who signed, not
    /// whether to trust them.
    pub public_key: String,
    pub signature: String,
}

impl Signature {
    /// The public key it names.
    pub fn key(&self) -> Option<PublicKey> {
        b64().decode(self.public_key.trim()).ok().and_then(|der| PublicKey::from_der(&der))
    }

    /// Whether it's `key`'s signature over `manifest`.
    pub fn verify(&self, key: &PublicKey, manifest: &[u8]) -> bool {
        self.algorithm == "ed25519" && b64().decode(self.signature.trim()).is_ok_and(|sig| ED25519.verify_sig(&key.0, manifest, &sig).is_ok())
    }
}

/// An Ed25519 public key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    fn from_der(der: &[u8]) -> Option<PublicKey> {
        match der.len() {
            32 => der.try_into().ok().map(PublicKey),
            44 if der.starts_with(&SPKI_PREFIX) => der[12..].try_into().ok().map(PublicKey),
            _ => None,
        }
    }

    fn spki(&self) -> Vec<u8> {
        [&SPKI_PREFIX[..], &self.0].concat()
    }

    /// The SHA-256 of its SPKI DER, in hex: what `openssl pkey -pubin -outform der | sha256sum` says.
    pub fn fingerprint(&self) -> String {
        Sha256::digest(self.spki()).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The first 16 hex digits of its fingerprint, as the window shows a key.
    pub fn short(&self) -> String {
        self.fingerprint()[..16].to_string()
    }

    pub fn pem(&self) -> String {
        pem("PUBLIC KEY", &self.spki())
    }

    /// The base64 line a policy can hold, PEM's body on one line.
    pub fn base64(&self) -> String {
        b64().encode(self.spki())
    }
}

fn pem(label: &str, der: &[u8]) -> String {
    let body = b64().encode(der);
    let lines: Vec<&str> = body.as_bytes().chunks(64).filter_map(|c| std::str::from_utf8(c).ok()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

/// The DER of a PEM block labelled `label`.
fn unpem(text: &str, label: &str) -> Option<Vec<u8>> {
    let (begin, end) = (format!("-----BEGIN {label}-----"), format!("-----END {label}-----"));
    let start = text.find(&begin)? + begin.len();
    let stop = text[start..].find(&end)? + start;
    let body: String = text[start..stop].chars().filter(|c| !c.is_whitespace()).collect();
    b64().decode(body).ok()
}

/// Whether text names a file rather than holding a key: a full path on Windows, macOS or Linux.
fn is_path(text: &str) -> bool {
    text.starts_with('/') || text.starts_with("\\\\") || Path::new(text).is_absolute() || text.as_bytes().get(1) == Some(&b':')
}

/// Checks text a policy gives for the key without reading a file it names: PEM and base64 must be
/// a key, a path must be a `.pem` or `.pub` file.
pub fn check_text(text: &str) -> Result<(), String> {
    let t = text.trim();
    if is_path(t) {
        let lower = t.to_ascii_lowercase();
        return if lower.ends_with(".pem") || lower.ends_with(".pub") { Ok(()) } else { Err(format!("Expected {PUBLIC_FORMS}.")) };
    }
    parse_public(t).map(drop)
}

/// The key as View Policy shows it: a path as it is, a key by its fingerprint.
pub fn shown(text: &str) -> String {
    match parse_public(text) {
        Ok(key) => format!("Ed25519 public key, SHA-256 {}…", key.short()),
        Err(_) => text.trim().to_string(),
    }
}

fn parse_public(text: &str) -> Result<PublicKey, String> {
    let t = text.trim();
    let der = if t.contains("-----BEGIN") { unpem(t, "PUBLIC KEY") } else { b64().decode(t).ok() };
    der.and_then(|der| PublicKey::from_der(&der)).ok_or_else(|| format!("Expected {PUBLIC_FORMS}."))
}

/// Reads a key file: small, and there.
pub fn read_key_file(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Quayside couldn't open {}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(MAX_KEY_FILE + 1).read_to_string(&mut text).map_err(|_| format!("{} isn't a key file.", path.display()))?;
    if text.len() as u64 > MAX_KEY_FILE {
        return Err(format!("{} is too big to be a key file.", path.display()));
    }
    Ok(text)
}

/// A public key as a policy or a person gives it: PEM text, the base64 line from one, or the full
/// path of a `.pem` or `.pub` file holding either.
pub fn public_key(text: &str) -> Result<PublicKey, String> {
    let t = text.trim();
    if is_path(t) {
        check_text(t)?;
        return parse_public(&read_key_file(Path::new(t))?);
    }
    parse_public(t)
}

/// The key the organization's policy says bundles must be signed with, and where it's set.
pub fn required(policy: &crate::policy::Policy) -> Result<Option<(PublicKey, String)>, String> {
    let Some((text, source)) = policy.text(KEY) else { return Ok(None) };
    public_key(text).map(|key| Some((key, source.to_string()))).map_err(|why| {
        format!("Your organization names the key bundles must be signed with ({KEY}), and Quayside can't read it: {why} Ask whoever manages your computer.")
    })
}

/// A private key from its PEM, a PKCS#8 key such as `openssl genpkey -algorithm ed25519` writes.
pub fn private_key(text: &str) -> Result<Ed25519KeyPair, String> {
    if text.contains("ENCRYPTED PRIVATE KEY") {
        return Err("The private key is encrypted. Quayside signs with an unencrypted PKCS#8 key, such as openssl genpkey writes.".into());
    }
    let der = unpem(text, "PRIVATE KEY").ok_or("That isn't a private key in PEM, which starts -----BEGIN PRIVATE KEY-----.")?;
    Ed25519KeyPair::from_pkcs8(&der).map_err(|_| "That isn't an Ed25519 private key.".to_string())
}

pub fn public_of(pair: &Ed25519KeyPair) -> Result<PublicKey, String> {
    PublicKey::from_der(pair.public_key().as_ref()).ok_or_else(|| "Quayside couldn't read the key's public half.".to_string())
}

/// Signs a manifest's bytes with a private key.
pub fn sign(pair: &Ed25519KeyPair, manifest: &[u8]) -> Result<(Signature, PublicKey), String> {
    let signature = pair.try_sign(manifest).map_err(|_| "Quayside couldn't sign the bundle.".to_string())?;
    let public = public_of(pair)?;
    Ok((Signature { algorithm: "ed25519".into(), public_key: public.base64(), signature: b64().encode(signature.as_ref()) }, public))
}

/// A new key pair: the private key's PEM, and its public key.
pub fn generate() -> Result<(String, PublicKey), String> {
    let pair = Ed25519KeyPair::generate().map_err(|_| "Quayside couldn't make a key.".to_string())?;
    let der = pair.to_pkcs8().map_err(|_| "Quayside couldn't write the key.".to_string())?;
    Ok((pem("PRIVATE KEY", der.as_ref()), public_of(&pair)?))
}

/// Writes a new key pair into `folder`: `quayside-bundle.key`, which only this user can read, and
/// `quayside-bundle.pub`. Neither may exist already.
pub fn write_pair(folder: &Path) -> Result<(PathBuf, PathBuf, PublicKey), String> {
    if !folder.is_dir() {
        return Err(format!("{} isn't a folder.", folder.display()));
    }
    let (private, public) = (folder.join("quayside-bundle.key"), folder.join("quayside-bundle.pub"));
    for path in [&private, &public] {
        if path.exists() {
            return Err(format!("{} already exists, and Quayside won't replace a key.", path.display()));
        }
    }
    let (pem, key) = generate()?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(&private).and_then(|mut f| f.write_all(pem.as_bytes())).map_err(|e| format!("Quayside couldn't write {}: {e}", private.display()))?;
    std::fs::write(&public, key.pem()).map_err(|e| format!("Quayside couldn't write {}: {e}", public.display()))?;
    Ok((private, public, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_checks_out_only_with_its_key_over_the_same_bytes() {
        let (private, key) = generate().unwrap();
        let pair = private_key(&private).unwrap();
        let manifest = br#"{"format":1,"items":[]}"#;
        let (signature, signer) = sign(&pair, manifest).unwrap();
        assert_eq!(signer, key);
        assert_eq!(signature.key(), Some(key), "it names its key");
        assert!(signature.verify(&key, manifest));
        assert!(!signature.verify(&key, br#"{"format":1,"items":[1]}"#), "a changed manifest");
        let (_, other) = generate().unwrap();
        assert!(!signature.verify(&other, manifest), "another key");
        assert!(!Signature { algorithm: "rsa".into(), ..signature.clone() }.verify(&key, manifest));
        assert!(!Signature { signature: "not base64!".into(), ..signature }.verify(&key, manifest));
    }

    #[test]
    fn keys_read_in_the_forms_openssl_writes_and_a_policy_holds() {
        // `openssl genpkey -algorithm ed25519` and `openssl pkey -pubout`: a PKCS#8 v1 private key.
        let private = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIIuKOGbSMMR0zMwr3c5/ZApQrzhPvWDQwmk8eR6ngd5o\n-----END PRIVATE KEY-----\n";
        let pair = private_key(private).unwrap();
        let key = public_of(&pair).unwrap();
        assert_eq!(public_key(&key.pem()).unwrap(), key, "PEM");
        assert_eq!(public_key(&key.base64()).unwrap(), key, "the base64 line");
        assert_eq!(key.fingerprint().len(), 64);
        let dir = std::env::temp_dir().join(format!("quayside-bundle-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("org.pub");
        std::fs::write(&file, key.pem()).unwrap();
        assert_eq!(public_key(&file.to_string_lossy()).unwrap(), key, "a file");
        assert!(check_text("/etc/quayside/bundle.pub").is_ok() && check_text(r"C:\Keys\bundle.pem").is_ok(), "a path is read when it's needed");
        assert!(check_text("/etc/quayside/bundle.txt").is_err());
        assert!(public_key("not a key").is_err());
        assert!(private_key("-----BEGIN ENCRYPTED PRIVATE KEY-----\nabc\n-----END ENCRYPTED PRIVATE KEY-----").unwrap_err().contains("encrypted"));
        let (made_private, made_public, made) = write_pair(&dir).unwrap();
        assert_eq!(public_key(&made_public.to_string_lossy()).unwrap(), made);
        assert_eq!(public_of(&private_key(&std::fs::read_to_string(&made_private).unwrap()).unwrap()).unwrap(), made);
        assert!(write_pair(&dir).unwrap_err().contains("already exists"), "a key is never replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
