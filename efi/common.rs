// Thunderbolt cold boot fix (MSI MEG Z790 ACE, Maple Ridge 8086:1136/1137): shared code, and the simple "Go2Sx + reset" method.
// If no PCIe tunnel is open: Go2Sx (0x05 in 0x54C), wait for the reply (0x548),
// then platform reset CF9h = 06h, only ONCE. Otherwise, and in any doubtful case: start Windows.
// Writes nothing to the BIOS chip, except one small NVRAM variable (time of the last try).
use core::ffi::c_void;
use core::ptr::{addr_of, addr_of_mut, null, null_mut};

pub type P = *mut c_void;
pub type Status = usize;
const ERR: usize = 1 << 63;
const NOT_FOUND: usize = ERR | 14;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
const G_IMAGE: Guid = Guid(0x5B1B31A1, 0x9562, 0x11d2, [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const G_FS: Guid = Guid(0x964E5B22, 0x6459, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const G_DEVICE_PATH: Guid = Guid(0x09576E91, 0x6D3F, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
pub const G_PCI: Guid = Guid(0x2F707EBB, 0x4A1A, 0x11D4, [0x9A, 0x38, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]);
const G_VAR: Guid = Guid(0x7B1F2C64, 0x3E0A, 0x4D57, [0x9C, 0x21, 0x60, 0x32, 0x53, 0x78, 0x24, 0x12]);

// Offsets in the UEFI tables (UEFI 2.x specification, x64)
const ST_CONOUT: usize = 64;
pub const ST_RT: usize = 88;
pub const ST_BS: usize = 96;
const BS_HANDLE_PROTOCOL: usize = 152;
const BS_LOAD_IMAGE: usize = 200;
const BS_START_IMAGE: usize = 208;
const BS_STALL: usize = 248;
const BS_LOCATE_HANDLES: usize = 312;
const RT_GET_TIME: usize = 24;
const RT_GET_VAR: usize = 72;
const RT_SET_VAR: usize = 88;
pub const RT_RESET: usize = 104;
const PCI_CFG_READ: usize = 56;
const PCI_CFG_WRITE: usize = 64;

pub unsafe fn field<T: Copy>(b: P, o: usize) -> T {
    ((b as *const u8).add(o) as *const T).read_unaligned()
}

pub const RP: (u8, u8, u8) = (0, 0x1C, 4); // PCH Root Port 5
pub const RP_ID: u32 = 0x7A3C8086;
pub const TBT_ID: u32 = 0x11368086;
pub const LOOP_GUARD_S: u64 = 300; // a try less than 5 min ago = do not try again

static mut LOG: [u8; 3000] = [0; 3000];
pub static mut LOG_LEN: usize = 0;
static mut PATH: [u8; 1024] = [0; 1024];

pub struct Ctx {
    pub h: P,
    pub st: P,
    pub bs: P,
    pub rt: P,
    pub pci: P,
}

pub unsafe fn put(c: u8) {
    let n = *addr_of!(LOG_LEN);
    if n < 3000 {
        (addr_of_mut!(LOG) as *mut u8).add(n).write_volatile(c);
        *addr_of_mut!(LOG_LEN) = n + 1;
    }
}
pub unsafe fn txt(s: &str) {
    for &c in s.as_bytes() {
        put(c)
    }
}
pub unsafe fn hex(v: u32, n: u32) {
    let mut i = n;
    while i > 0 {
        i -= 1;
        let d = ((v >> (4 * i)) & 15) as u8;
        put(if d < 10 { b'0' + d } else { b'A' + d - 10 })
    }
}
pub unsafe fn dec(v: u32, n: u32) {
    let mut p = 1u32;
    let mut i = 1;
    while i < n {
        p *= 10;
        i += 1
    }
    while p > 0 {
        put(b'0' + ((v / p) % 10) as u8);
        p /= 10
    }
}
pub unsafe fn eol() {
    put(13);
    put(10)
}

impl Ctx {
    pub unsafe fn screen(&self, s: &str) {
        let co: P = field(self.st, ST_CONOUT);
        if co.is_null() {
            return;
        }
        let f: extern "efiapi" fn(P, *const u16) -> Status = field(co, 8);
        for &c in s.as_bytes() {
            let m = [c as u16, 0u16];
            f(co, m.as_ptr());
        }
    }
    pub unsafe fn pause_ms(&self, ms: usize) {
        let f: extern "efiapi" fn(usize) -> Status = field(self.bs, BS_STALL);
        f(ms * 1000);
    }
    pub unsafe fn protocol(&self, h: P, g: &Guid) -> P {
        let f: extern "efiapi" fn(P, *const Guid, *mut P) -> Status = field(self.bs, BS_HANDLE_PROTOCOL);
        let mut r = null_mut();
        if f(h, g, &mut r) != 0 {
            null_mut()
        } else {
            r
        }
    }
    pub unsafe fn handles(&self, g: &Guid) -> (*const P, usize) {
        let f: extern "efiapi" fn(u32, *const Guid, P, *mut usize, *mut *const P) -> Status =
            field(self.bs, BS_LOCATE_HANDLES);
        let mut n = 0usize;
        let mut l: *const P = null();
        if f(2, g, null_mut(), &mut n, &mut l) != 0 {
            (null(), 0)
        } else {
            (l, n)
        }
    }
    pub fn address(b: u8, d: u8, f: u8, r: u16) -> u64 {
        let a = ((b as u64) << 24) | ((d as u64) << 16) | ((f as u64) << 8);
        if r < 256 {
            a | r as u64
        } else {
            a | ((r as u64) << 32)
        }
    }
    pub unsafe fn read(&self, b: u8, d: u8, f: u8, r: u16) -> u32 {
        let g: extern "efiapi" fn(P, u32, u64, usize, P) -> Status = field(self.pci, PCI_CFG_READ);
        let mut v = 0xFFFF_FFFFu32;
        if g(self.pci, 2, Self::address(b, d, f, r), 1, &mut v as *mut u32 as P) != 0 {
            0xFFFF_FFFF
        } else {
            v
        }
    }
    pub unsafe fn write(&self, b: u8, d: u8, f: u8, r: u16, v: u32) {
        let g: extern "efiapi" fn(P, u32, u64, usize, P) -> Status = field(self.pci, PCI_CFG_WRITE);
        let mut v = v;
        g(self.pci, 2, Self::address(b, d, f, r), 1, &mut v as *mut u32 as P);
    }
    // Seconds since 2000 (approximate: 31-day months), 0 if the clock does not answer
    pub unsafe fn time_now(&self) -> u64 {
        let f: extern "efiapi" fn(*mut u8, P) -> Status = field(self.rt, RT_GET_TIME);
        let mut t = [0u64; 2];
        let p = t.as_mut_ptr() as *mut u8;
        if f(p, null_mut()) != 0 {
            return 0;
        }
        let b: [u8; 16] = core::mem::transmute(t);
        let year = b[0] as u64 | (b[1] as u64) << 8;
        if year < 2024 || year > 2099 || b[2] == 0 || b[3] == 0 {
            return 0;
        }
        dec(b[3] as u32, 2);
        put(b'/');
        dec(b[2] as u32, 2);
        put(b'/');
        dec(year as u32, 4);
        put(b' ');
        dec(b[4] as u32, 2);
        put(b':');
        dec(b[5] as u32, 2);
        put(b':');
        dec(b[6] as u32, 2);
        txt(" (BIOS clock)");
        ((((year - 2000) * 12 + b[2] as u64 - 1) * 31 + b[3] as u64 - 1) * 24 + b[4] as u64) * 3600
            + b[5] as u64 * 60
            + b[6] as u64
    }
    pub unsafe fn var_read(&self) -> u64 {
        let f: extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, P) -> Status =
            field(self.rt, RT_GET_VAR);
        let mut v = 0u64;
        let mut n = 8usize;
        let mut a = 0u32;
        if f(VAR_NAME.as_ptr(), &G_VAR, &mut a, &mut n, &mut v as *mut u64 as P) != 0 || n != 8 {
            0
        } else {
            v
        }
    }
    // v = 0: deletes the variable
    pub unsafe fn var_write(&self, v: u64) -> bool {
        let f: extern "efiapi" fn(*const u16, *const Guid, u32, usize, P) -> Status = field(self.rt, RT_SET_VAR);
        let mut v = v;
        let n = if v == 0 { 0 } else { 8 };
        f(VAR_NAME.as_ptr(), &G_VAR, 7, n, &mut v as *mut u64 as P) == 0
    }
    pub unsafe fn find_pci(&mut self) -> bool {
        let (l, n) = self.handles(&G_PCI);
        for i in 0..n {
            self.pci = self.protocol(*l.add(i), &G_PCI);
            if !self.pci.is_null() && self.read(RP.0, RP.1, RP.2, 0) == RP_ID {
                return true;
            }
        }
        self.pci = null_mut();
        false
    }
    pub unsafe fn own_volume(&self) -> P {
        let i = self.protocol(self.h, &G_IMAGE);
        if i.is_null() {
            null_mut()
        } else {
            field(i, 24)
        }
    }
    pub unsafe fn open(&self, vol: P, name: *const u16, mode: u64) -> P {
        if vol.is_null() {
            return null_mut();
        }
        let fs = self.protocol(vol, &G_FS);
        if fs.is_null() {
            return null_mut();
        }
        let ov: extern "efiapi" fn(P, *mut P) -> Status = field(fs, 8);
        let mut root = null_mut();
        if ov(fs, &mut root) != 0 || root.is_null() {
            return null_mut();
        }
        let of: extern "efiapi" fn(P, *mut P, *const u16, u64, u64) -> Status = field(root, 8);
        let mut fi = null_mut();
        let s = of(root, &mut fi, name, mode, 0);
        Self::close(root);
        if s != 0 {
            null_mut()
        } else {
            fi
        }
    }
    pub unsafe fn close(f: P) {
        let c: extern "efiapi" fn(P) -> Status = field(f, 16);
        c(f);
    }
    // Appends the log to \go2sx.log, on the volume the program was started from
    pub unsafe fn save_log(&self) {
        eol();
        let vol = self.own_volume();
        let mut f = self.open(vol, LOG_NAME.as_ptr(), 0x8000_0000_0000_0003);
        if f.is_null() {
            return;
        }
        let mut sp: extern "efiapi" fn(P, u64) -> Status = field(f, 56);
        let gp: extern "efiapi" fn(P, *mut u64) -> Status = field(f, 48);
        let mut pos = 0u64;
        sp(f, u64::MAX);
        gp(f, &mut pos);
        if pos > 200_000 {
            let d: extern "efiapi" fn(P) -> Status = field(f, 24);
            d(f);
            f = self.open(vol, LOG_NAME.as_ptr(), 0x8000_0000_0000_0003);
            if f.is_null() {
                return;
            }
            sp = field(f, 56);
            sp(f, u64::MAX);
        }
        let w: extern "efiapi" fn(P, *mut usize, *const u8) -> Status = field(f, 40);
        let mut n = *addr_of!(LOG_LEN);
        w(f, &mut n, addr_of!(LOG) as *const u8);
        let fl: extern "efiapi" fn(P) -> Status = field(f, 80);
        fl(f);
        Self::close(f);
        *addr_of_mut!(LOG_LEN) = 0;
    }
    // Starts the Windows boot manager from the given volume
    pub unsafe fn launch_from(&self, vol: P) -> bool {
        let f = self.open(vol, WIN_NAME.as_ptr(), 1);
        if f.is_null() {
            return false;
        }
        Self::close(f);
        let dp = self.protocol(vol, &G_DEVICE_PATH) as *const u8;
        if dp.is_null() {
            return false;
        }
        let c = addr_of_mut!(PATH) as *mut u8;
        let mut n = 0usize;
        while dp.add(n).read_volatile() != 0x7F {
            let l = *dp.add(n + 2) as usize | (*dp.add(n + 3) as usize) << 8;
            if l < 4 || n + l > 800 {
                return false;
            }
            for i in 0..l {
                c.add(n + i).write_volatile(*dp.add(n + i))
            }
            n += l;
        }
        let l = WIN_NAME.len() * 2;
        for (i, v) in [4u8, 4, (l + 4) as u8, 0].iter().enumerate() {
            c.add(n + i).write_volatile(*v)
        }
        n += 4;
        for i in 0..WIN_NAME.len() {
            c.add(n + 2 * i).write_volatile(WIN_NAME[i] as u8);
            c.add(n + 2 * i + 1).write_volatile((WIN_NAME[i] >> 8) as u8)
        }
        n += l;
        for (i, v) in [0x7Fu8, 0xFF, 4, 0].iter().enumerate() {
            c.add(n + i).write_volatile(*v)
        }
        let li: extern "efiapi" fn(u8, P, P, P, usize, *mut P) -> Status = field(self.bs, BS_LOAD_IMAGE);
        let mut im = null_mut();
        if li(0, self.h, c as P, null_mut(), 0, &mut im) != 0 {
            return false;
        }
        let si: extern "efiapi" fn(P, *mut usize, *mut *mut u16) -> Status = field(self.bs, BS_START_IMAGE);
        si(im, null_mut(), null_mut());
        true
    }
    pub unsafe fn windows(&self) -> Status {
        txt("=> Windows");
        eol();
        self.save_log();
        let own = self.own_volume();
        if self.launch_from(own) {
            return NOT_FOUND;
        }
        let (l, n) = self.handles(&G_FS);
        for i in 0..n {
            let v = *l.add(i);
            if v != own && self.launch_from(v) {
                return NOT_FOUND;
            }
        }
        self.screen("Go2Sx: Windows not found, back to the BIOS.\r\n");
        self.pause_ms(3000);
        NOT_FOUND // the BIOS goes on with the next boot entry
    }
    // True if a PCIe tunnel is open behind the controller (bus = bus of the upstream port)
    pub unsafe fn tunnels(&self, bus: u8) -> bool {
        let s = (self.read(bus, 0, 0, 0x18) >> 8) as u8;
        txt("Internal bus ");
        hex(s as u32, 2);
        eol();
        if s == 0 || s == 0xFF {
            return false;
        }
        let mut is_open = false;
        for d in 0u8..4 {
            let id = self.read(s, d, 0, 0);
            txt("  port ");
            dec(d as u32, 1);
            txt(" id ");
            hex(id, 8);
            if id == 0xFFFF_FFFF {
                eol();
                continue;
            }
            let link = self.read(s, d, 0, 0xD0) >> 16;
            let slot = self.read(s, d, 0, 0xD8) >> 16;
            let sb = (self.read(s, d, 0, 0x18) >> 8) as u8;
            let child = if sb == 0 || sb == 0xFF { 0xFFFF_FFFF } else { self.read(sb, 0, 0, 0) };
            txt(" LNKSTA ");
            hex(link, 4);
            txt(" SLTSTA ");
            hex(slot, 4);
            txt(" bus ");
            hex(sb as u32, 2);
            txt(" device ");
            hex(child, 8);
            // Ports 1 and 3 = the two Thunderbolt sockets (ACPI method TSCH)
            if (d == 1 || d == 3) && (link & 0x2000 != 0 || (child != 0xFFFF_FFFF && child != 0)) {
                is_open = true;
                txt(" OPEN")
            }
            eol();
        }
        is_open
    }
    pub unsafe fn mem(a: u64, n: u64) -> u64 {
        let mut v = 0;
        for i in 0..n {
            v |= (crate::read_byte(a + i) as u64) << (8 * i)
        }
        v
    }
    // Address of the GNVS area, which changes between boots: UEFI tables -> RSDP -> XSDT -> FADT -> DSDT -> OperationRegion GNVS
    pub unsafe fn gnvs(&self) -> u64 {
        let n: usize = field(self.st, 104);
        let t: *const u8 = field(self.st, 112);
        if t.is_null() || n > 200 {
            return 0;
        }
        let mut rsdp = 0u64;
        for i in 0..n {
            let e = t.add(24 * i);
            if (e as *const u64).read_unaligned() == 0x11D3_E4F1_8868_E871 {
                rsdp = (e.add(16) as *const u64).read_unaligned()
            }
        }
        if rsdp == 0 {
            return 0;
        }
        let xsdt = Self::mem(rsdp + 24, 8);
        if xsdt == 0 {
            return 0;
        }
        let l = Self::mem(xsdt + 4, 4);
        let mut p = 36;
        let mut dsdt = 0;
        while p + 8 <= l && p < 2000 {
            let f = Self::mem(xsdt + p, 8);
            if f != 0 && Self::mem(f, 4) == 0x5043_4146 {
                dsdt = Self::mem(f + 140, 8);
                if dsdt == 0 {
                    dsdt = Self::mem(f + 40, 4)
                }
            }
            p += 8
        }
        if dsdt == 0 || Self::mem(dsdt, 4) != 0x5444_5344 {
            return 0;
        }
        let l = Self::mem(dsdt + 4, 4);
        if l > 4_000_000 {
            return 0;
        }
        let mut a = dsdt + 36;
        while a + 12 < dsdt + l {
            if crate::read_byte(a) == 0x5B && Self::mem(a, 8) == 0x0C00_5356_4E47_805B {
                break;
            }
            a += 1
        }
        if a + 12 >= dsdt + l {
            0
        } else {
            Self::mem(a + 8, 4)
        }
    }
    // Read only: controller pins, as described in the ACPI tables
    pub unsafe fn dump_pins(&self) {
        let g = self.gnvs();
        txt("GNVS ");
        hex(g as u32, 8);
        eol();
        if g == 0 {
            return;
        }
        for (name, o, n) in [
            ("PWR ", 0xC43u64, 4u64),
            (" pol ", 0xC47, 1),
            (" RST ", 0xC48, 4),
            (" pol ", 0xC4C, 1),
            (" WAKE ", 0xC4D, 4),
            (" RTD3 ", 0xCE7, 1),
        ] {
            let mut v = 0u32;
            for i in 0..n {
                v |= (crate::read_byte(g + o + i) as u32) << (8 * i)
            }
            txt(name);
            hex(v, 2 * n as u32);
        }
        eol();
    }
    pub unsafe fn go2sx(&self, bus: u8) -> bool {
        self.write(bus, 0, 0, 0x54C, 5);
        let mut reply = 0;
        let mut ok = false;
        for i in 0u32..100 {
            self.pause_ms(50);
            reply = self.read(bus, 0, 0, 0x548);
            if reply != 0xFFFF_FFFF && reply & 1 != 0 {
                ok = true;
                txt("Go2Sx accepted in ms: ");
                dec((i + 1) * 50, 4);
                break;
            }
        }
        self.write(bus, 0, 0, 0x54C, 0);
        if !ok {
            txt("Go2Sx NO REPLY")
        }
        txt(", 548 = ");
        hex(reply, 8);
        eol();
        ok
    }
}

macro_rules! utf16 {
    ($s:literal) => {{
        const N: usize = $s.len();
        let b = $s.as_bytes();
        let mut r = [0u16; N + 1];
        let mut i = 0;
        while i < N {
            r[i] = b[i] as u16;
            i += 1
        }
        r
    }};
}
static VAR_NAME: [u16; 11] = utf16!("Go2SxTrial");
static LOG_NAME: [u16; 11] = utf16!("\\go2sx.log");
static WIN_NAME: [u16; 33] = utf16!("\\EFI\\Microsoft\\Boot\\bootmgfw.efi");

pub unsafe fn run(h: P, st: P) -> Status {
    let mut c = Ctx { h, st, bs: field(st, ST_BS), rt: field(st, ST_RT), pci: null_mut() };
    *addr_of_mut!(LOG_LEN) = 0;
    txt("== ");
    let t = c.time_now();
    eol();
    if !c.find_pci() {
        txt("Root Port 5 not found");
        eol();
        return c.windows();
    }
    let bus = (c.read(RP.0, RP.1, RP.2, 0x18) >> 8) as u8;
    let id = if bus == 0 || bus == 0xFF { 0xFFFF_FFFF } else { c.read(bus, 0, 0, 0) };
    txt("Controller bus ");
    hex(bus as u32, 2);
    txt(" id ");
    hex(id, 8);
    eol();
    if id != TBT_ID {
        txt("Unexpected controller, nothing sent");
        eol();
        return c.windows();
    }
    if c.tunnels(bus) {
        txt("Tunnels open");
        eol();
        if c.var_read() != 0 {
            c.var_write(0);
        }
        return c.windows();
    }
    txt("No tunnel");
    eol();
    let previous = c.var_read();
    if t == 0 {
        txt("Clock unreadable, nothing sent");
        eol();
        return c.windows();
    }
    if previous != 0 && t >= previous && t - previous < LOOP_GUARD_S {
        txt("Already tried less than 5 min ago, no new try");
        eol();
        c.var_write(0);
        return c.windows();
    }
    if !c.var_write(t) || c.var_read() != t {
        txt("Marker variable cannot be written, nothing sent");
        eol();
        return c.windows();
    }
    c.dump_pins();
    c.screen("Go2Sx: Thunderbolt tunnels closed, repairing then resetting...\r\n");
    if !c.go2sx(bus) {
        c.var_write(0);
        return c.windows();
    }
    txt("=> Reset CF9 = 06");
    eol();
    c.save_log();
    c.pause_ms(1000);
    // Direct OUT instruction: the BIOS PCI protocol can refuse port CF9 (outside its range), as seen in a first test.
    crate::port_out(0xCF9, 6);
    c.pause_ms(3000);
    // Backup: type 1 (warm, CF9 = 06). NEVER type 0: this BIOS then writes 0E = power cycle, and Go2Sx is lost.
    txt("CF9 had no effect, using a warm ResetSystem");
    eol();
    c.save_log();
    let rs: extern "efiapi" fn(u32, usize, usize, P) = field(c.rt, RT_RESET);
    rs(1, 0, 0, null_mut());
    c.windows()
}
