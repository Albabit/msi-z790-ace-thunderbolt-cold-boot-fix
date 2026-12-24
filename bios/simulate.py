# Runs the REAL code of the module, read from the final BIOS image, in a small simulated x86 processor with fake hardware.
# Usage: python simulate.py <image> (needs: pip install capstone).
# Any unknown instruction, unexpected access or write to the BIOS chip stops the test.
import site, struct, sys, uuid
from concurrent.futures import ProcessPoolExecutor

sys.path.append(site.getusersitepackages())
from capstone import Cs, CS_ARCH_X86, CS_MODE_32
from capstone.x86 import X86_OP_IMM, X86_OP_REG

M = 0xFFFFFFFF
KHZ = 3000000  # simulated clock: 3 GHz
NAME = uuid.UUID("7b0f5c1e-3a86-4d52-9e41-c27a4f6d10b3").bytes_le
END_OF_PEI = uuid.UUID("605EA650-C65C-42E1-BA80-91A52AB618C6").bytes_le
CFG = 0xC0000000
RP = CFG + (0x1C << 15) + (4 << 12)
F12, G1 = 0xE06A0AA0, 0xE06D0890
ID_RP, ID_T = 0x7A3C8086, 0x11368086
STACK, SERVICES, PPS = 0xFEF20000, 0xFEF30000, 0xFEF31000  # processor memory (cache as RAM)
STOP, NOTIFY, GETBOOT, NEXT = 0xDEAD0000, 0xDEAD1000, 0xDEAD2000, 0xDEAD3000
IDT, PRIVATE, LISTS, NOTIFY2, PPI = 0xFEF32010, 0xFEF33000, 0xFEF34000, 0xFEF35000, 0xFEF35100


class Hardware:  # Root Port 5, pads and controller, modelled on the logs of the USB key tests
    def __init__(s, **o):
        s.o = dict(
            mode=0,
            back=60,
            go=50,
            g1_needed=True,
            rp=ID_RP,
            tbt=ID_T,
            f12=0x84000201,
            g1=0x84000201,
            base=CFG | 1,
            cpuid15=(2, 156, 38400000, 0),
            l23=5,
            f12_stuck=False,
            link0=True,
        )
        s.o.update(o)
        o = s.o
        s.tsc = 0
        s.r = {
            RP: o["rp"],
            RP + 0x18: 0x00070700,
            RP + 0x48: 0x0010000F,
            RP + 0x58: 0x01480008,
            RP + 0xE0: 0x00D17700,
            F12: o["f12"],
            G1: o["g1"],
        }
        s.alive = o["link0"]
        s.ready = 0
        s.armed = False
        s.closed = False
        s.low_since = {F12: None, G1: None}
        s.g1_off = 0
        s.f12_off = 0
        s.t54c = None
        s.v54c = 0
        s.l23_end = 0
        s.codes = []
        s.writes = []
        s.cf8 = 0
        s.repaired = False

    def ms(s):
        return s.tsc / KHZ

    def link(s):
        return s.alive and not s.closed and s.ms() >= s.ready

    def read(s, a):
        if a in (F12, G1):
            return s.r[a]
        if a == RP + 0x50:
            return 0x50410040 | (0x20000000 if s.link() else 0)
        if a == RP + 0xE0:
            return s.r[a] | (s.l23_bit if s.ms() < s.l23_end else 0)
        if a in s.r:
            return s.r[a]
        b = s.r[RP + 0x18] >> 8 & 0xFF
        if a >> 20 == (CFG >> 20) + b and b:  # the controller, on the bus given by register 18
            if not s.link():
                return M
            if a & 0xFFFFF == 0:
                return s.o["tbt"]
            if a & 0xFFFFF == 0x548:
                return s.v54c | (
                    1 if s.t54c is not None and s.o["go"] is not None and s.ms() >= s.t54c + s.o["go"] else 0
                )
        raise RuntimeError(f"unexpected read {a:08X}")

    def write(s, a, v):
        s.writes.append((round(s.ms()), a, v))
        b = s.r[RP + 0x18] >> 8 & 0xFF
        if a in (F12, G1):
            if s.o["f12_stuck"] and a == F12:
                return
            state = s.r[a] & 1
            assert (v ^ s.r[a]) & ~1 == 0, "another bit than the level changed"
            s.r[a] = v
            if state and not v & 1:
                s.low_since[a] = s.ms()
                if a == G1:
                    assert not s.r[F12] & 1, "G1 switched off while F12 is high"
                if s.alive:
                    assert s.closed, "controller switched off while the link is open"
                s.alive = False
            elif v & 1 and not state:
                d = s.ms() - s.low_since[a]
                if a == G1:
                    s.g1_off = d
                    s.g1_high_at = s.ms()
                else:
                    s.f12_off = d
                    ok = s.g1_off >= 1000 and s.ms() - getattr(s, "g1_high_at", 1e9) >= 300
                    if (ok or not s.o["g1_needed"]) and s.o["back"] is not None:
                        s.alive = True
                        s.ready = s.ms() + s.o["back"]
                        s.repaired = s.armed and ok
        elif a == RP + 0x18:
            assert v in (0x003F3F00, 0x00070700)
            s.r[a] = v
        elif a == RP + 0x48:
            s.r[a] = v & 0xFFFF | 0x00100000
        elif a == RP + 0x58:
            s.r[a] = v & 0xFFFF | (s.r[a] & 0xFFFF0000 & ~(v & 0x011F0000))
        elif a == RP + 0xE0:
            c = v & 0xC0000
            assert c in (0x40000, 0x80000), "L23"
            s.l23_bit = c
            s.l23_end = s.ms() + s.o["l23"]
            s.closed = c == 0x40000
        elif a == (CFG & 0xF0000000) + (b << 20) + 0x54C and s.link():
            assert v in (0, 5)
            if v:
                s.t54c = s.ms()
                s.v54c = v & ~1
            else:
                s.armed |= s.t54c is not None and s.o["go"] is not None and s.ms() >= s.t54c + s.o["go"]
                s.t54c = None
        else:
            raise RuntimeError(f"unexpected write {a:08X} = {v:08X}")


class Cpu:
    R = {n: i for i, n in enumerate("eax ecx edx ebx esp ebp esi edi".split())}

    def __init__(s, img, mat):
        s.img, s.m, s.g, s.ram, s.cf, s.zf, s.sf, s.of = img, mat, [0xCCCCCCCC] * 8, {}, 0, 0, 0, 0
        s.cs = Cs(CS_ARCH_X86, CS_MODE_32)
        s.cs.detail = True
        s.cache = {}
        s.notifies = []
        s.steps = 0
        s.core = 0
        s.order = []

    def lm(s, a, n=4):
        if a >= 0xFF000000:
            o = a - 0xFF000000 + 0x1000000
            return int.from_bytes(s.img[o : o + n], "little")
        if 0xFEF00000 <= a < 0xFEF40000:
            return sum(s.ram.get(a + i, 0xCC) << 8 * i for i in range(n))
        assert a % 4 == 0 and n in (2, 4), "unaligned hardware access"
        return s.m.read(a) & (1 << 8 * n) - 1

    def em(s, a, v, n=4):
        if 0xFEF00000 <= a < 0xFEF40000:
            for i in range(n):
                s.ram[a + i] = v >> 8 * i & 0xFF
            return
        assert a < 0xFEF00000 and n == 4 and a % 4 == 0, f"forbidden write {a:08X}"
        s.m.write(a, v & M)

    def reg(s, n, v=None):
        if n in s.R:
            if v is None:
                return s.g[s.R[n]]
            s.g[s.R[n]] = v & M
            return
        i, d, k = {
            "al": (0, 0, 8),
            "cl": (1, 0, 8),
            "dl": (2, 0, 8),
            "bl": (3, 0, 8),
            "ax": (0, 0, 16),
            "dx": (2, 0, 16),
        }[n]
        k = (1 << k) - 1
        if v is None:
            return s.g[i] & k
        s.g[i] = s.g[i] & ~k & M | v & k

    def addr(s, i, o):
        m = o.mem
        return (
            (s.reg(i.reg_name(m.base)) if m.base else 0)
            + (s.reg(i.reg_name(m.index)) * m.scale if m.index else 0)
            + m.disp
        ) & M

    def get(s, i, o):
        return (
            o.imm & M
            if o.type == X86_OP_IMM
            else s.reg(i.reg_name(o.reg))
            if o.type == X86_OP_REG
            else s.lm(s.addr(i, o), o.size)
        )

    def put(s, i, o, v):
        s.reg(i.reg_name(o.reg), v) if o.type == X86_OP_REG else s.em(s.addr(i, o), v, o.size)

    def push(s, v):
        s.g[4] -= 4
        s.em(s.g[4], v)

    def pop(s):
        v = s.lm(s.g[4])
        s.g[4] += 4
        return v

    def call(s, f, *a):
        s.g[4] = STACK
        [s.push(x) for x in reversed(a)]
        s.push(STOP)
        saved = s.g[3], s.g[5], s.g[6], s.g[7] = 0x11, 0x22, 0x33, 0x44
        stack = s.g[4]
        ip = f
        while ip != STOP:
            if ip == NOTIFY:
                s.notifies.append(s.lm(s.g[4] + 8))
                s.g[0] = 0
                ip = s.pop()
                continue
            if ip == NEXT:
                s.order.append(len(s.m.writes))
                s.g[0] = 0
                ip = s.pop()
                continue
            if ip == GETBOOT:
                s.em(s.lm(s.g[4] + 8), s.m.o["mode"])
                s.g[0], s.g[1], s.g[2] = 0, 0xBAD1, 0xBAD2
                ip = s.pop()
                continue
            ip = s.step(ip)
            s.steps += 1
        assert s.g[4] == stack + 4 and saved == (s.g[3], s.g[5], s.g[6], s.g[7]), "stack or registers not restored"
        return s.g[0]

    def flags(s, r, n=4):
        r &= (1 << 8 * n) - 1
        s.zf, s.sf = r == 0, r >> 8 * n - 1
        return r

    def step(s, ip):
        if ip not in s.cache:
            assert s.bounds[0] <= ip < s.bounds[1] or s.core and s.core <= ip < s.core + 0x6DA0, (
                f"execution outside the module {ip:08X}"
            )
            o = ip - 0xFF000000 + 0x1000000
            i = next(s.cs.disasm(s.img[o : o + 15], ip, 1))
            s.cache[ip] = i, i.mnemonic, i.operands, ip + i.size
        i, m, op, ip = s.cache[ip]
        L = lambda k: s.get(i, op[k])
        if m == "mov":
            s.put(i, op[0], L(1))
        elif m == "movzx":
            s.put(i, op[0], L(1))
        elif m == "push":
            s.push(L(0))
        elif m == "pop":
            s.put(i, op[0], s.pop())
        elif m == "lea":
            s.put(i, op[0], s.addr(i, op[1]))
        elif m in ("cmp", "sub", "sbb"):
            n = op[0].size
            a, b = L(0), L(1) & (1 << 8 * n) - 1
            c = s.cf if m == "sbb" else 0
            r = s.flags(a - b - c, n)
            s.cf = int(a < b + c)
            s.of = (a ^ b) & (a ^ r) >> 0 & 1 << 8 * n - 1 != 0
            if m != "cmp":
                s.put(i, op[0], r)
        elif m == "add":
            a, b = L(0), L(1)
            r = s.flags(a + b)
            s.cf = int(a + b > M)
            s.of = ~(a ^ b) & (a ^ r) & 1 << 31 != 0
            s.put(i, op[0], r)
        elif m in ("and", "or", "xor", "test"):
            n = op[0].size
            a, b = L(0), L(1)
            r = s.flags(a | b if m == "or" else a ^ b if m == "xor" else a & b, n)
            s.cf = s.of = 0
            if m != "test":
                s.put(i, op[0], r)
        elif m in ("inc", "dec"):
            s.put(i, op[0], s.flags(L(0) + (1 if m == "inc" else -1)))
        elif m == "neg":
            a = L(0)
            s.cf = int(a != 0)
            s.put(i, op[0], s.flags(-a))
        elif m == "imul" and len(op) == 2:
            s.put(i, op[0], L(0) * L(1))
        elif m == "div":
            v = s.g[2] << 32 | s.g[0]
            q, r = divmod(v, L(0))
            assert q <= M, "division"
            s.g[0], s.g[2] = q, r
        elif m == "jmp":
            return op[0].imm & M
        elif m == "call":
            c = L(0)
            s.push(ip)
            return c
        elif m == "ret":
            return s.pop()
        elif m == "leave":
            s.g[4] = s.g[5]
            s.g[5] = s.pop()
        elif m[0] == "j" or m[:3] == "set":
            c = {
                "e": s.zf,
                "ne": not s.zf,
                "b": s.cf,
                "jae": 0,
                "ae": not s.cf,
                "l": s.sf != s.of,
                "ge": s.sf == s.of,
                "le": s.zf or s.sf != s.of,
                "g": not s.zf and s.sf == s.of,
            }[m[3:] if m[0] == "s" else m[1:]]
            if m[0] == "s":
                s.put(i, op[0], int(bool(c)))
            elif c:
                return op[0].imm & M
        elif m == "cpuid":
            assert s.g[0] == 0x15
            s.g[0], s.g[3], s.g[1], s.g[2] = s.m.o["cpuid15"]
        elif m == "rdtsc":
            s.m.tsc += KHZ // 4 + 1
            s.g[0], s.g[2] = s.m.tsc & M, s.m.tsc >> 32  # each read moves the clock by 0.25 ms
        elif m == "pause":
            pass
        elif m == "sidt":
            s.em(s.addr(i, op[0]), 0xFFF, 2)
            s.em(s.addr(i, op[0]) + 2, IDT)
        elif m == "out":
            p = L(0)
            if p == 0x80:
                s.m.codes.append((round(s.m.ms()), s.g[0] & 0xFF))
            else:
                assert p == 0xCF8 and s.g[0] == 0x80000060, "port"
                s.m.cf8 = s.g[0]
        elif m == "in":
            assert L(1) == 0xCFC and s.m.cf8 == 0x80000060
            s.g[0] = s.m.o["base"]
        else:
            raise RuntimeError("unknown instruction " + m + " " + i.op_str)
        return ip


def find_module(img):  # walks the volume like the PEI core does, and checks the checksums
    b = 0x1F00000
    u = lambda f, o: struct.unpack_from(f, img, o)[0]
    p = b + u("<H", b + 52) + u("<I", b + u("<H", b + 52) + 16)
    found = None
    seen = 0
    while p < b + 0x100000 - 24:
        p = p + 7 & ~7
        n = int.from_bytes(img[p + 20 : p + 23], "little")
        assert n >= 24 and sum(img[p : p + 23]) - img[p + 17] & 0xFF == 0, hex(p)
        seen += 1
        assert img[p + 17] == 0xAA if not img[p + 19] & 0x40 else sum(img[p + 24 : p + n]) + img[p + 17] & 0xFF == 0, (
            hex(p)
        )
        if img[p : p + 16] == NAME:
            found = p, n
        p += n
    assert p == b + 0x100000 and found, "broken file chain"
    p, n = found
    q = p + 24
    while img[q + 3] != 0x12:
        q = q + int.from_bytes(img[q : q + 3], "little") + 3 & ~3
    te = q + 4
    assert img[te : te + 2] == b"VZ"
    base = 0xFF000000 + te - 0x1000000 + 40 - u("<H", te + 6)
    assert u("<Q", te + 16) == base
    return base + u("<I", te + 8), base, 0xFF000000 + p - 0x1000000 + n, seen


def case(a):
    path, name, opts, expected = a
    img = open(path, "rb").read()
    entry, base, end, _ = find_module(img)
    m = Hardware(**opts)
    c = Cpu(img, m)
    c.bounds = base, end
    for o, f in ((0x24, NOTIFY), (0x28, GETBOOT)):
        c.em(SERVICES + o, f)
    c.em(PPS, SERVICES)
    try:
        assert c.call(entry, 0x1234, PPS) == 0 and len(c.notifies) == 1 and not m.writes
        d = c.notifies[0]
        assert c.lm(d) == 0x80000020 and c.lm(c.lm(d + 4), 16).to_bytes(16, "little") == END_OF_PEI
        assert c.call(c.lm(d + 8), PPS, d, 0) == 0
        state = dict(m.r)
        restored = (
            m.r[RP + 0x18] == 0x00070700
            and m.r[RP + 0x48] & 0xFFFF == 0xF
            and m.r[F12] == m.o["f12"]
            and m.r[G1] == m.o["g1"]
            and not m.closed
        )
        assert restored, "state not restored " + str({hex(k): hex(v) for k, v in state.items()})
        code = m.codes[-1][1] if m.codes else 0
        assert code == expected, f"code {code:02X}"
        assert m.repaired == (expected == 0xC4)
        assert expected or not m.writes
        assert expected != 0xCF or not any(x[1] in (F12, G1) for x in m.writes), "pads were touched"
        return True, f"OK    {name}: " + " ".join(
            f"{k:02X}@{t}" for t, k in m.codes
        ) + f"; {m.ms():.0f} ms, {len(m.writes)} writes"
    except (AssertionError, RuntimeError, KeyError) as e:
        return False, f"FAIL  {name}: {type(e).__name__} {e}; codes {m.codes}; {m.writes[-3:]}"


def core(path):  # the real PeiCore of the image registers the module, then signals the end of PEI
    img = open(path, "rb").read()
    entry, base, end, _ = find_module(img)
    m = Hardware()
    c = Cpu(img, m)
    c.bounds = base, end
    c.core = n = 0xFFF19D84
    notify, install = n + 0x3C4E, n + 0x3A46
    assert (
        struct.pack("<I", notify) in img[0x1F19D84:0x1F20B48] and struct.pack("<I", install) in img[0x1F19D84:0x1F20B48]
    ), "services table"
    for k in range(0, 0x80, 4):
        c.em(PRIVATE + k, 0)
    c.em(PRIVATE + 4, SERVICES)
    c.em(PRIVATE + 0xC, 32)
    c.em(PRIVATE + 0x14, LISTS)
    c.em(PRIVATE + 0x1C, 32)
    c.em(PRIVATE + 0x20, LISTS + 0x80)
    c.em(PRIVATE + 0x28, 8)
    c.em(PRIVATE + 0x30, LISTS + 0x100)
    c.em(IDT - 4, PRIVATE + 4)
    c.em(SERVICES + 0x24, notify)
    c.em(SERVICES + 0x28, GETBOOT)
    guid = NOTIFY2 + 0x40
    c.em(guid, int.from_bytes(END_OF_PEI, "little"), 16)
    for a, v in (
        (NOTIFY2, 0x80000020),
        (NOTIFY2 + 4, guid),
        (NOTIFY2 + 8, NEXT),
        (PPI, 0x80000010),
        (PPI + 4, guid),
        (PPI + 8, 0),
    ):
        c.em(a, v)
    try:
        assert (
            c.call(entry, 0x1234, PRIVATE + 4) == 0 and c.lm(PRIVATE + 0x18) == 1
        )  # the module, before memory is ready
        assert (
            c.call(notify, PRIVATE + 4, NOTIFY2) == 0 and c.lm(PRIVATE + 0x18) == 2 and not m.writes
        )  # then another one, like PlatformInitPostMem
        assert c.call(install, PRIVATE + 4, PPI) == 0
        assert m.repaired and m.codes[-1][1] == 0xC4 and c.order == [len(m.writes)], "order of the calls"
        return True, "OK    real PEI core: module registered, called once, and finished before the next callback"
    except (AssertionError, RuntimeError, KeyError) as e:
        return False, f"FAIL  real PEI core: {type(e).__name__} {e}; {m.codes}; {c.order}"


CASES = [
    ("normal cold boot", {}, 0xC4),
    ("no CPUID 15h", dict(cpuid15=(0, 0, 0, 0)), 0xC4),
    ("crystal frequency not reported", dict(cpuid15=(2, 156, 0, 0)), 0xC4),
    ("boot mode 01", dict(mode=1), 0xC4),
    ("boot mode 02", dict(mode=2), 0xC4),
    ("S3 resume", dict(mode=0x11), 0),
    ("S4 resume", dict(mode=5), 0),
    ("flash update", dict(mode=0x12), 0),
    ("recovery", dict(mode=0x20), 0),
    ("MMCONFIG disabled", dict(base=CFG), 0),
    ("other Root Port", dict(rp=0x7A388086), 0),
    ("Root Port absent", dict(rp=M), 0),
    ("other controller", dict(tbt=0x15EF8086), 0xCF),
    ("controller absent", dict(link0=False), 0xCF),
    ("F12 is an input", dict(f12=0x84000102), 0xCF),
    ("F12 already low", dict(f12=0x84000200), 0xCF),
    ("G1 has another function", dict(g1=0x84000601), 0xCF),
    ("pads unreadable", dict(g1=M), 0xCF),
    ("no reply to Go2Sx", dict(go=None), 0xCF),
    ("slow Go2Sx (900 ms)", dict(go=900), 0xC4),
    ("Go2Sx too slow (1.5 s)", dict(go=1500), 0xCF),
    ("slow return (3 s)", dict(back=3000), 0xC4),
    ("return after 4.9 s", dict(back=4900), 0xC4),
    ("never comes back", dict(back=None), 0xCE),
    ("L23 bits never clear", dict(l23=10**9), 0xC4),
    ("F12 has no effect", dict(f12_stuck=True), 0xCE),
]
if __name__ == "__main__":
    img = open(sys.argv[1], "rb").read()
    e, b, f, n = find_module(img)
    print(f"{n} files in the volume, checksums correct; entry {e:08X}, base {b:08X}")
    with ProcessPoolExecutor() as ex:
        k = ex.submit(core, sys.argv[1])
        res = list(ex.map(case, [(sys.argv[1], *c) for c in CASES])) + [k.result()]
    print("\n".join(t for _, t in res))
    print(sum(o for o, _ in res), "out of", len(res))
    sys.exit(not all(o for o, _ in res))
