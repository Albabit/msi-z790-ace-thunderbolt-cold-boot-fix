"""Adds TbtWake.pe to the official MSI BIOS E7D86IMS.1H0, in the free space of its uncompressed PEI volume.

This only writes a file. It does not flash anything.

Usage: python build_image.py <official E7D86IMS.1H0> <TbtWake.pe> <output image> [BIOS file to copy the identity from]

The identity ($MS1: name, version, flag, 12 bytes) must be the one of the BIOS already in the chip, otherwise the
Flash BIOS button refuses the file. The 4th argument is only needed if the chip holds something else than 1.H0.
"""

import hashlib
import struct
import sys
import uuid

OFFICIAL_SHA256 = "6ad38e5779aa8af5"  # start of the SHA-256 of MSI's 1.H0 file
PLACE, PAD_SIZE = 0x1F89550, 0x70398  # the pad file of the volume: header offset, size
FREE_END = 0x1FF9000  # above this: processor startup code, which must not move
IDENTITY = 0x1FFDE88  # $MS1, in the last file of the volume (which has no data checksum)
MODULE_GUID = uuid.UUID("7b0f5c1e-3a86-4d52-9e41-c27a4f6d10b3")
MODULE_NAME = "ReveilTbt"  # original (French) name; kept so that the output is identical to the image that was tested


def u16(b, o):
    return struct.unpack_from("<H", b, o)[0]


def u32(b, o):
    return struct.unpack_from("<I", b, o)[0]


def flash_address(offset):
    return 0xFF000000 + offset - 0x1000000


def ffs_header(guid, type_, attributes, size, body=None):
    """FFS file header with its two checksums."""
    h = bytearray(guid + bytes([0, 0, type_, attributes]) + size.to_bytes(3, "little") + b"\0")
    h[16] = -sum(h) & 0xFF
    h[17] = 0xAA if body is None else -sum(body) & 0xFF
    h[23] = 0xF8
    return bytes(h)


def section(type_, body):
    return (4 + len(body)).to_bytes(3, "little") + bytes([type_]) + body


def pe_to_te(pe, position):
    """Converts the PE32 file to a TE image that runs in place at its final address, relocations applied."""
    n = u32(pe, 0x3C)
    sections = u16(pe, n + 6)
    opt = n + 24
    table = opt + u16(pe, n + 20)
    assert pe[n : n + 4] == b"PE\0\0" and u16(pe, n + 4) == 0x14C and u16(pe, opt) == 0x10B and u32(pe, opt + 28) == 0
    assert u32(pe, opt + 32) == u32(pe, opt + 36) == 32
    base = flash_address(position) + 40 - table
    out = bytearray(pe)
    reloc, reloc_size = u32(pe, opt + 96 + 40), u32(pe, opt + 100 + 40)
    for i in range(sections):  # each section must sit at the same place in the file and in memory
        s = table + 40 * i
        assert u32(pe, s + 12) == u32(pe, s + 20) and u32(pe, s + 8) <= u32(pe, s + 16)
    p, applied = reloc, 0
    while p < reloc + reloc_size:
        page, block = u32(pe, p), u32(pe, p + 4)
        for q in range(p + 8, p + block, 2):
            entry = u16(pe, q)
            assert entry >> 12 in (0, 3)
            if entry >> 12 == 3:
                a = page + (entry & 0xFFF)
                struct.pack_into("<I", out, a, u32(pe, a) + base)
                applied += 1
        p += block
    assert applied >= 3
    entry_point, code_base = u32(pe, opt + 16), u32(pe, opt + 20)
    header = struct.pack(
        "<2sHBBHIIQIIII",
        b"VZ",
        0x14C,
        sections,
        pe[opt + 68],
        table,
        entry_point,
        code_base,
        base,
        reloc,
        reloc_size,
        0,
        0,
    )
    return header + bytes(out[table:])


def build(image, pe):
    assert len(image) == 0x2000000 and hashlib.sha256(image).hexdigest().startswith(OFFICIAL_SHA256), (
        "this is not the official E7D86IMS.1H0 file"
    )
    assert image[PLACE : PLACE + 24] == ffs_header(b"\xff" * 16, 0xF0, 0, PAD_SIZE)  # same computation as MSI's tools
    assert image[PLACE + 24 : FREE_END] == b"\xff" * (FREE_END - PLACE - 24)
    body = section(0x1B, b"\x06\x08")  # DEPEX: always true
    body += bytes(-len(body) % 4)
    body += section(0x12, pe_to_te(pe, PLACE + 24 + len(body) + 4))
    body += bytes(-len(body) % 4)
    body += section(0x15, (MODULE_NAME + "\0").encode("utf-16-le"))
    ffs = ffs_header(MODULE_GUID.bytes_le, 6, 0x40, 24 + len(body), body) + body
    ffs += b"\xff" * (-len(ffs) % 8)
    out = bytearray(image)
    out[PLACE : PLACE + len(ffs)] = ffs
    n = PLACE + len(ffs)
    out[n : n + 24] = ffs_header(b"\xff" * 16, 0xF0, 0, PAD_SIZE - len(ffs))  # the pad file, made smaller
    end = n + 24
    assert len(out) == len(image) and out[:PLACE] == image[:PLACE] and out[end:] == image[end:] and end < FREE_END
    return bytes(out), len(ffs), end


def copy_identity(image, out, other):
    i = IDENTITY
    assert len(other) == len(out) and other[i : i + 4] == out[i : i + 4] == b"$MS1"
    assert other[i + 16] == out[i + 16] == 0xE9 and image[0x1FF98E8 + 17] == 0xAA
    out = out[: i + 4] + other[i + 4 : i + 16] + out[i + 16 :]
    print("identity", image[i + 4 : i + 15].decode(), "->", out[i + 4 : i + 15].decode())
    return out


if __name__ == "__main__":
    if len(sys.argv) not in (4, 5):
        sys.exit(__doc__)
    with open(sys.argv[1], "rb") as f:
        official = f.read()
    with open(sys.argv[2], "rb") as f:
        module = f.read()
    result, size, end = build(official, module)
    changed = sum(a != b for a, b in zip(official[PLACE:end], result[PLACE:end]))
    if len(sys.argv) == 5:
        with open(sys.argv[4], "rb") as f:
            result = copy_identity(official, result, f.read())
    with open(sys.argv[3], "wb") as f:
        f.write(result)
    print(f"module: {size} bytes at {PLACE:#x}; {changed} bytes changed, all between {PLACE:#x} and {end:#x}")
    print("SHA-256", hashlib.sha256(result).hexdigest())
