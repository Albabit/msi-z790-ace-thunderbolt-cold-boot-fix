# Thunderbolt cold boot fix for the MSI MEG Z790 ACE (Intel Maple Ridge)

After a full shutdown, Thunderbolt 3 devices connected to the board get no PCIe tunnel: a display shows a picture but its USB ports and brightness control are missing, and an audio interface is not detected at all, until you restart Windows. This repository explains the cause and contains the source code of two fixes, both tested on real hardware.

| Fix | What it is | Changes the BIOS? | Extra boot time |
|---|---|---|---|
| [`efi/`](efi) | A small UEFI program that runs before Windows | No | `go2sx`: one more reset. `power_cycle`: no reset |
| [`bios/`](bios) | A PEI module added to MSI's official BIOS 1.H0 | Yes | About 2.4 s |

The BIOS module is now installed on my board, and the PC no longer needs a restart after a cold boot.

> [!WARNING]
> Everything here is specific to **one board and one BIOS version**: MSI MEG Z790 ACE (MS-7D86), BIOS **1.H0** (`E7D86IMS.1H0`). The GPIO addresses are wrong for any other board, and writing them there could do harm. A modified BIOS can leave a board unable to start. This is not supported by MSI or Intel, and you use it at your own risk.

## Do you have this problem?

- The board has a separate Intel Thunderbolt 4 controller, JHL8540 "Maple Ridge" (PCI `8086:1136`, `1137`, `1138`), here with NVM 39.3.
- After a **cold boot**, Thunderbolt Control Center > Details shows "PCIe Tunneling: Disabled", for the whole session. DisplayPort still works.
- After a **restart**, sleep or hibernation, everything works.
- It happens with any memory setting above the defaults, such as XMP. At stock DDR5-4800 it works.

Windows Fast Startup hides the problem, because "Shut down" is then a kind of hibernation. Thunderbolt 4 and USB4 devices can hide it too, because their USB does not need a PCIe tunnel.

## Cause

The controller starts as soon as the PC is powered on. If devices are already connected and the BIOS takes too long to send its first commands, the controller never opens a PCIe tunnel until it is properly put to sleep and woken up again.

| Cold boot, devices connected | Time from power-on to the first BIOS command | PCIe tunnels |
|---|---|---|
| DDR5-4800, all Auto | about 7 s | open |
| DDR5-4800, CPU memory voltages set by hand | about 10.8 s | none |
| DDR5-5600, with or without XMP | about 12 s | none |
| DDR5-4800, Memory Fast Boot disabled | about 30 s | none |

RAM speed is only an indirect trigger: above the defaults, this BIOS resets the platform once or twice before memory training on every cold boot, which adds the few seconds that are too many.

A restart repairs it because the BIOS sends the **Go2Sx** command to the controller before the reset. A controller prepared this way waits for the BIOS as long as needed. If "DTBT Go2Sx Command" is disabled in the BIOS, a restart no longer repairs anything.

From the outside, this looks like a time limit inside the controller firmware (NVM). Only Intel can confirm that.

## The fix

Commands go through the controller's PCIe mailbox, in the extended configuration space of its upstream port: write to `0x54C`, wait for bit 0 of `0x548`, then write 0 to `0x54C`. The names below are the ones used in [coreboot](https://github.com/coreboot/coreboot/blob/main/src/drivers/intel/dtbt/dtbt.h).

**Method 1: Go2Sx, then a platform reset** (`efi/go2sx.rs`)

1. Send Go2Sx (`0x05`).
2. Write `0x06` to I/O port `CF9h`. It must not be `0x0E`: that is a power cycle, and the effect of Go2Sx is lost.

**Method 2: Go2Sx, then a power cycle of the controller alone** (`bios/TbtWake.c`, and step C of `efi/power_cycle.rs`)

1. Send Go2Sx (`0x05`).
2. Close the PCIe link: PCH Root Port 5 (`00:1C.4`), register `0xE0`, bit 18.
3. Reset pad GPP_F12 low, wait 10 ms.
4. Power pad GPP_G1 low for 1 s, then high, wait 300 ms.
5. GPP_F12 high.
6. Reopen the link: register `0xE0`, bit 19. The controller answers again within a few tens of milliseconds.
7. The normal boot commands follow: security level (`0x11`), then Boot On (`0x31`).

All three parts are needed. Without Go2Sx, or without GPP_G1, it fails: see [docs/evidence.md](docs/evidence.md).

## How the BIOS module works

`TbtWake` is a 32-bit PEI module of about 1.5 KB. It is placed in the free space of the uncompressed PEI volume. It registers for the end of PEI, so it runs after memory training and just before the BIOS module that sends `0x11` and `0x31`.

- It does nothing on S3 or S4 resume, during a BIOS update or in recovery mode.
- It does nothing if the Root Port, the controller, the link or the state of the two pads is not exactly what it expects.
- It never writes to the BIOS chip or to NVRAM.
- It shows its progress on the POST display: `C1` Go2Sx, `C2` controller off, `C3` waiting, `C4` success, `CE` failure, `CF` nothing done.

## Build and check

**No BIOS image is provided here**, because MSI's BIOS is MSI's property. You need the official `E7D86IMS.1H0` file from MSI's website. You also need Python 3, the Visual Studio C++ build tools for the module, and Rust for the EFI programs.

```
pwsh -File bios/build.ps1 out
python bios/build_image.py E7D86IMS.1H0 out/TbtWake.pe out/MSI.ROM
python bios/simulate.py out/MSI.ROM          # needs: pip install capstone
```

`build_image.py` refuses any other input file and prints the SHA-256 of the result. The image I built and checked is `57c2141cc74c149c07f74c077585581c2b314380b04b97f916912e3ea607ece7`. With another compiler version the hash can differ.

`simulate.py` runs the real machine code of the module, taken from the final image, in a small simulated processor with fake hardware. It covers 27 cases, including failures and the real PEI core of the BIOS.

For the EFI programs:

```
sh efi/build.sh out go2sx
sh efi/build.sh out power_cycle
cd efi && rustc --edition 2021 simulate_go2sx.rs && ./simulate_go2sx
```

## Use

**EFI program.** Copy it to a FAT32 USB key as `EFI/BOOT/BOOTX64.EFI`, disable Secure Boot, and start from the key (F11). It checks the tunnels, repairs them if needed, starts Windows, and writes `go2sx.log` on the key. It also stores one small NVRAM variable, so that it never loops.

**BIOS module.** Do not do this unless you know how to recover the board.

- This board has two BIOS chips and a switch (`BIOS_SW1`). Flash the chip you do **not** normally use, and keep the original BIOS on the other one.
- M-Flash refuses a modified image. The Flash BIOS button accepted it on my board.
- The button also refused files whose identity (name and version) was not the one of the BIOS already in the chip. My chip held another version, so I used the 4th argument of `build_image.py`. I have not tested the button with the official identity over an official 1.H0.
- Switching chips clears the BIOS settings and the TPM of the chip you switch to. Have your BitLocker recovery key and your Windows password ready.

## What is proven, and what is not

- Method 1 worked 2 times out of 2, from a USB key.
- Method 2 worked 3 times out of 3 from a USB key.
- With the modified BIOS, Thunderbolt enabled in the BIOS settings and DDR5-5600, both devices got their tunnels on all three starts so far: the first start after saving the settings, one true cold boot and one restart.
- Not tested yet with the modified BIOS: sleep and hibernation, where the module does nothing by design.
- The programs I ran had French names and messages. The code here is a translation of them: the BIOS module compiles to the same bytes, and the EFI programs to the same instructions apart from the texts.
- All of this comes from **one PC** with two self-powered Thunderbolt 3 devices: an Apple Pro Display XDR and a Universal Audio Apollo x4.

I will update this page if something changes. Reports from other boards are welcome in the issues.

## For MSI, Intel and other board makers

The right place for this fix is an official BIOS. Any of these would help:

- send Go2Sx before the reset, or power cycle the controller as in `bios/TbtWake.c`, on cold boots only;
- hold the controller in reset from power-on until the BIOS is ready to talk to it (an idea, not tested);
- a controller firmware (NVM) that waits for the BIOS without a time limit, or recovers when the commands come late.

The code is under the MIT license, so you can use it freely.

## About

All hardware tests were done on my own PC. This project is not affiliated with MSI, Intel, Apple or Universal Audio.
