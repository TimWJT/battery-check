# Battery Check

A small Windows app that tells you what your power and battery settings are doing **right now**, and reminds you when your PC is stuck in power-saving while it's plugged in.

**It only reads. It never changes a single setting.**

![Battery Check](docs/screenshot.png)

## Why

When a laptop goes on battery, Windows quietly switches a handful of things: energy saver turns on, the power mode drops to "Best power efficiency", the screen dims sooner, Wi-Fi and PCI Express save power, and so on. Plug back in and most of it should switch back, but energy saver you turned on yourself stays on, and it's easy to forget. Battery Check puts all of that on one screen.

## Download

### [⬇️ Download Battery Check for Windows](https://github.com/TimWJT/battery-check/releases/latest/download/BatteryCheck.exe)

**Recommended for most people.** Nothing to install: double-click the file once it has downloaded. Windows 10 or 11.

The exe isn't code-signed, so the first time Windows may say "Windows protected your PC". Click **More info**, then **Run anyway**.

## What it shows

| | |
|---|---|
| **Alerts** | When you're plugged in, it checks you're getting full performance. A yellow warning if energy saver is still on, "Always use energy saver" is on, the plugged-in power mode isn't "Best performance", the processor is capped below 100%, or anything else holds performance back: processor boost off or set to efficient, Intel graphics not on "Maximum performance", PCI Express or Wi-Fi power saving on, video set to save power, or the screen running below its fastest refresh rate. Green "Full performance" when nothing is. |
| **Right now** | Power source, battery % and charge rate, energy saver on/off, power mode in use, screen brightness and refresh rate, power plan. |
| **What changes when you unplug** | Every power plan setting that differs between plugged in and battery, side by side, with the column in use highlighted. Tick **Show settings that stay the same** for the full list. |
| **Reminder** (optional) | Closing the window quits the app. Tick the box at the bottom, or start it with `--tray`, to keep it running in the tray instead (battery icon by the clock, green or amber). Then if you're plugged in and energy saver or "Best power efficiency" is still on after 20 seconds, it pops up a notification, then again every 30 minutes until it's off. |

It re-reads every 5 seconds while the window is open (every 30 seconds in the tray) and straight away when you plug in or unplug.

## Start it with Windows (optional)

The app never edits your startup list itself. To have it start hidden in the tray:

1. Press **Win + R**, type `shell:startup`, press Enter.
2. Right-click in that folder → **New → Shortcut**, browse to `BatteryCheck.exe`.
3. Edit the shortcut's **Target** to add ` --tray` at the end.

## How it stays read-only

It uses only Windows *read* calls: `GetSystemPowerStatus`, `PowerGetActiveScheme`, `PowerReadACValueIndex` / `PowerReadDCValueIndex`, `PowerGetEffectiveOverlayScheme`, `EnumDisplaySettings`, WMI `SELECT` queries, and registry keys opened with read access only. It runs as a normal user (never asks for admin) and writes no files at all. The only thing it launches is the Settings page, when you click **Open power settings**.

`tests/read_only.rs` scans the source and fails the build if any write API (`PowerWrite…`, `PowerSetActive…`, registry writes or write access, `powercfg`, WMI method calls, file writes, starting programs) ever appears, or if a Windows feature that brings in file or device APIs is turned on.

## Limits

- Laptop makers' own modes (Lenovo Vantage, ASUS Armoury Crate, etc.) aren't visible to Windows' power APIs, so they aren't shown.
- "What energy saver does" is the general Windows behaviour; Microsoft doesn't publish an exact list.
- The tray reminder only works while the app is running.

## Build from source

Rust + Win32 + Direct2D, no runtime to install. Needs Rust (stable, MSVC) and the Windows SDK (for `rc.exe`, which embeds the icon and manifest).

```bash
cargo test --release
cargo build --release
```

The exe is `target/release/BatteryCheck.exe` (about 350 KB, runs on its own). The version lives only in `Cargo.toml`; CI refuses a tag that doesn't match it. Regenerate the icon with `tools/make-icon.ps1`. To compare a read with the old app: `cargo test --release dump_this_pc -- --ignored --nocapture`.

## Licence

PolyForm Noncommercial 1.0.0. See [LICENSE](LICENSE).
