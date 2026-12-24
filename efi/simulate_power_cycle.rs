// Fake BIOS and fake Thunderbolt controller to try power_cycle.rs on a normal PC: rustc --edition 2021 simulate_power_cycle.rs && ./simulate_power_cycle [DSDT.aml]
#![allow(static_mut_refs, dead_code)]
mod common;
mod power_cycle;
use common::{Guid, P};
type C = [u32; 1024];
// 0 Root Port, 1 upstream port, 2-5 ports 0 to 3, 6 NHI, 7 xHCI, 8 XDR display, 9 Apollo, 10 chipset USB device (must not be released)
struct State {
    f: Vec<C>,
    fresh: Vec<C>,
    alive: bool,
    back_at: u64,
    t: u64,
    f12: u32,
    locked: bool,
    stuck: bool,
    ack5: bool,
    ack: bool,
    delay: u64,
    opens: u8,
    tunnels_at: u64,
    sl: bool,
    asleep: bool,
    needs: u8,
    g1: u32,
    was_cut: bool,
    l23: bool,
    e0: u32,
    e0_fin: u64,
    cold_ok: bool,
    dpc: bool,
    dpc_after: bool,
    refuse: bool,
    rst: u32,
    ev: Vec<String>,
    var: u64,
    log: Vec<u8>,
    reset: bool,
    sec: u8,
}
static mut E: Option<State> = None;
fn e() -> &'static mut State {
    unsafe { E.as_mut().unwrap() }
}
fn ev(s: String) {
    if e().ev.last() != Some(&s) {
        e().ev.push(s)
    }
}
const ABSENT: u32 = 0xFFFF_FFFF;
fn tick() {
    let s = e();
    if s.back_at != 0 && s.t >= s.back_at {
        s.back_at = 0;
        s.alive = true;
        for i in 1..8 {
            s.f[i] = s.fresh[i]
        }
    }
}
fn link() -> bool {
    tick();
    let s = e();
    s.alive && !s.l23 && s.f[0][0x50 / 4] & 0x10 == 0 && !s.dpc
}
fn sec(i: usize) -> u8 {
    (e().f[i][6] >> 8) as u8
}
fn who(b: u8, d: u8, f: u8) -> Option<usize> {
    tick();
    let s = e();
    if (b, d, f) == (0, 0x1C, 4) {
        return Some(0);
    }
    if (b, d, f) == (0, 0x14, 0) {
        return Some(10);
    }
    if f != 0 || !link() || b == 0 {
        return None;
    }
    if b == sec(0) {
        return if d == 0 { Some(1) } else { None };
    }
    if sec(1) != 0 && b == sec(1) {
        return if d < 4 { Some(2 + d as usize) } else { None };
    }
    if d != 0 {
        return None;
    }
    let is_open = |k: u8| s.tunnels_at != 0 && s.t >= s.tunnels_at && s.opens & k != 0;
    for (p, x) in [(2, 6usize), (4, 7)] {
        if sec(p) == b {
            return Some(x);
        }
    }
    if sec(3) == b && is_open(1) {
        return Some(8);
    }
    if sec(5) == b && is_open(2) {
        return Some(9);
    }
    None
}
fn dec(a: u64) -> (u8, u8, u8, u16) {
    ((a >> 24) as u8, (a >> 16) as u8, (a >> 8) as u8, if a >> 32 != 0 { (a >> 32) as u16 } else { a as u16 & 0xFF })
}
extern "efiapi" fn pr(_: P, w: u32, a: u64, n: usize, b: P) -> usize {
    unsafe {
        assert!(w == 2 && n == 1);
        let k = dec(a);
        assert_eq!(k.3 % 4, 0);
        let mut v = who(k.0, k.1, k.2).map_or(ABSENT, |i| e().f[i][k.3 as usize / 4]);
        if (k.0, k.1, k.2) == (0, 0x1C, 4) {
            if k.3 == 0x50 && link() {
                v |= 0x2000_0000
            }
            if k.3 == 0xE0 && e().t < e().e0_fin {
                v |= e().e0
            }
            if k.3 == 0x228 && e().dpc {
                v |= 1
            }
        }
        *(b as *mut u32) = v;
        0
    }
}
extern "efiapi" fn pw(_: P, w: u32, a: u64, n: usize, b: P) -> usize {
    unsafe {
        assert!(w == 2 && n == 1);
        let k = dec(a);
        let v = *(b as *const u32);
        let Some(i) = who(k.0, k.1, k.2) else {
            ev(format!("LOST WRITE {:02X}:{:02X} {:X}", k.0, k.1, k.3));
            return 0;
        };
        let r = k.3 as usize / 4;
        let s = e();
        if i == 1 && k.3 == 0x54C {
            ev(format!("54C={:X}", v));
            let ok = if v == 5 { s.ack5 } else { s.ack };
            s.f[1][0x548 / 4] = if v != 0 && ok { v | 1 } else { 0 };
            if v == 5 && ok {
                s.asleep = true
            }
            if v == 0x11 && ok {
                s.sl = true
            }
            if v == 0x31 && ok && s.sl && s.reset && (s.asleep || s.was_cut && s.cold_ok) {
                s.tunnels_at = s.t + s.delay
            }
            return 0;
        }
        if i == 0 && k.3 == 0xE0 {
            assert_eq!((v ^ s.f[0][r]) & !0xC_0000, 0);
            s.e0 = v & 0xC_0000;
            s.e0_fin = s.t + 30;
            if s.e0 == 0x4_0000 {
                ev("LINK-".into());
                s.l23 = true
            } else {
                ev("LINK+".into());
                let was = s.l23;
                s.l23 = false;
                if s.needs == 1 && was && s.f12 & 1 == 1 && s.reset {
                    s.back_at = s.t + 700
                }
            }
            return 0;
        }
        if i == 0 && k.3 == 0x50 && (v ^ s.f[0][r]) & 0x10 != 0 {
            ev(format!("LDIS={}", v >> 4 & 1));
            if v & 0x10 == 0 && s.needs == 2 && s.reset && s.f12 & 1 == 1 {
                s.back_at = s.t + 300
            }
        }
        if i == 0 && k.3 == 0x228 {
            if v & 1 != 0 && s.dpc {
                ev("DPC cleared".into());
                s.dpc = false
            }
            return 0;
        }
        assert!(k.3 < 0x100 || i == 0, "extended write {:X}", k.3);
        // registers that are half control, half status: the status (upper half) is cleared by writing 1
        let mixed = [0x04u16, 0x48, 0x50, 0x58, 0xC8, 0xD0, 0xD8, 0xE8, 0xF0].contains(&k.3)
            || (k.3 == 0x1C && s.f[i][3] >> 16 & 0x7F == 1);
        if mixed {
            let h = s.f[i][r] & 0xFFFF_0000 & !v;
            s.f[i][r] = h | v & 0xFFFF
        } else if k.3 >= 0x100 {
            s.f[i][r] &= !v
        } else {
            s.f[i][r] = v
        }
        0
    }
}
pub unsafe fn port_out(p: u16, v: u8) {
    ev(format!("OUT {:X}={:X} F12={}", p, v, e().f12 & 1))
}
const F12: u64 = 0xE06A_0AA0;
const G1: u64 = 0xE06D_0890;
pub unsafe fn read32(a: u64) -> u32 {
    match a {
        G1 => e().g1,
        0xE06A_09F0 => 0x4088_0102,
        _ => {
            assert_eq!(a, F12);
            e().f12
        }
    }
}
pub unsafe fn write32(a: u64, v: u32) {
    let s = e();
    if a == G1 {
        assert_eq!((s.g1 ^ v) & !1, 0);
        assert_eq!(s.f12 & 1, 0, "G1 changes while F12 is high");
        if s.g1 != v {
            ev(format!("G1={}", v & 1))
        }
        if v & 1 == 0 {
            s.was_cut = true;
            s.asleep = false
        }
        s.g1 = v;
        return;
    }
    assert_eq!(a, F12);
    assert_eq!((s.f12 ^ v) & !1, 0, "another bit than the level changes");
    if s.locked || (s.stuck && v & 1 == 1) {
        return;
    }
    if s.f12 != v {
        ev(format!("F12={}", v & 1))
    }
    let previous = s.f12 & 1;
    s.f12 = v;
    if previous == 1 && v & 1 == 0 {
        s.alive = false;
        s.back_at = 0;
        if s.dpc_after {
            s.dpc = true;
            s.dpc_after = false
        }
        s.reset = false;
        s.sl = false;
        s.tunnels_at = 0;
        s.f[0][0x58 / 4] |= 0x0100_0000;
        s.f[0][0x104 / 4] = 0x20
    }
    if previous == 0 && v & 1 == 1 {
        s.reset = true;
        if s.g1 & 1 == 1 && (s.needs == 0 || s.needs == 3 && s.was_cut) {
            s.back_at = s.t + 700
        }
    }
}
pub unsafe fn read_byte(a: u64) -> u8 {
    let s = e();
    if (0x429C4000..0x429C4D1A).contains(&a) {
        let o = a - 0x429C4000;
        return match o {
            0xC48..=0xC4B => (s.rst >> (8 * (o - 0xC48))) as u8,
            0xC43..=0xC46 => (0x0806_0001u32 >> (8 * (o - 0xC43))) as u8,
            0xC47 => 1,
            _ => 0,
        };
    }
    if (0x42B01B18..0x42B01B18 + 0x37A).contains(&a) {
        return match a - 0x42B01B18 {
            0x9F => 0xE0,
            0x9C..=0x9E => 0,
            x => x as u8,
        };
    }
    (a as *const u8).read()
}
static mut T: [[usize; 48]; 12] = [[0; 48]; 12];
static PLACES: [(usize, usize, usize); 5] = [(0, 0x14, 0), (0, 0x1C, 4), (7, 0, 0), (9, 0, 0), (0x3D, 0, 0)];
static DEV_PATH: [u8; 12] = [4, 1, 8, 0, 0xBB, 1, 2, 3, 0x7F, 0xFF, 4, 0];
fn t(i: usize) -> P {
    unsafe { T[i].as_mut_ptr() as P }
}
extern "efiapi" fn out(_: P, _: *const u16) -> usize {
    0
}
extern "efiapi" fn stall(us: usize) -> usize {
    e().t += us as u64 / 1000;
    0
}
extern "efiapi" fn hp(h: P, g: *const Guid, r: *mut P) -> usize {
    unsafe {
        let h = h as usize;
        *r = match (h, (*g).0) {
            (1, 0x5B1B31A1) => t(2),
            (100, 0x964E5B22) => t(3),
            (200, 0x964E5B22) => t(4),
            (200, 0x09576E91) => DEV_PATH.as_ptr() as P,
            (300, 0x2F707EBB) => t(1),
            (400..=404, 0x4CF5B200) => t(7 + h - 400),
            _ => return 1 << 63 | 3,
        };
        0
    }
}
static L1: [usize; 1] = [300];
static L2: [usize; 2] = [100, 200];
static L3: [usize; 5] = [400, 401, 402, 403, 404];
extern "efiapi" fn lhb(_: u32, g: *const Guid, _: P, n: *mut usize, l: *mut *const usize) -> usize {
    unsafe {
        let x: &[usize] = match (*g).0 {
            0x2F707EBB => &L1,
            0x4CF5B200 => &L3,
            _ => &L2,
        };
        *n = x.len();
        *l = x.as_ptr();
        0
    }
}
extern "efiapi" fn place(p: P, s: *mut usize, b: *mut usize, d: *mut usize, f: *mut usize) -> usize {
    unsafe {
        let i = (0..5).find(|i| t(7 + i) == p).unwrap();
        *s = 0;
        *b = PLACES[i].0;
        *d = PLACES[i].1;
        *f = PLACES[i].2;
        0
    }
}
extern "efiapi" fn disc(h: P, a: P, b: P) -> usize {
    assert!(a.is_null() && b.is_null());
    ev(format!("RELEASE {:X}", PLACES[h as usize - 400].0));
    if e().refuse {
        1 << 63 | 7
    } else {
        0
    }
}
extern "efiapi" fn gt(t: *mut u8, _: P) -> usize {
    unsafe {
        let v = [0xEAu8, 0x07, 12, 24, 17, 55, e().sec, 0];
        for i in 0..8 {
            *t.add(i) = v[i]
        }
        0
    }
}
extern "efiapi" fn gv(_: *const u16, _: *const Guid, _: *mut u32, n: *mut usize, b: P) -> usize {
    unsafe {
        if e().var == 0 {
            return 1 << 63 | 14;
        }
        *n = 8;
        *(b as *mut u64) = e().var;
        0
    }
}
extern "efiapi" fn sv(_: *const u16, _: *const Guid, _: u32, n: usize, b: P) -> usize {
    unsafe {
        e().var = if n == 0 { 0 } else { *(b as *const u64) };
        ev(if n == 0 { "VAR=0" } else { "VAR" }.into());
        0
    }
}
extern "efiapi" fn rs(t: u32, _: usize, _: usize, _: P) {
    ev(format!("ResetSystem {}", t))
}
extern "efiapi" fn ov(fs: P, r: *mut P) -> usize {
    unsafe {
        *r = if fs == t(3) { t(5) } else { t(6) };
        0
    }
}
fn name(p: *const u16) -> String {
    unsafe {
        let mut s = String::new();
        let mut i = 0;
        while *p.add(i) != 0 {
            s.push(*p.add(i) as u8 as char);
            i += 1
        }
        s
    }
}
extern "efiapi" fn op(d: P, r: *mut P, n: *const u16, _: u64, _: u64) -> usize {
    unsafe {
        let ok = if name(n) == "\\go2sx.log" { d == t(5) } else { d == t(6) };
        if ok {
            *r = t(0);
            0
        } else {
            1 << 63 | 14
        }
    }
}
extern "efiapi" fn cl(_: P) -> usize {
    0
}
extern "efiapi" fn wr(_: P, n: *mut usize, b: *const u8) -> usize {
    unsafe {
        assert!(*n < 3000, "log truncated");
        e().log.extend_from_slice(std::slice::from_raw_parts(b, *n));
        0
    }
}
extern "efiapi" fn gp(_: P, p: *mut u64) -> usize {
    unsafe {
        *p = 0;
        0
    }
}
extern "efiapi" fn sp(_: P, _: u64) -> usize {
    0
}
extern "efiapi" fn li(_: u8, _: P, _: P, _: P, _: usize, r: *mut P) -> usize {
    unsafe {
        *r = 77 as P;
        0
    }
}
extern "efiapi" fn si(_: P, _: *mut usize, _: *mut *mut u16) -> usize {
    ev(format!("WINDOWS F12={}", e().f12 & 1));
    0
}
fn tables() -> *const u8 {
    let mut d = std::env::args().nth(1).map(|f| std::fs::read(f).unwrap()).unwrap_or_else(|| {
        let mut d = b"DSDT".to_vec();
        d.resize(500, 0x5B);
        d.extend(b"\x5B\x80GNVS\x00\x0C\x00\x40\x9C\x42\x0B\x1A\x0D\x08PNVB\x0C\x18\x1B\xB0\x42");
        d.resize(700, 0x08);
        d
    });
    let l = d.len() as u32;
    d[4..8].copy_from_slice(&l.to_le_bytes());
    let d = d.leak();
    let pt = |v: &mut [u8], o: usize, a: *const u8| v[o..o + 8].copy_from_slice(&(a as u64).to_le_bytes());
    let mut f = vec![0u8; 276];
    f[..4].copy_from_slice(b"FACP");
    pt(&mut f, 140, d.as_ptr());
    let f = f.leak();
    let mut x = vec![0u8; 44];
    x[4] = 44;
    pt(&mut x, 36, f.as_ptr());
    let x = x.leak();
    let mut r = vec![0u8; 36];
    pt(&mut r, 24, x.as_ptr());
    let r = r.leak();
    let mut c = vec![0u8; 24];
    c[..16].copy_from_slice(&[
        0x71, 0xE8, 0x68, 0x88, 0xF1, 0xE4, 0xD3, 0x11, 0xBC, 0x22, 0, 0x80, 0xC7, 0x3C, 0x88, 0x81,
    ]);
    pt(&mut c, 16, r.as_ptr());
    c.leak().as_ptr()
}
fn config(id: u32, bridge: bool, r18: u32) -> C {
    let mut c = [0u32; 1024];
    c[0] = id;
    c[1] = 0x0010_0007;
    c[3] = if bridge { 0x0001_0000 } else { 0 };
    c[13] = 0x80;
    c[0x80 / 4] = 0x0003_C001;
    c[0x84 / 4] = 0x8;
    c[0xC0 / 4] = 0x0002_0010;
    c[0xC8 / 4] = 0x0010_2810;
    c[0xD0 / 4] = 0x1041_0040;
    c[0xD8 / 4] = 0x0040_1000;
    c[0xE8 / 4] = 0x400;
    c[0xF0 / 4] = 0x1;
    if bridge {
        c[6] = r18;
        c[7] = 0x2000_00F1;
        c[8] = 0x7000_6000;
        c[9] = 0x0001_1001;
        c[10] = 0x40;
        c[11] = 0x41;
        c[15] = 0x0002_00FF
    } else {
        c[4] = 0x7010_0000;
        c[5] = 0x1;
        c[15] = 0xFF
    }
    c
}
fn case(title: &str, expected: &str, setup: impl Fn(&mut State)) -> bool {
    unsafe {
        let b = 0x1136_8086;
        let mut f = vec![
            config(0x7A3C_8086, true, 0x0070_0700),
            config(b, true, 0x0070_0807),
            config(b, true, 0x0009_0908),
            config(b, true, 0x003C_0A08),
            config(b, true, 0x003D_3D08),
            config(b, true, 0x0070_3E08),
            config(0x1137_8086, false, 0),
            config(0x1138_8086, false, 0),
            config(0x15EF_8086, true, 0),
            config(0x15C0_8086, true, 0),
            config(0x7A60_8086, false, 0),
        ];
        f[0][0x48 / 4] = 0x000F;
        f[0][0x100 / 4] = 0x2201_0001;
        f[0][0x220 / 4] = 0x0001_001D;
        f[0][0xE0 / 4] = 0x0100_0300;
        f[0][0x50 / 4] = 0x5041_0040;
        let mut fresh = f.clone();
        for i in 1..8 {
            for r in [1usize, 4, 5, 6, 7, 8, 9, 10, 11, 15, 0xC8 / 4, 0xD0 / 4, 0xD8 / 4, 0xE8 / 4] {
                if !(r == 6 && i > 5) {
                    fresh[i][r] = 0
                }
            }
        }
        let mut s = State {
            f,
            fresh,
            alive: true,
            back_at: 0,
            t: 0,
            f12: 0x8400_0201,
            locked: false,
            stuck: false,
            ack5: true,
            ack: true,
            delay: 2500,
            opens: 3,
            tunnels_at: 0,
            sl: false,
            asleep: false,
            needs: 1,
            g1: 0x8400_0201,
            was_cut: false,
            l23: false,
            e0: 0,
            e0_fin: 0,
            cold_ok: true,
            dpc: false,
            dpc_after: false,
            refuse: false,
            rst: 0x0810_000C,
            ev: vec![],
            var: 0,
            log: vec![],
            reset: false,
            sec: 30,
        };
        setup(&mut s);
        let start = s.f.clone();
        E = Some(s);
        for (o, x) in [
            (8, op as usize),
            (16, cl as usize),
            (40, wr as usize),
            (48, gp as usize),
            (56, sp as usize),
            (80, cl as usize),
        ] {
            T[0][o / 8] = x;
            T[5][o / 8] = x;
            T[6][o / 8] = x
        }
        T[1][7] = pr as usize;
        T[1][8] = pw as usize;
        T[2][3] = 100;
        T[3][1] = ov as usize;
        T[4][1] = ov as usize;
        for i in 7..12 {
            T[i][14] = place as usize
        }
        let mut co = [0usize; 4];
        co[1] = out as usize;
        let mut bs = [0usize; 48];
        for (o, x) in [
            (152, hp as usize),
            (200, li as usize),
            (208, si as usize),
            (248, stall as usize),
            (272, disc as usize),
            (312, lhb as usize),
        ] {
            bs[o / 8] = x
        }
        let mut rt = [0usize; 16];
        for (o, x) in [(24, gt as usize), (72, gv as usize), (88, sv as usize), (104, rs as usize)] {
            rt[o / 8] = x
        }
        let mut st = [0usize; 15];
        st[8] = co.as_mut_ptr() as usize;
        st[11] = rt.as_mut_ptr() as usize;
        st[12] = bs.as_mut_ptr() as usize;
        st[13] = 1;
        st[14] = tables() as usize;
        power_cycle::run_power_cycle(1 as P, st.as_mut_ptr() as P);
        let got = e().ev.join(" | ");
        let mut ok = got == expected;
        // After a success, every control register must have its original value again
        if expected.contains("54C=31") && !expected.contains("OUT") {
            for i in 0..8 {
                for r in 0..64usize {
                    let m = if r == 7 && start[i][3] != 0
                        || [1, 0x48 / 4, 0x58 / 4, 0xC8 / 4, 0xD0 / 4, 0xD8 / 4, 0xE8 / 4, 0xF0 / 4].contains(&r)
                    {
                        0xFFFF
                    } else {
                        ABSENT
                    };
                    if (e().f[i][r] ^ start[i][r]) & m != 0 {
                        ok = false;
                        println!(
                            "   function {} register {:X}: {:X} instead of {:X}",
                            i,
                            r * 4,
                            e().f[i][r],
                            start[i][r]
                        )
                    }
                }
            }
            if e().f[0][0x104 / 4] != 0 || e().f[0][0x58 / 4] >> 24 & 1 != 0 {
                ok = false;
                println!("   Root Port errors not cleared")
            }
        }
        println!("{} {}  ({} s)", if ok { "OK   " } else { "FAIL " }, title, e().t / 1000);
        if !ok {
            println!("   got      {}\n   expected {}", got, expected)
        }
        if title.starts_with('*') {
            print!("{}", String::from_utf8_lossy(&e().log))
        }
        ok
    }
}
fn main() {
    let g = "54C=5 | 54C=0";
    let l = "RELEASE 9 | RELEASE 3D";
    let o = "54C=11 | 54C=0 | 54C=31 | 54C=0";
    let c = "OUT CF9=6 F12=1 | ResetSystem 1 | WINDOWS F12=1";
    let w = "WINDOWS F12=1";
    let a = "LINK- | F12=0 | F12=1 | LINK+";
    let b = "LDIS=1 | LDIS=0";
    let z = "F12=0 | G1=0 | G1=1 | F12=1";
    let d = format!("VAR | {l} | {g} | {a}");
    let f = format!("{o} | VAR=0 | {w}");
    let untouched = format!("VAR | {g} | {c}");
    let f12_low = "WINDOWS F12=0";
    let mut r = vec![
        case("* A: comes back when the link is reopened", &format!("{d} | {f}"), |_| {}),
        case("A: comes back without help", &format!("{d} | {f}"), |s| s.needs = 0),
        case("* B: comes back after link disabled then enabled", &format!("{d} | {b} | {f}"), |s| s.needs = 2),
        case("* C: comes back after the power cycle", &format!("{d} | {b} | {z} | {f}"), |s| s.needs = 3),
        case(
            "C: comes back, but tunnels closed: Go2Sx then fallback",
            &format!("{d} | {b} | {z} | {o} | {g} | {c}"),
            |s| {
                s.needs = 3;
                s.cold_ok = false
            },
        ),
        case("* never comes back: fallback", &format!("{d} | {b} | {z} | {c}"), |s| s.needs = 4),
        case("G1 not as expected: no step C, fallback", &format!("{d} | {b} | {c}"), |s| {
            s.needs = 4;
            s.g1 = 0x8400_0200
        }),
        case("G1 not in GPIO mode: no step C, fallback", &format!("{d} | {b} | {c}"), |s| {
            s.needs = 4;
            s.g1 = 0x8400_0601
        }),
        case("DPC triggered: cleared, then B", &format!("{d} | DPC cleared | {b} | {f}"), |s| {
            s.needs = 2;
            s.dpc_after = true
        }),
        case("display only", &format!("{d} | {f}"), |s| s.opens = 1),
        case("Apollo only", &format!("{d} | {f}"), |s| s.opens = 2),
        case("slow tunnels (12 s)", &format!("{d} | {f}"), |s| s.delay = 12_000),
        case("* tunnels never open: fallback", &format!("{d} | {o} | {g} | {c}"), |s| s.opens = 0),
        case("commands without reply: fallback", &format!("{d} | {o} | {g} | {c}"), |s| s.ack = false),
        case("pad locked: fallback", &format!("VAR | {l} | {g} | LINK- | {c}"), |s| s.locked = true),
        case(
            "F12 does not go high again: fallback (CF9 restores it)",
            &format!("VAR | {l} | {g} | LINK- | F12=0 | OUT CF9=6 F12=0 | ResetSystem 1 | {f12_low}"),
            |s| s.stuck = true,
        ),
        case("different pad in ACPI: not touched, fallback", &untouched, |s| s.rst = 0x0806_0001),
        case("F12 not in GPIO mode: not touched, fallback", &untouched, |s| s.f12 = 0x8400_0601),
        case(
            "F12 already low: not touched, fallback",
            &format!("VAR | {g} | OUT CF9=6 F12=0 | ResetSystem 1 | {f12_low}"),
            |s| s.f12 = 0x8400_0200,
        ),
        case("BIOS driver refuses: F12 not touched, fallback", &format!("VAR | {l} | {g} | {c}"), |s| s.refuse = true),
        case("no reply to Go2Sx: Windows, F12 not touched", &format!("VAR | {l} | {g} | VAR=0 | {w}"), |s| {
            s.ack5 = false
        }),
        case("tunnels already open: Windows", w, |s| {
            s.t = 5;
            s.tunnels_at = 1
        }),
        case("recent try: no loop", &format!("VAR=0 | {w}"), |s| {
            s.var = ((((26u64 * 12 + 11) * 31 + 23) * 24 + 17) * 3600) + 55 * 60 + 5
        }),
        case("unexpected controller: nothing", w, |s| s.f[1][0] = 0x1234_8086),
    ];
    let n = r.len();
    r.retain(|x| *x);
    println!("\n{} cases passed out of {}", r.len(), n);
    std::process::exit((r.len() != n) as i32)
}
