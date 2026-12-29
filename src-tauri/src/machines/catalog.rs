//! What a new machine starts from. Each WSL root file system is pinned to one file and its SHA-256,
//! taken from Microsoft's own list of WSL distros (`microsoft/WSL`, `distributions/DistributionInfo.json`)
//! or, for Alpine, from Alpine's release folder, and checked after the download, before
//! `wsl --import` reads a byte of it. Lima's templates pin their images themselves, and Apple's
//! machine image is pinned by its digest.

use serde::Serialize;

use super::Provider;

/// A root file system for one architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pinned {
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

impl Pinned {
    /// The file a download is kept as, named after the URL's last part.
    pub fn file_name(&self) -> &'static str {
        self.url.rsplit('/').next().unwrap_or(self.url)
    }
}

/// A distro Quayside offers, with what each provider starts it from.
#[derive(Clone, Copy, Debug)]
pub struct Distro {
    pub id: &'static str,
    pub family: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    /// The name the create dialog suggests.
    pub name: &'static str,
    pub x86_64: Option<Pinned>,
    pub aarch64: Option<Pinned>,
    /// Lima's template, as `limactl create` takes it.
    pub lima: Option<&'static str>,
    /// An image Apple's `container machine create` can boot: one with an init system.
    pub apple: Option<&'static str>,
}

pub const UBUNTU: &str = "ubuntu-24.04";
pub const DEBIAN: &str = "debian-13";
pub const FEDORA: &str = "fedora-45";
pub const ALPINE: &str = "alpine-3.25";

pub const DISTROS: [Distro; 4] = [
    Distro {
        id: UBUNTU,
        family: "ubuntu",
        title: "Ubuntu 24.04 LTS",
        summary: "Canonical's long-term release, with apt and systemd.",
        name: "ubuntu",
        x86_64: Some(Pinned {
            url: "https://releases.ubuntu.com/24.04.5/ubuntu-24.04.5-wsl-amd64.wsl",
            sha256: "bb415d824822c4b878125729af451a5d18fb13d1cf5cbed9a7393ad64ac6039e",
            bytes: 388_975_696,
        }),
        aarch64: Some(Pinned {
            url: "https://cdimages.ubuntu.com/releases/24.04.5/release/ubuntu-24.04.5-wsl-arm64.wsl",
            sha256: "74478b5024d9047397ba79d17c27f73caf85ada4988f88cffc2892d65e6a806b",
            bytes: 388_300_496,
        }),
        lima: Some("ubuntu-24.04"),
        apple: None,
    },
    Distro {
        id: DEBIAN,
        family: "debian",
        title: "Debian 13",
        summary: "Debian's stable release: small, with apt.",
        name: "debian",
        x86_64: Some(Pinned {
            url: "https://salsa.debian.org/debian/WSL/-/jobs/9606244/artifacts/raw/Debian_WSL_AMD64_v1.26.0.0.wsl",
            sha256: "5ec7dc68216e75d1d4d4761474e99d8461a98d316537110314b137122a879e0f",
            bytes: 89_228_801,
        }),
        aarch64: Some(Pinned {
            url: "https://salsa.debian.org/debian/WSL/-/jobs/9606244/artifacts/raw/Debian_WSL_ARM64_v1.26.0.0.wsl",
            sha256: "09120df4fadc36fb2a0f7298e197785e6f599f12aaf95d43cba07a8ac7fb316b",
            bytes: 89_116_960,
        }),
        lima: Some("debian-13"),
        apple: None,
    },
    Distro {
        id: FEDORA,
        family: "fedora",
        title: "Fedora 45",
        summary: "Fedora's current release, with dnf and systemd.",
        name: "fedora",
        x86_64: Some(Pinned {
            url: "https://download.fedoraproject.org/pub/fedora/linux/releases/45/Container/x86_64/images/Fedora-WSL-Base-45-1.4.x86_64.wsl",
            sha256: "d20e476140d4cb121b85b1ad2b8fd6bf9fc2750140a7212ad4051ae3c6bd1e23",
            bytes: 170_807_901,
        }),
        aarch64: Some(Pinned {
            url: "https://download.fedoraproject.org/pub/fedora/linux/releases/45/Container/aarch64/images/Fedora-WSL-Base-45-1.4.aarch64.wsl",
            sha256: "9a25779562113c10ce8f480857217d52f6a386cee2301752d2a34a320e8fd35c",
            bytes: 156_364_295,
        }),
        lima: Some("fedora-45"),
        apple: None,
    },
    Distro {
        id: ALPINE,
        family: "alpine",
        title: "Alpine 3.25",
        summary: "A few megabytes, with apk and BusyBox. No systemd.",
        name: "alpine",
        x86_64: Some(Pinned {
            url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz",
            sha256: "b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53",
            bytes: 3_722_961,
        }),
        aarch64: Some(Pinned {
            url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/aarch64/alpine-minirootfs-3.25.1-aarch64.tar.gz",
            sha256: "ec3045bc27d4fdb0a6f4405f7f8a71058477832225c03f853f062e949d442964",
            bytes: 4_048_131,
        }),
        lima: Some("alpine-3.25"),
        apple: Some("docker.io/library/alpine:3.25.1@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e"),
    },
];

pub fn distro(id: &str) -> Option<&'static Distro> {
    DISTROS.iter().find(|d| d.id == id)
}

/// This computer's architecture, as Linux names it.
pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" }
}

impl Distro {
    /// The root file system for `arch`.
    pub fn rootfs(&self, arch: &str) -> Option<Pinned> {
        if arch == "aarch64" { self.aarch64 } else { self.x86_64 }
    }
}

/// One image as the create dialog lists it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub id: &'static str,
    pub family: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub name: &'static str,
    /// Where it comes from: a host, a Lima template or an image reference.
    pub source: String,
    /// What the download is, when Quayside downloads it.
    pub download_bytes: Option<u64>,
    pub sha256: Option<&'static str>,
    /// Already downloaded and checked, so creating another starts at once.
    pub cached: bool,
    pub available: bool,
    pub reason: Option<String>,
}

pub fn host(url: &str) -> String {
    url.split("://").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or(url).to_string()
}

/// The images `provider` offers on `arch`, with whether each is downloaded already.
pub fn images(provider: Provider, arch: &str, cached: &dyn Fn(&Pinned) -> bool) -> Vec<Image> {
    DISTROS
        .iter()
        .map(|d| {
            let base = Image {
                id: d.id,
                family: d.family,
                title: d.title,
                summary: d.summary,
                name: d.name,
                source: String::new(),
                download_bytes: None,
                sha256: None,
                cached: false,
                available: true,
                reason: None,
            };
            match provider {
                Provider::Wsl => match d.rootfs(arch) {
                    Some(p) => Image { source: host(p.url), download_bytes: Some(p.bytes), sha256: Some(p.sha256), cached: cached(&p), ..base },
                    None => Image { available: false, reason: Some(format!("{} has no root file system for {arch}.", d.title)), ..base },
                },
                Provider::Lima => match d.lima {
                    Some(t) => Image { source: format!("template://{t}"), ..base },
                    None => Image { available: false, reason: Some("Lima has no template for it.".into()), ..base },
                },
                Provider::Apple => match d.apple {
                    Some(r) => Image { source: r.split('@').next().unwrap_or(r).to_string(), ..base },
                    None => Image {
                        available: false,
                        reason: Some(format!(
                            "Apple's machines boot the image's own init system, which the {} image doesn't have. Build one with an init system, as Apple's guide shows.",
                            d.title
                        )),
                        ..base
                    },
                },
                Provider::Podman => Image { available: false, reason: Some(super::podman::NO_CREATE.into()), ..base },
            }
        })
        .collect()
}
