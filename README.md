# Phydre Unlock

![Version](https://img.shields.io/badge/version-0.8.6-blue)
![License](https://img.shields.io/badge/license-Apache--2.0-green)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20x86__64-lightgrey)
![Target](https://img.shields.io/badge/Lumin%20OS-0.98.35-orange)

Unofficial desktop and CLI tool for setting up a **Magic Leap One** offline, installing apps, and backing up or restoring headset data after Magic Leap shut down its servers.

Without Magic Leap's servers, a new or reset headset gets stuck forever at the Wi-Fi / Magic Leap ID screen, and apps cannot be installed. Phydre Unlock bypasses that offline setup wall, enables sideloading for script and native `.mpk` apps, and optionally enables a root shell for full backups, restores, and development. You only need one computer and a USB-C data cable: no account, no keys, no firmware image, no second headset, and no internet connection.

[Support & Progress](#support--progress) · [Requirements](#requirements) · [Quick Start](#quick-start) · [Features](#features) · [CLI & AI Agents](#command-line--ai-agents) · [Build from Source](#build-from-source) · [Documentation](#documentation)

![Phydre Unlock main window](docs/window.png)

> [!CAUTION]
> **Read before using.** Phydre Unlock modifies the headset's system partition through its Tegra X2 recovery mode, and Magic Leap no longer repairs these headsets.
> - The underlying patches have run on **8 real headsets**: 6 that we have records of and 2 from a user's report. (Of the 6: app patches on 6, OOBE setup bypass on 2 factory-new units, root shell on 2).
> - **Phydre Unlock itself has unlocked 3 real headsets so far.** Two belong to a user, who did it with `0.8.2` on Windows 10 and sent a report. The third is ours, seven times: four times from Linux, first when it was factory-new and then after an undo, and three times from one Windows 11 computer, each time after an undo.
> - **`0.8.2` was the first public version.** `0.8.6` only adds reading: it has collected files from three headsets with other releases, from Linux and from Windows, and the build before it from ours. `0.8.6` itself has not been on a real 0.98.35 headset yet. `0.8.5` has there only saved apps. Neither changes what the unlock or the undo writes. `0.8.4` has undone and unlocked our headset once, from Windows 11; from Linux it has only read it and installed an app. It does to a 0.98.35 headset what `0.8.0` did, which was never published and ran on the same headset from Linux and from Windows 11: undo, a new unlock with root, installing an app, and a backup. `0.8.1`, also never published, never changed the system: from Windows it read that headset twice and installed a script app over its older version. `0.8.3` has only read headsets, and changed none. `undo --as-shipped` ran only on the computer.
> - **After an undo the headset deletes the script apps that Phydre signed, and their data.** Make a backup first.
> - **Windows is less tested than Linux.** It ran on one Windows 11 computer of ours and one Windows 10 computer of a user, where setup and auto-pair mode worked. A restore has never run from Windows on a real headset. Windows hung and crashed once while restarting after an unlock with an earlier version. The headset was fine. The crash file names the headset's own USB entry, held by Windows' USB driver WinUSB; why it was held is not known. Save your open work before you begin.
> - See [docs/STATUS.md](docs/STATUS.md) for the exact testing record and [docs/SAFETY.md](docs/SAFETY.md) before starting. Use only on a headset you own and can afford to lose.

---

## Support & Progress

> [!NOTE]
> **Compatibility & Verification Matrix (`v0.8.6`)** · Detailed hardware log in [docs/STATUS.md](docs/STATUS.md). "Proven" means that it worked on a real headset, with this version or an earlier one.
>
> #### Lumin OS Firmware Support
> | Lumin OS Version | Unlock & Apps | Root & Backup | Status |
> | :--- | :---: | :---: | :--- |
> | **0.98.35** (`A4C.220708.01`, Slot A) | ✅ Proven | ✅ Proven | **Supported.** Verified on 6 real headsets, 2 of them unlocked end-to-end with Phydre (one of these from a user's report), the others patched with earlier tools. The root channel uses `com.magicleap.dcapairing` since `0.7.0` (proven on 1 real headset, after a full undo and a new unlock). |
> | **0.98.35** (`A4C.220708.01`, Slot B) | 🟡 Partial | ⬜ Unconfirmed | One user's headset, unlocked with `0.8.2` on Windows 10: it started normally and paired. Whether root answered there cannot be told from the report. Phydre says so before you agree to any change. |
> | **0.98.33** | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **0.98.30** (`--older` CLI flag) | 🟡 Partial | ⬜ Untested | Blocked by default. App patches worked on 1 real headset (Slot B) with an earlier tool. Phydre itself was never tried there, and root by no tool. |
> | **0.98.20** | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **0.98.00** | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **0.93.0** | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **0.91.0** | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **0.15.0** (factory test build, 2018) | ⬜ Untested | ⬜ Untested | Never tried on a headset. Blocked by default; Phydre has no patch table for it. |
> | **Other Lumin OS releases** | 🧪 Opt-in | 🧪 Opt-in | Never tried. Blocked by default. Community testers can turn on **Developer tools > Experimental firmware testing**, then run **Help and recovery > Check the headset**, which only reads. Phydre writes nothing if the release name is elsewhere or any known block differs from 0.98.35, which is likely on most releases. **You have one? [Help us port it](docs/PORTING.md): it takes one read-only command.** |
> | **Developer prototypes** | ❌ Unsupported | ❌ Unsupported | Retail Magic Leap One / Creator Edition only. |
>
> #### Supported Host Platforms (What to Run Phydre On)
> | Host OS | Build | Real-Headset Status | Notes |
> | :--- | :--- | :---: | :--- |
> | **Linux (`x86_64`)** | GUI + CLI (single binary) | ✅ Proven | Full unlock, undo, pairing, apps, root shell, backups, and single-file restore verified on real hardware. Direct USB port required. |
> | **Windows 11 (`x86_64`)** | GUI `.exe` + CLI `.zip` | 🟡 Partial | Unlock with root, undo, pairing, installing a script app, saving one (the file was checked, not installed), root shell, backup of data and calibration, system check, and restart ran on real hardware, on one PC. The first setup of a new headset, restore, auto-pair, native or store apps, and a backup of partitions never did. Windows crashed once while restarting after an unlock (cause only partly known). |
> | **Windows 10 (`x86_64`)** | GUI `.exe` + CLI `.zip` | 🟡 Partial | One user's computer (21H2), with `0.8.2`, from their report: the unlock with root on two headsets, pairing, auto-pair mode, root shell on at least one of them, and saving apps. Undo and restore were never tried there, and no backup was made: the headset was too full. |
> | **macOS / ARM64 / VMs / USB Hubs** | None | ❌ Not supported | No macOS or ARM64 builds. Virtual machines have not been tried with a real headset, and setup, undo and checks not through a USB hub: recovery mode depends on exact USB behavior, so do not count on them. One user copied apps through a hub. |
>
> #### Feature Progress
> | Feature | Status | Details |
> | :--- | :---: | :--- |
> | **Offline setup & OOBE bypass** | ✅ Proven (Linux) / 🧪 Simulated (Win 11) | Bypasses the dead Wi-Fi / Magic Leap ID setup wall. |
> | **Unlock with root** | ✅ Proven (Linux & Win 11) / 🟡 Partial (Win 10) | One real headset of ours, seven times: four from Linux, three from one Windows 11 computer. Two headsets of a user, once each, from Windows 10. |
> | **App sideloading (`.mpk`)** | ✅ Proven (Linux) / 🟡 Partial (Win 11) | Checks packages, auto-signs script apps, preserves native app signatures. From Windows two script apps were installed on a real headset, one of them only over itself; no native or store app was tried there. |
> | **Root shell** | ✅ Proven (Linux & Win 11) | Optional; enables backups, restores, and developer commands. |
> | **Backup (data, calibration)** | ✅ Proven (Linux & Win 11) | Backs up `/data` and the `/persist` calibration. |
> | **Backup (kernel/startup files, all partitions)** | ✅ Proven (Linux) / ⬜ Untested (Win 11) | Only for safekeeping: Phydre cannot write partitions back. |
> | **Save an app as a file** | ✅ Proven (Linux) / 🟡 Partial (Win 11) | New in `0.7.2`. From Windows one script app was saved; the saved file was checked, not installed. From Linux, two script apps and one store app were saved from a real headset, installed again from the saved files, and opened. Other developers' native apps are refused: keep their original file. |
> | **Restore** | 🟡 Partial | Single-file restore verified on Linux; multi-file and full restores tested in VM only. |
> | **Undo unlock** | ✅ Proven (Linux) / 🟡 Twice (Win 11) | Six undos on one real headset, two of them from Windows. The headset then started normally on Magic Leap's own system each time. At that start it deleted the script apps that Phydre had signed; a store app and another developer's app stayed. Since `0.7.2` changed blocks stay allowed by default; the last four undos ran that way. |
> | **System check (`check-system`)** | ✅ Proven (Linux & Win 11) | Reads the whole system partition and tells whether another tool changed it. Run before and after an undo on one real headset. |
> | **Recovery mode without buttons** | 🟡 Partial (Linux & Win 11) | For a running headset that already trusts the computer. Recovery mode came 6 of 6 times on a real headset, four from Linux and two from Windows, but the way in after it worked only twice, once from Linux and once from Windows, both for a check that only reads. After the other four the buttons finished it. |

---

## Requirements

- **Headset:** Magic Leap One or Creator Edition running **Lumin OS 0.98.35, build `A4C.220708.01`** (Phydre checks this automatically and stops on anything else). The business edition calls its build `A4D.220708.01` 0.98.35 too; that one is not supported.
- **Computer:** 64-bit (`x86_64`) PC running **Linux** or **Windows 10 / 11**. Do not use a virtual machine, or a USB hub for setup, undo and checks.
- **Cable & charge:** A USB-C **data** cable (short cables work best; many USB-C cables only charge) and a headset charged to at least 50%.
- **Time:** About 10 minutes for setup, plus 5 minutes for the recommended backup.
- **Offline:** Keep the headset off the internet. Never connect it to Wi-Fi with internet access.

---

## Quick Start

### 1. Download

Grab the latest release from the **Releases** page (no installer needed), and verify the SHA-256 checksum against `SHA256SUMS`:

> **Linux is the better tested choice.** Windows works too, with the limits named above: one Windows 11 computer with three unlocks, two undos, and one crash of Windows that is only partly explained, and one Windows 10 computer of a user with two unlocks.

- **Linux (GUI & CLI):** Extract `phydre-unlock-<version>-linux-x86_64.tar.gz` and run `./phydre`. To add it to your `PATH`:
  ```bash
  install -Dm755 phydre ~/.local/bin/phydre
  ```
- **Windows (GUI):** Download `phydre-unlock-<version>-windows-x86_64.exe` and run it. If SmartScreen warns about an unknown publisher, verify its SHA-256 against `SHA256SUMS`, then click **More info > Run anyway**.
- **Windows (CLI):** Download `phydre-<version>-windows-x86_64-command-line.zip`, extract it, and run `phydre.exe` from PowerShell. (The GUI executable does not block a terminal.)

### 2. Set Up Your Headset

For a full walkthrough with troubleshooting tips, see [docs/NEW-HEADSET.md](docs/NEW-HEADSET.md).

1. Launch Phydre Unlock and click **Set up headset**.
2. Read the safety warning and choose **Unlock + backup & root (recommended)** or **Unlock only**.
3. Follow the prompts to put the Lightpack into recovery mode.
   - If the headset is running and already trusts this computer, Phydre offers to do this over the cable, without the two buttons. This is new; the buttons still work.
   - If your PC needs a USB rule (Linux) or WinUSB driver (Windows), click **Allow USB access** when prompted.
   - Needing 4 or 5 tries in a row to enter recovery mode is normal and harmless: nothing is read or written on a missed attempt.
4. Review the exact list of blocks to be modified, then click **Apply changes**.
5. Put the headset on until you reach the home menu and approve the USB debugging prompt. Many new headsets never show it: then Phydre offers **auto-pair mode**, which takes the two buttons twice more. Then run the optional backup if you enabled root. If Phydre does not find the headset after the restart, pull the cable out of the Lightpack, wait 5 seconds, and plug it back in.

> [!TIP]
> As soon as a running headset is plugged in, Phydre displays its model and serial number. USB does not report the Lumin OS version until the first recovery check or after the headset trusts your computer.

---

## Features

### Install Apps

Open **Manage apps** and click **Install an app file…** or drag and drop `.mpk` files directly onto the window.

- Validates every `.mpk` package before installing.
- Automatically signs MagicScript (JavaScript) apps if they lack a valid signature.
- Leaves native apps untouched with their original developer signatures.
- Says so when an app did not really install or start: nobody answered the headset's question, or the app ended at once.
- **Save a copy** (needs root access) stores an installed app as an `.mpk` file in `Magic Leap One backups/Apps`, so that you can install it again. It works for script apps and for apps from Magic Leap's store. A native app from another developer cannot be saved this way: keep its original file. The copies are for yourself; the apps belong to their makers.
- **Save all apps** does that for every added app, one after the other, and then lists what is saved, what is too large, and what cannot be saved. Press it again after a stop: apps that are saved already are not copied again. Apps that came with the headset are a part of its system and need no copy. One of them only announces **Dr. Grordbort's Invaders**; the game itself was a download from the store.
- **Remove…** asks for a tick first, because many apps can no longer be downloaded anywhere.
- Includes a small test app (**Desk Timer**) to verify installation works.
- The headset may ask you to trust the app's developer the first time; put it on to answer.

Only install apps from sources you trust. Some legacy Magic Leap store apps still depend on dead servers and will not run offline.

### Backup and Restore

Factory calibration for each headset's lenses, cameras, and sensors is unique and cannot be recreated. Open **Backup and restore** to save a copy (requires a set-up, awake headset with root access).

| Tab | What it does |
| :--- | :--- |
| **Back up** | Copies `/data` and `/persist` calibration to `~/Magic Leap One backups` (or a folder/drive you pick), organized by serial number and date (~5 min/GB). Under **Advanced backup options**, you can also archive the kernel and startup files (~500 MB, ~10 min) or all partitions (~18 GB, ~1 hr) for safekeeping. |
| **Saved backups** | Browse all backups across your headsets (works offline with no headset connected), inspect size and contents, open folders, or permanently delete old backups from your PC. |
| **Restore** | Compares a backup against the connected headset, shows every file difference, backs up replaced files on your PC first, and checks every new file before and after it takes the old one's place (~6 min for small changes). Restart the headset immediately afterward. |

> [!WARNING]
> **Restore a whole backup only in an emergency.** On a real headset we have only ever restored a single file; more than that was only tried in a virtual machine. A database that is put back beside a newer `-wal` file of the same name on the headset could be damaged. If you only need the calibration, choose **Factory calibration only**. Read the list of differences before you agree.

A restore only works on a headset that still starts; it cannot revive one that does not. Phydre tries to keep the headset awake during a backup; that works in a virtual machine and is not certain on a real headset. If it disconnects, put it on for a moment and the backup goes on by itself; if that happens again, switch sleep off under **Settings > Device > Sleep** in the headset.

Connect one headset at a time. Restore only lists backups matching the connected headset's serial number, never writes encryption keys or raw partitions, and never deletes files. Keep backups private: they contain Wi-Fi passwords and user data. See [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md#backup-and-restore) for technical details.

### Root Access & Developer Tools

Setup recommends **Unlock + backup & root**, which asks separately for permission to enable root access. If you choose **Unlock only**, you can still sideload apps without root and enable root later.

- **In the GUI:** Open **Help and recovery > Developer tools** for a standalone window with a root shell, AI agent prompt/activity log, and experimental firmware testing toggle.
- **In the CLI:** Run `phydre unlock --root`, then use `phydre root "COMMAND"`.

Root commands can permanently break the headset. Read [docs/SAFETY.md](docs/SAFETY.md) before modifying system files.

### Undo Unlock

Open **Help and recovery > Undo the unlock** to inspect modified blocks and put every block that Phydre can change back to its shipped content, also where another tool made the same change. **At its next start the headset then deletes the script apps that Phydre signed, and everything saved in them**, so make a backup first. In our four tests, all on the same headset, a store app and another developer's app stayed. App management, backups, and root require running setup again.

An undo leaves changed system blocks *allowed*, so the headset also starts if another tool changed something that Phydre does not know. If a headset restarts forever for that reason, undo ends it. To forbid changes again, exactly as shipped, use `phydre undo --as-shipped` or the tick in the window, but only after `phydre check-system` (needs root, about 2 minutes, changes nothing) found nothing else: otherwise the headset restarts forever.

### Activity Log

Expand **Log** at the bottom of the window to inspect timestamped events, or click **Copy log** / **Save log…**. **Help and recovery > Save diagnostic report…** exports a fuller report with serial numbers stripped automatically. Still review files for private data before sharing.

When the window opens, it asks GitHub once whether a newer version is out, and shows it at the bottom right. It sends nothing about you or your headset. To turn this off, set `PHYDRE_NO_UPDATE_CHECK=1`.

---

## Command Line & AI Agents

Everything in the GUI, except the experimental firmware testing, is also available via `phydre` (`phydre help` lists all subcommands):

```bash
phydre doctor              # check USB permissions, drivers, and connected headset
phydre unlock --root       # unlock the headset with root access
phydre root "id"           # run a single command as root
phydre new "My App"        # create a starter MagicScript app
phydre run "My App"        # pack, sign, install, and launch it
phydre log                 # read headset logs (--save: into a new file with the date and time)
phydre save-app APP        # keep an installed app as an .mpk file (needs root)
phydre save-apps           # keep all of them, and list those that cannot be saved
phydre backup              # back up data and calibration (--startup / --images for partitions)
phydre restore BACKUP      # compare, confirm, and restore files
phydre check-system        # has anything besides Phydre changed the system? (reads only)
phydre collect             # another Lumin release? collect what a port needs (reads only)
phydre port FILE.zip       # what such a file tells, with a draft of a patch table (no headset needed)
```

**Using an AI agent** (Claude Code, Codex, Gemini CLI, OpenCode, Cursor, or a local model)? Built-in safety guidance is shipped with the binary (`AGENTS.md` / `phydre agents`). Copy the ready-made prompt from **Developer tools**, or tell your agent:

> Run `phydre agents` and follow what it says. Then help me with my Magic Leap One: ...

- [AGENTS.md](AGENTS.md) defines what agents may run automatically, what requires confirmation, and what stays manual (unlock, undo, and restore stay in your hands). It is guidance, not a hard lock, so review `phydre root` commands carefully.
- Active and recent agent commands appear at the bottom right of the Phydre window (click to view history in **Developer tools**).
- Only one process accesses the headset at a time: the GUI and CLI/agents wait their turn automatically.

---

## Build from Source

Builds run on **Linux `x86_64`** and require `curl`, a C compiler (`gcc` / `cc`), and `libudev` development headers. `release` and `sim` also need `python3`, and `sim` needs `libclang`:

- Debian / Ubuntu: `sudo apt install curl build-essential libudev-dev python3 libclang-dev`
- Fedora: `sudo dnf install curl gcc systemd-devel python3 clang-devel`
- Arch: `sudo pacman -S curl base-devel python clang`

```bash
./build.sh             # build target/release/phydre for this machine
./build.sh release     # run workspace test suite and build Linux + Windows artifacts into dist/
./build.sh sim-fast    # real engine + chip program against synthetic blocks (about 2 min)
./build.sh usb-sim     # end-to-end Linux USB tests in QEMU against fake-chip (needs qemu-system-x86 + usb-redir)
./build.sh sim         # test the program for the headset's chip against a simulated chip (about 30 min)
```

`build.sh` downloads pinned compiler toolchains, verifies their SHA-256 checksums, and keeps them self-contained inside `./vendor`.

---

## Documentation

| Document | Description |
| :--- | :--- |
| [docs/NEW-HEADSET.md](docs/NEW-HEADSET.md) | Step-by-step setup guide for a new or reset headset |
| [docs/STATUS.md](docs/STATUS.md) | Full breakdown of what is proven on real headsets vs. simulated |
| [docs/SAFETY.md](docs/SAFETY.md) | Risks, safety rules, backups, and offline precautions |
| [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) | Solutions for USB, pairing, root, backup, and app issues |
| [docs/PORTING.md](docs/PORTING.md) | How to help with other Lumin OS releases, and how a port is made |
| [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md) | Technical architecture, patches, recovery protocol, and repo layout |
| [docs/THIRD-PARTY.txt](docs/THIRD-PARTY.txt) | Licences of the libraries inside the program |
| [AGENTS.md](AGENTS.md) | Operating rules and command reference for AI agents |

---

## Credits & License

- **EliseZeroTwo** for [tx2hax](https://github.com/EliseZeroTwo/tx2hax), the Tegra X2 recovery-mode entry that makes all of this possible.
- **Microreal** for [ml1-sideloading-javascripts-mpk](https://git.shadyknollcave.io/micro/ml1-sideloading-javascripts-mpk), the first recovery-mode storage tool, setup and script-app patches, and first unlocked headsets.
- **TheGoldenLeaper** (also known as Noah_A_S), moderator of [r/magicleap](https://www.reddit.com/r/magicleap/), for pointing me in the right direction within the community.
- **[Mrvrman](https://github.com/Mrvrman)** for finding why Phydre could not read the start-up notes of some headsets, for testing the fix on a real one ([#7](https://github.com/Krample/phydre-unlock/issues/7)), and for collecting the files of Lumin 0.98.01.
- **[Ari43](https://github.com/ari43)** for reports from two headsets with other releases, and for collecting the files of Lumin 0.98.36 and 0.97.0.

This codebase is licensed under the [Apache License 2.0](LICENSE). It was written after studying the two projects above and follows the same USB and storage steps (it is not a clean-room implementation; neither upstream project carries a license). The licences of all libraries inside the program are in [docs/THIRD-PARTY.txt](docs/THIRD-PARTY.txt), under **About** in the window, and in `phydre licenses`. The Windows and Linux downloads contain [libusb](https://libusb.info) (LGPL 2.1 or later), built from source by `build.sh`. Its unchanged source lies beside every release as `libusb1-sys-<version>.crate`; to use your own version of libusb, replace `libusb/` in `vendor/cargo/registry/src/*/libusb1-sys-<version>` and run `./build.sh release`. This project is unofficial and not affiliated with Magic Leap, Inc.
