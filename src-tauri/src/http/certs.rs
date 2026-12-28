//! Certificates added in Settings > Network. Each is a PEM file in the data folder's
//! `certificates` folder, named by its SHA-256 fingerprint; certificates are public, so they sit
//! beside the settings rather than in the credential store. Quayside trusts them alongside the
//! system's store, and writes `ca-bundle.pem` (the system's roots plus these) for the tools it
//! runs, through `SSL_CERT_FILE`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// The largest certificate file Quayside reads. A bundle of every public root is about 250 KB.
const MAX_FILE: u64 = 1 << 20;
/// How many certificates can be added in all.
pub const MAX_CERTS: usize = 100;

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

/// What Settings shows for a certificate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertInfo {
    /// SHA-256 of the certificate, lowercase hex.
    pub fingerprint: String,
    pub subject: String,
    pub issuer: String,
    pub not_before_ms: i64,
    pub not_after_ms: i64,
    /// Its own issuer: a root.
    pub self_signed: bool,
    /// From the organization's policy: always trusted, and it can't be removed here.
    pub managed: bool,
}

/// An added certificate: its DER bytes and what they say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cert {
    pub der: Vec<u8>,
    pub info: CertInfo,
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("certificates")
}

pub fn bundle_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ca-bundle.pem")
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn pem(der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let lines: Vec<&str> = body.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    format!("{BEGIN}\n{}\n{END}\n", lines.join("\n"))
}

/// The certificates in a PEM file (one or more) or a DER file (one). A file holding a private key
/// is refused, so a key never lands in the data folder by mistake.
pub fn parse_file(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("That file is bigger than 1 MB, which is too big for a certificate.".into());
    }
    if bytes.first() == Some(&0x30) {
        return Ok(vec![bytes.to_vec()]);
    }
    let text = String::from_utf8_lossy(bytes);
    if text.contains("PRIVATE KEY-----") {
        return Err("That file holds a private key. Add a file with only the certificate in it.".into());
    }
    let mut found = Vec::new();
    let mut rest: &str = &text;
    while let Some(start) = rest.find(BEGIN) {
        let after = &rest[start + BEGIN.len()..];
        let end = after.find(END).ok_or("A certificate in that file is cut short.")?;
        let body: String = after[..end].chars().filter(|c| !c.is_whitespace()).collect();
        found.push(STANDARD.decode(body).map_err(|_| "A certificate in that file isn't readable.")?);
        rest = &after[end + END.len()..];
    }
    if found.is_empty() {
        return Err("That file has no certificate in it. Quayside reads PEM files (with -----BEGIN CERTIFICATE-----) and DER files.".into());
    }
    if found.len() > MAX_CERTS {
        return Err(format!("That file holds {} certificates. Add at most {MAX_CERTS}.", found.len()));
    }
    Ok(found)
}

/// Reads a certificate's names and dates, and checks it can be trusted as a root.
pub fn read(der: &[u8]) -> Result<CertInfo, String> {
    let parsed = parse(der).ok_or("That isn't an X.509 certificate.")?;
    let mut store = rustls::RootCertStore::empty();
    store.add(rustls::pki_types::CertificateDer::from(der.to_vec())).map_err(|e| format!("That certificate can't be trusted as a root: {e}."))?;
    Ok(CertInfo {
        fingerprint: fingerprint(der),
        subject: parsed.subject,
        issuer: parsed.issuer,
        not_before_ms: parsed.not_before_ms,
        not_after_ms: parsed.not_after_ms,
        self_signed: parsed.self_signed,
        managed: false,
    })
}

/// The certificates an organization's policy adds (`network.certificates`): PEM text, or full
/// paths to PEM or DER files. A path can be on a slow share, so this runs off the startup path. A
/// certificate that can't be read is skipped and logged; the rest still apply.
pub fn from_policy(items: &[String]) -> Vec<Cert> {
    let mut out: Vec<Cert> = Vec::new();
    for item in items {
        let pem = item.contains(BEGIN);
        let bytes = if pem {
            Ok(item.as_bytes().to_vec())
        } else {
            fs::metadata(item)
                .map_err(|e| e.to_string())
                .and_then(|m| if m.len() > MAX_FILE { Err("it's bigger than 1 MB".to_string()) } else { fs::read(item).map_err(|e| e.to_string()) })
        };
        let read_all = |bytes: Vec<u8>| -> Result<Vec<Cert>, String> {
            parse_file(&bytes)?.into_iter().map(|der| read(&der).map(|info| Cert { der, info: CertInfo { managed: true, ..info } })).collect()
        };
        match bytes.and_then(read_all) {
            Ok(certs) => {
                for cert in certs {
                    if !out.iter().any(|c| c.info.fingerprint == cert.info.fingerprint) {
                        out.push(cert);
                    }
                }
            }
            Err(e) => {
                let what = if pem { "A PEM certificate in the policy".to_string() } else { item.clone() };
                crate::telemetry::warn("read certificate", &what, &format!("Skipped {what} from managed settings: {e}"));
            }
        }
    }
    out.truncate(MAX_CERTS);
    out
}

/// Everything Quayside trusts besides the system's store: the organization's certificates first,
/// then the ones added here that the organization doesn't also add.
pub fn trusted(data_dir: &Path, policy: &[Cert]) -> Vec<Cert> {
    let mut all = policy.to_vec();
    for cert in load(data_dir) {
        if !all.iter().any(|c| c.info.fingerprint == cert.info.fingerprint) {
            all.push(cert);
        }
    }
    all
}

/// The added certificates, oldest file first. Files that no longer read are skipped and logged.
pub fn load(data_dir: &Path) -> Vec<Cert> {
    let Ok(entries) = fs::read_dir(dir(data_dir)) else { return Vec::new() };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pem")))
        .filter_map(|p| fs::metadata(&p).ok().filter(|m| m.is_file() && m.len() <= MAX_FILE).map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), p)))
        .collect();
    files.sort();
    let mut certs: Vec<Cert> = Vec::new();
    for (_, path) in files {
        match fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| parse_file(&bytes)).and_then(|ders| {
            let der = ders.into_iter().next().ok_or_else(|| "empty".to_string())?;
            read(&der).map(|info| Cert { der, info })
        }) {
            Ok(cert) if !certs.iter().any(|c| c.info.fingerprint == cert.info.fingerprint) => certs.push(cert),
            Ok(_) => {}
            Err(e) => crate::telemetry::warn("read certificate", path.display(), &format!("Skipped {}: {e}", path.display())),
        }
    }
    certs.truncate(MAX_CERTS);
    certs
}

/// Adds certificates from a file's bytes. Returns the ones that weren't already there.
pub fn add(data_dir: &Path, ders: Vec<Vec<u8>>) -> Result<Vec<CertInfo>, String> {
    let existing = load(data_dir);
    let mut added = Vec::new();
    for der in ders {
        let info = read(&der)?;
        if existing.iter().any(|c| c.info.fingerprint == info.fingerprint) || added.iter().any(|a: &CertInfo| a.fingerprint == info.fingerprint) {
            continue;
        }
        if existing.len() + added.len() >= MAX_CERTS {
            return Err(format!("Quayside keeps at most {MAX_CERTS} added certificates. Remove one first."));
        }
        let path = dir(data_dir).join(format!("{}.pem", info.fingerprint));
        crate::persist::write_atomic(&path, pem(&der).as_bytes()).map_err(|e| format!("Couldn't save the certificate: {e}"))?;
        added.push(info);
    }
    Ok(added)
}

/// Removes an added certificate by its fingerprint.
pub fn remove(data_dir: &Path, fingerprint: &str) -> Result<(), String> {
    if fingerprint.len() != 64 || !fingerprint.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("That isn't a certificate fingerprint.".into());
    }
    let fingerprint = fingerprint.to_ascii_lowercase();
    for cert in load(data_dir).iter().filter(|c| c.info.fingerprint == fingerprint) {
        let named = dir(data_dir).join(format!("{fingerprint}.pem"));
        if named.exists() {
            fs::remove_file(&named).map_err(|e| format!("Couldn't remove the certificate: {e}"))?;
        }
        // A file added under another name (by hand, say) goes too.
        for entry in fs::read_dir(dir(data_dir)).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("pem"))
                && fs::read(&path).ok().and_then(|b| parse_file(&b).ok()).is_some_and(|ders| ders.first() == Some(&cert.der))
            {
                fs::remove_file(&path).map_err(|e| format!("Couldn't remove the certificate: {e}"))?;
            }
        }
    }
    Ok(())
}

/// Writes the bundle the tools Quayside runs read through `SSL_CERT_FILE`: the bundle
/// `SSL_CERT_FILE` already named, or else the system's roots, then the added certificates. With
/// nothing added there's no bundle, and the tools keep their own defaults.
pub fn write_bundle(data_dir: &Path, added: &[Cert]) -> Option<PathBuf> {
    let path = bundle_path(data_dir);
    if added.is_empty() {
        let _ = fs::remove_file(&path);
        return None;
    }
    let text = bundle_text(&path, added.iter().map(|c| c.der.as_slice()));
    crate::persist::write_atomic(&path, text.as_bytes()).ok()?;
    Some(path)
}

/// A bundle's text: the bundle `SSL_CERT_FILE` names (unless that's `except`, the file being
/// written), or else the system's roots, then `added`, as PEM.
pub fn bundle_text<'a>(except: &Path, added: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut text = String::new();
    let inherited = std::env::var_os("SSL_CERT_FILE").map(PathBuf::from).filter(|p| p != except).and_then(|p| fs::read_to_string(p).ok());
    match inherited {
        Some(existing) => {
            text.push_str(existing.trim_end());
            text.push('\n');
        }
        None => {
            for cert in rustls_native_certs::load_native_certs().certs {
                text.push_str(&pem(cert.as_ref()));
            }
        }
    }
    for der in added {
        text.push_str(&pem(der));
    }
    text
}

// ───────────── Reading DER ─────────────

struct Parsed {
    subject: String,
    issuer: String,
    not_before_ms: i64,
    not_after_ms: i64,
    self_signed: bool,
}

/// One DER element: its tag, its contents, what follows it, and the whole element.
pub(crate) type Element<'a> = (u8, &'a [u8], &'a [u8], &'a [u8]);

pub(crate) fn tlv(data: &[u8]) -> Option<Element<'_>> {
    let tag = *data.first()?;
    let first = *data.get(1)?;
    let (len, header) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | *data.get(2 + i)? as usize;
        }
        (len, 2 + n)
    };
    let end = header.checked_add(len)?;
    let value = data.get(header..end)?;
    Some((tag, value, &data[end..], &data[..end]))
}

fn parse(der: &[u8]) -> Option<Parsed> {
    let (0x30, cert, _, _) = tlv(der)? else { return None };
    let (0x30, tbs, _, _) = tlv(cert)? else { return None };
    let mut rest = tbs;
    // [0] version, absent from version 1 certificates.
    if let Some((0xa0, _, after, _)) = tlv(rest) {
        rest = after;
    }
    let (0x02, _, after, _) = tlv(rest)? else { return None };
    let (0x30, _, after, _) = tlv(after)? else { return None };
    let (0x30, issuer, after, issuer_raw) = tlv(after)? else { return None };
    let (0x30, validity, after, _) = tlv(after)? else { return None };
    let (0x30, subject, _, subject_raw) = tlv(after)? else { return None };
    let (nb_tag, not_before, after_nb, _) = tlv(validity)?;
    let (na_tag, not_after, _, _) = tlv(after_nb)?;
    Some(Parsed {
        subject: name(subject),
        issuer: name(issuer),
        not_before_ms: time(nb_tag, not_before)?,
        not_after_ms: time(na_tag, not_after)?,
        self_signed: issuer_raw == subject_raw,
    })
}

const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANIZATION: &[u8] = &[0x55, 0x04, 0x0a];
const UNIT: &[u8] = &[0x55, 0x04, 0x0b];

/// A name to show for a distinguished name: its common name, else its organization, else its unit.
fn name(rdns: &[u8]) -> String {
    let mut found: Vec<(&[u8], String)> = Vec::new();
    let mut rest = rdns;
    while let Some((0x31, set, after, _)) = tlv(rest) {
        let mut attrs = set;
        while let Some((0x30, attr, next, _)) = tlv(attrs) {
            if let Some((0x06, oid, value_rest, _)) = tlv(attr)
                && let Some((tag, value, _, _)) = tlv(value_rest)
            {
                found.push((oid, text(tag, value)));
            }
            attrs = next;
        }
        rest = after;
    }
    [COMMON_NAME, ORGANIZATION, UNIT]
        .iter()
        .find_map(|oid| found.iter().find(|(o, v)| o == oid && !v.trim().is_empty()).map(|(_, v)| v.trim().to_string()))
        .or_else(|| found.first().map(|(_, v)| v.clone()))
        .unwrap_or_else(|| "(no name)".into())
}

fn text(tag: u8, value: &[u8]) -> String {
    match tag {
        // BMPString: UTF-16 big-endian.
        0x1e => String::from_utf16_lossy(&value.as_chunks::<2>().0.iter().map(|p| u16::from_be_bytes(*p)).collect::<Vec<_>>()),
        // UniversalString: UTF-32 big-endian.
        0x1c => value.as_chunks::<4>().0.iter().filter_map(|p| char::from_u32(u32::from_be_bytes(*p))).collect(),
        // TeletexString, read as Latin-1, which is what it holds in practice.
        0x14 => value.iter().map(|&b| b as char).collect(),
        _ => String::from_utf8_lossy(value).into_owned(),
    }
}

/// UTCTime (`YYMMDDHHMMSSZ`) or GeneralizedTime (`YYYYMMDDHHMMSS[.fff]Z`), as milliseconds since 1970.
pub(crate) fn time(tag: u8, value: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(value).ok()?;
    let s = s.strip_suffix('Z')?;
    let (year, rest) = match tag {
        0x17 => {
            let yy: i32 = s.get(..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, s.get(2..)?)
        }
        0x18 => (s.get(..4)?.parse().ok()?, s.get(4..)?),
        _ => return None,
    };
    let rest = rest.split('.').next()?;
    let field = |at: usize| -> Option<u8> { rest.get(at..at + 2)?.parse().ok() };
    let month = time::Month::try_from(field(0)?).ok()?;
    let date = time::Date::from_calendar_date(year, month, field(2)?).ok()?;
    let clock = time::Time::from_hms(field(4)?, field(6)?, field(8).unwrap_or(0)).ok()?;
    Some(time::PrimitiveDateTime::new(date, clock).assume_utc().unix_timestamp() * 1000)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A root and a server certificate it signed, for tests here and in `inspect`.
    pub(crate) fn root_and_leaf(root_name: &str, host: &str) -> (rcgen::Certificate, rcgen::KeyPair, rcgen::Certificate, rcgen::KeyPair) {
        let root_key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(rcgen::DnType::CommonName, root_name);
        params.distinguished_name.push(rcgen::DnType::OrganizationName, "Contoso");
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let root = params.self_signed(&root_key).unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let leaf_params = rcgen::CertificateParams::new(vec![host.to_string()]).unwrap();
        let issuer = rcgen::Issuer::from_params(&params, &root_key);
        let leaf = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
        (root, root_key, leaf, leaf_key)
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-certs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn reads_names_dates_and_fingerprints() {
        let (root, _, leaf, _) = root_and_leaf("Contoso Inspection Root", "registry.test");
        let info = read(root.der()).unwrap();
        assert_eq!((info.subject.as_str(), info.issuer.as_str(), info.self_signed), ("Contoso Inspection Root", "Contoso Inspection Root", true));
        assert_eq!(info.fingerprint, fingerprint(root.der()));
        assert_eq!(info.fingerprint.len(), 64);
        assert!(info.not_before_ms < info.not_after_ms);
        let leaf = read(leaf.der()).unwrap();
        assert_eq!(leaf.issuer, "Contoso Inspection Root");
        assert!(!leaf.self_signed);
    }

    #[test]
    fn pem_and_der_files_read_and_keys_and_junk_are_refused() {
        let (root, root_key, leaf, _) = root_and_leaf("Contoso Root", "registry.test");
        let both = format!("Bag Attributes\n{}{}", root.pem(), leaf.pem());
        let found = parse_file(both.as_bytes()).unwrap();
        assert_eq!(found, vec![root.der().to_vec(), leaf.der().to_vec()]);
        assert_eq!(parse_file(root.der()).unwrap(), vec![root.der().to_vec()]);
        assert_eq!(parse_file(pem(root.der()).as_bytes()).unwrap(), vec![root.der().to_vec()]);
        assert!(parse_file(format!("{}{}", root.pem(), root_key.serialize_pem()).as_bytes()).unwrap_err().contains("private key"));
        assert!(parse_file(b"hello").unwrap_err().contains("no certificate"));
        assert!(parse_file(format!("{BEGIN}\nnot base64!\n{END}\n").as_bytes()).is_err());
        assert!(read(&[0x30, 0x03, 0x02, 0x01, 0x00]).is_err());
    }

    #[test]
    fn times_in_both_encodings() {
        assert_eq!(time(0x17, b"491231235959Z"), Some(2_524_607_999_000));
        assert_eq!(time(0x17, b"500101000000Z"), Some(-631_152_000_000));
        assert_eq!(time(0x18, b"20500101000000Z"), Some(2_524_608_000_000));
        assert_eq!(time(0x18, b"20500101000000.123Z"), Some(2_524_608_000_000));
        assert_eq!(time(0x18, b"20501301000000Z"), None);
        assert_eq!(time(0x05, b"x"), None);
    }

    #[test]
    fn added_certificates_round_trip_through_the_data_folder() {
        let data = temp("store");
        let (root, _, _, _) = root_and_leaf("Contoso Root", "registry.test");
        let (other, _, _, _) = root_and_leaf("Fabrikam Root", "registry.test");
        let added = add(&data, vec![root.der().to_vec(), other.der().to_vec(), root.der().to_vec()]).unwrap();
        assert_eq!(added.len(), 2);
        assert!(add(&data, vec![root.der().to_vec()]).unwrap().is_empty());
        let loaded = load(&data);
        assert_eq!(loaded.iter().map(|c| c.info.subject.as_str()).collect::<Vec<_>>(), vec!["Contoso Root", "Fabrikam Root"]);

        let bundle = write_bundle(&data, &loaded).unwrap();
        let text = fs::read_to_string(&bundle).unwrap();
        assert!(text.ends_with(&pem(other.der())));
        assert!(text.matches(BEGIN).count() > 2, "the bundle keeps the system's roots too");

        remove(&data, &added[0].fingerprint.to_ascii_uppercase()).unwrap();
        assert_eq!(load(&data).len(), 1);
        assert!(remove(&data, "../../etc/passwd").is_err());
        assert_eq!(write_bundle(&data, &[]), None);
        assert!(!bundle.exists());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn the_shipped_certificates_still_read() {
        let file = "certificates/88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86.pem";
        let data = crate::persist::fixtures::state_dir(&[(&format!("v0.12.0/{file}"), file)]);
        let loaded = load(&data);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].info.subject, "Contoso TLS Inspection Root");
        assert_eq!(loaded[0].info.fingerprint, "88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86");
        assert!(loaded[0].info.self_signed);
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_policys_certificates_read_from_pem_or_a_file_and_come_first() {
        let file = "certificates/88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86.pem";
        let path = crate::persist::fixtures::path(&format!("v0.12.0/{file}"));
        let pem = fs::read_to_string(&path).unwrap();
        let missing = std::env::temp_dir().join("quayside-no-such-certificate.cer");
        let items = [pem, path.display().to_string(), missing.display().to_string()];
        let policy = from_policy(&items);
        assert_eq!(policy.len(), 1, "the same certificate twice is one, and a missing file is skipped");
        assert!(policy[0].info.managed);
        assert_eq!(policy[0].info.subject, "Contoso TLS Inspection Root");

        // Added here as well: listed once, as the organization's.
        let data = crate::persist::fixtures::state_dir(&[(&format!("v0.12.0/{file}"), file)]);
        let all = trusted(&data, &policy);
        assert_eq!(all.len(), 1);
        assert!(all[0].info.managed);
        assert!(!trusted(&data, &[])[0].info.managed, "without the policy it's the one added here");
        let _ = fs::remove_dir_all(&data);
    }
}
