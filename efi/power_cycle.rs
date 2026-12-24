// Wakes up the Thunderbolt controller by power cycling it ALONE, with its two GPIO pads, without resetting the PC.
// This is the test version (E3b) that proved the sequence. Steps A and B never worked on this board, step C did, so a
// clean implementation only needs step C (see bios/TbtWake.c). The PCIe link is closed then reopened as in this BIOS's
// ACPI methods POFF (DL23) and PON_ (L23D). Step A: Go2Sx, link closed (E2h bit 2), F12 low, F12 high, link reopened (E2h bit 3).
// If the controller does not come back: B = link disabled then enabled; C = F12 low, power (GPP_G1) off for 1 s, then F12 high.
// Then the two commands of a normal boot (0x11 = security level 0, 0x31 = Boot On, as found in PlatformInitPostMem),
// PCI configuration restored, wait for the tunnels.
// In any doubt: F12 high, then the method that was already proven (Go2Sx + CF9h = 06h).
use crate::common::*;
use core::ptr::{addr_of, addr_of_mut, null_mut};
const G_PCIIO: Guid = Guid(0x4CF5B200, 0x68B8, 0x4CA5, [0x9E, 0xEC, 0xB2, 0x3E, 0x3F, 0x50, 0x02, 0x9A]);
const BS_DISCONNECT: usize = 272;
const PCIIO_LOCATION: usize = 112;
const RST_EXPECTED: u32 = 0x0810_000C; // GPP_F12, active low
const F12_DW0: u64 = 0x6A_0000 + 0x9E0 + 12 * 0x10; // table GPCS of the DSDT, group 0x10
const G1_DW0: u64 = 0x6D_0000 + 0x880 + 0x10;
const F1_DW0: u64 = 0x6A_0000 + 0x9E0 + 0x10;
const ABSENT: u32 = 0xFFFF_FFFF;
const LINK_ACTIVE: u32 = 0x2000_0000; // LNKSTA bit 13, read at offset 50h of the Root Port (LASX in ACPI)
const L23_ENTER: u32 = 0x0004_0000;
const L23_EXIT: u32 = 0x0008_0000; // E2h bits 2 and 3 (L23E and L23R in ACPI)
static mut G1: u64 = 0; // register of GPP_G1 if it is as expected, otherwise 0
static mut SAVED: [[u32; 64]; 8] = [[0; 64]; 8];
static mut FUNCS: [(u8, u8); 8] = [(0, 0); 8];
static mut N_FUNCS: usize = 0;

impl Ctx {
    unsafe fn line(&self, s: &str) {
        txt(s);
        eol()
    }
    // Address of the F12 register, or 0 if anything differs from what was read on the tested board
    unsafe fn f12_register(&self) -> u64 {
        let g = self.gnvs();
        if g == 0 {
            self.line("GNVS not found");
            return 0;
        }
        let rst = Self::mem(g + 0xC48, 4) as u32;
        let pol = Self::mem(g + 0xC4C, 1);
        let p = self.dsdt_name(0x0C42_564E_5008);
        let sb = if p == 0 { 0 } else { Self::mem(p + 0x9C, 4) };
        txt("RST ");
        hex(rst, 8);
        txt(" pol ");
        hex(pol as u32, 2);
        txt(" SBREG ");
        hex(sb as u32, 8);
        if rst != RST_EXPECTED || pol != 0 || sb < 0xC000_0000 || sb & 0xFF_FFFF != 0 {
            self.line(": NOT AS EXPECTED");
            return 0;
        }
        // G1 (power, expected high) and F1 (wake): read only, to check the address formula
        txt(" G1 ");
        hex(crate::read32(sb + G1_DW0), 8);
        txt(" F1 ");
        hex(crate::read32(sb + F1_DW0), 8);
        let v = crate::read32(sb + G1_DW0);
        let good = Self::mem(g + 0xC43, 4) == 0x0806_0001 && Self::mem(g + 0xC47, 1) == 1 && v & 0x3D01 == 1;
        *addr_of_mut!(G1) = if good { sb + G1_DW0 } else { 0 };
        if !good {
            txt(" (G1 not as expected, step C impossible)")
        }
        let v = crate::read32(sb + F12_DW0);
        txt(" F12 ");
        hex(v, 8);
        // GPIO mode (bits 10-13 = 0), output enabled (bit 8 = 0), level high (bit 0 = 1)
        if v == ABSENT || v & 0x3C00 != 0 || v & 0x100 != 0 || v & 1 == 0 {
            self.line(": NOT AS EXPECTED");
            return 0;
        }
        eol();
        sb + F12_DW0
    }
    // 32-bit value of a "Name(xxxx, DWord)" of the DSDT; pattern = 08, name, 0C (6 bytes)
    unsafe fn dsdt_name(&self, pattern: u64) -> u64 {
        let (d, l) = self.dsdt();
        if d == 0 {
            return 0;
        }
        let mut a = d + 36;
        while a + 10 < d + l {
            if crate::read_byte(a) == 0x08 && Self::mem(a, 6) == pattern {
                return Self::mem(a + 6, 4);
            }
            a += 1
        }
        0
    }
    unsafe fn dsdt(&self) -> (u64, u64) {
        let n: usize = field(self.st, 104);
        let t: *const u8 = field(self.st, 112);
        if t.is_null() || n > 200 {
            return (0, 0);
        }
        let mut rsdp = 0u64;
        for i in 0..n {
            let e = t.add(24 * i);
            if (e as *const u64).read_unaligned() == 0x11D3_E4F1_8868_E871 {
                rsdp = (e.add(16) as *const u64).read_unaligned()
            }
        }
        if rsdp == 0 {
            return (0, 0);
        }
        let x = Self::mem(rsdp + 24, 8);
        if x == 0 {
            return (0, 0);
        }
        let l = Self::mem(x + 4, 4);
        let mut p = 36;
        let mut d = 0;
        while p + 8 <= l && p < 2000 {
            let f = Self::mem(x + p, 8);
            if f != 0 && Self::mem(f, 4) == 0x5043_4146 {
                d = Self::mem(f + 140, 8);
                if d == 0 {
                    d = Self::mem(f + 40, 4)
                }
            }
            p += 8
        }
        if d == 0 || Self::mem(d, 4) != 0x5444_5344 {
            return (0, 0);
        }
        let l = Self::mem(d + 4, 4);
        if l > 4_000_000 {
            (0, 0)
        } else {
            (d, l)
        }
    }
    unsafe fn set_level(&self, a: u64, high: bool) -> bool {
        let v = crate::read32(a);
        crate::write32(a, if high { v | 1 } else { v & !1 });
        crate::read32(a) & 1 == high as u32
    }
    unsafe fn rp(&self, r: u16) -> u32 {
        self.read(RP.0, RP.1, RP.2, r)
    }
    unsafe fn ext_capability(&self, id: u32) -> u16 {
        let mut p = 0x100u16;
        let mut i = 0;
        while p >= 0x100 && i < 40 {
            let v = self.rp(p);
            if v == ABSENT || v == 0 {
                return 0;
            }
            if v & 0xFFFF == id {
                return p;
            }
            p = (v >> 20) as u16 & 0xFFC;
            i += 1
        }
        0
    }
    unsafe fn rp_state(&self, when: &str) {
        txt("  RP ");
        txt(when);
        for r in [0x50u16, 0x58, 0xE0, 0x328] {
            put(b' ');
            hex(r as u32, 3);
            put(b'=');
            hex(self.rp(r), 8)
        }
        let p = self.ext_capability(0x1D);
        if p != 0 {
            txt(" DPC=");
            hex(self.rp(p + 4), 8);
            put(b' ');
            hex(self.rp(p + 8), 8)
        }
        eol();
    }
    // Asks the Root Port to close (L23_ENTER) or reopen (L23_EXIT) the link; the bit clears itself when done
    unsafe fn l23(&self, bit: u32) {
        let v = self.rp(0xE0);
        self.write(RP.0, RP.1, RP.2, 0xE0, v | bit);
        let mut i = 0u32;
        while i < 32 && self.rp(0xE0) & bit != 0 {
            self.pause_ms(10);
            i += 1
        }
        txt(if bit == L23_ENTER { "Link closed" } else { "Link reopened" });
        txt(if i < 32 { " in ms " } else { ": NO REPLY in ms " });
        dec(i * 10, 4);
        eol();
    }
    // Waits for the link, then for the controller (never read while the link is down)
    unsafe fn wait_back(&self, bus: u8, step: &str, ms: u32) -> bool {
        txt("Step ");
        txt(step);
        let mut link = ABSENT;
        let mut id = ABSENT;
        let mut i = 0u32;
        while i * 10 < ms {
            if self.rp(0x50) & LINK_ACTIVE != 0 {
                if link == ABSENT {
                    link = i * 10
                }
                id = self.read(bus, 0, 0, 0);
                if id == TBT_ID {
                    break;
                }
            }
            self.pause_ms(10);
            i += 1;
        }
        if link == ABSENT {
            txt(": link NEVER active")
        } else {
            txt(": link active in ms ");
            dec(link, 5)
        }
        if id == TBT_ID {
            txt(", controller back in ms ");
            dec(i * 10, 5);
            txt(", register 18 = ");
            hex(self.read(bus, 0, 0, 0x18), 8);
            eol();
            true
        } else {
            txt(", controller NOT back in ms ");
            dec(ms, 5);
            txt(", id ");
            hex(id, 8);
            eol();
            false
        }
    }
    unsafe fn save(&self, b: u8, d: u8) {
        let n = *addr_of!(N_FUNCS);
        if n == 8 || b == 0 || b == 0xFF || self.read(b, d, 0, 0) == ABSENT {
            return;
        }
        let c = addr_of_mut!(SAVED) as *mut u32;
        for i in 0..64usize {
            c.add(n * 64 + i).write_volatile(self.read(b, d, 0, 4 * i as u16))
        }
        (addr_of_mut!(FUNCS) as *mut (u8, u8)).add(n).write_volatile((b, d));
        *addr_of_mut!(N_FUNCS) = n + 1;
    }
    unsafe fn saved(k: usize, o: usize) -> u32 {
        (addr_of!(SAVED) as *const u32).add(k * 64 + o / 4).read_volatile()
    }
    unsafe fn capability(k: usize, id: u8) -> usize {
        let mut p = Self::saved(k, 0x34) as usize & 0xFC;
        let mut i = 0;
        while p >= 0x40 && i < 48 {
            let v = Self::saved(k, p);
            if v as u8 == id {
                return p;
            }
            p = (v >> 8) as usize & 0xFC;
            i += 1
        }
        0
    }
    // Restores the configuration of a function that was reset (the "status" halves, cleared by writing 1, receive 0)
    unsafe fn restore(&self, k: usize) -> bool {
        let (b, d) = (addr_of!(FUNCS) as *const (u8, u8)).add(k).read_volatile();
        let mut i = 0;
        while self.read(b, d, 0, 0) != Self::saved(k, 0) {
            if i == 200 {
                return false;
            }
            self.pause_ms(10);
            i += 1
        }
        let bridge = (Self::saved(k, 0x0C) >> 16) & 0x7F == 1;
        if bridge {
            self.write(b, d, 0, 0x18, Self::saved(k, 0x18))
        }
        for o in [0x10usize, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30, 0x3C] {
            if (!bridge && (o == 0x28 || o == 0x2C)) || (bridge && o == 0x18) {
                continue;
            }
            let v = Self::saved(k, o);
            self.write(b, d, 0, o as u16, if bridge && o == 0x1C { v & 0xFFFF } else { v });
        }
        let p = Self::capability(k, 0x10);
        if p != 0 {
            for q in [0x08usize, 0x10, 0x18, 0x28, 0x30] {
                if p + q < 256 {
                    self.write(b, d, 0, (p + q) as u16, Self::saved(k, p + q) & 0xFFFF)
                }
            }
        }
        let p = Self::capability(k, 0x01);
        if p != 0 {
            self.write(b, d, 0, p as u16 + 4, Self::saved(k, p + 4) & 0x7FFF)
        }
        self.write(b, d, 0, 0x04, Self::saved(k, 0x04) & 0xFFFF);
        let o = if bridge { 0x18 } else { 0x10 };
        self.read(b, d, 0, o) == Self::saved(k, o as usize) && (self.read(b, d, 0, 4) ^ Self::saved(k, 4)) & 0x7 == 0
    }
    // The BIOS must let go of the (USB) controllers behind the Thunderbolt controller before they are reset
    unsafe fn release(&self, from: u8, a: u8) -> bool {
        let (l, n) = self.handles(&G_PCIIO);
        let mut ok = true;
        for i in 0..n {
            let h = *l.add(i);
            let p = self.protocol(h, &G_PCIIO);
            if p.is_null() {
                continue;
            }
            let g: extern "efiapi" fn(P, *mut usize, *mut usize, *mut usize, *mut usize) -> Status =
                field(p, PCIIO_LOCATION);
            let mut v = [0usize; 4];
            let q = v.as_mut_ptr();
            if g(p, q, q.add(1), q.add(2), q.add(3)) != 0 {
                continue;
            }
            if v[0] != 0
                || v[1] < from as usize
                || v[1] > a as usize
                || (self.read(v[1] as u8, v[2] as u8, v[3] as u8, 0x0C) >> 16) & 0x7F != 0
            {
                continue;
            }
            let f: extern "efiapi" fn(P, P, P) -> Status = field(self.bs, BS_DISCONNECT);
            let s = f(h, null_mut(), null_mut());
            txt("Driver released ");
            hex(v[1] as u32, 2);
            txt(" status ");
            hex((s >> 32) as u32 | s as u32, 8);
            eol();
            if s != 0 {
                ok = false
            }
        }
        ok
    }
    unsafe fn command(&self, bus: u8, v: u32) -> bool {
        txt("Command ");
        hex(v, 4);
        self.write(bus, 0, 0, 0x54C, v);
        let mut reply = 0;
        let mut ok = false;
        let mut i = 0u32;
        while i < 250 {
            self.pause_ms(20);
            i += 1;
            reply = self.read(bus, 0, 0, 0x548);
            if reply != ABSENT && reply & 1 != 0 {
                ok = true;
                break;
            }
        }
        self.write(bus, 0, 0, 0x54C, 0);
        txt(if ok { " accepted in ms " } else { " NO REPLY in ms " });
        dec(i * 20, 4);
        txt(", 548 = ");
        hex(reply, 8);
        eol();
        let mut j = 0;
        while j < 50 && self.read(bus, 0, 0, 0x548) & 1 != 0 {
            self.pause_ms(20);
            j += 1
        }
        ok
    }
    // bit 0: device visible behind port 1; bit 1: behind port 3
    unsafe fn open_ports(&self, s: u8) -> u8 {
        let mut r = 0;
        for (d, bit) in [(1u8, 1u8), (3, 2)] {
            let b = (self.read(s, d, 0, 0x18) >> 8) as u8;
            if b == 0 || b == 0xFF {
                continue;
            }
            let i = self.read(b, 0, 0, 0);
            if i != ABSENT && i & 0xFFFF > 1 {
                r |= bit
            }
        }
        r
    }
    // Clears the errors the Root Port noted while the link was down, then restores its error settings
    unsafe fn clean_rp(&self, devctl: u32) {
        let (b, d, f) = RP;
        let v = self.read(b, d, f, 0x1C);
        self.write(b, d, f, 0x1C, v);
        let p = self.ext_capability(1);
        if p != 0 {
            for q in [4u16, 0x10, 0x30] {
                let e = self.read(b, d, f, p + q);
                if e != 0 {
                    self.write(b, d, f, p + q, e)
                }
            }
        }
        let v = self.read(b, d, f, 0x58);
        self.write(b, d, f, 0x58, v);
        self.write(b, d, f, 0x48, devctl & 0xFFFF | 0x000F_0000);
    }
    // The method of go2sx.efi
    unsafe fn fallback(&self, bus: u8, go2sx_again: bool) -> Status {
        if go2sx_again {
            if self.read(bus, 0, 0, 0) == TBT_ID {
                self.go2sx(bus);
            } else {
                self.line("Controller absent, no Go2Sx")
            }
        }
        self.line("=> FALLBACK: reset CF9 = 06");
        self.save_log();
        self.pause_ms(1000);
        crate::port_out(0xCF9, 6);
        self.pause_ms(3000);
        self.line("CF9 had no effect, using a warm ResetSystem");
        self.save_log();
        let rs: extern "efiapi" fn(u32, usize, usize, P) = field(self.rt, RT_RESET);
        rs(1, 0, 0, null_mut());
        self.windows()
    }
}

pub unsafe fn run_power_cycle(h: P, st: P) -> Status {
    let mut c = Ctx { h, st, bs: field(st, ST_BS), rt: field(st, ST_RT), pci: null_mut() };
    *addr_of_mut!(LOG_LEN) = 0;
    *addr_of_mut!(N_FUNCS) = 0;
    txt("== power cycle == ");
    let t = c.time_now();
    eol();
    if !c.find_pci() {
        c.line("Root Port 5 not found");
        return c.windows();
    }
    let r18 = c.read(RP.0, RP.1, RP.2, 0x18);
    let bus = (r18 >> 8) as u8;
    let last = (r18 >> 16) as u8;
    let id = if bus == 0 || bus == 0xFF { ABSENT } else { c.read(bus, 0, 0, 0) };
    txt("Controller bus ");
    hex(bus as u32, 2);
    txt(" id ");
    hex(id, 8);
    eol();
    if id != TBT_ID {
        c.line("Unexpected controller, nothing sent");
        return c.windows();
    }
    if c.tunnels(bus) {
        c.line("Tunnels open");
        if c.var_read() != 0 {
            c.var_write(0);
        }
        return c.windows();
    }
    c.line("No tunnel");
    let previous = c.var_read();
    if t == 0 {
        c.line("Clock unreadable, nothing sent");
        return c.windows();
    }
    if previous != 0 && t >= previous && t - previous < LOOP_GUARD_S {
        c.line("Already tried less than 5 min ago, no new try");
        c.var_write(0);
        return c.windows();
    }
    if !c.var_write(t) || c.var_read() != t {
        c.line("Marker variable cannot be written, nothing sent");
        return c.windows();
    }
    c.screen("Repairing Thunderbolt. The screen can stay black until Windows starts (1 to 2 minutes).\r\n");
    c.pause_ms(2000);

    let f12 = c.f12_register();
    if f12 == 0 {
        return c.fallback(bus, true);
    }
    let s = (c.read(bus, 0, 0, 0x18) >> 8) as u8;
    c.save(bus, 0);
    for d in 0u8..4 {
        c.save(s, d)
    }
    for d in [0u8, 2] {
        let b = (c.read(s, d, 0, 0x18) >> 8) as u8;
        c.save(b, 0)
    }
    let n = *addr_of!(N_FUNCS);
    txt("Configurations saved: ");
    dec(n as u32, 1);
    eol();
    if !c.release(bus, last) {
        c.line("A BIOS driver refuses to let go");
        return c.fallback(bus, true);
    }
    if !c.go2sx(bus) {
        c.var_write(0);
        return c.windows();
    }
    let devctl = c.read(RP.0, RP.1, RP.2, 0x48);
    c.line("F12 is about to go low");
    c.save_log();

    c.write(RP.0, RP.1, RP.2, 0x48, devctl & 0xFFF0);
    c.rp_state("before   ");
    c.l23(L23_ENTER);
    c.rp_state("closed   ");
    if !c.set_level(f12, false) {
        c.set_level(f12, true);
        c.line("F12 locked, does not move");
        return c.fallback(bus, false);
    }
    c.pause_ms(200);
    c.rp_state("F12 low  ");
    let high = c.set_level(f12, true);
    if !high {
        c.line("F12 does not go high again");
        return c.fallback(bus, false);
    }
    c.pause_ms(100);
    c.l23(L23_EXIT);
    let mut back = c.wait_back(bus, "A", 3000);
    c.rp_state("step A   ");
    if !back {
        let p = c.ext_capability(0x1D);
        if p != 0 {
            let v = c.rp(p + 8);
            if v & 1 != 0 {
                txt("DPC triggered, cleared");
                eol();
                c.write(RP.0, RP.1, RP.2, p + 8, v)
            }
        }
        let k = c.rp(0x50) & 0xFFFF;
        c.write(RP.0, RP.1, RP.2, 0x50, k | 0x10);
        c.pause_ms(100);
        c.write(RP.0, RP.1, RP.2, 0x50, k & !0x10);
        back = c.wait_back(bus, "B (link disabled then enabled)", 3000);
        c.rp_state("step B   ");
    }
    c.save_log();
    let g1 = *addr_of!(G1);
    if !back && g1 != 0 {
        c.set_level(f12, false);
        c.pause_ms(10);
        let low = c.set_level(g1, false);
        c.pause_ms(1000);
        c.rp_state("G1 low   ");
        let high = c.set_level(g1, true);
        c.pause_ms(300);
        let high2 = c.set_level(f12, true);
        c.pause_ms(100);
        if !low || !high || !high2 {
            c.line("A pad does not follow its order")
        }
        back = c.wait_back(bus, "C (power off for 1 s)", 5000);
        c.rp_state("step C   ");
    }
    if !back {
        return c.fallback(bus, true);
    }

    let ok = c.command(bus, 0x0011) & c.command(bus, 0x0031);
    for k in 0..n {
        let r = c.restore(k);
        let (b, d) = (addr_of!(FUNCS) as *const (u8, u8)).add(k).read_volatile();
        txt("Configuration restored ");
        hex(b as u32, 2);
        put(b':');
        hex(d as u32, 2);
        txt(if r { " OK" } else { " FAILED" });
        eol();
    }
    c.save_log();
    if !ok {
        c.line("One command got no reply, waiting for the tunnels anyway")
    }
    let mut i = 0u32;
    let mut first = 0u32;
    let mut v = 0u8;
    while i < 150 {
        v = c.open_ports(s);
        if v != 0 && first == 0 {
            first = i + 1
        }
        if v == 3 || (first != 0 && i + 1 - first >= 50) {
            break;
        }
        c.pause_ms(100);
        i += 1
    }
    txt("Open ports: ");
    dec(v as u32, 1);
    txt(" (1 = port 1, 2 = port 3, 3 = both), waited ms ");
    dec(i * 100, 5);
    eol();
    c.tunnels(bus);
    if v == 0 {
        c.line("No tunnel after the controller power cycle");
        return c.fallback(bus, true);
    }
    c.clean_rp(devctl);
    c.var_write(0);
    c.line("SUCCESS: tunnels open without resetting the PC");
    c.windows()
}
