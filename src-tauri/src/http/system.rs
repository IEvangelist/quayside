//! The system's proxy settings: WinHTTP on Windows (including automatic detection and auto-config
//! scripts), CFNetwork on macOS, and the desktop's settings on Linux. A lookup can take seconds
//! (finding and downloading a script), so lookups run only through `route`'s cache, on a thread
//! of their own, never on the async runtime.

use reqwest::Url;

#[cfg(any(target_os = "linux", test))]
use super::route::Fixed;
use super::route::Route;

/// Whether this platform can run proxy auto-config scripts.
pub const PAC_SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));
pub const PAC_UNSUPPORTED: &str = "Quayside can't run proxy auto-config scripts on Linux yet. Choose Manual and enter the proxy's address.";

/// What a lookup asks.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// The system's settings, whatever they are.
    System,
    /// A script at an address from Quayside's own settings.
    Pac(Url),
}

/// A lookup's answer, and anything worth telling the user about how it was reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub route: Route,
    pub note: Option<String>,
}

impl Lookup {
    pub fn direct() -> Self {
        Self { route: Route::Direct, note: None }
    }

    fn noted(route: Route, note: impl Into<String>) -> Self {
        Self { route, note: Some(note.into()) }
    }
}

/// Where the system's settings come from, for Settings and Diagnostics.
pub fn describe() -> &'static str {
    if cfg!(windows) {
        "Windows proxy settings"
    } else if cfg!(target_os = "macos") {
        "macOS network settings"
    } else {
        "your desktop's proxy settings"
    }
}

pub fn lookup(source: &Source, url: &Url) -> Lookup {
    imp::lookup(source, url)
}

/// Reads a proxy list as WinHTTP and PAC scripts write it, and picks the first proxy for `scheme`:
/// `proxy:8080`, `http=a:80;https=b:443`, `PROXY a:80; DIRECT` or `DIRECT`. A list that names
/// proxies per scheme and leaves `scheme` out connects directly, as Windows does. SOCKS entries
/// are skipped, since Quayside's connections can't use them.
#[cfg(any(windows, test))]
pub fn parse_proxy_list(list: &str, scheme: &str) -> Route {
    for entry in list.split([';', ',']).map(str::trim).filter(|e| !e.is_empty()) {
        let mut words = entry.split_whitespace();
        let first = words.next().unwrap_or_default();
        let (kind, target) = match words.next() {
            Some(target) => (first.to_ascii_uppercase(), target),
            None if first.eq_ignore_ascii_case("DIRECT") => return Route::Direct,
            None => ("PROXY".to_string(), first),
        };
        match kind.as_str() {
            "PROXY" | "HTTP" | "HTTPS" => {}
            _ => continue,
        }
        let (for_scheme, address) = match target.split_once('=') {
            Some((s, a)) => (Some(s.to_ascii_lowercase()), a),
            None => (None, target),
        };
        if for_scheme.as_deref().is_some_and(|s| s != scheme) {
            continue;
        }
        // The proxy itself speaks plain HTTP unless the entry says HTTPS (a PAC `HTTPS host:port`).
        let proxy_scheme = if kind == "HTTPS" { "https" } else { "http" };
        let address = address.split_once("://").map_or(address, |(_, rest)| rest).trim_end_matches('/');
        let Ok(url) = Url::parse(&format!("{proxy_scheme}://{address}")) else { continue };
        if url.host_str().is_none_or(str::is_empty) {
            continue;
        }
        return Route::Proxy(url);
    }
    Route::Direct
}

/// A desktop's proxy settings on Linux.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq)]
pub enum Desktop {
    None,
    Fixed(Fixed),
    /// An auto-config script, or automatic detection.
    Auto,
}

/// Reads `gsettings list-recursively org.gnome.system.proxy` (GNOME and the desktops built on it).
#[cfg(any(target_os = "linux", test))]
pub fn parse_gsettings(text: &str) -> Desktop {
    let mut values = std::collections::HashMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        if let (Some(schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next()) {
            values.insert(format!("{}.{key}", schema.trim_start_matches("org.gnome.system.proxy").trim_start_matches('.')), value.trim().to_string());
        }
    }
    let text_of = |key: &str| values.get(key).map(|v| v.trim_matches('\'').to_string()).unwrap_or_default();
    match text_of(".mode").as_str() {
        "manual" => {
            let proxy = |which: &str| {
                let host = text_of(&format!("{which}.host"));
                let port: u16 = text_of(&format!("{which}.port")).parse().unwrap_or(0);
                (!host.is_empty() && port != 0).then(|| super::settings::proxy_url(&format!("{host}:{port}")).ok()).flatten()
            };
            let ignore = text_of(".ignore-hosts");
            let list = ignore.trim_start_matches('[').trim_end_matches(']').replace('\'', "");
            let http = proxy("http");
            let https = proxy("https").or_else(|| (text_of(".use-same-proxy") != "false").then(|| http.clone()).flatten());
            if http.is_none() && https.is_none() {
                return Desktop::None;
            }
            Desktop::Fixed(Fixed::new(http, https, &list))
        }
        "auto" => Desktop::Auto,
        _ => Desktop::None,
    }
}

/// Reads KDE's `kioslaverc`. Its proxies are written `http://proxy 8080` or `http://proxy:8080`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_kioslaverc(text: &str) -> Desktop {
    let mut in_section = false;
    let mut values = std::collections::HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line == "[Proxy Settings]";
        } else if in_section && let Some((key, value)) = line.split_once('=') {
            values.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    let get = |key: &str| values.get(key).cloned().unwrap_or_default();
    match get("ProxyType").as_str() {
        "1" => {
            let proxy = |key: &str| {
                let raw = get(key);
                let raw = raw.trim();
                if raw.is_empty() {
                    return None;
                }
                let joined = match raw.rsplit_once(' ') {
                    Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => format!("{host}:{port}"),
                    _ => raw.to_string(),
                };
                super::settings::proxy_url(&joined).ok()
            };
            let (http, https) = (proxy("httpProxy"), proxy("httpsProxy"));
            // "Use these settings for all but the listed hosts" reversed means only the listed
            // hosts use the proxy, which Quayside doesn't do: treat the proxy as unset.
            if (http.is_none() && https.is_none()) || get("ReversedException") == "true" {
                return Desktop::None;
            }
            Desktop::Fixed(Fixed::new(http, https, &get("NoProxyFor")))
        }
        "2" | "3" => Desktop::Auto,
        _ => Desktop::None,
    }
}

#[cfg(windows)]
mod imp {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    use reqwest::Url;
    use windows_sys::Win32::{
        Foundation::{GetLastError, GlobalFree},
        Networking::WinHttp::{
            ERROR_WINHTTP_AUTODETECTION_FAILED, ERROR_WINHTTP_BAD_AUTO_PROXY_SCRIPT, ERROR_WINHTTP_LOGIN_FAILURE, ERROR_WINHTTP_UNABLE_TO_DOWNLOAD_SCRIPT,
            WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_AUTOPROXY_AUTO_DETECT,
            WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO, WinHttpCloseHandle,
            WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen, WinHttpSetTimeouts,
        },
    };

    use super::{Lookup, Source, parse_proxy_list};
    use crate::http::route::Route;

    /// When automatic detection last found no script. Detection queries the network, so once it
    /// has failed it isn't tried again for every new host until the cache would expire anyway.
    static DETECTION_FAILED: Mutex<Option<Instant>> = Mutex::new(None);
    const DETECTION_RETRY: Duration = crate::http::route::TTL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Takes a string WinHTTP allocated, and frees it.
    fn take(p: *mut u16) -> Option<String> {
        if p.is_null() {
            return None;
        }
        // SAFETY: WinHTTP returns NUL-terminated strings it allocated with GlobalAlloc; the length
        // is found before reading and the string is freed exactly once, here.
        let text = unsafe {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            GlobalFree(p.cast());
            text
        };
        Some(text).filter(|t| !t.trim().is_empty())
    }

    struct IeConfig {
        auto_detect: bool,
        script: Option<String>,
        proxy: Option<String>,
        bypass: Option<String>,
    }

    /// The proxy settings Windows shows under Settings > Network & internet > Proxy.
    fn ie_config() -> Option<IeConfig> {
        let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        // SAFETY: `config` is a writable, zeroed struct; on success its strings are ours to free.
        if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) } == 0 {
            return None;
        }
        Some(IeConfig {
            auto_detect: config.fAutoDetect != 0,
            script: take(config.lpszAutoConfigUrl),
            proxy: take(config.lpszProxy),
            bypass: take(config.lpszProxyBypass),
        })
    }

    enum Auto {
        Direct,
        Proxy(String),
        Failed(u32),
    }

    /// Runs automatic detection or a script for `url` through WinHTTP's proxy service.
    fn auto_proxy(url: &str, detect: bool, script: Option<&str>) -> Auto {
        let agent = wide(concat!("Quayside/", env!("CARGO_PKG_VERSION")));
        // SAFETY: `agent` is NUL-terminated; null proxy names are allowed for NO_PROXY sessions.
        let session = unsafe { WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, std::ptr::null(), std::ptr::null(), 0) };
        if session.is_null() {
            // SAFETY: reads the error WinHttpOpen just set.
            return Auto::Failed(unsafe { GetLastError() });
        }
        // Finding and downloading a script gets 5 seconds per step rather than WinHTTP's minutes.
        // SAFETY: `session` is a valid handle.
        unsafe { WinHttpSetTimeouts(session, 5000, 5000, 5000, 5000) };
        let url = wide(url);
        let script = script.map(wide);
        let mut options = WINHTTP_AUTOPROXY_OPTIONS {
            dwFlags: if detect { WINHTTP_AUTOPROXY_AUTO_DETECT } else { 0 } | if script.is_some() { WINHTTP_AUTOPROXY_CONFIG_URL } else { 0 },
            dwAutoDetectFlags: if detect { WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A } else { 0 },
            lpszAutoConfigUrl: script.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            ..Default::default()
        };
        let mut info = WINHTTP_PROXY_INFO::default();
        // SAFETY: every pointer in `options` and `url` outlives the call; `info` is writable.
        let mut ok = unsafe { WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut info) } != 0;
        // SAFETY: reads the error the call above set.
        if !ok && unsafe { GetLastError() } == ERROR_WINHTTP_LOGIN_FAILURE {
            // The script's server asked who's asking: try again signed in as this Windows user,
            // as Microsoft recommends.
            options.fAutoLogonIfChallenged = 1;
            // SAFETY: as above.
            ok = unsafe { WinHttpGetProxyForUrl(session, url.as_ptr(), &mut options, &mut info) } != 0;
        }
        // SAFETY: reads the last call's error before anything else can change it.
        let error = if ok { 0 } else { unsafe { GetLastError() } };
        // SAFETY: `session` came from WinHttpOpen and is closed once.
        unsafe { WinHttpCloseHandle(session) };
        if !ok {
            return Auto::Failed(error);
        }
        let proxy = take(info.lpszProxy);
        let _ = take(info.lpszProxyBypass);
        match proxy {
            Some(list) if info.dwAccessType != WINHTTP_ACCESS_TYPE_NO_PROXY => Auto::Proxy(list),
            _ => Auto::Direct,
        }
    }

    fn script_failed(script: &str, error: u32) -> String {
        match error {
            ERROR_WINHTTP_UNABLE_TO_DOWNLOAD_SCRIPT => format!("Couldn't download the proxy auto-config script at {script}, so Quayside connected directly."),
            ERROR_WINHTTP_BAD_AUTO_PROXY_SCRIPT => format!("The proxy auto-config script at {script} has an error, so Quayside connected directly."),
            code => format!("The proxy auto-config script at {script} couldn't be used (WinHTTP error {code}), so Quayside connected directly."),
        }
    }

    pub fn lookup(source: &Source, url: &Url) -> Lookup {
        let scheme = url.scheme();
        if let Source::Pac(script) = source {
            return match auto_proxy(url.as_str(), false, Some(script.as_str())) {
                Auto::Proxy(list) => Lookup { route: parse_proxy_list(&list, scheme), note: None },
                Auto::Direct => Lookup::direct(),
                Auto::Failed(error) => Lookup::noted(Route::Direct, script_failed(script.as_str(), error)),
            };
        }
        let Some(ie) = ie_config() else { return Lookup::direct() };
        let fixed = || match &ie.proxy {
            Some(list) => {
                let host = url.host_str().unwrap_or_default();
                let bypass = crate::http::bypass::Bypass::parse(ie.bypass.as_deref().unwrap_or_default());
                if bypass.matches(host, url.port_or_known_default()) { Route::Direct } else { parse_proxy_list(list, scheme) }
            }
            None => Route::Direct,
        };
        let recently_failed = DETECTION_FAILED.lock().ok().and_then(|at| *at).is_some_and(|at| at.elapsed() < DETECTION_RETRY);
        let detect = ie.auto_detect && !recently_failed;
        if !detect && ie.script.is_none() {
            return Lookup { route: fixed(), note: None };
        }
        match auto_proxy(url.as_str(), detect, ie.script.as_deref()) {
            Auto::Proxy(list) => Lookup { route: parse_proxy_list(&list, scheme), note: None },
            Auto::Direct => Lookup::direct(),
            // Nothing on this network offers a script, which is the usual answer at home.
            Auto::Failed(ERROR_WINHTTP_AUTODETECTION_FAILED) => {
                if let Ok(mut at) = DETECTION_FAILED.lock() {
                    *at = Some(Instant::now());
                }
                Lookup { route: fixed(), note: None }
            }
            Auto::Failed(error) => match &ie.script {
                Some(script) => Lookup { route: fixed(), note: Some(script_failed(script, error)) },
                None => Lookup { route: fixed(), note: None },
            },
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::{
        ffi::c_void,
        time::{Duration, Instant},
    };

    use core_foundation::{base::TCFType, string::CFString};
    use core_foundation_sys::{
        array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef},
        base::{CFGetTypeID, CFIndex, CFRelease, CFRetain, CFTypeRef, kCFAllocatorDefault},
        dictionary::{CFDictionaryGetValue, CFDictionaryRef},
        error::{CFErrorCopyDescription, CFErrorRef},
        number::{CFNumberGetTypeID, CFNumberGetValue, CFNumberRef, kCFNumberSInt32Type},
        runloop::{CFRunLoopAddSource, CFRunLoopGetCurrent, CFRunLoopRemoveSource, CFRunLoopRunInMode, CFRunLoopSourceRef, CFRunLoopStop},
        string::{CFStringGetTypeID, CFStringRef},
        url::{CFURLCreateWithString, CFURLGetString, CFURLRef},
    };
    use reqwest::Url;

    use super::{Lookup, Source};
    use crate::http::route::Route;

    #[repr(C)]
    struct CFStreamClientContext {
        version: CFIndex,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    type ResultCallback = extern "C" fn(client: *mut c_void, proxies: CFArrayRef, error: CFErrorRef);

    #[link(name = "CFNetwork", kind = "framework")]
    unsafe extern "C" {
        fn CFNetworkCopySystemProxySettings() -> CFDictionaryRef;
        fn CFNetworkCopyProxiesForURL(url: CFURLRef, proxy_settings: CFDictionaryRef) -> CFArrayRef;
        fn CFNetworkExecuteProxyAutoConfigurationURL(
            script: CFURLRef,
            target: CFURLRef,
            callback: ResultCallback,
            context: *mut CFStreamClientContext,
        ) -> CFRunLoopSourceRef;
        static kCFProxyTypeKey: CFStringRef;
        static kCFProxyHostNameKey: CFStringRef;
        static kCFProxyPortNumberKey: CFStringRef;
        static kCFProxyAutoConfigurationURLKey: CFStringRef;
        static kCFProxyTypeNone: CFStringRef;
        static kCFProxyTypeHTTP: CFStringRef;
        static kCFProxyTypeHTTPS: CFStringRef;
        static kCFProxyTypeAutoConfigurationURL: CFStringRef;
    }

    /// How long a script gets to download and run.
    const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

    /// An owned CoreFoundation reference, released when dropped.
    struct Owned(CFTypeRef);

    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `Owned` only holds references this code got under the create rule (or
                // retained), and releases each once.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn url_ref(text: &str) -> Owned {
        let text = CFString::new(text);
        // SAFETY: `text` is a valid CFString; the URL is returned under the create rule.
        Owned(unsafe { CFURLCreateWithString(kCFAllocatorDefault, text.as_concrete_TypeRef(), std::ptr::null()) }.cast())
    }

    /// A string value from a dictionary the caller holds, if it is one.
    ///
    /// SAFETY: `dict` must be a valid CFDictionary and `key` a valid CFString.
    unsafe fn string_value(dict: CFDictionaryRef, key: CFStringRef) -> Option<String> {
        // SAFETY: the caller's contract; the value is borrowed (get rule) and wrapped with a retain.
        unsafe {
            let value = CFDictionaryGetValue(dict, key.cast());
            (!value.is_null() && CFGetTypeID(value) == CFStringGetTypeID()).then(|| CFString::wrap_under_get_rule(value.cast()).to_string())
        }
    }

    /// SAFETY: as `string_value`.
    unsafe fn port_value(dict: CFDictionaryRef, key: CFStringRef) -> Option<u16> {
        // SAFETY: the caller's contract; the value is borrowed and only read.
        unsafe {
            let value = CFDictionaryGetValue(dict, key.cast());
            if value.is_null() || CFGetTypeID(value) != CFNumberGetTypeID() {
                return None;
            }
            let mut port: i32 = 0;
            (CFNumberGetValue(value as CFNumberRef, kCFNumberSInt32Type, (&mut port as *mut i32).cast()) && (1..=65535).contains(&port)).then_some(port as u16)
        }
    }

    /// SAFETY: `a` and `b` must be valid CFStrings.
    unsafe fn same(a: CFStringRef, b: CFStringRef) -> bool {
        // SAFETY: the caller's contract.
        unsafe { CFString::wrap_under_get_rule(a) == CFString::wrap_under_get_rule(b) }
    }

    enum Entry {
        Direct,
        Proxy(Url),
        Script(Owned),
    }

    /// The first entry of a CFNetwork proxy list Quayside can use.
    ///
    /// SAFETY: `list` must be a valid CFArray of CFDictionaries, as CFNetwork returns.
    unsafe fn first_entry(list: CFArrayRef) -> Option<Entry> {
        // SAFETY: the caller's contract; every value read is borrowed for the length of this call.
        unsafe {
            for i in 0..CFArrayGetCount(list) {
                let dict: CFDictionaryRef = CFArrayGetValueAtIndex(list, i).cast();
                let kind = CFDictionaryGetValue(dict, kCFProxyTypeKey.cast()) as CFStringRef;
                if kind.is_null() || CFGetTypeID(kind.cast()) != CFStringGetTypeID() {
                    continue;
                }
                if same(kind, kCFProxyTypeNone) {
                    return Some(Entry::Direct);
                }
                if same(kind, kCFProxyTypeHTTP) || same(kind, kCFProxyTypeHTTPS) {
                    // An "HTTPS proxy" is the proxy for https addresses; Quayside reaches it over HTTP.
                    let (Some(host), Some(port)) = (string_value(dict, kCFProxyHostNameKey), port_value(dict, kCFProxyPortNumberKey)) else { continue };
                    if let Ok(url) = Url::parse(&format!("http://{host}:{port}")) {
                        return Some(Entry::Proxy(url));
                    }
                    continue;
                }
                if same(kind, kCFProxyTypeAutoConfigurationURL) {
                    let script = CFDictionaryGetValue(dict, kCFProxyAutoConfigurationURLKey.cast());
                    if !script.is_null() {
                        return Some(Entry::Script(Owned(CFRetain(script))));
                    }
                }
                // SOCKS and inline scripts: skip to the next entry.
            }
            None
        }
    }

    struct Slot {
        done: bool,
        result: Result<Owned, String>,
    }

    extern "C" fn finished(client: *mut c_void, proxies: CFArrayRef, error: CFErrorRef) {
        // SAFETY: `client` is the `Slot` `run_script` passed in, alive until it stops the run loop.
        let slot = unsafe { &mut *client.cast::<Slot>() };
        slot.result = if !error.is_null() {
            // SAFETY: `error` is valid for this callback; its description comes under the create rule.
            Err(unsafe { CFString::wrap_under_create_rule(CFErrorCopyDescription(error)) }.to_string())
        } else if proxies.is_null() {
            Err("The script gave no answer.".into())
        } else {
            // SAFETY: `proxies` is borrowed for this callback; retaining it keeps it.
            Ok(Owned(unsafe { CFRetain(proxies.cast()) }))
        };
        slot.done = true;
        // SAFETY: called on the thread whose run loop `run_script` is running.
        unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
    }

    /// Downloads and runs the script at `script` for `target` on this thread's run loop.
    fn run_script(script: CFURLRef, target: CFURLRef) -> Result<Owned, String> {
        let slot = Box::into_raw(Box::new(Slot { done: false, result: Err("The script didn't answer within 10 seconds.".into()) }));
        let mut context =
            CFStreamClientContext { version: 0, info: slot.cast(), retain: std::ptr::null(), release: std::ptr::null(), copy_description: std::ptr::null() };
        // SAFETY: both URLs are valid; the context points at `slot`, which outlives the run loop below.
        let source = unsafe { CFNetworkExecuteProxyAutoConfigurationURL(script, target, finished, &mut context) };
        if source.is_null() {
            // SAFETY: `slot` came from Box::into_raw and nothing else holds it.
            drop(unsafe { Box::from_raw(slot) });
            return Err("CFNetwork couldn't start the script.".into());
        }
        let mode = CFString::from_static_string("dev.quayside.proxy-script");
        let deadline = Instant::now() + SCRIPT_TIMEOUT;
        // SAFETY: the source runs on this thread only, in a mode nothing else uses, and is removed
        // and released before returning.
        unsafe {
            let run_loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(run_loop, source, mode.as_concrete_TypeRef());
            while !(*slot).done && Instant::now() < deadline {
                CFRunLoopRunInMode(mode.as_concrete_TypeRef(), 0.25, 0);
            }
            CFRunLoopRemoveSource(run_loop, source, mode.as_concrete_TypeRef());
            CFRelease(source as CFTypeRef);
        }
        // SAFETY: the callback can no longer run: its source is off the run loop. A script that
        // never finished leaves its slot behind rather than risk a late callback writing to freed memory.
        let done = unsafe { (*slot).done };
        if done {
            // SAFETY: `slot` came from Box::into_raw, and the callback that wrote to it has finished.
            unsafe { Box::from_raw(slot) }.result
        } else {
            Err("The script didn't answer within 10 seconds.".into())
        }
    }

    fn resolve(list: &Owned, target: CFURLRef, depth: u8) -> Lookup {
        // SAFETY: `list` is a CFArray CFNetwork returned.
        match unsafe { first_entry(list.0.cast()) } {
            None | Some(Entry::Direct) => Lookup::direct(),
            Some(Entry::Proxy(url)) => Lookup { route: Route::Proxy(url), note: None },
            Some(Entry::Script(script)) if depth == 0 => {
                // SAFETY: `script` holds a CFURL CFNetwork gave as the script's address.
                let shown = unsafe { CFString::wrap_under_get_rule(CFURLGetString(script.0.cast())) }.to_string();
                match run_script(script.0.cast(), target) {
                    Ok(answer) => resolve(&answer, target, depth + 1),
                    Err(why) => Lookup::noted(
                        Route::Direct,
                        format!("The proxy auto-config script at {shown} couldn't be used ({why}), so Quayside connected directly."),
                    ),
                }
            }
            Some(Entry::Script(_)) => Lookup::direct(),
        }
    }

    pub fn lookup(source: &Source, url: &Url) -> Lookup {
        let target = url_ref(url.as_str());
        if target.0.is_null() {
            return Lookup::direct();
        }
        match source {
            Source::Pac(script) => {
                let script_ref = url_ref(script.as_str());
                if script_ref.0.is_null() {
                    return Lookup::direct();
                }
                match run_script(script_ref.0.cast(), target.0.cast()) {
                    Ok(answer) => resolve(&answer, target.0.cast(), 1),
                    Err(why) => Lookup::noted(
                        Route::Direct,
                        format!("The proxy auto-config script at {script} couldn't be used ({why}), so Quayside connected directly."),
                    ),
                }
            }
            Source::System => {
                // SAFETY: returns a dictionary under the create rule, or null.
                let settings = Owned(unsafe { CFNetworkCopySystemProxySettings() }.cast());
                if settings.0.is_null() {
                    return Lookup::direct();
                }
                // SAFETY: both arguments are valid; the list comes under the create rule.
                let list = Owned(unsafe { CFNetworkCopyProxiesForURL(target.0.cast(), settings.0.cast()) }.cast());
                if list.0.is_null() {
                    return Lookup::direct();
                }
                resolve(&list, target.0.cast(), 0)
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::{
        process::{Command, Stdio},
        sync::Mutex,
        time::{Duration, Instant},
    };

    use reqwest::Url;

    use super::{Desktop, Lookup, PAC_UNSUPPORTED, Source, parse_gsettings, parse_kioslaverc};
    use crate::http::route::{Route, TTL};

    static DESKTOP: Mutex<Option<(Instant, Desktop)>> = Mutex::new(None);

    /// A command's output, or nothing if it isn't there or takes over two seconds.
    fn output(program: &str, args: &[&str]) -> Option<String> {
        let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) | Err(_) => return None,
                Ok(None) if Instant::now() > deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let mut text = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take()?, &mut text).ok()?;
        Some(text)
    }

    fn read_desktop() -> Desktop {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_uppercase();
        if desktop.contains("KDE") {
            let config = std::env::var_os("XDG_CONFIG_HOME")
                .map(std::path::PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config")));
            return config.and_then(|dir| std::fs::read_to_string(dir.join("kioslaverc")).ok()).map_or(Desktop::None, |text| parse_kioslaverc(&text));
        }
        output("gsettings", &["list-recursively", "org.gnome.system.proxy"]).map_or(Desktop::None, |text| parse_gsettings(&text))
    }

    fn desktop() -> Desktop {
        let mut cached = DESKTOP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, desktop)) = cached.as_ref()
            && at.elapsed() < TTL
        {
            return desktop.clone();
        }
        let desktop = read_desktop();
        *cached = Some((Instant::now(), desktop.clone()));
        desktop
    }

    pub fn lookup(source: &Source, url: &Url) -> Lookup {
        match source {
            Source::Pac(_) => Lookup::noted(Route::Direct, PAC_UNSUPPORTED),
            Source::System => match desktop() {
                Desktop::None => Lookup::direct(),
                Desktop::Fixed(fixed) => Lookup { route: fixed.route(url), note: None },
                Desktop::Auto => Lookup::noted(
                    Route::Direct,
                    "Your desktop's proxy settings use an auto-config script, which Quayside can't run on Linux yet, so it connected directly. Choose Manual and enter the proxy's address.",
                ),
            },
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod imp {
    use reqwest::Url;

    use super::{Lookup, Source};

    pub fn lookup(_source: &Source, _url: &Url) -> Lookup {
        Lookup::direct()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Times real lookups through this computer's own settings, for the performance budget in
    /// docs/specs/w0-http-proxy-ca.md. From src-tauri:
    /// `cargo test --lib -- --ignored http::system::tests::live_lookup_timing --nocapture`.
    #[test]
    #[ignore = "live: asks this computer's proxy settings, which may query the network"]
    fn live_lookup_timing() {
        for url in ["https://registry-1.docker.io/v2/", "https://ghcr.io/v2/", "https://github.com/IEvangelist/quayside/releases/latest/download/latest.json"] {
            let url = Url::parse(url).unwrap();
            for attempt in ["first", "second"] {
                let started = std::time::Instant::now();
                let answer = lookup(&Source::System, &url);
                println!("{attempt} lookup for {}: {:?} -> {:?} {:?}", url.host_str().unwrap_or_default(), started.elapsed(), answer.route, answer.note);
            }
        }
    }

    fn proxy(route: Route) -> String {
        match route {
            Route::Direct => "DIRECT".into(),
            Route::Proxy(url) => url.to_string(),
        }
    }

    #[test]
    fn proxy_lists_from_windows_and_scripts() {
        assert_eq!(proxy(parse_proxy_list("proxy.contoso.com:8080", "https")), "http://proxy.contoso.com:8080/");
        assert_eq!(proxy(parse_proxy_list("http=a:80;https=b:8443", "https")), "http://b:8443/");
        assert_eq!(proxy(parse_proxy_list("http=a:80;https=b:8443", "http")), "http://a/");
        assert_eq!(proxy(parse_proxy_list("http=a:3128", "https")), "DIRECT");
        assert_eq!(proxy(parse_proxy_list("ftp=f:21", "https")), "DIRECT");
        assert_eq!(proxy(parse_proxy_list("PROXY p1:8080; PROXY p2:8080; DIRECT", "https")), "http://p1:8080/");
        assert_eq!(proxy(parse_proxy_list("SOCKS s:1080; PROXY p:3128", "https")), "http://p:3128/");
        assert_eq!(proxy(parse_proxy_list("HTTPS secure:443", "https")), "https://secure/");
        assert_eq!(proxy(parse_proxy_list("DIRECT", "https")), "DIRECT");
        assert_eq!(proxy(parse_proxy_list("", "https")), "DIRECT");
        assert_eq!(proxy(parse_proxy_list("socks=s:1080", "https")), "DIRECT");
        assert_eq!(proxy(parse_proxy_list("http://p:8080/", "http")), "http://p:8080/");
    }

    #[test]
    fn gnome_settings() {
        let manual = "org.gnome.system.proxy autoconfig-url ''\n\
            org.gnome.system.proxy ignore-hosts ['localhost', '127.0.0.0/8', '::1', '*.contoso.com']\n\
            org.gnome.system.proxy mode 'manual'\n\
            org.gnome.system.proxy use-same-proxy true\n\
            org.gnome.system.proxy.http host 'proxy.contoso.com'\n\
            org.gnome.system.proxy.http port 8080\n\
            org.gnome.system.proxy.https host ''\n\
            org.gnome.system.proxy.https port 0\n";
        let Desktop::Fixed(fixed) = parse_gsettings(manual) else { panic!("manual settings read as {:?}", parse_gsettings(manual)) };
        assert_eq!(proxy(fixed.route(&Url::parse("https://registry-1.docker.io/v2/").unwrap())), "http://proxy.contoso.com:8080/");
        assert_eq!(proxy(fixed.route(&Url::parse("https://git.contoso.com/").unwrap())), "DIRECT");
        assert_eq!(parse_gsettings(&manual.replace("'manual'", "'auto'")), Desktop::Auto);
        assert_eq!(parse_gsettings(&manual.replace("'manual'", "'none'")), Desktop::None);
        assert_eq!(parse_gsettings(&manual.replace("'proxy.contoso.com'", "''")), Desktop::None);
    }

    #[test]
    fn kde_settings() {
        let text = "[General]\nx=1\n\n[Proxy Settings]\nProxyType=1\nhttpProxy=http://proxy.contoso.com 8080\nhttpsProxy=http://secure.contoso.com:3128\nNoProxyFor=.local,10.0.0.0/8\n";
        let Desktop::Fixed(fixed) = parse_kioslaverc(text) else { panic!("manual settings read as {:?}", parse_kioslaverc(text)) };
        assert_eq!(proxy(fixed.route(&Url::parse("http://example.com/").unwrap())), "http://proxy.contoso.com:8080/");
        assert_eq!(proxy(fixed.route(&Url::parse("https://example.com/").unwrap())), "http://secure.contoso.com:3128/");
        assert_eq!(proxy(fixed.route(&Url::parse("https://10.2.3.4/").unwrap())), "DIRECT");
        assert_eq!(parse_kioslaverc(&text.replace("ProxyType=1", "ProxyType=2")), Desktop::Auto);
        assert_eq!(parse_kioslaverc(&text.replace("ProxyType=1", "ProxyType=0")), Desktop::None);
        assert_eq!(parse_kioslaverc(&format!("{text}ReversedException=true\n")), Desktop::None);
    }
}
