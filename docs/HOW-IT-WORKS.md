# How Phydre Unlock Works

Magic Leap has shut down the servers that a Magic Leap One needs for its first-time setup. Without them, a new or factory-reset headset stops forever at the Wi-Fi / Magic Leap ID screen, and even an already-set-up headset cannot register new developer certificates or install apps freely. The checks behind all of that live inside a `/system` partition that is encrypted, cryptographically verified at boot, and backed by error-correction data that repairs unexpected changes.

Phydre Unlock gets past those walls offline from a single Linux or Windows PC over a USB-C cable, without encryption keys, a firmware dump, a developer account, or a second headset. It builds on prior community work by **EliseZeroTwo** (`tx2hax`) and **Microreal** (`ml1-sideloading-javascripts-mpk`).

> [!NOTE]
> This page explains the design. Phydre has completed the full unlock on two headsets of a user, with `0.8.2`, and on one of ours, seven times, the last time with version `0.8.4` from Windows 11. Read [STATUS.md](STATUS.md) for what is proven on hardware versus simulated, and [SAFETY.md](SAFETY.md) for what can go wrong, before trying anything.

## Contents

- [Big Picture](#big-picture)
- [Getting Code onto the Chip](#getting-code-onto-the-chip)
- [The Chip Payload and Single-Connection Protocol](#the-chip-payload-and-single-connection-protocol)
- [Why No Encryption Keys Are Needed](#why-no-encryption-keys-are-needed)
- [Getting Past dm-verity and Reed-Solomon FEC](#getting-past-dm-verity-and-reed-solomon-fec)
- [What the Patches Change](#what-the-patches-change)
- [The Optional Root Shell](#the-optional-root-shell)
- [Talking to a Running Headset](#talking-to-a-running-headset)
- [Whole-System Integrity Check](#whole-system-integrity-check)
- [Backup and Restore](#backup-and-restore)
- [Sharing the Headset and Local Records](#sharing-the-headset-and-local-records)
- [Repository Layout](#repository-layout)

---

## Big Picture

A permanent unlock (or undo) usually finishes in one recovery-mode session split into two jobs over the same USB connection:

```text
  [Fastboot 2c55:b100]  or  [Trusted Lumin 2c55:a100]
           │                         │
   reboot-forced-recovery    reboot:forced-recovery
           └───────────┬─────────────┘
                       ▼
          [Tegra X2 RCM 0955:7818]
                       │
          rcmhax (~4 GiB USB wrap, ~100 s)
                       ▼
    [Bare-metal ARM payload ml1-chip.bin on BPMP]
                       │
      Job 1 (embedded): bring up UFS storage, check GPT,
      read 85 blocks from MDA + Slot A + Slot B
                       │
      ◄── framed 4 KB blocks (UFEB + CRC-32) over USB ──►
                       │
    [Host inspects active slot, builds write plan,
     waits for user confirmation while chip stays parked]
                       │
      Job 2 (fixed 0x7ff0-byte payload over same USB handle):
      double-read hashes → write + flush + read back →
      echo modified blocks → reboot into Lumin
```

Once Lumin starts with the patches in place, everyday work (installing or saving apps, running root commands, checking system integrity, and backing up or restoring files) runs over Magic Leap's normal USB bridge (`MLDB`). A few operations still go back through recovery mode: temporary auto-pair mode if a headset hides its pairing dialog, adding root later, and undoing the unlock.

---

## Getting Code onto the Chip

The Magic Leap One Lightpack runs on an **NVIDIA Tegra X2 (T186)** SoC. Like other Tegra chips, its read-only BootROM includes a USB recovery mode (**RCM / APX**, USB ID `0955:7818`).

### Entering Recovery Mode

Phydre reaches recovery mode in two ways (`src/usb.rs`):

- **From Fastboot (`2c55:b100`):** Once you put the Lightpack into fastboot with Volume Down + Power, Phydre sends the single fastboot command `reboot-forced-recovery`.
- **From a running, trusted headset (`2c55:a100`):** If Lumin is already running and trusts this computer, Phydre can offer to reboot it straight into recovery mode over MLDB via `reboot:forced-recovery`, skipping the buttons. Phydre checks battery level first and refuses below 20%. On a real headset this has entered recovery mode 6 of 6 times so far, though the `rcmhax` step missed on four of those tries and succeeded only twice, each time on a read-only check (see [STATUS.md](STATUS.md)).

### How `rcmhax` Runs Our Code

Phydre implements EliseZeroTwo's **rcmhax** exploit in Rust (`src/way_in.rs`), following the USB sequence and memory layout from `tx2hax`.

The core bug is simple: the BootROM's RCM receiver asks how many bytes are coming and never bounds-checks the answer. It tracks the byte count in 64 bits, but uses only the lower 32 bits as a destination address in IRAM (on-chip static RAM). By announcing a transfer larger than 4 GiB, we can stream zeros until the 32-bit address wraps all the way around to the start of IRAM and lands on the BootROM's own USB controller tables. That is why the exploit takes roughly 95 to 100 seconds on Linux: moving 4 GiB over USB 2.0 High-Speed is the bottleneck. (On the one real Windows 11 PC tested so far, the same port took about 155 seconds one day and 97 seconds the next, for reasons that are still open.)

<details>
<summary>Memory map and step-by-step exploit sequence</summary>

1. Streaming begins at `START = 0x4001_fa50`. After wrapping around the 32-bit space, the stream reaches `EP0_RING = 0x4000_2200`, where the BootROM keeps its xUSB device-controller transfer rings (`EP0_RING`, `OUT_RING = 0x4000_2300`, `IN_RING = 0x4000_2400`).
2. Phydre zeros active transfer request blocks (TRBs) in lockstep with USB control requests, then writes a link TRB redirecting endpoint 0 onto the BootROM's call dispatcher (`0x0d48_1c40`). Further control requests overwrite the dispatcher until the control endpoint stops responding.
3. Next, Phydre writes clean endpoint contexts so bulk transfers continue working, drops a 256-instruction Thumb NOP sled at `0x4000_2600` ending in a branch to `0x4002_0000`, and uploads our payload (`ml1-chip.bin` + Job 1) at `0x4002_0000`.
4. One final control request triggers the overwritten dispatcher, jumping into the sled and starting our ARM code.

</details>

Because overtaking the active USB ring is timing-sensitive, roughly **4 in 10 attempts miss** even when everything is set up properly. A miss happens before our payload ever executes, so nothing is read from or written to storage. You just try again.

### Why USB Control-Ring Counts Differ Across Computers

Because we overwrite endpoint 0's ring buffer while the BootROM is actively using it, Phydre has to know which slot the chip is currently on. Every USB control request moves that pointer forward, including the enumeration requests your operating system sends before Phydre even opens the device, plus the four string-descriptor requests Phydre sends before resetting the port (matching `tx2hax`).

A control read uses 2 ring slots, while a no-data control write uses 1 slot. With 15 usable ring entries and 2 cycle-bit states, the ring repeats every **30 slots** (15 full questions). Linux and Windows enumerate USB differently, so Phydre starts with OS-specific defaults:

- **Linux:** 21 questions (42 slots)
- **Windows:** 24 questions (48 slots)
- *(The code also carries a 19-question constant for macOS, though there is no macOS build.)*

Individual Windows machines and driver transitions can still shift the count. Using a simulated chip in a Windows 11 VM, Phydre measured two extra cases (`Greeting` in `src/usb.rs`): the first time Windows ever sees `0955:7818` adds 2 slots, and a slow driver attach (11.5 seconds or longer) lets Windows suspend and re-greet the port, adding 5 slots. Even after that, real hardware can differ: on the one real Windows 11 PC tested so far, 24 was off and 28 worked.

When a try fails during the early ring-alignment phase, Phydre looks at *which* question or request failed. Using a lookup table verified against an emulator running the actual BootROM USB code, it adjusts the count for the next attempt (including half-question shifts using a single no-data control write). Some failure points give the exact offset immediately, while others take a best guess refined on the next miss; in the emulator model, every starting offset converges within at most three misses. Ordinary late-stage timing misses teach nothing about the count: with the right count, the emulator says, request 13 is the one that kills the control endpoint.

A real computer can differ from that. On our Windows 11 PC, 28 questions and 27 and a half have both got in, though the emulator allows only one right count; why is not known. After the buttons, the misses there that we could read ended at request 13 with 28 questions and at request 14 with 27 and a half. So Phydre keeps its count after a miss at request 12 or later.

On Windows, the learned slot count is saved in `%APPDATA%\phydre\way-in` so later runs start with the right number. A headset that was sent into recovery mode over the cable, not by the buttons, has its own count, `way-in-cable`: on a real Windows computer a miss after that taught Phydre another number, which up to `0.8.0` the next tries by the buttons then used too.

---

## The Chip Payload and Single-Connection Protocol

When `rcmhax` jumps to `0x4002_0000`, Phydre's own bare-metal `#![no_std]` ARM binary (`chip/`, compiled to `data/ml1-chip.bin`) runs directly on the Tegra X2's **BPMP** (Boot and Power Management Processor), before any bootloader or Lumin OS code is loaded.

### Bringing Up USB and UFS Storage

The payload cleans up the BootROM's overwritten dispatcher and USB state so it can reuse the BootROM's own USB routines for bulk I/O, then cold-starts the UFS storage chip and validates the GPT partition table.

<details>
<summary>For the curious: how the payload initializes USB, UFS, and GPT</summary>

1. **BootROM cleanup (`chip/src/start.rs`):** `_start` sets stacks across ARM processor modes, zeroes `.bss`, clears the BootROM USB state (`0x0d48_1df0..0x0d48_2f20`), and restores the four overwritten instructions at `0x0d48_1c40`. That lets `chip/` call back into the BootROM's Thumb USB functions to re-enumerate and move bulk data.
2. **MMIO access (`chip/src/hw.rs`):** The BootROM's memory map does not cover the UFS host controller or its PHY registers. For each register access in that region, `hw.rs` briefly disables the MMU (clearing bit 0 of `SCTLR` via `mrc`/`mcr p15` with `dsb`/`isb` barriers) and re-enables it right afterward.
3. **UFS cold start (`chip/src/ufs.rs`):** Enables UFS/PHY clocks and power gates, configures both high-speed M-PHY/PLL lanes using per-chip factory calibration fuses (`0x0382_04a0`), resets the storage chip, brings up the UniPro link (the UFS transport layer), sets up DMA descriptor lists (converting CPU addresses to DMA addresses by subtracting `0x1000_0000`), and runs `READ CAPACITY(10)` to confirm 4096-byte blocks.
4. **GPT verification (`chip/src/main.rs`):** Reads the primary GPT header (block 1) and partition entries, verifies both CRC-32 checksums, and refuses to continue unless `APP`, `APP_b`, and `MDA` sit at their exact expected LBA ranges:
   - `APP` (Slot A): `0xDD41..=0x20_DD40` (2,097,152 blocks, 8 GiB)
   - `APP_b` (Slot B): `0x20_DD41..=0x40_DD40` (2,097,152 blocks, 8 GiB)
   - `MDA` (boot verification metadata): `0x44_A841..=0x44_AA40` (512 blocks, 2 MiB)

</details>

### Two Jobs Over One Connection

Doing `rcmhax` twice (once to read, once to write) would double the wait time, double the chance of a miss, and create a window where someone might accidentally boot the headset in between. Instead, Phydre runs both jobs over a single USB connection whenever possible:

1. **Job 1 (read and park):** Placed right behind `ml1-chip.bin` at `0x4002_8000` with an `ML1J` header and CRC-32 (`src/job.rs`), Job 1 asks the chip to read **85 blocks**:
   - `MDA` block `0x44_A845` (verity mode and last-booted system signature)
   - For **both** Slot A and Slot B: the signed dm-verity table (`2,080,693`), the two `build.prop` blocks (`175,183..=175,184`), the 9-block FEC header scan range (`2,097,142..=2,097,150`), and every patch data block plus its FEC parity block (42 blocks per slot).

   On real hardware, the BootROM's USB stack stops accepting bulk-in sends after 13 transfers. To stay comfortably inside that limit, the chip wraps each 4096-byte block in a 16-byte `UFEB` frame (magic, LBA, block size, CRC-32) and batches up to **15 frames per 64 KiB transfer**. After sending `ML1 DONE <job-crc32>`, it parks in `usb_receive` to wait for Job 2.

2. **Host planning and approval:** While the chip sits parked (so Lumin cannot boot), the host (`src/engine.rs`, `src/capture.rs`, `src/plan.rs`):
   - Parses `MDA` to read `verity_state_system` and `verity_lastsig_system`.
   - Hashes bytes `8..264` (the 256-byte RSA signature) of Slot A's and Slot B's dm-verity identity blocks to find which slot booted last. If neither matches, or if both slots hold the exact same system, Phydre refuses to guess and stops.
   - Verifies the dm-verity table layout (`4096 4096 2064436`, `sha256`, expected salt), confirms no stray FEC header sits in the scan range, and reads `ro.build.fingerprint` (requiring `0.98.35` / `A4C.220708.01` unless `--older` or experimental testing is enabled).
   - Builds the write plan and shows every block, file, and hash change for your confirmation.

3. **Job 2 (write and verify):** Once you click **Apply changes**, the host sends Job 2 over the open USB handle as a fixed `0x7ff0`-byte payload (deliberately not a multiple of 512 bytes so USB short-packet termination is unambiguous). The chip validates Job 2 with the same `ML1J` parser, applies the writes, sends back the modified blocks with CRC-32 frames so the host can compare them byte-for-byte, and reboots into Lumin.

If the open connection fails to accept Job 2, nothing in Job 2 runs and Phydre falls back to a second recovery-mode entry (`src/engine.rs`). If you cancel, Phydre sends nothing; the chip stays waiting until you hold Power, or after roughly an hour it reboots back into recovery mode on its own (setting bit 1 of `PMC_SCRATCH0` at `0x0c39_2000` and triggering reset via bit 4 at `0x0c36_0000`).

### What Stops a Bad Write

The chip does not trust the computer. It checks every job again against its own rules (`chip/src/job.rs`, `chip/src/main.rs`):

- **Hard partition boundaries:** The chip binary has no QSPI boot-flash driver at all, and its job validator rejects any write outside `APP`, `APP_b` (at most one slot per job), or `MDA` block `0x44_A845`. Inside `APP`/`APP_b`, writes to the signed verity table (`2,080,693`) and blocks `≥ 2,097,142` (including the FEC header at `2,097,151`) are blocked. For `MDA`, the chip only allows a single-byte XOR of `3`, while the host selects the `verity_state_system` byte and checks that the change only toggles between `1` and `2`. (The chip reads the GPT to check partition bounds, and never writes to it.)
- **XOR deltas with full-block SHA-256 checks:** Jobs do not ship raw replacement blocks. Each change specifies 16-byte aligned XOR masks plus the SHA-256 of the entire 4096-byte block *before* and *after* the edit.
- **Double-read pre-flight check:** Before touching storage, the chip reads every `match` block (always including the target slot's signed dm-verity identity block, so a job built for one headset will not run on another) and every target block **twice**, verifying SHA-256 on both reads to rule out unstable I/O. It also confirms the host is still listening on USB before writing begins.
- **Cache-bypassing writes and read-back:** Each block is written using SCSI `WRITE(10)` with FUA (Force Unit Access, bit `0x08`, bypassing the drive's write cache), flushed with `SYNCHRONIZE CACHE(10)` (`0x35`), and read back to verify its SHA-256.
- **Rollback on write refusal:** If storage rejects a write and the failed block can be restored, the chip rolls back earlier blocks in reverse order. During an unlock, `MDA` is written first and rolled back last so modified system blocks are never stranded under enforcing verity; during `undo --as-shipped`, `MDA` is written last and rolled back first for the same reason. If storage stops responding or a block cannot be restored, the chip stops there, reports which changes remain (`LEFT`), and halts.
- **Safe restart rules:** On the host side, Phydre refuses to build a read-only job that restarts into Lumin (`src/engine.rs`). On the chip, a write job clears the recovery scratch bits and boots normally only after every block has been written and confirmed on a final verification pass. (The chip boots once that pass succeeds even if the USB read-back fails to reach the PC; in that case the host keeps an `unfinished` marker on disk warning you not to power on the headset until a follow-up check confirms the state.) After any write error, the chip halts with a dark display.

---

## Why No Encryption Keys Are Needed

Phydre never decrypts anything. Lumin OS uses per-file ext4 encryption (AES-256-XTS) inside `/system`: plain metadata like `build.prop` and the dm-verity table sit unencrypted on raw blocks, while the executables and libraries we patch are stored as ciphertext.

The key observation is that on every 0.98.35 Creator Edition headset we have inspected (six patched headsets plus an additional image for app blocks, and two headsets compared for root blocks), **those encrypted files hold the exact same ciphertext bytes at the exact same block numbers**. Only the per-device signed dm-verity table and one developer file vary across units.

Because AES operates on 16-byte blocks, `data/patches-0.98.35.txt` can simply say "replace these 16 encrypted bytes with those 16 encrypted bytes" and attach the SHA-256 hash of the entire 4096-byte block before and after. No encryption keys and no Magic Leap binaries live in the repository.

If a headset runs a different build, Phydre normally stops as soon as it checks `ro.build.fingerprint`. That includes the Business Edition (`A4D.220708.01`), which also calls itself `0.98.35` (its update file does not open with Creator Edition keys, and nobody has compared its system partition). Before it stops, it compares the known blocks with 0.98.35 and notes the result in `journal.txt`. Even with experimental firmware testing on, it writes nothing if the release name is elsewhere or any block matches neither the stock nor the patched hash.

`phydre collect` (`src/collect.rs`, `Engine::collect`) reads what somebody needs to make the changes fit such a build, with the same program for the chip. It follows the ext4 structures itself: superblock, inodes and extents are in the clear, and file names are compared as they are stored, encrypted. It reads the system that the start-up notes name; if they name none, both, and says so. See [PORTING.md](PORTING.md).

---

## Getting Past dm-verity and Reed-Solomon FEC

Changing bytes on `/system` is only half the story. Lumin OS protects `/system` with two kernel layers that have to be handled in order.

### 1. Turning Off the Reboot on Mismatch (`dm-verity`)

At boot, Linux `dm-verity` checks every 4096-byte block read from `/system` against a signed SHA-256 Merkle tree covering 2,064,436 data blocks (about 8.46 GB).

Whether a mismatch reboots the headset is controlled by a single field, `verity_state_system`, stored inside `MDA` block `0x44_A845` (in a TLV, or type-length-value, record starting with magic `0x0156_4C54`):

| Mode | Meaning |
| :---: | :--- |
| `0` | Storage or I/O error recorded at last boot (Phydre refuses to write anything) |
| `1` | **Logging mode (`ignore_corruption`):** log modified blocks to `dmesg` and keep booting |
| `2` | **Enforcing mode (as shipped):** reboot immediately on any mismatched block |

On unlock, Phydre sets this byte from `2` to `1` first, before touching any `/system` block.

### 2. Disabling Error Correction on Patched Blocks (`dm-verity-fec`)

Turning off the reboot is not enough. `/system` also carries Reed-Solomon `RS(255, 253)` forward error correction (FEC) starting at block `2,080,701` (interleaved across `8,225` rounds, with its metadata header at block `2,097,151`). When `dm-verity` notices a modified block, `dm-verity-fec` treats our patch as storage corruption and quietly repairs it back to stock in memory.

With `RS(255, 253)`, two parity bytes can repair one wrong byte per codeword. For each patched block, Phydre locates the two parity bytes covering the first modified byte:

```text
pos          = ((block % 8225) * 4096 + first_changed_byte) * 2
parity_block = 2_080_701 + (pos / 4096)
parity_at    = pos % 4096
```

and bitwise-inverts both (`!b0, !b1`). That puts three mismatched bytes in the codeword, which exceeds what `RS(255, 253)` can correct. FEC gives up on that block, and the kernel hands Lumin our patched block as-is.

### Write Order and Why Undo Leaves Changes Allowed

Because FEC masks a changed code block until its parity bytes are inverted, the write order is deliberate (`src/plan.rs`):

- **Applying patches:** Phydre sets `MDA` to mode `1` first, then works through the selected patch groups (`base`, `setup`, `native`, and if root is requested, `export` and `root`). Within each group, it writes the code blocks first and that group's FEC parity bytes second, which is what switches the group on. In the `root` group, `ROOT-2` (the branch instruction calling into the patched module code) is the last code block written before the root group's parity bytes.
- **Undoing patches:** Phydre works through the groups in reverse. Within each group, it restores the **FEC parity bytes first** (beginning with `ROOT-2`'s parity in the `root` group, so FEC immediately switches the patch off), then restores the code blocks in reverse order. Original per-headset parity bytes are saved in `check-bytes-<slot>.txt`, which matters for patches like `LS-1` whose stock parity varies across units because a per-device block shares the same Reed-Solomon round.

**Why plain `phydre undo` leaves `MDA` in mode `1`:** If another tool left an unknown change on `/system`, flipping `MDA` back to enforcing mode (`2`) traps the headset in an endless boot loop. Since `0.7.2` (run four times on one real headset; see [STATUS.md](STATUS.md)), a plain `phydre undo` restores every block Phydre knows about while keeping `MDA` at `1`, which should also recover a headset stuck in a boot loop from a third-party edit (tried on the computer only). Use `phydre undo --as-shipped` to restore `MDA` to `2` only after [`phydre check-system`](#whole-system-integrity-check) confirms nothing else on `/system` was changed.

> [!NOTE]
> Even after a plain `undo`, Magic Leap's restored package manager re-checks app signatures at the next boot and deletes self-signed script apps (such as Desk Timer) along with their saved data. In testing on one real headset, one store app and one previously trusted native app survived and still opened; other apps have not been tested. Back up first.

---

## What the Patches Change

All patch definitions live in [`data/patches-0.98.35.txt`](../data/patches-0.98.35.txt). The setup and script-app patches build on **Microreal**'s work in `ml1-sideloading-javascripts-mpk`.

- **Unlock only** modifies **6 places** (12 blocks: 6 code + 6 FEC parity) plus the 1-byte `MDA` change.
- **Unlock + root** modifies **11 places** (22 blocks: 11 code + 11 FEC parity) plus the 1-byte `MDA` change (`EXP-1` is added together with `root`).

| Patch | Group | Target File | What It Changes |
| :--- | :--- | :--- | :--- |
| `MXS-2` | `base` | `/system/lib64/libinstallutils.so` | Installer accepts packages whose outer signer is not in Magic Leap's trust store. |
| `MXS-1` | `base` | `/system/lib64/libsecure_app_management.so` | MagicScript runtime accepts any valid script digest list (`digest.sha512.signed`). |
| `OOBE-1` | `setup` | `/system/bin/oobeservice` | First-run setup completes locally without Wi-Fi or a Magic Leap ID. |
| `NAT-1` | `native` | `/system/lib64/libsecure_app_management.so` | Registers a package's embedded developer certificate locally instead of contacting Magic Leap's cloud. |
| `NAT-2` | `native` | `/system/lib64/libsecure_app_management.so` | Accepts expired developer certificates at install time (the kernel already ignores expiry at load time). |
| `NAT-3` | `native` | `/system/bin/packagemanagerservice` | Removes the requirement for the "allow untrusted sources" setting. |
| `EXP-1` | `export` | `/system/bin/mlpm` | Allows listing and pulling files from app sandboxes over MLDB (`sync:<package>`), used by the root channel and app backups. |
| `ROOT-1`, `ROOT-3`, `ROOT-2` | `root` | `/system/lib/modules/wearable_comm2k_iostr.ko` | Boot-loaded kernel module marks the `init_graph_pss` SELinux domain permissive. `ROOT-2` is the call site: last code block written in the root group, and its parity is restored first on undo. |
| `ROOT-4` | `root` | `/system/bin/init.ml.graph_pss.sh` | Starts a background root command loop while keeping every original startup command byte-identical. |
| `LS-1` | `pairing` | `/system/bin/loginstatus` | **Temporary auto-pair mode only.** Reports setup as incomplete so MLDB accepts a new host key without a headset prompt. Blocks app installs while active and must be turned back off after pairing. |
| `SPOT-1`..`3` | `old` | `/system/ml-app/com.magicleap.invaders/invaders_splash_app` | **Undo-only (legacy ≤ 0.6.1).** Never applied by current versions; kept in the table so newer versions cleanly undo older unlocks. |

---

## The Optional Root Shell

Because Phydre never flashes the kernel partition, root access works entirely through `/system` patches (`ROOT-1`..`4` and `EXP-1`):

1. **Privilege:** At every boot, Lumin loads `/system/lib/modules/wearable_comm2k_iostr.ko`. The patched routine (`ROOT-1`/`ROOT-2`/`ROOT-3`) sets the `init_graph_pss` SELinux domain to permissive, giving `/system/bin/init.ml.graph_pss.sh` full `uid=0` access.
2. **Command loop (`ROOT-4`):** Without changing any of its original startup commands, `init.ml.graph_pss.sh` spawns a background loop (`ra1`) that checks `/data/local/tmp/ra1c` every **10 seconds**. When it sees a file whose first line is `#ra1b`, it renames `ra1c` to `ra1r` (so a command runs at most once and cannot boot-loop), runs `sh ra1r`, captures stdout/stderr and `rc=$?` into `ra1o`, and copies `ra1o` next to every marker file named `rS` under `/data`.
3. **Host exchange over MLDB (`src/mldb/mod.rs`):** Phydre uploads `ra1c` into `/data/local/tmp` via MLDB's install staging service (`sync:af8816ed-7b4d-4aeb-b87c-79d85f91214e`). Inside `ra1c`, the command begins by echoing a random per-command nonce (`ra1-<hex>`) so the host can tell a fresh answer from a stale one.

   Because MLDB only allows pulling files from app data folders (not `/data/local/tmp`), Phydre routes output through the data folder of a dormant preinstalled app, `com.magicleap.dcapairing` (`/data/user/1/apps/com.magicleap.dcapairing/documents/C1`), without editing or launching that app. Each command makes sure the `rS` marker exists there with the app's UID and SELinux context, and starts a short background helper that applies `chown`/`chcon`/`chmod 644` to `ra1o` as soon as the matching nonce lands. Phydre then polls `sync:com.magicleap.dcapairing` (unlocked by `EXP-1`) until the response starts with its nonce.

> [!NOTE]
> Up to `0.6.1`, root output used the preinstalled stub of *Dr. Grordbort's Invaders* (`SPOT-1`..`3`). Installing the full game from the store replaced that stub and broke root. Moving to `com.magicleap.dcapairing` in `0.7.0` dropped three system patches and avoided that conflict; `com.magicleap.dcapairing` just has to remain installed (Phydre refuses to uninstall it).
>
> **Security boundary:** `/data/local/tmp` is readable by apps on the headset, so commands (`ra1c`/`ra1r`) and output (`ra1o`) are visible to local apps. Never print secrets or keys through `phydre root`.

---

## Talking to a Running Headset

Once Lumin is running (`2c55:a100`), Phydre speaks Magic Leap's **MLDB** protocol directly in Rust (`src/mldb/`), with no external `mldb` or `adb` tools needed.

### MLDB Protocol and Closed Service List

MLDB uses ADB packet framing (24-byte header plus up to 4096 bytes of payload) with Magic Leap's service names (`packagesv2:`, `installv2:`, `launchv2:`, `terminatev2:`, `uninstallv2:`, `batteryv2:`, `logv2:-d`, `psv2:`, `getprop:`, `sync:`, and `reboot:`). In ADB's header format, the checksum field is named `data_crc32`, but Lumin expects a plain byte sum; sending a CRC-32 causes the headset to drop every `AUTH` packet silently (`src/mldb/link.rs`).

Phydre hardcodes the exact list of services it can open and has no raw service passthrough. Lumin exposes a vendor USB service that permanently burns a chip fuse, so keeping the service list closed prevents invoking it by accident.

### Pairing and `guardiand`

Lumin authenticates host computers with RSA-2048 keys (Android's `adbkey` format). Phydre generates its own key (`host-key.pem`) on first pairing, and also checks `~/.android/adbkey` (read-only) so headsets paired with earlier tools work right away.

On USB, Lumin exposes two bridge interfaces (`src/mldb/usb.rs`):

- Before any computer authenticates after boot, only **`guardiand`** (USB interface subclass `0x45`) is present.
- Once a trusted computer connects, the main MLDB interface appears ahead of `guardiand`, and that main interface rejects new public keys (`unexpected arg0=3`).

Whenever Phydre offers a new key, it explicitly selects interface subclass `0x45` so `guardiand` handles the request and shows the trust prompt inside the headset. On one headset that never showed the dialog, the hidden setting `is_developer_mode_enabled` was `0` (versus `1` on another headset that did ask; setting it to `1` made the prompt appear). When a headset will not show the dialog, `phydre pairing-help` temporarily applies `LS-1` so the headset accepts the key without a prompt.

### App Verification, Signing, and Exporting

Before installing an `.mpk` file, Phydre validates it locally (`mpk/`, `src/lumin.rs`):

- **Structure and manifest:** Checks for ZIP path issues, confirms `manifest.xml` components exist, and checks `min_api_level` (Lumin `0.98.35` is API level `10`).
- **Script apps (MagicScript):** Detected by a component starting with `#!/system/bin/script/mxs`. If unsigned or invalid, Phydre builds `digest.sha512.signed` (covering `.js` files only, because the runtime rejects anything else), signs it with a local 20-year self-signed RSA-2048 identity (`app-signing.pem`), and appends a Linux-style module signature block ending in `~Module signature appended~` (`mpk/src/tail.rs`). Magic Leap's own tools use the same ending, with a PKCS#7 signature and a `TAILDATA` block in front of it.
- **Native apps (ARM64 ELF):** Left byte-for-byte untouched. Lumin's kernel checks native binaries against its built-in root certificates (plus an embedded developer certificate for non-store apps). Phydre verifies PKCS#7 signatures when the developer certificate is in the package (or when you provide the optional kernel certificate list via `phydre roots`). Without that list, store apps are checked by matching their signer's name and serial number against Magic Leap's known root certificates, and the kernel makes the final call at load time.
- **Best-effort install and launch checks:** If a native app triggers an in-headset developer-trust dialog and nobody answers it, Lumin still reports `Success` on install and then refuses to launch the app. Phydre checks `logv2:-d` for `No user input received for install certificate dialog` when the log is readable, and checks `psv2:` for a few seconds after `launchv2:` to notice apps that exit right away (falling back to Lumin's initial `Success` if the process list is unavailable).
- **Saving installed apps (`phydre save-app`, `src/backup/app.rs`):** Uses the root shell to pull `/data/app/<package>` (up to 900 MiB), verifies every file's SHA-1, repacks and signs the outer `.mpk` wrapper, and runs the pre-install check on the result. This works for script apps and Magic Leap store apps (whose binaries carry Magic Leap's own signatures), and refuses third-party native apps because the headset does not keep their developer certificate in `/data/app`. *Testing note:* two script apps and one store app were saved from a real headset, installed again from the saved files, and opened; another developer's native app was refused, as intended.
- **Saving all of them (`phydre save-apps`, `src/backup/apps.rs`):** One look lists the folders in `/data/app` and `/system/ml-app`. Then each added app goes the same way as above, the small ones first. If the folder on this computer has a file of that app already, the headset makes one sum over the sums of all its files, without the signed list of scripts, which every copy gets anew, and counts the files, so that one it cannot read is noticed. If both agree, the app is not copied again. Trouble with one app does not stop the others; a stop, a headset that stays away, or a disk that does not keep the copies does. Apps in `/system/ml-app` came with the headset. An added app of the same name takes the place of such a one: the system's `com.magicleap.invaders` only announces the game that the store had under that name.

---

## Whole-System Integrity Check

Before running `phydre undo --as-shipped`, you need to know whether anything besides Phydre modified `/system`, or re-enabling enforcing `dm-verity` (`mode = 2`) could leave the headset rebooting endlessly.

`phydre check-system` (`src/backup/whole.rs`, `src/backup/whole.sh`) checks the entire partition in 2 to 5 minutes without writing to `/system`, by letting the headset's own kernel verify every block:

1. Drops `/system`'s page cache (`blockdev --flushbufs`) so no block is served from RAM unchecked.
2. Reads all 2,064,436 signed blocks through the `dm-verity` device in 256 MiB chunks via `dd`.
3. After each chunk, scans `dmesg` for `verity: ... is corrupted` lines. Because the kernel rate-limits `verity_handle_err` to 10 messages per 5 seconds, the script sleeps 5 seconds whenever new corruption lines show up to avoid hitting that limit; if the kernel still reports `callbacks suppressed`, the host notices and refuses to report a clean result.
4. Reads blocks 0 and 1 directly from the underlying UFS partition (their ext4 superblock pages stay pinned in RAM despite cache flushes) and checks their SHA-1 against the known 0.98.35 value.
5. Confirms that Phydre's own base unlock blocks *did* appear in `dmesg` (catching truncated or silent logs), then checks whether every reported block is in `data/patches-0.98.35.txt`.

> [!NOTE]
> Unallocated/empty areas of the signed image are not verified by `dm-verity` (the kernel returns zeros without reading disk), and the FEC parity region lies outside the Merkle tree. Neither causes a boot failure when enforcing mode is restored.

---

## Backup and Restore

Backup and restore (`src/backup/`) run through the root shell while Lumin is running.

> [!CAUTION]
> **Privacy & testing status:** Backups are stored unencrypted in `~/Magic Leap One backups` (or `PHYDRE_BACKUPS`) and contain private user data, Wi-Fi passwords, room maps, and headset keys. Keep them private. On real hardware, backups of `/data`, `/persist`, the 39 startup partition images (including both GPT copies), and an earlier `0.5.0` full backup of 41 partition images have been verified; the current 43-image full set and its 3-core re-hash have been tested on simulated headsets only, and **restore has only been verified on real hardware for single files** (multi-file and full restores have been tested in a VM only; see [STATUS.md](STATUS.md)).

### Taking a Backup

Phydre offers three backup levels (`src/backup/take.rs`, `src/backup/images.rs`), using decimal sizes (`MB` / `GB`) to match the UI and [STATUS.md](STATUS.md):

| Option | Typical Size | What It Saves | Notes |
| :--- | :--- | :--- | :--- |
| **Default** | Varies with user data | `/data` and `/persist` (unique factory calibration for lenses, cameras, and sensors) | Packed into `cpio` chunks (≤ 8 MiB) with per-file SHA-1 sums, UID/GID, permissions, and SELinux contexts. Files modified mid-copy (like active logs) are flagged and excluded from restores. |
| **Startup files** (`--startup`) | User data + ~500 MB | Default + 39 small partition images (kernel, DTBs, bootloaders, QSPI `mtdblock0`, UFS `sdb`/`sdc`, primary + backup GPT) | Small partitions are bundled into a few root commands to avoid the 10-second poll overhead. Each is read twice (copy + hash) and retried alone if Lumin wrote to it in between. |
| **All partitions** (`--images`) | User data + ~18.5 GB | Startup + the 4 large OS partitions (`APP`, `APP_b`, `vendor`, `vendor_b`, 43 images total) | Skips `UDA` (`/data`) because a raw block image would hold only encrypted files while `/data` is already backed up as readable files. Large images are re-hashed across 3 CPU cores on the headset (tested on imitations only), retrying changed chunks. |

Partition images are only for safekeeping: Phydre never flashes raw partitions back. Any missing expected partition is reported and marks the backup incomplete.

### Keeping the Headset Awake

An unworn headset sleeps after a few minutes and drops off USB. As a best-effort measure during backups, restores, and `check-system`, Phydre writes a 10-minute timed kernel wake lock (`echo 'phydre_unlock 600000000000' > /sys/power/wake_lock`) and renews it during transfers roughly every 2 minutes (`src/backup/mod.rs`). It changes no user settings and expires on its own. (Wake locking worked in VM testing; real-headset behavior is not yet certain.) If the headset disconnects anyway, Phydre waits up to 30 minutes per disconnect (for up to 6 disconnects per command or transfer) and resumes automatically once the same serial number returns.

### How a Restore Works

Restore (`src/backup/restore.rs`, `src/backup/run.sh`) writes only to `/data` and `/persist` and never deletes files. It skips device-bound keys, logs, runtime mounts, raw partitions, and (unless opted in) files held open by running processes. It refuses backups from another serial number or firmware release.

1. **Inspect:** The headset inventories current `/data` and `/persist` with SHA-1 sums; the host computes the exact diff.
2. **Confirm:** You review summary counts and the full list of files to be added or replaced.
3. **Stage and safety copy:** New files are uploaded in batches, unpacked next to their destination paths, checked by SHA-1, given matching ownership/permissions/SELinux labels, and flushed with `sync` (important because `/data`'s mount options can leave newly written, un-synced files zero-length after sudden power loss). Before anything is swapped, the existing files that will be replaced are archived and copied back to your PC as a pre-restore backup.
4. **Replace:** Each file is swapped into place with `rename`, followed by directory and file metadata updates (`chown`/`chcon`/`chmod`). Each individual file swap is atomic, so a file is never half-written, **but the restore as a whole is not**: if power drops partway through, some files may already be restored while others are not. Phydre records an interrupted-restore marker; run the same restore again, and it will compare what is on the headset and finish what remains. (If the cable disconnects *before* step 4, nothing on the headset was replaced; during step 4, the headset finishes the swap on its own.)
5. **Check:** Phydre re-verifies the planned changes and checks that no leftover staging files remain, then prompts you to restart the headset immediately so running services reload the restored files instead of overwriting them.

### Deleting Backups

Deleting a backup from **Saved backups** is refused if an interrupted restore may still need it (`src/backup/mod.rs`). Otherwise, Phydre marks `backup.txt` incomplete (so an interrupted deletion never looks like a complete backup), recursively deletes the `files/` and `images/` folders (including anything manually placed inside those two folders), and removes `backup.txt` last. Unrelated files placed *beside* them in the backup folder are left untouched, and symlinks are never followed.

---

## Sharing the Headset and Local Records

### Exclusive Access and AI Agent Activity

Because the GUI, CLI, and AI agents can all invoke `phydre`, every live headset command acquires an exclusive lock file (`in-use`) in the Phydre records folder and writes the current owner to `turn` (`src/turn.rs`). A second caller waits up to 45 seconds before stopping with `"the headset is busy"`. Commands invoked with `--agent NAME` (or detected from standard agent environment variables) are also recorded in an `agents` log so the desktop window can display recent agent activity; once that log grows past 64 KB, it is trimmed to the latest 100 entries. The `agents` log is never included in diagnostic reports.

### Local Directories and Records

Phydre uses two default locations (`src/files.rs`), falling back to the legacy `ml1-unlock` folder name from before `0.5.2` only when that older folder exists and the corresponding `phydre` folder does not:

- **Config** (`~/.config/phydre/` on Linux, `%APPDATA%\phydre\` on Windows, override with `PHYDRE_CONFIG`): `host-key.pem` (MLDB pairing key), `app-signing.pem` (MagicScript signing key), optional extracted kernel roots, and on Windows the learned slot counts, `way-in` and `way-in-cable`.
- **Per-headset records** (`~/.local/share/phydre/<serial>/` on Linux, `%LOCALAPPDATA%\phydre\<serial>\` on Windows, override with `PHYDRE_RECORDS`):
  - `journal.txt` — timestamped log of every recovery read, plan approval, miss, and write
  - `001-read.bin`, `002-change.bin`, … — raw `UFEB` captures (including untouched original blocks)
  - `check-bytes-a.txt` / `check-bytes-b.txt` — original FEC parity bytes saved per slot for clean undo
  - `about.txt` / `release.txt` — cached model, firmware release, and trust state
  - `unfinished` — safety marker created before any write and removed only after verification

---

## Repository Layout

The main source files and crates in this repository:

| Path | Role |
| :--- | :--- |
| `src/engine.rs` | Top-level state machine for reading, planning, confirming, writing, and recovery safety guards |
| `src/way_in.rs` | Tegra X2 `rcmhax` exploit and adaptive endpoint-0 control-ring solver |
| `src/usb.rs` | Pre-Lumin USB transport (fastboot, RCM, `reboot:forced-recovery`, Windows greeting/driver handling) |
| `src/job.rs` | `ML1J` job binary format, XOR delta encoder, and CRC-32 framing (shared in host and chip tests) |
| `src/capture.rs` | `UFEB` frame parser, `MDA` TLV verity parser, active-slot detection, and layout validation |
| `src/table.rs`, `src/plan.rs` | Patch table loader, Reed-Solomon FEC parity math, write ordering, and host-side safety checks |
| `src/mldb/` | Native Rust MLDB client: byte-sum framing (`link.rs`), shell framing (`shell.rs`), `guardiand` interface picker (`usb.rs`), service allowlist and root channel (`mod.rs`) |
| `src/lumin.rs` | Operations on a running headset: pairing, app prep/install/launch verification, Desk Timer generator |
| `src/backup/` | Backup (`take.rs`, `take.sh`), partition imaging (`images.rs`), restore (`restore.rs`, `run.sh`), archive/progress helpers (`set.rs`, `way.rs`), system check (`whole.rs`, `whole.sh`), app export (`app.rs`), and VM tests (`vm.rs`) |
| `src/driver.rs` | Linux udev rule installer (`70-magic-leap-one.rules`) and Windows WinUSB driver helper |
| `src/about.rs`, `src/files.rs`, `src/turn.rs` | Headset metadata helpers, config/record paths, cross-process USB lock, and AI agent activity log |
| `src/window.rs`, `src/window/slate.rs`, `src/worker.rs`, `src/cli.rs`, `src/words.rs` | Desktop GUI (`eframe`/`egui`), theme/layout helpers, background worker, CLI dispatcher, and user-facing text |
| `chip/` | Bare-metal `#![no_std]` ARM payload (`ml1-chip.bin`): BootROM USB bridge, UFS/UniPro/SCSI driver, GPT and SHA-256 guards |
| `chip-sim/` | Simulated Tegra X2 + UFS storage harness for end-to-end tests of the real `chip/` firmware |
| `mpk/` | Standalone crate (`ml1-mpk`) for `.mpk` ZIP, manifest, X.509/PKCS#7 verification, and MagicScript signing |
| `data/` | Patch table (`patches-0.98.35.txt`), prebuilt chip payload (`ml1-chip.bin`), udev rule, and UI assets |
| `apps/desk-timer/` | Bundled MagicScript starter/test app (`com.local.desktimer`) |
