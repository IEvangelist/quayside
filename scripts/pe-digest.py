"""Prints a Windows program's PE digest: the SHA-256 of the file without its checksum, its
certificate table's directory entry and the table, which are what Authenticode signing changes.
A signed copy has the same one as the program it signed. Quayside's app checks OpenVMM the same
way (src-tauri/src/sandbox/microvm/release.rs, pe_digest).

Usage: python3 scripts/pe-digest.py <file>
"""

import hashlib
import struct
import sys


def pe_digest(data: bytes) -> str:
    (pe,) = struct.unpack_from("<I", data, 0x3C)
    if data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a PE program")
    optional = pe + 24
    (magic,) = struct.unpack_from("<H", data, optional)
    if magic == 0x20B:
        count, directories = optional + 108, optional + 112
    elif magic == 0x10B:
        count, directories = optional + 92, optional + 96
    else:
        raise ValueError("an optional header of no known kind")
    if struct.unpack_from("<I", data, count)[0] < 5:
        raise ValueError("no certificate table directory")
    checksum = optional + 64
    security = directories + 4 * 8
    table, size = struct.unpack_from("<II", data, security)
    if size == 0:
        end = len(data)
    elif table + size == len(data) and table >= security + 8:
        end = table
    else:
        raise ValueError("a certificate table that isn't at the end")
    digest = hashlib.sha256()
    digest.update(data[:checksum])
    digest.update(data[checksum + 4 : security])
    digest.update(data[security + 8 : end])
    return digest.hexdigest()


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1], "rb") as program:
        print(pe_digest(program.read()))
