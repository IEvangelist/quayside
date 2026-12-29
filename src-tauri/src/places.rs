//! Where Quayside keeps its bulky data: build history, scanners, the AI runtime, downloads, the
//! image layer cache, SBOMs and microVM sandboxes. By default they sit in Quayside's data folder
//! (`home`), the layer cache in the app's cache folder; choosing a data folder puts them all under it
//! instead. The choice lives in `storage.json` beside the settings.
//!
//! A chosen data folder is often on a second drive, whose root lets every account on the computer
//! change what's under it. So each folder Quayside makes there is private (`make_private`): on
//! Windows a protected DACL giving the user, SYSTEM and Administrators full control and nobody else
//! anything, which everything made inside it inherits; elsewhere mode 0700. Folders made by an
//! earlier version get the same the next time Quayside starts. The data folder itself is yours, and
//! Quayside leaves its permissions alone.

use std::{
    io,
    path::{Path, PathBuf},
    sync::RwLock,
};

use serde::{Deserialize, Serialize};

use crate::locks::RwLockExt;

/// The folders that move with the data folder, by name.
pub const FOLDERS: [&str; 7] = ["builds", "tools", "ai", "downloads", "layers", "sboms", "microvm"];
/// Every folder Quayside keeps under a chosen data folder: the ones that move with it, Linux
/// machines' disks and snapshots, and Helm's charts.
pub const PRIVATE: [&str; 10] = ["builds", "tools", "ai", "downloads", "layers", "sboms", "microvm", "machines", "snapshots", "helm-charts"];
const FILE: &str = "storage.json";

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Stored {
    data_folder: Option<PathBuf>,
}

struct Places {
    config_dir: PathBuf,
    cache_dir: PathBuf,
    folder: Option<PathBuf>,
}

static PLACES: RwLock<Option<Places>> = RwLock::new(None);

fn load(config_dir: &Path) -> Option<PathBuf> {
    crate::persist::load_json::<Stored>(&config_dir.join(FILE)).and_then(|s| s.data_folder)
}

fn save(config_dir: &Path, folder: Option<&Path>) -> std::io::Result<()> {
    crate::persist::write_json(&config_dir.join(FILE), &Stored { data_folder: folder.map(Path::to_path_buf) })
}

/// Where `name` lives with `folder` chosen, or under `default_parent` without one.
fn resolve(folder: Option<&Path>, default_parent: &Path, name: &str) -> PathBuf {
    folder.map(|f| f.join(name)).unwrap_or_else(|| default_parent.join(name))
}

/// Reads the chosen data folder, if any, and makes its folders private. Until this runs (in tests,
/// say) every folder is at its default.
pub fn init(config_dir: PathBuf, cache_dir: PathBuf) {
    let folder = load(&config_dir);
    let defaults = [(config_dir.clone(), true), (cache_dir.clone(), false)];
    *PLACES.write_safe() = Some(Places { config_dir, cache_dir, folder: folder.clone() });
    secure(folder.as_deref(), &defaults);
}

/// Makes each of `PRIVATE` under `folder` private, making the ones that aren't there yet at once,
/// before anything can put files in them. Folders made earlier are closed up off the startup path:
/// Windows passes the change to every file inside. On Linux and macOS the folders at their default
/// places are closed up too, since a home folder can be open to other accounts there. A folder of
/// programs closed up now was open until now, so `programs` checks what's in it before it counts
/// as protected.
fn secure(folder: Option<&Path>, defaults: &[(PathBuf, bool)]) {
    let mut existing: Vec<PathBuf> = Vec::new();
    if let Some(folder) = folder {
        for name in PRIVATE {
            let dir = folder.join(name);
            if dir.exists() {
                existing.push(dir);
            } else if let Err(e) = make_private(&dir) {
                crate::telemetry::warn("Storage · private folder", dir.display().to_string(), &format!("Quayside couldn't make it private: {e}"));
            }
        }
    }
    if cfg!(unix) && folder.is_none() {
        for (parent, config) in defaults {
            existing.extend(PRIVATE.iter().filter(|name| (**name == "layers") != *config).map(|name| parent.join(name)).filter(|d| d.is_dir()));
        }
    }
    if existing.is_empty() {
        return;
    }
    for dir in &existing {
        crate::programs::hold(dir);
    }
    std::thread::spawn(move || {
        for dir in existing {
            let started = std::time::Instant::now();
            let changed = match make_private(&dir) {
                Ok(true) => {
                    crate::telemetry::event(
                        crate::telemetry::Level::Info,
                        "storage.private",
                        format_args!("Made {} private in {} ms", dir.display(), started.elapsed().as_millis()),
                        &[],
                    );
                    true
                }
                Ok(false) => false,
                Err(e) => {
                    crate::telemetry::warn("Storage · private folder", dir.display().to_string(), &format!("Quayside couldn't make it private: {e}"));
                    false
                }
            };
            crate::programs::release(&dir, changed);
        }
    });
}

/// Makes `dir` (and any parents it lacks) and closes it to everyone but this user, as the module
/// says. A folder that's there already is closed up the same way. True when it changed anything.
pub fn make_private(dir: &Path) -> io::Result<bool> {
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)?;
        acl::protect(dir)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        if !dir.exists() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            return Ok(true);
        }
        let mode = std::fs::metadata(dir)?.permissions().mode();
        if mode & 0o077 == 0 {
            return Ok(false);
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode & 0o7700))?;
        Ok(true)
    }
    #[cfg(not(any(windows, unix)))]
    {
        std::fs::create_dir_all(dir).map(|()| true)
    }
}

/// Whether only this user, SYSTEM and administrators can change what's in `dir`: on Windows, the
/// folder is theirs and its DACL, inherited or its own, names nobody else; elsewhere, it's this
/// user's with mode 0700. A drive with no permissions (FAT, exFAT), a share, or a policy that
/// kept Quayside from setting its DACL leaves a folder that isn't.
pub fn is_protected(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        let Ok(user) = crate::mcp::pipe::current_user_sid() else { return false };
        let name = acl::sddl_name(&user).unwrap_or_else(|_| user.clone());
        let us = [user.as_str(), name.as_str()];
        acl::read_owned(dir).is_ok_and(|(owner, dacl)| (us.contains(&owner.as_str()) || ["SY", "BA"].contains(&owner.as_str())) && acl::only(&dacl, &us))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: getuid has no preconditions and can't fail.
        let uid = unsafe { libc::getuid() };
        std::fs::metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.permissions().mode() & 0o077 == 0)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = dir;
        false
    }
}

/// Opens `dir` to every account, as a folder on a drive with no permissions is.
#[cfg(test)]
pub fn open_up(dir: &Path) {
    #[cfg(windows)]
    acl::apply(dir, "D:P(A;OICI;FA;;;WD)").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Windows' half: the DACL, and reading it back.
#[cfg(windows)]
pub mod acl {
    use std::{io, os::windows::ffi::OsStrExt, path::Path};

    use windows_sys::Win32::{
        Foundation::{ERROR_SUCCESS, LocalFree},
        Security::{
            ACL,
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
                SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR,
        },
    };

    /// Full control, inherited by every folder and file inside, for the user, SYSTEM and
    /// Administrators, and nothing for anyone else. `P` stops the drive's entries from flowing in,
    /// as the pipe's DACL does (`mcp::pipe::pipe_sddl`).
    pub fn sddl(user: &str) -> String {
        format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// The DACL on `path`, as SDDL.
    pub fn read(path: &Path) -> io::Result<String> {
        read_parts(path, DACL_SECURITY_INFORMATION)
    }

    /// `path`'s owner, as SDDL names it (`BA`, `SY` or a SID), and its DACL.
    pub fn read_owned(path: &Path) -> io::Result<(String, String)> {
        let text = read_parts(path, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION)?;
        let rest = text.strip_prefix("O:").ok_or_else(|| io::Error::other(format!("No owner in {text}")))?;
        let at = rest.find("D:").ok_or_else(|| io::Error::other(format!("No DACL in {text}")))?;
        Ok((rest[..at].to_string(), rest[at..].to_string()))
    }

    fn read_parts(path: &Path, parts: OBJECT_SECURITY_INFORMATION) -> io::Result<String> {
        let name = wide(path);
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; on success `sd` is a LocalAlloc'd descriptor, freed below.
        let status = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                parts,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let result = text_of(sd, parts);
        // SAFETY: allocated by GetNamedSecurityInfoW, freed once.
        unsafe { LocalFree(sd) };
        result
    }

    /// `parts` of the descriptor `sd` as SDDL.
    fn text_of(sd: PSECURITY_DESCRIPTOR, parts: OBJECT_SECURITY_INFORMATION) -> io::Result<String> {
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sd` is a valid descriptor; `text` is LocalAlloc'd on success and freed below.
        let ok = unsafe { ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, parts, &mut text, std::ptr::null_mut()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `text` is a NUL-terminated string the call above returned.
        let len = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
        // SAFETY: `len` UTF-16 units precede the NUL.
        let out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
        // SAFETY: allocated by the call above, freed once.
        unsafe { LocalFree(text.cast()) };
        Ok(out)
    }

    /// How SDDL writes `sid` when Windows reads one back: an alias where SDDL has one, such as `LA`
    /// for the computer's built-in Administrator account, and the SID itself otherwise.
    pub fn sddl_name(sid: &str) -> io::Result<String> {
        let text: Vec<u16> = format!("O:{sid}").encode_utf16().chain(Some(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor, freed below.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = text_of(sd, OWNER_SECURITY_INFORMATION);
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW, freed once.
        unsafe { LocalFree(sd) };
        let owner = result?;
        Ok(owner.strip_prefix("O:").unwrap_or(&owner).to_string())
    }

    /// Whether `sddl` is exactly the private DACL for `user`, however Windows marks it inherited
    /// and whichever name SDDL gives the user.
    pub fn is_private(sddl_read: &str, user: &str) -> bool {
        let aces = |s: &str| s.find('(').map(|at| s[at..].to_string());
        let name = sddl_name(user).unwrap_or_else(|_| user.to_string());
        sddl_read.starts_with("D:P") && [user, name.as_str()].iter().any(|us| aces(sddl_read) == aces(&sddl(us)))
    }

    /// Whether a DACL lets in nobody but `us` (the user, by SID or by the name SDDL gives it),
    /// SYSTEM and administrators, whether its entries are its own or inherited. Entries that deny
    /// don't count; a DACL with no entries at all lets nobody in, and one that's missing
    /// (`NO_ACCESS_CONTROL`) lets everyone in.
    pub fn only(dacl: &str, us: &[&str]) -> bool {
        if dacl.contains("NO_ACCESS_CONTROL") {
            return false;
        }
        dacl.split('(').skip(1).all(|ace| {
            let fields: Vec<&str> = ace.trim_end_matches(')').split(';').collect();
            let denies = fields.first().is_some_and(|kind| kind.starts_with('D') || kind.starts_with("OD") || kind.starts_with("XD"));
            denies || fields.get(5).is_some_and(|sid| us.contains(sid) || ["SY", "BA"].contains(sid))
        })
    }

    /// Sets the private DACL on `dir`, unless it has it already. True when it changed it.
    pub fn protect(dir: &Path) -> io::Result<bool> {
        let user = crate::mcp::pipe::current_user_sid()?;
        if !crate::mcp::pipe::valid_sid(&user) {
            return Err(io::Error::other(format!("Unexpected user SID {user}")));
        }
        if read(dir).is_ok_and(|now| is_private(&now, &user)) {
            return Ok(false);
        }
        apply(dir, &sddl(&user))?;
        Ok(true)
    }

    /// Sets `dacl`, as SDDL, on `dir`, protected from what its parent would pass down.
    pub(super) fn apply(dir: &Path, dacl: &str) -> io::Result<()> {
        let text: Vec<u16> = dacl.encode_utf16().chain(Some(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor, freed below.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut present, mut defaulted) = (0, 0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `sd` is valid; `dacl` points into it and is used only while it's alive.
        let got = unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) };
        let status = if got == 0 || present == 0 {
            Err(io::Error::last_os_error())
        } else {
            let name = wide(dir);
            // SAFETY: `name` is NUL-terminated and `dacl` is valid for the call; Windows copies it.
            let status = unsafe {
                SetNamedSecurityInfoW(
                    name.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    dacl,
                    std::ptr::null(),
                )
            };
            if status == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(status as i32)) }
        };
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sd) };
        status
    }
}

/// The chosen data folder, or `None` for Quayside's own app folders.
pub fn folder() -> Option<PathBuf> {
    PLACES.read_safe().as_ref().and_then(|p| p.folder.clone())
}

/// Quayside's private config folder, where its records live, once `init` has run.
pub fn config_dir() -> Option<PathBuf> {
    PLACES.read_safe().as_ref().map(|p| p.config_dir.clone())
}

/// Where `name` lives: under the chosen data folder, or under `default_parent`.
pub fn under(default_parent: &Path, name: &str) -> PathBuf {
    resolve(folder().as_deref(), default_parent, name)
}

/// Where each of `FOLDERS` would be with `folder` chosen (`None` for the defaults).
pub fn current(folder: Option<&Path>) -> Vec<(&'static str, PathBuf)> {
    let places = PLACES.read_safe();
    let Some(p) = places.as_ref() else { return Vec::new() };
    FOLDERS
        .iter()
        .map(|name| {
            let default_parent = if *name == "layers" { &p.cache_dir } else { &p.config_dir };
            (*name, resolve(folder, default_parent, name))
        })
        .collect()
}

/// Saves and applies a new data folder (`None` goes back to the defaults), making its folders private.
pub fn set(folder: Option<PathBuf>) -> std::io::Result<()> {
    let mut places = PLACES.write_safe();
    let Some(p) = places.as_mut() else { return Ok(()) };
    save(&p.config_dir, folder.as_deref())?;
    p.folder = folder.clone();
    let defaults = [(p.config_dir.clone(), true), (p.cache_dir.clone(), false)];
    drop(places);
    secure(folder.as_deref(), &defaults);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_the_chosen_data_folder() {
        let dir = std::env::temp_dir().join(format!("quayside-places-{}", std::process::id()));
        let config = dir.join("config");
        std::fs::create_dir_all(&config).unwrap();
        assert_eq!(load(&config), None);
        let chosen = dir.join("D-drive");
        save(&config, Some(&chosen)).unwrap();
        assert_eq!(load(&config).as_deref(), Some(chosen.as_path()), "the choice survives a restart");
        assert_eq!(resolve(Some(&chosen), &config, "tools"), chosen.join("tools"));
        assert_eq!(resolve(None, &config, "tools"), config.join("tools"));
        save(&config, None).unwrap();
        assert_eq!(load(&config), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_folder_under_a_chosen_data_folder_is_made_private() {
        let dir = std::env::temp_dir().join(format!("quayside-places-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chosen = dir.join("Containers");
        std::fs::create_dir_all(&chosen).unwrap();
        secure(Some(&chosen), &[]);
        for name in PRIVATE {
            assert!(chosen.join(name).is_dir(), "{name} is made before anything writes into it");
        }
        let tools = chosen.join("tools");
        #[cfg(windows)]
        {
            let user = crate::mcp::pipe::current_user_sid().unwrap();
            let read = acl::read(&tools).unwrap();
            assert!(acl::is_private(&read, &user), "{read}");
            let sids: Vec<&str> = read.split('(').skip(1).map(|ace| ace.trim_end_matches(')').rsplit(';').next().unwrap()).collect();
            let name = acl::sddl_name(&user).unwrap();
            assert_eq!(sids, [name.as_str(), "SY", "BA"], "nobody else has an entry: {read}");
            assert!(read.starts_with("D:P"), "the drive's entries don't flow in: {read}");
            // What's made inside inherits it, and nothing else.
            std::fs::create_dir_all(tools.join("docker")).unwrap();
            std::fs::write(tools.join("docker").join("docker.exe"), b"MZ").unwrap();
            let inside = acl::read(&tools.join("docker").join("docker.exe")).unwrap();
            let entries: Vec<&str> = inside.split('(').skip(1).collect();
            assert_eq!(entries.len(), 3, "{inside}");
            assert!(entries.iter().all(|ace| ace.starts_with("A;ID;FA;;;")), "only the three inherited entries: {inside}");
            assert!(!make_private(&tools).unwrap(), "a private folder is left as it is");
            // The data folder itself is the user's, and keeps its own entries.
            assert!(!acl::read(&chosen).unwrap().starts_with("D:P"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&tools), 0o700);
            std::fs::set_permissions(&tools, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(make_private(&tools).unwrap());
            assert_eq!(mode(&tools), 0o700, "one made open is closed up again");
            assert!(!make_private(&tools).unwrap());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder made by an earlier version, with the drive's entries, is closed up.
    #[cfg(windows)]
    #[test]
    fn a_folder_made_before_gets_the_private_dacl() {
        let dir = std::env::temp_dir().join(format!("quayside-places-before-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let snapshots = dir.join("snapshots");
        std::fs::create_dir_all(snapshots.join("wsl").join("dev")).unwrap();
        std::fs::write(snapshots.join("wsl").join("dev").join("20261228-142501.tar.zst"), b"x").unwrap();
        let user = crate::mcp::pipe::current_user_sid().unwrap();
        assert!(!acl::is_private(&acl::read(&snapshots).unwrap(), &user), "it starts with what it inherited");
        assert!(make_private(&snapshots).unwrap());
        assert!(acl::is_private(&acl::read(&snapshots).unwrap(), &user));
        let file = acl::read(&snapshots.join("wsl").join("dev").join("20261228-142501.tar.zst")).unwrap();
        assert!(file.split('(').skip(1).all(|ace| ace.starts_with("A;ID;FA;;;")) && file.split('(').count() == 4, "the file inside follows: {file}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_open_to_other_accounts_isnt_protected() {
        let dir = std::env::temp_dir().join(format!("quayside-places-protected-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tools = dir.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        open_up(&tools);
        assert!(!is_protected(&tools), "every account can change what's in it");
        assert!(make_private(&tools).unwrap());
        assert!(is_protected(&tools), "closed up, only the user, SYSTEM and administrators can");
        assert!(!is_protected(&dir.join("missing")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The DACLs a folder can have, as SDDL, read for whether anyone else gets in.
    #[cfg(windows)]
    #[test]
    fn only_the_user_system_and_administrators_count_as_protected() {
        let user = "S-1-5-21-1-2-3-1001";
        let us = [user];
        assert!(acl::only(&acl::sddl(user), &us), "Quayside's own");
        assert!(acl::only(&format!("D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIID;FA;;;{user})"), &us), "a home folder's, inherited");
        assert!(acl::only(&format!("D:P(D;OICI;FA;;;WD)(A;OICI;FA;;;{user})"), &us), "an entry that denies lets nobody in");
        assert!(!acl::only(&format!("D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIID;0x1301bf;;;AU)(A;OICIID;FA;;;{user})"), &us), "a second drive's");
        assert!(!acl::only("D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1002)", &us), "another account's");
        assert!(!acl::only("D:(A;OICIIO;FA;;;CO)", &us), "whoever makes a file in it");
        assert!(!acl::only("D:NO_ACCESS_CONTROL", &us), "a drive with no permissions");
        // The computer's built-in Administrator account, as on CI's runners, reads back as `LA`.
        assert!(acl::only("D:PAI(A;OICI;FA;;;LA)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", &["S-1-5-21-1-2-3-500", "LA"]));
        assert_eq!(acl::sddl_name("S-1-5-18").unwrap(), "SY");
        assert_eq!(acl::sddl_name(user).unwrap(), user, "an account with no alias keeps its SID");
    }
}
