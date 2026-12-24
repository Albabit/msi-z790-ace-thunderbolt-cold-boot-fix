// TbtWake: PEI module for the MSI MEG Z790 ACE (BIOS 1.H0) that makes Thunderbolt PCIe tunnels open on a cold boot.
//
// It registers for the "end of PEI" signal before memory is ready, so it runs just before PlatformInitPostMem,
// the MSI/Intel module that sends 0x11 (security level) and 0x31 (boot on) to the Thunderbolt controller.
//
// Sequence: Go2Sx, PCIe link closed, F12 (reset) low, G1 (power) low for 1 s, G1 high, 300 ms, F12 high, link reopened.
// The same sequence was first proven from a USB key, without any flash (see docs/evidence.md).
//
// If anything differs from what was read on this board, the module does nothing.
// It never writes to the BIOS chip or to NVRAM.
//
// Codes shown on the board's POST display:
//   C1 Go2Sx sent, C2 controller off, C3 waiting for it, C4 success, CE failure (shown for 2 s), CF nothing done.
//
// Note: the compiler places the functions in alphabetical order. With these names, the output is byte-identical to the
// module that was tested on the board (it was first written with French names).
typedef unsigned char U8;
typedef unsigned short U16;
typedef unsigned long U32;
typedef unsigned __int64 U64;
#define EFIAPI __cdecl

typedef struct { U32 a; U16 b, c; U8 d[8]; } GUID;
typedef struct PEI PEI; // PEI services table (32-bit)
typedef struct Notify {
    U32 flags;
    const GUID *guid;
    U32 (EFIAPI *fn)(PEI **ps, const struct Notify *n, void *ppi);
} Notify;
struct PEI {
    U8 header[24];
    void *InstallPpi, *ReInstallPpi, *LocatePpi;
    U32 (EFIAPI *NotifyPpi)(PEI **, const Notify *);
    U32 (EFIAPI *GetBootMode)(PEI **, U32 *);
};

void __outbyte(U16, U8);
U32 __indword(U16);
void __outdword(U16, U32);
U64 __rdtsc(void);
void __cpuid(int *, int);
void _mm_pause(void);
#pragma intrinsic(__outbyte, __indword, __outdword, __rdtsc, __cpuid, _mm_pause)

#define R(a) (*(volatile U32 *)(a))
#define SBREG 0xE0000000u         // PCH sideband registers (SBRG in the ACPI tables)
#define F12 (SBREG + 0x6A0AA0u)   // GPP_F12 pad: controller reset, active low
#define G1 (SBREG + 0x6D0890u)    // GPP_G1 pad: controller power, active high
#define RP_ID 0x7A3C8086u         // PCH Root Port 5 (00:1C.4)
#define TBT_ID 0x11368086u        // Maple Ridge
#define LINK_ACTIVE 0x20000000u   // LNKSTA bit 13, read at offset 50h
#define CODE(c) __outbyte(0x80, (c))

// Delay based on the TSC (CPUID 15h: crystal frequency x ratio)
static void pause_ms(U32 n)
{
    int r[4];
    U32 per_ms = 0;
    __cpuid(r, 0x15);
    if (r[0] && r[1] && r[2]) per_ms = (U32)r[2] / 1000 * (U32)r[1] / (U32)r[0];
    if (per_ms < 500000) per_ms = 6000000; // unreadable: better to wait too long than not enough
    while (n--) {
        U32 t = (U32)__rdtsc();
        while ((U32)__rdtsc() - t < per_ms) _mm_pause();
    }
}

// Waits until (value & mask) == wanted at address a, for at most n ms
static int await_value(U32 a, U32 mask, U32 wanted, U32 n)
{
    for (;; pause_ms(1)) {
        if ((R(a) & mask) == wanted) return 1;
        if (!n--) return 0;
    }
}

// Closes (bit 18, L23E) or reopens (bit 19, L23R) the link. Never both bits at once.
static void link(U32 rp, U32 bit)
{
    R(rp + 0xE0) = (R(rp + 0xE0) & ~0xC0000u) | bit;
    await_value(rp + 0xE0, bit, 0, 320);
}

static int drive_pad(U32 a, U32 high)
{
    U32 v = R(a);
    R(a) = high ? v | 1 : v & ~1u;
    return (R(a) & 1) == high;
}

// GPIO mode (bits 10-13), output enabled (bit 8), level high (bit 0)
static int is_expected(U32 a)
{
    U32 v = R(a);
    return v != 0xFFFFFFFFu && (v & 0x3D01) == 1;
}

// Returns 1 = success, 0 = the controller did not come back, -1 = nothing done
static int wake(U32 rp, U32 tbt)
{
    U32 devctl;
    int ok;
    if (!await_value(tbt, 0xFFFFFFFFu, TBT_ID, 200) || !(R(rp + 0x50) & LINK_ACTIVE) || !is_expected(F12) || !is_expected(G1)) return -1;

    CODE(0xC1);
    R(tbt + 0x54C) = 5; // Go2Sx
    for (ok = 0; ok < 1000; ok++) {
        U32 v = R(tbt + 0x548);
        if (v != 0xFFFFFFFFu && v & 1) break;
        pause_ms(1);
    }
    R(tbt + 0x54C) = 0;
    if (ok == 1000) return -1;
    pause_ms(500); // in the USB key version, writing the log also left a delay here

    CODE(0xC2);
    devctl = R(rp + 0x48) & 0xFFFF;
    R(rp + 0x48) = devctl & ~0xFu; // no error reporting while the controller is off
    link(rp, 0x40000);             // close the link (DL23 in the ACPI tables)
    ok = drive_pad(F12, 0);
    pause_ms(10);
    if (ok) { // never touch G1 if F12 did not obey
        ok = drive_pad(G1, 0);
        pause_ms(1000);
        ok &= drive_pad(G1, 1);
        pause_ms(300);
    }
    ok &= drive_pad(F12, 1);

    CODE(0xC3);
    link(rp, 0x80000); // reopen the link (L23D in the ACPI tables)
    ok &= await_value(rp + 0x50, LINK_ACTIVE, LINK_ACTIVE, 5000) && await_value(tbt, 0xFFFFFFFFu, TBT_ID, 1000);
    R(rp + 0x58) = R(rp + 0x58); // clear the slot status changes (write 1 to clear)
    R(rp + 0x48) = devctl | 0x000F0000;
    return ok;
}

static U32 EFIAPI end_of_pei(PEI **ps, const Notify *n, void *ppi)
{
    U32 mode = 0, base, rp, bus;
    int r;
    (void)n;
    (void)ppi;
    (*ps)->GetBootMode(ps, &mode);
    if (mode == 0x11 || mode == 0x05 || mode == 0x12 || mode == 0x20) return 0; // S3 and S4 resume, flash update, recovery
    __outdword(0xCF8, 0x80000060);
    base = __indword(0xCFC); // PCIEXBAR: memory-mapped PCIe configuration space
    if (!(base & 1)) return 0;
    base &= 0xF0000000u;
    rp = base + (0x1Cu << 15) + (4u << 12);
    if (R(rp) != RP_ID) return 0;
    bus = R(rp + 0x18);
    R(rp + 0x18) = 0x003F3F00; // temporary bus 3Fh, as PlatformInitPostMem does
    r = wake(rp, base + (0x3Fu << 20));
    R(rp + 0x18) = bus;
    CODE(r > 0 ? 0xC4 : r ? 0xCF : 0xCE);
    if (!r) pause_ms(2000);
    return 0;
}

static const GUID END_OF_PEI = { 0x605EA650, 0xC65C, 0x42E1, { 0xBA, 0x80, 0x91, 0xA5, 0x2A, 0xB6, 0x18, 0xC6 } };
static const Notify NOTIFY = { 0x80000020, &END_OF_PEI, end_of_pei };

U32 EFIAPI Entry(void *file, PEI **ps)
{
    (void)file;
    return (*ps)->NotifyPpi(ps, &NOTIFY);
}
