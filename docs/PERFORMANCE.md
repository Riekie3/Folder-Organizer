# GlassFolders Performance Report

Version 2.0.0 (Rust), measured on 2026-12-21 and 2026-12-22 on Windows 11 25H2 (build 26200), against 1.4.0 (.NET 10). The report for the .NET app on its own is [PERFORMANCE-DOTNET-1.4.0.md](PERFORMANCE-DOTNET-1.4.0.md).

## How it was measured

Both versions ran release builds on the same PC, one at a time, with the same four folders. Each ran on a hidden Windows desktop (a second desktop that shows nothing on screen) with a stand-in for Explorer, started from a clean data folder. The 1.4.0 copy was a copy of the installed app, run on its own data. A hidden desktop has no graphics acceleration, so the numbers only compare the two versions with each other; times on a real desktop are shorter.

## 2.0.0 against 1.4.0

| Measure | 1.4.0 (.NET) | 2.0.0 (Rust) | Better by |
|---|---:|---:|---:|
| Start until the folders are visible (5 runs) | 1.39 to 1.65 s | 0.49 to 0.74 s | about 2.5 times |
| Private memory, idle | 72 MB | 22 MB | 3 times |
| Working set, idle | 14 MB | under 1 MB | |
| Handles, idle | 805 | 340 | 2.4 times |
| Threads, idle | 26 | 17 to 19 | |
| Processor use, 5 s idle | 0 ms | 0 ms | same |
| Program | 1 MB, and needs the 70 MB .NET 10 runtime | 2.5 MB, nothing else | |
| Installer | 2.8 MB | 3.3 MB | |
| Automated tests | 335 | 563 | |

On the real desktop, 1.4.0 used 142 MB of private memory and a 53 MB working set (measured 2026-12-20).

## 2.0.0 in use

| Measure | Result |
|---|---|
| Click until the popup is visible | 30 to 110 ms, usually about 77 ms |
| Private memory after 12 popups opened and closed | 39 to 44 MB, then 33 to 36 MB after 8 seconds |
| Memory after opening 16 popups on the real desktop | 43 MB |
| Working set | about 40 MB while in use, handed back to Windows 5 seconds after the last window closes |
| Memory growth over repeated opens | none beyond the first few; handles flat |
| Clean exit | 22 ms through the exit signal |

1.4.0's popup could not be timed this way, because it ignores the clicks used to open it here.

## Animations

- Animations follow the clock. Opening takes 280 ms and closing 170 ms, at 60 frames per second.
- The first frame of an animation moves on by one tick, so a popup starts small, and no frame moves an animation more than 33 ms, so a slow frame does not make it jump.
- The shine on a popup is drawn again only when its brightness changes. Opening and closing 12 popups used 12.7 s of processor time on the hidden desktop, which draws everything on the processor, against 18.5 s before this was changed.

## Idle

No timer runs while nothing animates, no thread wakes, and nothing is read from the screen. The processor use over 5 seconds idle was 0 ms.

## What was not measured

- Popup speed of 1.4.0 (see above).
- Frame times on a real, accelerated screen. The popup was checked on a recording at 30 frames per second.
- A second monitor, a display scale change on real hardware, and sleep and wake. These were covered by tests and by the owner's use.
