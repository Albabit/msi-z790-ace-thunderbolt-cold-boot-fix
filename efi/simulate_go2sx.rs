// Fake BIOS to try common.rs on a normal PC: rustc --edition 2021 simulate_go2sx.rs && ./simulate_go2sx
#![allow(static_mut_refs)]
#[path = "common.rs"]
mod common;
use common::{Guid, P};
use std::collections::HashMap;
#[derive(Default)]
struct State {
    pci: HashMap<(u8, u8, u8, u16), u32>,
    ev: Vec<String>,
    var: u64,
    var_ok: bool,
    time_ok: bool,
    ack: bool,
    win: bool,
    log: Vec<u8>,
    pos: u64,
    waited: u64,
    sec: u8,
}
static mut E: Option<State> = None;
fn e() -> &'static mut State {
    unsafe { E.as_mut().unwrap() }
}
fn ev(s: String) {
    e().ev.push(s)
}
static mut T_PCI: [usize; 20] = [0; 20];
static mut T_FS: [usize; 4] = [0; 4];
static mut T_IMG: [usize; 12] = [0; 12];
static mut T_ROOT: [[usize; 12]; 2] = [[0; 12]; 2];
static mut T_FILE: [usize; 12] = [0; 12];
static mut T_FS2: [usize; 4] = [0; 4];
static mut H: [P; 2] = [100 as P, 200 as P];
static mut HP: [P; 2] = [300 as P, 301 as P];
static mut T_PCI2: [usize; 20] = [0; 20];
static PATHS: [[u8; 12]; 2] =
    [[4, 1, 8, 0, 0xAA, 1, 2, 3, 0x7F, 0xFF, 4, 0], [4, 1, 8, 0, 0xBB, 1, 2, 3, 0x7F, 0xFF, 4, 0]];
extern "efiapi" fn out(_: P, _: *const u16) -> usize {
    0
}
extern "efiapi" fn stall(us: usize) -> usize {
    e().waited += us as u64;
    0
}
extern "efiapi" fn hp(h: P, g: *const Guid, r: *mut P) -> usize {
    unsafe {
        let h = h as usize;
        let k = (*g).0;
        *r = match (h, k) {
            (1, 0x5B1B31A1) => T_IMG.as_mut_ptr() as P,
            (100, 0x964E5B22) => T_FS.as_mut_ptr() as P,
            (200, 0x964E5B22) => T_FS2.as_mut_ptr() as P,
            (100, 0x09576E91) => PATHS[0].as_ptr() as P,
            (200, 0x09576E91) => PATHS[1].as_ptr() as P,
            (300, 0x2F707EBB) => T_PCI2.as_mut_ptr() as P,
            (301, 0x2F707EBB) => T_PCI.as_mut_ptr() as P,
            _ => return 1 << 63 | 3,
        };
        0
    }
}
extern "efiapi" fn lhb(t: u32, g: *const Guid, _: P, n: *mut usize, l: *mut *const P) -> usize {
    unsafe {
        assert_eq!(t, 2);
        *n = 2;
        *l = if (*g).0 == 0x2F707EBB { HP.as_ptr() } else { H.as_ptr() };
        0
    }
}
fn dec(a: u64) -> (u8, u8, u8, u16) {
    ((a >> 24) as u8, (a >> 16) as u8, (a >> 8) as u8, if a >> 32 != 0 { (a >> 32) as u16 } else { a as u16 & 0xFF })
}
extern "efiapi" fn pr(t: P, w: u32, a: u64, n: usize, b: P) -> usize {
    unsafe {
        assert!(w == 2 && n == 1);
        let v = if t as usize == T_PCI2.as_ptr() as usize {
            0xFFFF_FFFF
        } else {
            *e().pci.get(&dec(a)).unwrap_or(&0xFFFF_FFFF)
        };
        *(b as *mut u32) = v;
        0
    }
}
extern "efiapi" fn pw(_: P, w: u32, a: u64, n: usize, b: P) -> usize {
    unsafe {
        assert!(w == 2 && n == 1);
        let k = dec(a);
        let v = *(b as *const u32);
        ev(format!("PCI {:02X}:{:02X}.{} {:03X}={:X}", k.0, k.1, k.2, k.3, v));
        if k.3 == 0x54C && v == 5 && e().ack {
            e().pci.insert((k.0, 0, 0, 0x548), 5);
        }
        0
    }
}
pub unsafe fn port_out(p: u16, v: u8) {
    ev(format!("OUT {:X}={:X}", p, v))
}
// Fake GNVS area at address 0x429C4000 (read from the DSDT), the rest = real tables in memory
pub unsafe fn read_byte(a: u64) -> u8 {
    if (0x429C4000..0x429C4D1A).contains(&a) {
        a as u8
    } else {
        (a as *const u8).read()
    }
}
// Fake ACPI tables (UEFI configuration table, with RSDP -> XSDT -> FADT -> DSDT); DSDT = file given as argument, otherwise a minimal one
fn tables() -> *const u8 {
    let mut dsdt = std::env::args().nth(1).map(|f| std::fs::read(f).unwrap()).unwrap_or_else(|| {
        let mut d = b"DSDT".to_vec();
        d.resize(500, 0x5B);
        d.extend(b"\x5B\x80GNVS\x00\x0C\x00\x40\x9C\x42\x0B\x1A\x0D");
        d.resize(600, 0);
        d
    });
    let l = dsdt.len() as u32;
    dsdt[4..8].copy_from_slice(&l.to_le_bytes());
    let dsdt = dsdt.leak();
    let mut f = vec![0u8; 276];
    f[..4].copy_from_slice(b"FACP");
    f[140..148].copy_from_slice(&(dsdt.as_ptr() as u64).to_le_bytes());
    let f = f.leak();
    let other = vec![0x41u8; 64].leak();
    let mut x = vec![0u8; 52];
    x[..4].copy_from_slice(b"XSDT");
    x[4] = 52;
    x[36..44].copy_from_slice(&(other.as_ptr() as u64).to_le_bytes());
    x[44..52].copy_from_slice(&(f.as_ptr() as u64).to_le_bytes());
    let x = x.leak();
    let mut r = vec![0u8; 36];
    r[24..32].copy_from_slice(&(x.as_ptr() as u64).to_le_bytes());
    let r = r.leak();
    let mut c = vec![0u8; 48];
    c[24..40].copy_from_slice(&[
        0x71, 0xE8, 0x68, 0x88, 0xF1, 0xE4, 0xD3, 0x11, 0xBC, 0x22, 0, 0x80, 0xC7, 0x3C, 0x88, 0x81,
    ]);
    c[40..48].copy_from_slice(&(r.as_ptr() as u64).to_le_bytes());
    c.leak().as_ptr()
}
// Like the real BIOS: the PCI protocol refuses ports outside its range
extern "efiapi" fn iow(_: P, _: u32, a: u64, _: usize, _: P) -> usize {
    ev(format!("IO {:X} REFUSED", a));
    1 << 63 | 2
}
extern "efiapi" fn gt(t: *mut u8, _: P) -> usize {
    unsafe {
        if !e().time_ok {
            return 1 << 63 | 3;
        }
        let v = [0xEAu8, 0x07, 12, 24, 16, 55, e().sec, 0];
        for i in 0..8 {
            *t.add(i) = v[i]
        }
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
extern "efiapi" fn gv(n: *const u16, _: *const Guid, _: *mut u32, t: *mut usize, b: P) -> usize {
    unsafe {
        assert_eq!(name(n), "Go2SxTrial");
        if e().var == 0 {
            return 1 << 63 | 14;
        }
        *t = 8;
        *(b as *mut u64) = e().var;
        0
    }
}
extern "efiapi" fn sv(n: *const u16, _: *const Guid, a: u32, t: usize, b: P) -> usize {
    unsafe {
        assert_eq!(name(n), "Go2SxTrial");
        assert_eq!(a, 7);
        if !e().var_ok {
            return 1 << 63 | 8;
        }
        if t == 0 {
            e().var = 0;
            ev("VAR deleted".into())
        } else {
            e().var = *(b as *const u64);
            ev("VAR written".into())
        }
        0
    }
}
extern "efiapi" fn rs(t: u32, _: usize, _: usize, _: P) {
    ev(format!("ResetSystem {}", t))
}
extern "efiapi" fn ov(fs: P, r: *mut P) -> usize {
    unsafe {
        *r = T_ROOT[if fs as usize == T_FS.as_ptr() as usize { 0 } else { 1 }].as_mut_ptr() as P;
        0
    }
}
extern "efiapi" fn op(d: P, r: *mut P, n: *const u16, m: u64, _: u64) -> usize {
    unsafe {
        let v = if d as usize == T_ROOT[0].as_ptr() as usize { 0 } else { 1 };
        let s = name(n);
        let ok = match s.as_str() {
            "\\go2sx.log" => v == 0 && m == 0x8000_0000_0000_0003,
            "\\EFI\\Microsoft\\Boot\\bootmgfw.efi" => v == 1 && e().win && m == 1,
            _ => panic!("file {}", s),
        };
        if ok {
            *r = T_FILE.as_mut_ptr() as P;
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
        e().log.extend_from_slice(std::slice::from_raw_parts(b, *n));
        ev("LOG".into());
        0
    }
}
extern "efiapi" fn gp(_: P, p: *mut u64) -> usize {
    unsafe {
        *p = e().pos;
        0
    }
}
extern "efiapi" fn sp(_: P, p: u64) -> usize {
    assert_eq!(p, u64::MAX);
    0
}
extern "efiapi" fn dl(_: P) -> usize {
    ev("LOG deleted".into());
    e().pos = 0;
    0
}
extern "efiapi" fn li(b: u8, h: P, c: P, s: P, t: usize, r: *mut P) -> usize {
    unsafe {
        assert!(b == 0 && h as usize == 1 && s.is_null() && t == 0);
        let c = c as *const u8;
        assert_eq!(*c.add(4), 0xBB);
        assert_eq!((*c.add(8), *c.add(9)), (4, 4));
        let l = *c.add(10) as usize;
        let f = name(c.add(12) as *const u16);
        assert_eq!(l, 4 + 2 * (f.len() + 1));
        assert_eq!((*c.add(8 + l), *c.add(9 + l), *c.add(10 + l)), (0x7F, 0xFF, 4));
        ev(format!("START {}", f));
        *r = 77 as P;
        0
    }
}
extern "efiapi" fn si(h: P, _: *mut usize, _: *mut *mut u16) -> usize {
    assert_eq!(h as usize, 77);
    0
}

fn case(title: &str, expected: &[&str], setup: impl Fn(&mut State)) -> bool {
    unsafe {
        let mut s = State { var_ok: true, time_ok: true, ack: true, win: true, sec: 30, ..Default::default() };
        for (k, v) in [
            ((0, 0x1C, 4, 0), 0x7A3C8086u32),
            ((0, 0x1C, 4, 0x18), 0x00700700),
            ((7, 0, 0, 0), 0x11368086),
            ((7, 0, 0, 0x18), 0x00700807),
            ((7, 0, 0, 0x548), 0),
        ] {
            s.pci.insert(k, v);
        }
        for d in 0..4u8 {
            for (r, v) in [(0u16, 0x11368086u32), (0x18, ((9 + d as u32) << 8) | 8), (0xD0, 0), (0xD8, 0)] {
                s.pci.insert((8, d, 0, r), v);
            }
        }
        setup(&mut s);
        E = Some(s);
        let mut co = [0usize; 4];
        co[1] = out as usize;
        let mut bs = [0usize; 48];
        for (o, f) in
            [(152, hp as usize), (200, li as usize), (208, si as usize), (248, stall as usize), (312, lhb as usize)]
        {
            bs[o / 8] = f
        }
        let mut rt = [0usize; 16];
        for (o, f) in [(24, gt as usize), (72, gv as usize), (88, sv as usize), (104, rs as usize)] {
            rt[o / 8] = f
        }
        for t in [&mut T_PCI, &mut T_PCI2] {
            t[6] = iow as usize;
            t[7] = pr as usize;
            t[8] = pw as usize
        }
        T_FS[1] = ov as usize;
        T_FS2[1] = ov as usize;
        T_IMG[3] = 100;
        for r in T_ROOT.iter_mut() {
            r[1] = op as usize;
            r[2] = cl as usize
        }
        T_FILE =
            [0, op as usize, cl as usize, dl as usize, 0, wr as usize, gp as usize, sp as usize, 0, 0, cl as usize, 0];
        let mut st = [0usize; 15];
        st[8] = co.as_mut_ptr() as usize;
        st[11] = rt.as_mut_ptr() as usize;
        st[12] = bs.as_mut_ptr() as usize;
        if !title.starts_with("no ACPI") {
            st[13] = 2;
            st[14] = tables() as usize
        }
        let r = common::run(1 as P, st.as_mut_ptr() as P);
        let ok = e().ev.iter().map(|s| s.as_str()).eq(expected.iter().copied()) && r == (1 << 63 | 14);
        println!("{} {}", if ok { "OK   " } else { "FAIL " }, title);
        if !ok {
            println!("   got      {:?}\n   expected {:?}", e().ev, expected)
        }
        if title.starts_with('*') {
            print!("{}", String::from_utf8_lossy(&e().log))
        }
        ok
    }
}

fn main() {
    let w = "START \\EFI\\Microsoft\\Boot\\bootmgfw.efi";
    let (g, z) = ("PCI 07:00.0 54C=5", "PCI 07:00.0 54C=0");
    let reply = ["VAR written", g, z, "LOG", "OUT CF9=6", "LOG", "ResetSystem 1", "LOG", w];
    let t30 = ((((26u64 * 12 + 11) * 31 + 23) * 24 + 16) * 3600) + 55 * 60 + 30;
    let opens = |s: &mut State| {
        s.pci.insert((8, 1, 0, 0xD0), 0x2000_0000);
    };
    let mut r = vec![
        case("* cold boot, no tunnel: repair", &reply, |_| {}),
        case("* tunnels open (link active): Windows", &["LOG", w], opens),
        case("tunnel detected by the device behind port 3", &["LOG", w], |s| {
            s.pci.insert((12, 0, 0, 0), 0x15EF8086);
        }),
        case("back after a successful repair: marker deleted", &["VAR deleted", "LOG", w], |s| {
            opens(s);
            s.var = t30 - 25
        }),
        case("* back after a failed repair: no loop", &["VAR deleted", "LOG", w], |s| s.var = t30 - 25),
        case("old marker (1 h): new repair", &reply, |s| s.var = t30 - 3600),
        case("marker in the future (clock moved back): new repair", &reply, |s| s.var = t30 + 9999),
        case("no ACPI: repairs anyway", &reply, |_| {}),
        case("unexpected controller: nothing sent", &["LOG", w], |s| {
            s.pci.insert((7, 0, 0, 0), 0x12345678);
        }),
        case("controller absent (bus 0): nothing sent", &["LOG", w], |s| {
            s.pci.insert((0, 0x1C, 4, 0x18), 0);
        }),
        case("Root Port absent: nothing sent", &["LOG", w], |s| {
            s.pci.remove(&(0, 0x1C, 4, 0));
        }),
        case("no reply to Go2Sx: no reset", &["VAR written", g, z, "VAR deleted", "LOG", w], |s| s.ack = false),
        case("NVRAM write refused: nothing sent", &["LOG", w], |s| s.var_ok = false),
        case("clock does not answer: nothing sent", &["LOG", w], |s| s.time_ok = false),
        case("log too big: created again", &["LOG deleted", "LOG", w], |s| {
            opens(s);
            s.pos = 300_000
        }),
        case("Windows not found: back to the BIOS", &["LOG"], |s| {
            opens(s);
            s.win = false
        }),
    ];
    let n = r.len();
    r.retain(|x| *x);
    println!("\n{} cases passed out of {}", r.len(), n);
    std::process::exit((r.len() != n) as i32)
}
