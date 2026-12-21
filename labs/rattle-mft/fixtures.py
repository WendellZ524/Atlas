"""Build the same 1 KiB FILE fixtures and expected decoded fields without either parser."""
import struct

MASK = 2**64 - 1
TABLE = 1 << 48
CLUSTERS = 8_000_000
N = 8192


def pad(n):
    return (n + 7) & ~7


def put(buf, offset, fmt, *fields):
    struct.pack_into("<" + fmt, buf, offset, *fields)


def pack(fmt, *fields):
    return struct.pack("<" + fmt, *fields)


def resident(kind, data):
    attr = bytearray(pad(24 + len(data)))
    put(attr, 0, "II", kind, len(attr))
    put(attr, 16, "IH", len(data), 24)
    attr[24:24+len(data)] = data
    return attr


def data_attr(start, last, raw, size=0, offset=64):
    attr = bytearray(pad(max(64, offset + len(raw))))
    put(attr, 0, "IIB", 0x80, len(attr), 1)
    put(attr, 16, "QQH", start, last, offset)
    put(attr, 40, "QQQ", pad(size), size, size)
    attr[offset:offset+len(raw)] = raw
    return attr


def make(slot, attrs, directory=False, base=0, clusters=CLUSTERS):
    buf = bytearray(1024)
    buf[:4] = b"FILE"
    put(buf, 4, "HH", 48, 3)
    put(buf, 16, "HHHH", 3, 1, 56, 3 if directory else 1)
    put(buf, 28, "IQ", 1024, base)
    put(buf, 44, "I", slot)
    pos = 56
    for j, attr in enumerate(attrs):
        buf[pos:pos+len(attr)] = attr
        put(buf, pos + 14, "H", j)
        pos += len(attr)
    assert pos + 8 <= 1024
    put(buf, pos, "I", 0xffffffff)
    put(buf, 24, "I", pos + 8)
    put(buf, 48, "H", 0xcafe)
    for i, end in enumerate((510, 1022)):
        buf[50+i*2:52+i*2] = buf[end:end+2]
        put(buf, end, "H", 0xcafe)
    return pack("QQ", slot, clusters) + buf


def ok(slot, base=0, directory=False, reparse=False, size=MASK, dos=False):
    return f"OK {3*TABLE+slot} {base} {int(directory)} {int(reparse)} {size} {int(dos)}"


def mapping(count, delta, n, m):
    return bytes([16*m+n]) + count.to_bytes(n, "little") + delta.to_bytes(m, "little", signed=True)


def files(i):
    slot = i+42
    directory, reparse, dos = i % 13 == 0, i % 17 == 0, i % 5 == 0
    info = bytearray(72)
    put(info, 32, "I", 0x400 if reparse else 0)
    attrs = [resident(0x10, info)]
    names = [f"相册📁-{i:05d}.png"]
    if i % 9 == 0:
        names.append(f"link {i}.png")
    if dos:
        names.append(f"F{i}.PNG")
    suffix = ""
    for j, name in enumerate(names):
        namespace = 2 if dos and j == len(names)-1 else 1
        parent = TABLE+5+j
        raw = name.encode("utf-16le")
        data = pack("Q", parent) + bytes(56) + bytes([len(raw)//2, namespace]) + raw
        attrs.append(resident(0x30, data))
        if namespace != 2:
            suffix += f" N{parent}" + "".join(f",{c}" for c, in struct.iter_unpack("<H", raw))
    size = MASK
    if not directory:
        if i % 2:
            size = i % 317
            attrs.append(resident(0x80, bytes(size)))
        else:
            size = 4096 + 17*i
            count = (size + 4095)//4096
            attrs.append(data_attr(0, count-1, mapping(count, 32+i, 1, 2)+b"\0", size))
    return make(slot, attrs, directory), ok(slot, 0, directory, reparse, size, dos)+suffix


def fragmented(i):
    slot = i+42
    start = 1+i*512
    vcn, lcn = start, 0
    raw = bytearray()
    expected = ok(slot, TABLE)
    for j in range(16):
        count = 1+(i+j*5) % 25
        target = 1024+i+j*128+(1024 if j%2 == 0 else 0)
        raw.extend(mapping(count, target-lcn, 1+(i+j)%4, 2+(i+j)%3))
        expected += f" R{vcn},{target},{count}"
        vcn += count
        lcn = target
    return make(slot, [data_attr(start, vcn-1, raw+b"\0")], base=TABLE), expected


def edges():
    slot = 42
    zero = pack("QQ", slot, CLUSTERS)+bytes(1024)
    yield zero, "SKIP"
    b = bytearray(make(slot, []))
    for off, value, msg in [
        (0, 0, "invalid FILE signature"), (4, 1, "invalid update sequence array"),
        (6, 2, "invalid update sequence array"), (22, 0, None),
        (510, 0, "torn FILE record"), (1022, 0, "torn FILE record"),
        (44, 1, "wrong FILE slot"), (20, 1, "invalid FILE bounds")
    ]:
        row = b.copy()
        row[16+off] = value
        yield row, "ERR "+msg if msg else "SKIP"
    for name in ("a/b", "a\\b", "a\0b"):
        filename = bytes(64)+b"\x03\x01"+name.encode("utf-16le")
        yield make(slot, [resident(0x30, filename)]), "ERR invalid filename"
    small = resident(0x80, b"abc")
    yield make(slot, [small, small]), "ERR conflicting resident data"
    yield make(slot, [data_attr(0, 0, b"\0", 1 << 63)]), "ERR invalid logical length"

    def row(start, last, raw, offset=64, clusters=CLUSTERS, flags=0):
        attr = data_attr(start, last, raw, offset=offset)
        put(attr, 12, "H", flags)
        return make(slot, [attr], base=TABLE, clusters=clusters)

    for n in range(1, 9):
        for m in range(1, 9):
            raw = mapping(4, 16, n, m) + mapping(8, -16, n, m) + b"\0"
            yield row(13, 24, raw), ok(slot, TABLE)+" R13,16,4 R17,0,8"
    # Count and physical end can reach, but must not cross, the volume limit.
    yield row(0, 0, mapping(1, 9, 1, 1)+b"\0", clusters=10), ok(slot, TABLE, size=0)+" R0,9,1"
    yield row(0, MASK-1, mapping(MASK, 0, 8, 1)+b"\0", clusters=MASK), ok(slot, TABLE, size=0)+f" R0,0,{MASK}"
    yield row(0, MASK, b"\0"), "ERR invalid VCN"
    yield row(0, 0, b"", offset=32), "ERR invalid MFT extent header"
    yield row(0, 0, b"\0", flags=1), "ERR invalid MFT extent header"
    yield row(2, 1, b"\0"), "ERR invalid MFT extent header"
    yield row(0, 10, b"\0", clusters=10), "ERR invalid MFT extent header"
    yield row(0, 0, b""), "ERR missing runlist terminator"
    yield row(0, 0, b"\0"), "ERR incomplete runlist"
    yield row(0, 0, b"\x11", offset=71), "ERR truncated run length"
    yield row(0, 0, b"\x11\x01", offset=70), "ERR truncated run offset"
    for tag in (1, 0x10, 0x19, 0x91, 255):
        yield row(0, 0, bytes([tag])), "ERR unsupported MFT run"
    for count, delta, error in [
        (0, 0, "out of volume MFT run"), (2, 0, "out of volume MFT run"),
        (1, 10, "out of volume MFT run"), (1, -1, "negative physical extent"),
        (1, -(1 << 63), "negative physical extent")
    ]:
        yield row(0, 0, mapping(count, delta, 8, 8)+b"\0", clusters=10), "ERR "+error
    yield row(0, 1, mapping(1, 1, 1, 1)+b"\0"), "ERR incomplete runlist R0,1,1"


def write(folder):
    sizes = {}
    for name, data in (
        ("edges", edges()),
        ("files", (files(i) for i in range(N))),
        ("fragmented", (fragmented(i) for i in range(N))),
    ):
        with (folder/f"{name}.bin").open("wb") as f, (folder/f"{name}.txt").open("wb") as g:
            count = 0
            for item, want in data:
                assert len(item) == 1040
                f.write(item)
                g.write((want+"\n").encode("ascii"))
                count += 1
            sizes[name] = count
    return sizes
