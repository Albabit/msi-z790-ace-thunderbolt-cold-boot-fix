# Evidence

All tests were done on one PC: MSI MEG Z790 ACE, BIOS 1.H0, Maple Ridge JHL8540 with NVM 39.3, 2 x 32 GB DDR5, Windows 11 with Fast Startup disabled. An Apple Pro Display XDR and a Universal Audio Apollo x4 (both Thunderbolt 3, both with their own power supply) stayed connected and powered on.

"Success" means that both devices had their PCIe tunnel in Windows, without a restart.

## Why a restart repairs it

| Test at DDR5-5600 | Result |
|---|---|
| Cold boot | no tunnel |
| Restart from this state, "DTBT Go2Sx Command" = Enabled | repaired |
| Restart from this state, "DTBT Go2Sx Command" = Disabled | not repaired (2 out of 2) |
| Same, with only Go2Sx set back to Enabled | repaired |

At DDR5-4800 with Memory Fast Boot disabled, a restart also works although POST takes 47 s: once prepared by Go2Sx, the controller waits.

## Method 1: Go2Sx, then reset (cold boot at DDR5-5600, official BIOS)

| Test | Result |
|---|---|
| Go2Sx, then `CF9h` = `06h`, typed in the UEFI Shell | success |
| Same, done by `go2sx.efi` | success |
| Go2Sx, then a UEFI reset that wrote `0Eh` (power cycle) | no tunnel |
| Go2Sx, then Sx Exit (`0x09`), without any reset | both commands accepted, but no tunnel |

## Method 2: Go2Sx, then a power cycle of the controller (cold boot at DDR5-5600, official BIOS)

The PC itself was never reset in the successful tries below. The kernel boot time stamp confirms it.

| Go2Sx | F12 (reset) low | G1 (power) low | Controller comes back | Tunnels |
|---|---|---|---|---|
| yes | 0.2 s | no | never | none |
| **yes** | **1.3 s** | **1 s** | **yes** | **both open** |
| no | 1.0 s | 1 s | yes, 20 ms | none in 15 s |
| no | 1.3 s | 1 s | yes, 20 ms | none in 15 s |
| **yes** | **1.3 s** | **1 s** | **yes, 50 ms** | **both open** |
| yes | 1.3 s | no | never (5 s) | none |
| **yes** | **1.3 s** | **1 s** | **yes, 60 ms** | **both open** |

So Go2Sx, F12 and G1 are all needed. Several tries were made in the same boot, one after the other, so they are not fully independent.

Pads before the test, as read from the hardware: GPP_F12 at `0xE06A0AA0` and GPP_G1 at `0xE06D0890`, both `0x84000201` (GPIO mode, output, high). Only bit 0 is changed.

## Modified BIOS (DDR5-5600)

| Start | Reset of the PC added by the fix | POST time | Result |
|---|---|---|---|
| First start after saving the BIOS settings | no | 64.7 s (probably memory training) | success |
| **True cold boot**, after a full shutdown | no | 23.1 s | **success** |
| Restart from Windows | no | 23.8 s | success |

On the same day and with the same settings, a cold boot of the official 1.H0 had no tunnel.

Two earlier starts, just after flashing, had no tunnel either. They do not count: the BIOS was at its factory settings, where Thunderbolt support is disabled.
