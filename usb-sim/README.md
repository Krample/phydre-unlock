# usb-sim: the whole way through Linux's USB stack, without a headset

`fake-chip` plays a Magic Leap One on a virtual USB cable: fastboot, the chip's recovery mode, and Lumin's bridge. QEMU's `usb-redir` plugs it into a virtual machine, where the released `phydre` finds it with the real libusb and the real Linux kernel USB stack. The program that `phydre` sends to the chip then really runs, on [`chip-sim`](../chip-sim), with a disk in memory.

A pass here is necessary, not sufficient. Timing, analogue behaviour and everything that nobody has recorded are missing. It is no proof for a real headset.

## Run it

```
cargo build --release --locked --no-default-features     # in the main folder: the released program
cd usb-sim
cargo test --release --locked                            # the parts, without a virtual machine
cargo build --release --locked --bins
./vm-session.sh                                          # the short round
MODE=extended ./vm-session.sh
```

Building needs `cmake` (`./build.sh sim` puts one into `vendor/cmake/cmake/data/bin`) and libclang. The virtual machine needs QEMU with `usb-redir` and the files of a Linux kernel:

- **Ubuntu 24.04:** `sudo apt install qemu-system-x86 cpio zstd`, and `sudo chmod +r /boot/vmlinuz-*`, because only root may read the kernel there. With `sudo chmod 666 /dev/kvm` a GitHub runner is faster.
- **Arch:** `sudo pacman -S qemu-system-x86 qemu-hw-usb-redirect cpio`

The guest's kernel is the running one, with its USB modules. It has no disk and no network. Without a usable `/dev/kvm` QEMU computes everything itself (`tcg`), which takes longer; the first line says which of the two it is. On eight processors the short round took about one minute with either, up to two on a busy computer, and the extended one under three with `kvm`.

| Setting of `vm-session.sh` | |
|---|---|
| `MODE=smoke` | The default, see below |
| `MODE=extended` | Without buttons, misses, a wrong count, system B, an unknown release, trouble with the cable and with apps |
| `MODE=own` | The released program with images of your own headset, see below |
| `ONLY="unlock lumin"` | Only these sessions |
| `JOBS=1` | So many at the same time. Usually half the processors, at most 4 |
| `ACCEL=tcg` | Also `kvm` |
| `PHYDRE=`, `DIR=` | Another program, another folder than `target/vm-session` |
| `GUEST_KERNEL=`, `GUEST_MODULES=` | A `vmlinuz-VERSION`, and its folder `…/lib/modules/VERSION` |
| `QEMU=`, `QEMU_MODULE_DIR=` | Another QEMU, and the folder with a fitting `hw-usb-redirect.so` |

A session passes only if every command in the guest ends with the expected code and words, the guest comes to its end, QEMU and `fake-chip` end well, nothing came that a real headset does not take, and the right blocks are changed. Its logs are in `target/vm-session/NAME/`.

The short round:

1. `refused`: the released program gets in, reads, does not know the made-up blocks, and writes nothing.
2. `unlock`: `phydre-sim-harness` changes 23 blocks and takes all of them back.
3. `lumin`: the released program pairs, installs, starts, stops and removes an app, and asks the root shell for `id`.

## The made-up system

No firmware is needed, and none may be put here. `src/synth.rs` fills the blocks with noise and puts the 16-byte pieces of the real table `data/patches-0.98.35.txt` into them. Places, pieces and check bytes are the real ones; only the SHA-256 sums differ. So the released program refuses these blocks, as it must. `phydre-sim-harness` is the same engine, the same USB code and the same program for the chip, with the sums of the made-up blocks. It works only with the serial number `G0000M000000`, which is nobody's.

With images of your own headset, a system partition as shipped and its MDA partition, the released program does the same: `MODE=own SYSTEM=FILE MDA=FILE ./vm-session.sh`. They are only read. Keep them out of this repository.

## fake-chip by itself

`fake-chip SOCKET [SECONDS [PLUG]]` waits at a socket for `-chardev socket,id=c,path=SOCKET -device usb-redir,chardev=c`. It appears on the port after PLUG seconds, and ends when QEMU does: with code 0 if all was well, and not if something wrong was asked or done, or after SECONDS. Its settings come from the environment:

| Setting | |
|---|---|
| `SYNTHETIC=1` | The made-up system. With `SLOT=a` or `b`: the one that started last. `NO_BUILD_PROP=1`: without a release name |
| `SYSTEM=`, `MDA=` | Or these images. Without either the program that comes in does not run |
| `RELEASE=` | Another release, also in Lumin |
| `FASTBOOT=1` | In fastboot at first, and after each miss |
| `BACK=N` | In fastboot again N seconds after a normal start, as if somebody held the buttons |
| `MISSES=N` | So many tries miss although their count is right, as on a real chip |
| `EXTRA=N` | So many places of the control ring are used up beforehand |
| `LUMIN=N` | Lumin runs from the start, and N seconds after every normal start |
| `AGREE=N` | The person in the headset agrees after N seconds (4), 0: never |
| `PARTS=2` | Another computer has signed on already |
| `AWAY=N` | So long it is off the bus after the first sign-on (3) |
| `BATTERY=N` | Its charge (76) |
| `NAP=N` | It sleeps for 25 seconds in the middle of the N-th service |
| `NONSENSE=1` | A read that waits gets nonsense instead of an error when the headset leaves the bus |
| `CLING=1` | It says yes to recovery mode and stays |
| `PIPE_ONCE=N` | The N-th service is answered with a USB stall, once |
| `CRASH_APP=NAME` | This app ends right after its start |
| `UNANSWERED_INSTALL=1` | After each installation the log says that nobody answered the question about the developer |
| `WINUSB=1` | Names WinUSB as its driver to Windows (Microsoft OS 1.0 descriptors) |

## Licence

The source is under Apache-2.0 like the rest. But the finished programs contain Unicorn (GPL-2.0) through `chip-sim`. They are for tests on your own computer and never part of a release.
