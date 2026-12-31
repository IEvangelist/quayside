//! When base images' versions reach their end of life, for the `base-end-of-life` check
//! (docs/specs/dockerfile-editor.md, "New checks"). The table is endoflife.date's, as it read on
//! `TAKEN`. Language runtimes and Alpine end when their own support does, and Ubuntu when its
//! standard support does, since Docker's images carry no ESM. Debian ends with Debian LTS, because
//! the official images keep getting LTS fixes; a release only LTS still fixes is worth a note.
//!
//! A tag says more than its version: `node:22-bullseye-slim` is Node.js 22 on Debian 11, and
//! `gcr.io/distroless/static-debian12` is Debian 12. Both parts are checked. The fix keeps the
//! image's variant (`alpine`, `slim`, `jre`, `apache`) and moves to the newest supported release,
//! leaving out the old distribution's name so the tag is one the publisher still makes.

use serde::Serialize;
use time::{Date, macros::date};

/// The day the table below was taken from endoflife.date.
pub const TAKEN: Date = date!(2026 - 12 - 31);

/// Today, by this computer's clock. Tests read the table's own day, so they don't age with it.
pub fn today() -> Date {
    if cfg!(test) { TAKEN } else { time::OffsetDateTime::now_utc().date() }
}

/// `2026-12-31`.
pub fn day(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// One release of a product, as endoflife.date lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cycle {
    pub version: &'static str,
    pub released: Date,
    /// The last day it gets security fixes; `None` until one is announced.
    pub eol: Option<Date>,
    /// Since when it's a long-term support release, for products that have them.
    pub lts: Option<Date>,
    /// The name tags use for it: `bookworm`, `noble`.
    pub codename: Option<&'static str>,
    /// Debian: the last day of regular security support, after which only Debian LTS fixes it.
    pub regular: Option<Date>,
}

impl Cycle {
    const fn new(version: &'static str, released: Date, eol: Option<Date>) -> Self {
        Self { version, released, eol, lts: None, codename: None, regular: None }
    }
    const fn lts(self, since: Date) -> Self {
        Self { lts: Some(since), ..self }
    }
    const fn codename(self, name: &'static str) -> Self {
        Self { codename: Some(name), ..self }
    }
    const fn regular(self, until: Date) -> Self {
        Self { regular: Some(until), ..self }
    }

    fn ended(&self, today: Date) -> bool {
        self.eol.is_some_and(|eol| eol < today)
    }

    fn supported(&self, today: Date) -> bool {
        self.released <= today && !self.ended(today)
    }
}

pub struct Product {
    pub name: &'static str,
    pub cycles: &'static [Cycle],
    /// Whether moving on means its newest long-term support release, where it has them.
    lts_first: bool,
}

impl Product {
    /// The release a version as tags write it belongs to: `16.20.2` is 16, `3.12.4` is 3.12, and
    /// .NET's `8.0` is 8. `3` alone names no release: that tag moves.
    fn cycle(&self, version: &str) -> Option<&'static Cycle> {
        self.cycles
            .iter()
            .filter(|c| version == c.version || version.strip_prefix(c.version).is_some_and(|rest| rest.starts_with('.')))
            .max_by_key(|c| c.version.len())
    }

    fn by_codename(&self, name: &str) -> Option<&'static Cycle> {
        self.cycles.iter().find(|c| c.codename == Some(name))
    }

    /// The newest release supported `today`: the newest long-term support release for products
    /// that have them, so Node.js moves to an LTS release rather than a six-month one.
    pub fn newest(&self, today: Date) -> Option<&'static Cycle> {
        let supported = || self.cycles.iter().filter(|c| c.supported(today));
        let lts = supported().filter(|c| c.lts.is_some_and(|since| since <= today)).max_by_key(|c| c.released);
        if self.lts_first && lts.is_some() {
            return lts;
        }
        supported().max_by_key(|c| c.released)
    }

    /// "Node.js 16", "Debian 12 (bookworm)", ".NET Core 3.1".
    pub fn release(&self, cycle: &Cycle) -> String {
        if self.name == ".NET" && cycle.version.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m < 5) {
            return format!(".NET Core {}", cycle.version);
        }
        match cycle.codename {
            Some(code) => format!("{} {} ({code})", self.name, cycle.version),
            None => format!("{} {}", self.name, cycle.version),
        }
    }
}

// The table, from https://endoflife.date/api/<product>.json on `TAKEN`, newest first.

const NODEJS: &[Cycle] = &[
    Cycle::new("26", date!(2026 - 05 - 05), Some(date!(2029 - 04 - 30))).lts(date!(2026 - 10 - 28)),
    Cycle::new("25", date!(2025 - 10 - 15), Some(date!(2026 - 06 - 01))),
    Cycle::new("24", date!(2025 - 05 - 06), Some(date!(2028 - 04 - 30))).lts(date!(2025 - 10 - 28)),
    Cycle::new("23", date!(2024 - 10 - 16), Some(date!(2025 - 06 - 01))),
    Cycle::new("22", date!(2024 - 04 - 24), Some(date!(2027 - 04 - 30))).lts(date!(2024 - 10 - 29)),
    Cycle::new("21", date!(2023 - 10 - 17), Some(date!(2024 - 06 - 01))),
    Cycle::new("20", date!(2023 - 04 - 18), Some(date!(2026 - 04 - 30))).lts(date!(2023 - 10 - 24)),
    Cycle::new("19", date!(2022 - 10 - 18), Some(date!(2023 - 06 - 01))),
    Cycle::new("18", date!(2022 - 04 - 19), Some(date!(2025 - 04 - 30))).lts(date!(2022 - 10 - 25)),
    Cycle::new("17", date!(2021 - 10 - 19), Some(date!(2022 - 06 - 01))),
    Cycle::new("16", date!(2021 - 04 - 20), Some(date!(2023 - 09 - 11))).lts(date!(2021 - 10 - 26)),
    Cycle::new("15", date!(2020 - 10 - 20), Some(date!(2021 - 06 - 01))),
    Cycle::new("14", date!(2020 - 04 - 21), Some(date!(2023 - 04 - 30))).lts(date!(2020 - 10 - 27)),
    Cycle::new("13", date!(2019 - 10 - 22), Some(date!(2020 - 06 - 01))),
    Cycle::new("12", date!(2019 - 04 - 23), Some(date!(2022 - 04 - 30))).lts(date!(2019 - 10 - 21)),
    Cycle::new("11", date!(2018 - 10 - 23), Some(date!(2019 - 06 - 30))),
    Cycle::new("10", date!(2018 - 04 - 24), Some(date!(2021 - 04 - 30))).lts(date!(2018 - 10 - 30)),
    Cycle::new("9", date!(2017 - 10 - 31), Some(date!(2018 - 06 - 30))),
    Cycle::new("8", date!(2017 - 05 - 30), Some(date!(2019 - 12 - 31))).lts(date!(2017 - 10 - 31)),
    Cycle::new("7", date!(2016 - 10 - 25), Some(date!(2017 - 06 - 30))),
    Cycle::new("6", date!(2016 - 04 - 26), Some(date!(2019 - 04 - 30))).lts(date!(2016 - 10 - 18)),
    Cycle::new("5", date!(2015 - 10 - 30), Some(date!(2016 - 06 - 30))),
    Cycle::new("4", date!(2015 - 09 - 09), Some(date!(2018 - 04 - 30))).lts(date!(2015 - 10 - 01)),
];

const PYTHON: &[Cycle] = &[
    Cycle::new("3.15", date!(2026 - 10 - 09), Some(date!(2031 - 10 - 31))),
    Cycle::new("3.14", date!(2025 - 10 - 07), Some(date!(2030 - 10 - 31))),
    Cycle::new("3.13", date!(2024 - 10 - 07), Some(date!(2029 - 10 - 31))),
    Cycle::new("3.12", date!(2023 - 10 - 02), Some(date!(2028 - 10 - 31))),
    Cycle::new("3.11", date!(2022 - 10 - 24), Some(date!(2027 - 10 - 31))),
    Cycle::new("3.10", date!(2021 - 10 - 04), Some(date!(2026 - 10 - 01))),
    Cycle::new("3.9", date!(2020 - 10 - 05), Some(date!(2025 - 10 - 31))),
    Cycle::new("3.8", date!(2019 - 10 - 14), Some(date!(2024 - 10 - 07))),
    Cycle::new("3.7", date!(2018 - 06 - 27), Some(date!(2023 - 06 - 27))),
    Cycle::new("3.6", date!(2016 - 12 - 23), Some(date!(2021 - 12 - 23))),
    Cycle::new("3.5", date!(2015 - 09 - 13), Some(date!(2020 - 09 - 30))),
    Cycle::new("3.4", date!(2014 - 03 - 16), Some(date!(2019 - 03 - 18))),
    Cycle::new("2.7", date!(2010 - 07 - 03), Some(date!(2020 - 01 - 01))),
];

const GO: &[Cycle] = &[
    Cycle::new("1.27", date!(2026 - 08 - 19), None),
    Cycle::new("1.26", date!(2026 - 02 - 10), None),
    Cycle::new("1.25", date!(2025 - 08 - 12), Some(date!(2026 - 08 - 19))),
    Cycle::new("1.24", date!(2025 - 02 - 11), Some(date!(2026 - 02 - 10))),
    Cycle::new("1.23", date!(2024 - 08 - 13), Some(date!(2025 - 08 - 12))),
    Cycle::new("1.22", date!(2024 - 02 - 06), Some(date!(2025 - 02 - 11))),
    Cycle::new("1.21", date!(2023 - 08 - 08), Some(date!(2024 - 08 - 13))),
    Cycle::new("1.20", date!(2023 - 02 - 01), Some(date!(2024 - 02 - 06))),
    Cycle::new("1.19", date!(2022 - 08 - 02), Some(date!(2023 - 09 - 06))),
    Cycle::new("1.18", date!(2022 - 03 - 15), Some(date!(2023 - 02 - 01))),
    Cycle::new("1.17", date!(2021 - 08 - 16), Some(date!(2022 - 08 - 02))),
    Cycle::new("1.16", date!(2021 - 02 - 16), Some(date!(2022 - 03 - 15))),
    Cycle::new("1.15", date!(2020 - 08 - 11), Some(date!(2021 - 08 - 16))),
    Cycle::new("1.14", date!(2020 - 02 - 25), Some(date!(2021 - 02 - 16))),
    Cycle::new("1.13", date!(2019 - 09 - 03), Some(date!(2020 - 08 - 11))),
    Cycle::new("1.12", date!(2019 - 02 - 25), Some(date!(2020 - 02 - 25))),
    Cycle::new("1.11", date!(2018 - 08 - 24), Some(date!(2019 - 09 - 03))),
    Cycle::new("1.10", date!(2018 - 02 - 16), Some(date!(2019 - 02 - 25))),
];

const DOTNET: &[Cycle] = &[
    Cycle::new("11", date!(2026 - 11 - 10), Some(date!(2028 - 11 - 14))),
    Cycle::new("10", date!(2025 - 11 - 11), Some(date!(2028 - 11 - 14))).lts(date!(2025 - 11 - 11)),
    Cycle::new("9", date!(2024 - 11 - 12), Some(date!(2026 - 11 - 10))),
    Cycle::new("8", date!(2023 - 11 - 14), Some(date!(2026 - 11 - 10))).lts(date!(2023 - 11 - 14)),
    Cycle::new("7", date!(2022 - 11 - 08), Some(date!(2024 - 05 - 14))),
    Cycle::new("6", date!(2021 - 11 - 08), Some(date!(2024 - 11 - 12))).lts(date!(2021 - 11 - 08)),
    Cycle::new("5", date!(2020 - 11 - 10), Some(date!(2022 - 05 - 10))),
    Cycle::new("3.1", date!(2019 - 12 - 03), Some(date!(2022 - 12 - 13))).lts(date!(2019 - 12 - 03)),
    Cycle::new("3.0", date!(2019 - 09 - 23), Some(date!(2020 - 03 - 03))),
    Cycle::new("2.2", date!(2018 - 12 - 04), Some(date!(2019 - 12 - 23))),
    Cycle::new("2.1", date!(2018 - 05 - 30), Some(date!(2021 - 08 - 21))).lts(date!(2018 - 05 - 30)),
];

const TEMURIN: &[Cycle] = &[
    Cycle::new("27", date!(2026 - 09 - 22), Some(date!(2027 - 03 - 09))),
    Cycle::new("26", date!(2026 - 03 - 23), Some(date!(2026 - 09 - 22))),
    Cycle::new("25", date!(2025 - 09 - 22), Some(date!(2033 - 09 - 30))).lts(date!(2025 - 09 - 22)),
    Cycle::new("24", date!(2025 - 03 - 20), Some(date!(2025 - 09 - 22))),
    Cycle::new("23", date!(2024 - 09 - 17), Some(date!(2025 - 03 - 18))),
    Cycle::new("22", date!(2024 - 03 - 20), Some(date!(2024 - 09 - 17))),
    Cycle::new("21", date!(2023 - 10 - 10), Some(date!(2031 - 09 - 30))).lts(date!(2023 - 10 - 10)),
    Cycle::new("20", date!(2023 - 03 - 23), Some(date!(2023 - 09 - 19))),
    Cycle::new("19", date!(2022 - 09 - 26), Some(date!(2023 - 03 - 31))),
    Cycle::new("18", date!(2022 - 03 - 24), Some(date!(2022 - 09 - 30))),
    Cycle::new("17", date!(2021 - 09 - 22), Some(date!(2029 - 01 - 31))).lts(date!(2021 - 09 - 22)),
    Cycle::new("11", date!(2021 - 08 - 01), Some(date!(2032 - 01 - 31))).lts(date!(2021 - 08 - 01)),
    Cycle::new("16", date!(2021 - 07 - 30), Some(date!(2021 - 09 - 30))),
    Cycle::new("8", date!(2021 - 07 - 29), Some(date!(2032 - 12 - 31))).lts(date!(2021 - 07 - 29)),
];

/// The `openjdk` image ships Oracle's OpenJDK builds, which end when the next release comes out.
const OPENJDK: &[Cycle] = &[
    Cycle::new("27", date!(2026 - 09 - 15), Some(date!(2027 - 03 - 09))),
    Cycle::new("26", date!(2026 - 03 - 17), Some(date!(2026 - 09 - 15))),
    Cycle::new("25", date!(2025 - 09 - 16), Some(date!(2026 - 03 - 17))),
    Cycle::new("24", date!(2025 - 03 - 18), Some(date!(2025 - 09 - 16))),
    Cycle::new("23", date!(2024 - 09 - 17), Some(date!(2025 - 03 - 18))),
    Cycle::new("22", date!(2024 - 03 - 19), Some(date!(2024 - 09 - 17))),
    Cycle::new("21", date!(2023 - 09 - 19), Some(date!(2024 - 03 - 19))),
    Cycle::new("20", date!(2023 - 03 - 21), Some(date!(2023 - 09 - 19))),
    Cycle::new("19", date!(2022 - 09 - 20), Some(date!(2023 - 03 - 21))),
    Cycle::new("18", date!(2022 - 03 - 22), Some(date!(2022 - 09 - 20))),
    Cycle::new("17", date!(2021 - 09 - 14), Some(date!(2022 - 03 - 22))),
    Cycle::new("16", date!(2021 - 03 - 16), Some(date!(2021 - 09 - 14))),
    Cycle::new("15", date!(2020 - 09 - 15), Some(date!(2021 - 03 - 16))),
    Cycle::new("14", date!(2020 - 03 - 17), Some(date!(2020 - 09 - 16))),
    Cycle::new("13", date!(2019 - 09 - 17), Some(date!(2020 - 03 - 17))),
    Cycle::new("12", date!(2019 - 03 - 19), Some(date!(2019 - 09 - 17))),
    Cycle::new("11", date!(2018 - 09 - 25), Some(date!(2019 - 03 - 19))),
    Cycle::new("10", date!(2018 - 03 - 20), Some(date!(2018 - 09 - 25))),
    Cycle::new("9", date!(2017 - 09 - 21), Some(date!(2018 - 03 - 20))),
];

const PHP: &[Cycle] = &[
    Cycle::new("8.6", date!(2026 - 11 - 19), Some(date!(2030 - 12 - 31))),
    Cycle::new("8.5", date!(2025 - 11 - 20), Some(date!(2029 - 12 - 31))),
    Cycle::new("8.4", date!(2024 - 11 - 21), Some(date!(2028 - 12 - 31))),
    Cycle::new("8.3", date!(2023 - 11 - 23), Some(date!(2027 - 12 - 31))),
    Cycle::new("8.2", date!(2022 - 12 - 08), Some(date!(2026 - 12 - 31))),
    Cycle::new("8.1", date!(2021 - 11 - 25), Some(date!(2025 - 12 - 31))),
    Cycle::new("8.0", date!(2020 - 11 - 26), Some(date!(2023 - 11 - 26))),
    Cycle::new("7.4", date!(2019 - 11 - 28), Some(date!(2022 - 11 - 28))),
    Cycle::new("7.3", date!(2018 - 12 - 06), Some(date!(2021 - 12 - 06))),
    Cycle::new("7.2", date!(2017 - 11 - 30), Some(date!(2020 - 11 - 30))),
    Cycle::new("7.1", date!(2016 - 12 - 01), Some(date!(2019 - 12 - 01))),
    Cycle::new("7.0", date!(2015 - 12 - 03), Some(date!(2019 - 01 - 10))),
    Cycle::new("5.6", date!(2014 - 08 - 28), Some(date!(2018 - 12 - 31))),
];

const RUBY: &[Cycle] = &[
    Cycle::new("4.1", date!(2026 - 12 - 25), Some(date!(2030 - 03 - 31))),
    Cycle::new("4.0", date!(2025 - 12 - 25), Some(date!(2029 - 03 - 31))),
    Cycle::new("3.4", date!(2024 - 12 - 24), Some(date!(2028 - 03 - 31))),
    Cycle::new("3.3", date!(2023 - 12 - 25), Some(date!(2027 - 03 - 31))),
    Cycle::new("3.2", date!(2022 - 12 - 25), Some(date!(2026 - 04 - 01))),
    Cycle::new("3.1", date!(2021 - 12 - 25), Some(date!(2025 - 03 - 26))),
    Cycle::new("3.0", date!(2020 - 12 - 25), Some(date!(2024 - 04 - 23))),
    Cycle::new("2.7", date!(2019 - 12 - 25), Some(date!(2023 - 03 - 31))),
    Cycle::new("2.6", date!(2018 - 12 - 25), Some(date!(2022 - 03 - 31))),
    Cycle::new("2.5", date!(2017 - 12 - 25), Some(date!(2021 - 03 - 31))),
    Cycle::new("2.4", date!(2016 - 12 - 23), Some(date!(2020 - 03 - 31))),
];

/// Ends with Debian LTS (endoflife.date's `eol`); `regular` is endoflife.date's `support`.
const DEBIAN: &[Cycle] = &[
    Cycle::new("13", date!(2025 - 08 - 09), Some(date!(2030 - 06 - 30))).codename("trixie").regular(date!(2028 - 08 - 09)),
    Cycle::new("12", date!(2023 - 06 - 10), Some(date!(2028 - 06 - 30))).codename("bookworm").regular(date!(2026 - 07 - 11)),
    Cycle::new("11", date!(2021 - 08 - 14), Some(date!(2026 - 08 - 31))).codename("bullseye").regular(date!(2024 - 08 - 14)),
    Cycle::new("10", date!(2019 - 07 - 06), Some(date!(2024 - 06 - 30))).codename("buster").regular(date!(2022 - 09 - 10)),
    Cycle::new("9", date!(2017 - 06 - 17), Some(date!(2022 - 07 - 01))).codename("stretch").regular(date!(2020 - 07 - 18)),
    Cycle::new("8", date!(2015 - 04 - 25), Some(date!(2020 - 06 - 30))).codename("jessie").regular(date!(2018 - 06 - 17)),
    Cycle::new("7", date!(2013 - 05 - 04), Some(date!(2018 - 05 - 31))).codename("wheezy").regular(date!(2016 - 04 - 25)),
];

/// Ends with standard support: Docker's Ubuntu images carry no ESM.
const UBUNTU: &[Cycle] = &[
    Cycle::new("26.10", date!(2026 - 10 - 15), Some(date!(2027 - 07 - 15))).codename("stonking"),
    Cycle::new("26.04", date!(2026 - 04 - 23), Some(date!(2031 - 05 - 29))).lts(date!(2026 - 04 - 23)).codename("resolute"),
    Cycle::new("25.10", date!(2025 - 10 - 09), Some(date!(2026 - 07 - 09))).codename("questing"),
    Cycle::new("25.04", date!(2025 - 04 - 17), Some(date!(2026 - 01 - 15))).codename("plucky"),
    Cycle::new("24.10", date!(2024 - 10 - 10), Some(date!(2025 - 07 - 10))).codename("oracular"),
    Cycle::new("24.04", date!(2024 - 04 - 25), Some(date!(2029 - 05 - 31))).lts(date!(2024 - 04 - 25)).codename("noble"),
    Cycle::new("23.10", date!(2023 - 10 - 12), Some(date!(2024 - 07 - 12))).codename("mantic"),
    Cycle::new("23.04", date!(2023 - 04 - 20), Some(date!(2024 - 01 - 20))).codename("lunar"),
    Cycle::new("22.10", date!(2022 - 10 - 20), Some(date!(2023 - 07 - 20))).codename("kinetic"),
    Cycle::new("22.04", date!(2022 - 04 - 21), Some(date!(2027 - 06 - 01))).lts(date!(2022 - 04 - 21)).codename("jammy"),
    Cycle::new("21.10", date!(2021 - 10 - 14), Some(date!(2022 - 07 - 14))).codename("impish"),
    Cycle::new("21.04", date!(2021 - 04 - 22), Some(date!(2022 - 01 - 20))).codename("hirsute"),
    Cycle::new("20.10", date!(2020 - 10 - 22), Some(date!(2021 - 07 - 22))).codename("groovy"),
    Cycle::new("20.04", date!(2020 - 04 - 23), Some(date!(2025 - 05 - 31))).lts(date!(2020 - 04 - 23)).codename("focal"),
    Cycle::new("19.10", date!(2019 - 10 - 17), Some(date!(2020 - 07 - 06))).codename("eoan"),
    Cycle::new("19.04", date!(2019 - 04 - 18), Some(date!(2020 - 01 - 23))).codename("disco"),
    Cycle::new("18.10", date!(2018 - 10 - 18), Some(date!(2019 - 07 - 18))).codename("cosmic"),
    Cycle::new("18.04", date!(2018 - 04 - 26), Some(date!(2023 - 05 - 31))).lts(date!(2018 - 04 - 26)).codename("bionic"),
    Cycle::new("16.04", date!(2016 - 04 - 21), Some(date!(2021 - 04 - 02))).lts(date!(2016 - 04 - 21)).codename("xenial"),
    Cycle::new("14.04", date!(2014 - 04 - 17), Some(date!(2019 - 04 - 02))).lts(date!(2014 - 04 - 17)).codename("trusty"),
];

const ALPINE: &[Cycle] = &[
    Cycle::new("3.25", date!(2026 - 12 - 03), Some(date!(2028 - 11 - 01))),
    Cycle::new("3.24", date!(2026 - 06 - 09), Some(date!(2028 - 06 - 01))),
    Cycle::new("3.23", date!(2025 - 12 - 04), Some(date!(2027 - 11 - 01))),
    Cycle::new("3.22", date!(2025 - 05 - 30), Some(date!(2027 - 05 - 01))),
    Cycle::new("3.21", date!(2024 - 12 - 05), Some(date!(2026 - 11 - 01))),
    Cycle::new("3.20", date!(2024 - 05 - 22), Some(date!(2026 - 04 - 01))),
    Cycle::new("3.19", date!(2023 - 12 - 07), Some(date!(2025 - 11 - 01))),
    Cycle::new("3.18", date!(2023 - 05 - 09), Some(date!(2025 - 05 - 09))),
    Cycle::new("3.17", date!(2022 - 11 - 22), Some(date!(2024 - 11 - 22))),
    Cycle::new("3.16", date!(2022 - 05 - 23), Some(date!(2024 - 05 - 23))),
    Cycle::new("3.15", date!(2021 - 11 - 24), Some(date!(2023 - 11 - 01))),
    Cycle::new("3.14", date!(2021 - 06 - 15), Some(date!(2023 - 05 - 01))),
    Cycle::new("3.13", date!(2021 - 01 - 14), Some(date!(2022 - 11 - 01))),
    Cycle::new("3.12", date!(2020 - 05 - 29), Some(date!(2022 - 05 - 01))),
    Cycle::new("3.11", date!(2019 - 12 - 19), Some(date!(2021 - 11 - 01))),
    Cycle::new("3.10", date!(2019 - 06 - 19), Some(date!(2021 - 05 - 01))),
    Cycle::new("3.9", date!(2019 - 01 - 29), Some(date!(2020 - 11 - 01))),
    Cycle::new("3.8", date!(2018 - 06 - 26), Some(date!(2020 - 05 - 01))),
];

static NODE_PRODUCT: Product = Product { name: "Node.js", cycles: NODEJS, lts_first: true };
static PYTHON_PRODUCT: Product = Product { name: "Python", cycles: PYTHON, lts_first: false };
static GO_PRODUCT: Product = Product { name: "Go", cycles: GO, lts_first: false };
static DOTNET_PRODUCT: Product = Product { name: ".NET", cycles: DOTNET, lts_first: true };
static TEMURIN_PRODUCT: Product = Product { name: "Eclipse Temurin", cycles: TEMURIN, lts_first: true };
static OPENJDK_PRODUCT: Product = Product { name: "OpenJDK", cycles: OPENJDK, lts_first: false };
static PHP_PRODUCT: Product = Product { name: "PHP", cycles: PHP, lts_first: false };
static RUBY_PRODUCT: Product = Product { name: "Ruby", cycles: RUBY, lts_first: false };
static DEBIAN_PRODUCT: Product = Product { name: "Debian", cycles: DEBIAN, lts_first: false };
static UBUNTU_PRODUCT: Product = Product { name: "Ubuntu", cycles: UBUNTU, lts_first: true };
static ALPINE_PRODUCT: Product = Product { name: "Alpine", cycles: ALPINE, lts_first: false };

/// Every product in the table, for tests that hold the table to its promises.
#[cfg(test)]
pub fn products() -> [&'static Product; 11] {
    [
        &NODE_PRODUCT,
        &PYTHON_PRODUCT,
        &GO_PRODUCT,
        &DOTNET_PRODUCT,
        &TEMURIN_PRODUCT,
        &OPENJDK_PRODUCT,
        &PHP_PRODUCT,
        &RUBY_PRODUCT,
        &DEBIAN_PRODUCT,
        &UBUNTU_PRODUCT,
        &ALPINE_PRODUCT,
    ]
}

/// Node.js's release names, which its images also use as tags (`node:gallium-alpine`).
const NODE_CODENAMES: [(&str, &str); 11] = [
    ("argon", "4"),
    ("boron", "6"),
    ("carbon", "8"),
    ("dubnium", "10"),
    ("erbium", "12"),
    ("fermium", "14"),
    ("gallium", "16"),
    ("hydrogen", "18"),
    ("iron", "20"),
    ("jod", "22"),
    ("krypton", "24"),
];

/// Where Docker Hub's official images are found: Docker Hub itself and its public mirrors.
const OFFICIAL: [&str; 9] = [
    "",
    "library/",
    "docker.io/",
    "docker.io/library/",
    "index.docker.io/",
    "index.docker.io/library/",
    "registry-1.docker.io/library/",
    "public.ecr.aws/docker/library/",
    "mirror.gcr.io/library/",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Node,
    Python,
    Go,
    Php,
    Ruby,
    Temurin,
    OpenJdk,
    DotNet,
    Debian,
    Ubuntu,
    Alpine,
    /// Another official image, whose tag can still name the distribution it's built on.
    Official,
    Distroless,
}

impl Family {
    fn runtime(self) -> Option<&'static Product> {
        Some(match self {
            Family::Node => &NODE_PRODUCT,
            Family::Python => &PYTHON_PRODUCT,
            Family::Go => &GO_PRODUCT,
            Family::Php => &PHP_PRODUCT,
            Family::Ruby => &RUBY_PRODUCT,
            Family::Temurin => &TEMURIN_PRODUCT,
            Family::OpenJdk => &OPENJDK_PRODUCT,
            Family::DotNet => &DOTNET_PRODUCT,
            _ => return None,
        })
    }

    /// The operating system the image is, rather than one it's built on.
    fn os(self) -> Option<&'static Product> {
        Some(match self {
            Family::Debian => &DEBIAN_PRODUCT,
            Family::Ubuntu => &UBUNTU_PRODUCT,
            Family::Alpine => &ALPINE_PRODUCT,
            _ => return None,
        })
    }

    /// Words a tag of this family uses for its variants, which the fix keeps.
    fn variants(self) -> &'static [&'static str] {
        match self {
            Family::Node | Family::Python | Family::Ruby => &["alpine", "slim"],
            Family::Go => &["alpine"],
            Family::Php => &["apache", "fpm", "cli", "zts", "alpine"],
            Family::Temurin | Family::OpenJdk => &["jdk", "jre", "alpine"],
            Family::DotNet => &["alpine", "chiseled", "extra"],
            _ => &[],
        }
    }
}

/// `docker.io/library/node:16-alpine@sha256:…` in its parts.
struct Reference<'a> {
    /// The registry and namespace before the repository's own name, with their `/`.
    prefix: &'a str,
    name: &'a str,
    tag: Option<&'a str>,
}

fn reference(image: &str) -> Reference<'_> {
    let named = image.split('@').next().unwrap_or(image);
    let slash = named.rfind('/').map_or(0, |i| i + 1);
    let (path, tag) = match named[slash..].rfind(':') {
        Some(c) => (&named[..slash + c], Some(&named[slash + c + 1..])),
        None => (named, None),
    };
    let short = path.rfind('/').map_or(0, |i| i + 1);
    Reference { prefix: &path[..short], name: &path[short..], tag }
}

fn family(r: &Reference<'_>) -> Option<Family> {
    if OFFICIAL.contains(&r.prefix) {
        return Some(match r.name {
            "node" => Family::Node,
            "python" => Family::Python,
            "golang" => Family::Go,
            "php" => Family::Php,
            "ruby" => Family::Ruby,
            "eclipse-temurin" => Family::Temurin,
            "openjdk" => Family::OpenJdk,
            "debian" => Family::Debian,
            "ubuntu" => Family::Ubuntu,
            "alpine" => Family::Alpine,
            _ => Family::Official,
        });
    }
    if matches!(r.prefix, "mcr.microsoft.com/dotnet/" | "mcr.microsoft.com/dotnet/core/") && matches!(r.name, "sdk" | "aspnet" | "runtime" | "runtime-deps") {
        return Some(Family::DotNet);
    }
    (r.prefix == "gcr.io/distroless/").then_some(Family::Distroless)
}

/// The leading version in a tag's first word: `16.20.2`, Temurin's `8u402` (8) or `17.0.9_9`.
fn leading_version(word: &str) -> &str {
    let end = word.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(word.len());
    word[..end].trim_end_matches('.')
}

fn runtime_cycle(family: Family, product: &'static Product, word: &str) -> Option<&'static Cycle> {
    if family == Family::Node
        && let Some((_, version)) = NODE_CODENAMES.iter().find(|(name, _)| *name == word)
    {
        return product.cycle(version);
    }
    let version = leading_version(word);
    if version.is_empty() { None } else { product.cycle(version) }
}

/// A word naming the distribution an image is built on: a Debian or Ubuntu codename, or Alpine
/// with its version (`alpine3.19`).
fn distro_word(word: &str) -> Option<(&'static Product, &'static Cycle)> {
    if let Some(c) = DEBIAN_PRODUCT.by_codename(word) {
        return Some((&DEBIAN_PRODUCT, c));
    }
    if let Some(c) = UBUNTU_PRODUCT.by_codename(word) {
        return Some((&UBUNTU_PRODUCT, c));
    }
    let version = word.strip_prefix("alpine").filter(|v| !v.is_empty())?;
    ALPINE_PRODUCT.cycle(version).map(|c| (&ALPINE_PRODUCT, c))
}

/// Where a release is in its life on `today`, when that's worth a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Security fixes stopped after this day.
    Ended(Date),
    /// Regular security support stopped after `regular`; Debian LTS fixes it until `until`.
    LongTerm { regular: Date, until: Date },
}

fn stage(cycle: &Cycle, today: Date) -> Option<Stage> {
    match (cycle.eol, cycle.regular) {
        (Some(eol), _) if eol < today => Some(Stage::Ended(eol)),
        (Some(until), Some(regular)) if regular < today => Some(Stage::LongTerm { regular, until }),
        _ => None,
    }
}

/// What the check finds about one base image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The release it's about: "Node.js 16", "Debian 11 (bullseye)".
    pub release: String,
    /// Whether that release is the distribution the image is built on, rather than the image's own.
    pub underneath: bool,
    pub stage: Stage,
    /// The distribution under an ended runtime, when it ended too: "Debian 10 (buster)" and the day.
    pub also: Option<(String, Date)>,
    /// The supported release a fix moves to: "Node.js 26", "Debian 13 (trixie)".
    pub newest: Option<String>,
    /// The image the fix writes, when Quayside knows a tag the publisher makes for it.
    pub replacement: Option<String>,
}

/// Whether `image`'s release, or the distribution under it, is past its end of life on `today`.
pub fn check(image: &str, today: Date) -> Option<Verdict> {
    let r = reference(image.trim());
    let family = family(&r)?;
    if family == Family::Distroless {
        return distroless(&r, today);
    }
    let tag = r.tag?;
    let words: Vec<&str> = tag.split('-').collect();
    // The distribution: the image itself (`debian:11`), or a word in its tag (`node:22-bullseye`).
    let os = match family.os() {
        Some(product) => {
            let word = words[0];
            product
                .by_codename(word)
                .or_else(|| product.cycle(leading_version(word)).filter(|_| word.starts_with(|c: char| c.is_ascii_digit())))
                .map(|c| (0, product, c))
        }
        None => words.iter().enumerate().find_map(|(i, w)| distro_word(w).map(|(p, c)| (i, p, c))),
    };
    let os_stage = os.and_then(|(i, product, cycle)| stage(cycle, today).map(|s| (i, product, cycle, s)));

    if let Some(product) = family.runtime()
        && let Some(cycle) = runtime_cycle(family, product, words[0])
        && let Some(Stage::Ended(day)) = stage(cycle, today)
    {
        // The `openjdk` image is deprecated; Eclipse Temurin is the maintained build of the same JDK.
        let target = if family == Family::OpenJdk { &TEMURIN_PRODUCT } else { product };
        let newest = target.newest(today);
        return Some(Verdict {
            release: product.release(cycle),
            underneath: false,
            stage: Stage::Ended(day),
            also: os_stage.and_then(|(_, p, c, s)| match s {
                Stage::Ended(on) => Some((p.release(c), on)),
                Stage::LongTerm { .. } => None,
            }),
            newest: newest.map(|n| target.release(n)),
            replacement: newest.and_then(|n| upgraded(&r, family, n, &words)),
        });
    }

    let (at, product, cycle, stage) = os_stage?;
    let newest = product.newest(today);
    Some(Verdict {
        release: product.release(cycle),
        underneath: family.os().is_none(),
        stage,
        also: None,
        newest: newest.map(|n| product.release(n)),
        replacement: newest.and_then(|n| moved_os(&r, family, &words, at, n)),
    })
}

/// The same image on the newest supported release, keeping its variant. `None` when the tag has
/// words Quayside can't carry over, such as a Windows base, so it can't be sure the tag exists.
fn upgraded(r: &Reference<'_>, family: Family, to: &Cycle, words: &[&str]) -> Option<String> {
    let mut keep: Vec<&str> = Vec::new();
    for &word in &words[1..] {
        let word = if word.starts_with("alpine") { "alpine" } else { word };
        if distro_word(word).is_some() || (matches!(family, Family::DotNet | Family::OpenJdk) && word == "slim") {
            continue;
        }
        // Temurin's build numbers: `8u402-b06-jdk`.
        if word.strip_prefix('b').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        if !family.variants().contains(&word) {
            return None;
        }
        if !keep.contains(&word) {
            keep.push(word);
        }
    }
    let (prefix, name, version) = match family {
        Family::OpenJdk => (r.prefix, "eclipse-temurin", to.version.to_string()),
        Family::DotNet => ("mcr.microsoft.com/dotnet/", r.name, if to.version.contains('.') { to.version.to_string() } else { format!("{}.0", to.version) }),
        _ => (r.prefix, r.name, to.version.to_string()),
    };
    let tag = if family == Family::DotNet {
        match (keep.contains(&"chiseled"), keep.contains(&"alpine"), keep.contains(&"extra")) {
            (true, false, extra) => format!("{version}-noble-chiseled{}", if extra { "-extra" } else { "" }),
            (false, true, false) => format!("{version}-alpine"),
            (false, false, false) => version,
            _ => return None,
        }
    } else {
        std::iter::once(version.as_str()).chain(keep).collect::<Vec<_>>().join("-")
    };
    Some(format!("{prefix}{name}:{tag}"))
}

/// The same image on a supported distribution. The distribution's own image moves to the newest
/// release, written as its tag was (`bullseye` becomes `trixie`, `11` becomes `13`). Another image
/// drops the distribution's name, so it gets the one its publisher builds on now, except when the
/// name leads the tag (`golang:bullseye`), where it becomes the newest one.
fn moved_os(r: &Reference<'_>, family: Family, words: &[&str], at: usize, to: &Cycle) -> Option<String> {
    let dated = |w: &str| w.len() == 8 && w.chars().all(|c| c.is_ascii_digit());
    let mut out: Vec<String> = Vec::new();
    for (i, &word) in words.iter().enumerate() {
        if i != at {
            if !(family.os().is_some() && dated(word)) {
                out.push(word.to_string());
            }
            continue;
        }
        let named = word.starts_with(|c: char| c.is_ascii_alphabetic());
        if word.starts_with("alpine") && family.os().is_none() {
            out.push("alpine".into());
        } else if family.os().is_some() || i == 0 {
            out.push(if named { to.codename.unwrap_or(to.version).to_string() } else { to.version.to_string() });
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(format!("{}{}:{}", r.prefix, r.name, out.join("-")))
}

/// Distroless images name their Debian release, and Node.js's, in the image's name:
/// `gcr.io/distroless/nodejs20-debian12`.
fn distroless(r: &Reference<'_>, today: Date) -> Option<Verdict> {
    let (stem, debian) = r.name.rsplit_once("-debian")?;
    let os = DEBIAN_PRODUCT.cycle(debian)?;
    let os_stage = stage(os, today);
    if let Some(node) = stem.strip_prefix("nodejs").and_then(|v| NODE_PRODUCT.cycle(v))
        && let Some(Stage::Ended(day)) = stage(node, today)
    {
        return Some(Verdict {
            release: NODE_PRODUCT.release(node),
            underneath: false,
            stage: Stage::Ended(day),
            also: match os_stage {
                Some(Stage::Ended(on)) => Some((DEBIAN_PRODUCT.release(os), on)),
                _ => None,
            },
            newest: NODE_PRODUCT.newest(today).map(|n| NODE_PRODUCT.release(n)),
            replacement: None,
        });
    }
    let stage = os_stage?;
    let newest = DEBIAN_PRODUCT.newest(today);
    // The images distroless makes for every Debian release; the language ones come and go.
    let general = matches!(stem, "static" | "base" | "base-nossl" | "cc");
    Some(Verdict {
        release: DEBIAN_PRODUCT.release(os),
        underneath: true,
        stage,
        also: None,
        newest: newest.map(|n| DEBIAN_PRODUCT.release(n)),
        replacement: newest
            .filter(|_| general)
            .map(|n| format!("{}{stem}-debian{}{}", r.prefix, n.version, r.tag.map(|t| format!(":{t}")).unwrap_or_default())),
    })
}

/// A base image's place in its life, for the Security panel: when support ends, or ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    /// "Node.js 22", "Debian 12 (bookworm)".
    pub release: String,
    /// The last day of security fixes, `2027-04-30`; `None` until one is announced.
    pub until: Option<String>,
    pub ended: bool,
    /// Debian's regular security support, when it ends before Debian LTS does.
    pub regular_until: Option<String>,
    /// Whether the release is the distribution the image is built on.
    pub underneath: bool,
}

/// What the table knows about `image`: its release, and the distribution its tag names, each with
/// when its support ends. Empty for images the table doesn't cover.
pub fn lifecycle(image: &str, today: Date) -> Vec<Lifecycle> {
    let r = reference(image.trim());
    let Some(family) = family(&r) else { return Vec::new() };
    let entry = |product: &Product, cycle: &Cycle, underneath: bool| Lifecycle {
        release: product.release(cycle),
        until: cycle.eol.map(day),
        ended: cycle.ended(today),
        regular_until: cycle.regular.filter(|regular| Some(*regular) != cycle.eol).map(day),
        underneath,
    };
    let mut out = Vec::new();
    if family == Family::Distroless {
        let Some((stem, debian)) = r.name.rsplit_once("-debian") else { return out };
        if let Some(node) = stem.strip_prefix("nodejs").and_then(|v| NODE_PRODUCT.cycle(v)) {
            out.push(entry(&NODE_PRODUCT, node, false));
        }
        if let Some(os) = DEBIAN_PRODUCT.cycle(debian) {
            out.push(entry(&DEBIAN_PRODUCT, os, true));
        }
        return out;
    }
    let Some(tag) = r.tag else { return out };
    let words: Vec<&str> = tag.split('-').collect();
    if let Some(product) = family.runtime()
        && let Some(cycle) = runtime_cycle(family, product, words[0])
    {
        out.push(entry(product, cycle, false));
    }
    match family.os() {
        Some(product) => {
            let word = words[0];
            if let Some(cycle) =
                product.by_codename(word).or_else(|| product.cycle(leading_version(word)).filter(|_| word.starts_with(|c: char| c.is_ascii_digit())))
            {
                out.push(entry(product, cycle, false));
            }
        }
        None => {
            if let Some((product, cycle)) = words.iter().find_map(|w| distro_word(w)) {
                out.push(entry(product, cycle, true));
            }
        }
    }
    out
}

/// What the Security panel shows for a base image: each part's lifecycle, and how fresh the table is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseLifecycle {
    pub image: String,
    pub parts: Vec<Lifecycle>,
    /// The day the table was taken from endoflife.date.
    pub taken: String,
}

/// When an image's release, and the distribution its tag names, stop getting security fixes. It
/// reads the table Quayside ships with, so it reaches no engine and no network.
#[crate::telemetry::command]
pub fn craft_base_lifecycle(image: String) -> crate::engine::error::EngineResult<BaseLifecycle> {
    let image = image.trim();
    if image.is_empty() || image.len() > 300 || image.chars().any(char::is_whitespace) {
        return Err(crate::engine::error::EngineError::InvalidInput("Name an image, such as node:22-slim.".into()));
    }
    Ok(BaseLifecycle { image: image.to_string(), parts: lifecycle(image, today()), taken: day(TAKEN) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(image: &str) -> Verdict {
        check(image, TAKEN).unwrap_or_else(|| panic!("{image} should be past its end of life"))
    }

    fn fixed(image: &str) -> Option<String> {
        found(image).replacement
    }

    #[test]
    fn the_tables_dates_hold_together() {
        for p in products() {
            assert!(!p.cycles.is_empty(), "{}", p.name);
            for c in p.cycles {
                if let Some(eol) = c.eol {
                    assert!(eol > c.released, "{} {} ends before it starts", p.name, c.version);
                }
                if let (Some(regular), Some(eol)) = (c.regular, c.eol) {
                    assert!(regular <= eol, "{} {}: regular support outlasts LTS", p.name, c.version);
                }
                assert!(c.released <= TAKEN, "{} {} is released after the table was taken", p.name, c.version);
            }
            let mut versions: Vec<&str> = p.cycles.iter().map(|c| c.version).collect();
            versions.sort_unstable();
            versions.dedup();
            assert_eq!(versions.len(), p.cycles.len(), "{} lists a release twice", p.name);
        }
    }

    #[test]
    fn every_fix_names_a_supported_release() {
        for p in products() {
            let newest = p.newest(TAKEN).unwrap_or_else(|| panic!("{} has a supported release on {}", p.name, day(TAKEN)));
            assert!(newest.supported(TAKEN), "{} {}", p.name, newest.version);
            assert!(stage(newest, TAKEN).is_none(), "{} {} needs no finding of its own", p.name, newest.version);
        }
        assert_eq!(NODE_PRODUCT.newest(TAKEN).unwrap().version, "26", "Node.js moves to its newest LTS release");
        assert_eq!(DOTNET_PRODUCT.newest(TAKEN).unwrap().version, "10", ".NET 11 is a standard-term release, so 10 is the one to move to");
        assert_eq!(TEMURIN_PRODUCT.newest(TAKEN).unwrap().version, "25");
        assert_eq!(UBUNTU_PRODUCT.newest(TAKEN).unwrap().version, "26.04");
        assert_eq!(DEBIAN_PRODUCT.newest(TAKEN).unwrap().version, "13");
        assert_eq!(PYTHON_PRODUCT.newest(TAKEN).unwrap().version, "3.15");
        assert_eq!(GO_PRODUCT.newest(TAKEN).unwrap().version, "1.27");
        assert_eq!(ALPINE_PRODUCT.newest(TAKEN).unwrap().version, "3.25");
        for (image, to) in [
            ("node:16-alpine", "node:26-alpine"),
            ("python:3.8-slim", "python:3.15-slim"),
            ("golang:1.20-alpine3.18", "golang:1.27-alpine"),
            ("php:8.1-apache", "php:8.6-apache"),
            ("ruby:3.2-slim-bookworm", "ruby:4.1-slim"),
            ("eclipse-temurin:22-jre-alpine", "eclipse-temurin:25-jre-alpine"),
            ("mcr.microsoft.com/dotnet/aspnet:8.0", "mcr.microsoft.com/dotnet/aspnet:10.0"),
            ("ubuntu:20.04", "ubuntu:26.04"),
            ("debian:bullseye-slim", "debian:trixie-slim"),
            ("alpine:3.18", "alpine:3.25"),
        ] {
            let after = fixed(image).unwrap_or_else(|| panic!("{image} has a fix"));
            assert_eq!(after, to, "{image}");
            assert!(check(&after, TAKEN).is_none(), "{after}, the fix for {image}, is supported");
        }
    }

    #[test]
    fn runtimes_past_their_end() {
        let v = found("node:16-alpine");
        assert_eq!(v.release, "Node.js 16");
        assert_eq!(v.stage, Stage::Ended(date!(2023 - 09 - 11)));
        assert_eq!(v.newest.as_deref(), Some("Node.js 26"));
        assert_eq!(fixed("node:gallium-alpine3.16").as_deref(), Some("node:26-alpine"), "a codename is its version");
        assert_eq!(fixed("docker.io/library/node:20.11.1-bookworm-slim").as_deref(), Some("docker.io/library/node:26-slim"));
        assert_eq!(fixed("node:16@sha256:0123").as_deref(), Some("node:26"), "the old digest goes with the old tag");
        assert_eq!(fixed("python:3.10-windowsservercore-ltsc2022"), None, "a Windows variant Quayside can't carry over gets no fix");
        assert_eq!(found("python:3.10-windowsservercore-ltsc2022").release, "Python 3.10");
        let temurin = found("eclipse-temurin:8u402-b06-jdk-focal");
        assert_eq!((temurin.release.as_str(), temurin.underneath), ("Ubuntu 20.04 (focal)", true), "Temurin 8 is supported; the Ubuntu under it isn't");
        assert_eq!(temurin.replacement.as_deref(), Some("eclipse-temurin:8u402-b06-jdk"));
        assert_eq!(check("eclipse-temurin:11.0.21_9-jre-alpine", TAKEN), None, "Temurin 11 and Alpine's default are both supported");
        assert_eq!(fixed("openjdk:17-jdk-slim").as_deref(), Some("eclipse-temurin:25-jdk"), "openjdk moves to Temurin");
        assert_eq!(found("openjdk:17-jdk-slim").newest.as_deref(), Some("Eclipse Temurin 25"));
        assert_eq!(fixed("mcr.microsoft.com/dotnet/core/sdk:3.1").as_deref(), Some("mcr.microsoft.com/dotnet/sdk:10.0"));
        assert_eq!(found("mcr.microsoft.com/dotnet/core/sdk:3.1").release, ".NET Core 3.1");
        assert_eq!(fixed("mcr.microsoft.com/dotnet/aspnet:8.0-jammy-chiseled").as_deref(), Some("mcr.microsoft.com/dotnet/aspnet:10.0-noble-chiseled"));
        assert_eq!(fixed("mcr.microsoft.com/dotnet/runtime:6.0-bullseye-slim").as_deref(), Some("mcr.microsoft.com/dotnet/runtime:10.0"));
        let both = found("node:16-buster-slim");
        assert_eq!(both.also, Some(("Debian 10 (buster)".to_string(), date!(2024 - 06 - 30))));
    }

    #[test]
    fn distributions_past_their_end() {
        let v = found("node:22-bullseye");
        assert_eq!((v.release.as_str(), v.underneath, v.stage), ("Debian 11 (bullseye)", true, Stage::Ended(date!(2026 - 08 - 31))));
        assert_eq!(v.replacement.as_deref(), Some("node:22"));
        assert_eq!(fixed("rust:1-bullseye").as_deref(), Some("rust:1"));
        assert_eq!(fixed("golang:bullseye").as_deref(), Some("golang:trixie"), "a codename that leads the tag becomes the newest one");
        assert_eq!(fixed("python:3.12-alpine3.19").as_deref(), Some("python:3.12-alpine"));
        assert_eq!(fixed("nginx:1.27-alpine3.20").as_deref(), Some("nginx:1.27-alpine"));
        assert_eq!(fixed("eclipse-temurin:17-jdk-focal").as_deref(), Some("eclipse-temurin:17-jdk"));
        assert_eq!(fixed("debian:11").as_deref(), Some("debian:13"));
        assert_eq!(fixed("debian:buster-20240612-slim").as_deref(), Some("debian:trixie-slim"));
        assert_eq!(fixed("ubuntu:focal-20240530").as_deref(), Some("ubuntu:resolute"));
        assert_eq!(found("ubuntu:20.04").release, "Ubuntu 20.04 (focal)");
        assert_eq!(fixed("gcr.io/distroless/static-debian11:nonroot").as_deref(), Some("gcr.io/distroless/static-debian13:nonroot"));
        assert_eq!(found("gcr.io/distroless/nodejs18-debian11").release, "Node.js 18");
        assert_eq!(fixed("gcr.io/distroless/nodejs18-debian11"), None, "distroless makes Node.js images for some releases only");
    }

    #[test]
    fn debian_in_long_term_support_is_a_note() {
        for image in ["debian:12-slim", "debian:bookworm", "python:3.12-slim-bookworm", "rust:1-bookworm", "gcr.io/distroless/static-debian12"] {
            let v = found(image);
            assert_eq!(v.stage, Stage::LongTerm { regular: date!(2026 - 07 - 11), until: date!(2028 - 06 - 30) }, "{image}");
            assert_eq!(v.newest.as_deref(), Some("Debian 13 (trixie)"), "{image}");
        }
        assert_eq!(fixed("debian:12-slim").as_deref(), Some("debian:13-slim"));
        assert_eq!(fixed("python:3.12-slim-bookworm").as_deref(), Some("python:3.12-slim"));
    }

    #[test]
    fn supported_and_unknown_images_have_nothing_to_say() {
        for image in [
            "node:24-alpine",
            "node:22",
            "node:lts",
            "node",
            "python:3",
            "python:3.13-slim-trixie",
            "golang:1.27",
            "mcr.microsoft.com/dotnet/aspnet:10.0-noble-chiseled",
            "eclipse-temurin:21-jre-noble",
            "eclipse-temurin:8-jdk",
            "debian:trixie-slim",
            "debian:stable",
            "ubuntu:24.04",
            "alpine:3.25",
            "alpine:3",
            "php:8.2-apache",
            "gcr.io/distroless/static-debian13:nonroot",
            "ghcr.io/acme/node:16",
            "myregistry.example.com/python:3.8",
            "scratch",
        ] {
            assert_eq!(check(image, TAKEN), None, "{image}");
        }
    }

    #[test]
    fn the_end_is_the_day_after_the_last() {
        assert!(check("php:8.2-apache", date!(2026 - 12 - 31)).is_none(), "PHP 8.2 gets fixes through its last day");
        assert!(check("php:8.2-apache", date!(2027 - 01 - 01)).is_some());
    }

    #[test]
    fn lifecycles_name_each_part_with_its_dates() {
        let l = lifecycle("node:22-bookworm-slim", TAKEN);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].release.as_str(), l[0].until.as_deref(), l[0].ended), ("Node.js 22", Some("2027-04-30"), false));
        assert_eq!((l[1].release.as_str(), l[1].regular_until.as_deref(), l[1].underneath), ("Debian 12 (bookworm)", Some("2026-07-11"), true));
        assert_eq!(lifecycle("golang:1.27", TAKEN)[0].until, None, "Go announces an end only when the next release comes");
        assert!(lifecycle("ghcr.io/acme/app:1", TAKEN).is_empty());
        assert_eq!(day(date!(2026 - 01 - 05)), "2026-01-05");
    }
}
