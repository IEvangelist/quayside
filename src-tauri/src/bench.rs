//! Entry points for the criterion benches in `benches/`. They link the library from outside, so they
//! reach only public items; these wrap hot paths that live in private modules without opening those
//! modules up. Not part of Quayside's API.

use std::io;

use crate::craft::{context::ContextFacts, dockerfile, rules, scaffold};
use crate::layers::index::{self, Compression};

/// Indexes one layer blob, a plain tar or a gzipped one, the way reading an image's layers does,
/// and returns how many entries it holds.
pub fn index_layer(blob: &[u8], gzip: bool) -> io::Result<usize> {
    let compression = if gzip { Compression::Gzip } else { Compression::None };
    let indexed = index::index_layer(blob, compression, &mut io::sink(), |_| {})?;
    Ok(indexed.index.entries.len())
}

/// Parses a Dockerfile and runs every check on it, as the Dockerfile workbench does for a build
/// context with nothing notable in it, and returns how many findings there are.
pub fn dockerfile_findings(source: &str) -> usize {
    rules::check(&dockerfile::parse(source), &ContextFacts::default()).len()
}

/// Reads a project folder as Containerize a Folder does, and returns the stack it found.
pub fn containerize_detect(folder: &std::path::Path) -> Option<&'static str> {
    let tree = scaffold::walk::walk(folder);
    scaffold::detect::detect(folder, &tree).map(|p| p.stack.label())
}

/// Suggest a Free Subnet's search, as it runs once the create dialog has read what's in use: the
/// first free /24 in Quayside's pools, given the IPv4 blocks in use as (first address, prefix length).
pub fn free_subnet(used: &[(u32, u8)]) -> Option<String> {
    use crate::subnets::{
        POOLS_V4,
        cidr::{Block, first_free},
    };
    let used: Vec<Block> = used.iter().map(|&(start, len)| Block::around(std::net::IpAddr::V4(start.into()), len)).collect();
    first_free(&POOLS_V4, 24, &used).map(|b| b.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_a_plain_layer() {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, body) in [("etc/hostname", "box\n"), ("usr/bin/tool", "#!/bin/sh\n")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, body.as_bytes()).unwrap();
        }
        assert_eq!(index_layer(&tar.into_inner().unwrap(), false).unwrap(), 2);
    }

    #[test]
    fn checks_a_dockerfile() {
        assert!(dockerfile_findings("FROM node:22\nRUN npm install\nCMD npm start\n") > 0);
    }

    #[test]
    fn finds_a_free_subnet() {
        let v4 = |a: u32, b: u32, c: u32| (a << 24) | (b << 16) | (c << 8);
        assert_eq!(free_subnet(&[(v4(172, 20, 0), 16)]).as_deref(), Some("172.21.0.0/24"));
    }
}
