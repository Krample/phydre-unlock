#!/usr/bin/env bash
# The released program and the real engine against `fake-chip`, over Linux's USB stack inside a virtual machine.
# Never touches a headset, needs no administrator, and changes nothing outside its folder. See README.md.
#   ./vm-session.sh                 the short round
#   MODE=extended ./vm-session.sh   the rarer ways and the things that go wrong
#   MODE=own SYSTEM=FILE MDA=FILE ./vm-session.sh   the released program with images of one's own headset
#
# PHYDRE=      the program, without a window (../target/release/phydre)
# DIR=         where everything goes (target/vm-session); must be empty or already owned by this script
# ONLY=        only these sessions, by name           JOBS=  so many at the same time
# ACCEL=       kvm or tcg; without it kvm where this user may use it
# GUEST_KERNEL= GUEST_MODULES=   another kernel than the running one, and its folder below lib/modules
# QEMU= QEMU_MODULE_DIR=         another QEMU, and the folder that has hw-usb-redirect.so
set -euo pipefail
here=$(dirname "$(readlink -f "$0")")
MODE=${MODE:-smoke}
PHYDRE=$(realpath -m "${PHYDRE:-$here/../target/release/phydre}")
QEMU=${QEMU:-qemu-system-x86_64}
dir=$(realpath -m "${DIR:-$here/target/vm-session}")
root=$dir/root

die() { echo "Stopped: $*" >&2; exit 1; }

# ---- Check prerequisites before creating or modifying anything in DIR.
chip_program=$here/target/release/fake-chip harness=$here/target/release/phydre-sim-harness
for f in "$chip_program" "$harness"; do [ -x "$f" ] || die "$f is missing: cargo build --release --locked in $here"; done
[ -x "$PHYDRE" ] || die "$PHYDRE is missing: cargo build --release --locked --no-default-features, or give PHYDRE="
command -v "$QEMU" >/dev/null || die "QEMU is missing. Debian/Ubuntu: qemu-system-x86   Arch: qemu-system-x86 qemu-hw-usb-redirect"

# A module folder from elsewhere usually has its libraries one folder above.
[ -z "${QEMU_MODULE_DIR:-}" ] || export QEMU_MODULE_DIR
libraries=${QEMU_MODULE_DIR:+$QEMU_MODULE_DIR/..:}${LD_LIBRARY_PATH:-}
LD_LIBRARY_PATH=$libraries "$QEMU" -device help 2>/dev/null | grep '"usb-redir"' >/dev/null ||
    die "this QEMU has no usb-redir. Debian/Ubuntu: qemu-system-common has it   Arch: qemu-hw-usb-redirect   Or give QEMU_MODULE_DIR="

if [ -z "${ACCEL:-}" ]; then
    if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then ACCEL=kvm; else ACCEL=tcg; fi
fi
case $ACCEL in
kvm) cpu=host limit=150 life=420 ;;
# With the fast string instructions QEMU copies the 4 GiB of the way in byte by byte, four times as long.
tcg) cpu=max,-erms,-fsrm,-fsrs,-fzrm limit=600 life=1500 ;;
*) die "ACCEL is kvm or tcg" ;;
esac

kernel=${GUEST_KERNEL:-}
for k in "/boot/vmlinuz-$(uname -r)" "/usr/lib/modules/$(uname -r)/vmlinuz"; do
    [ -n "$kernel" ] || [ ! -e "$k" ] || kernel=$k
done
[ -n "$kernel" ] || die "no kernel for the guest: give GUEST_KERNEL="
[ -r "$kernel" ] || die "this user cannot read $kernel. Ubuntu: sudo chmod +r $kernel   Or give GUEST_KERNEL="
case $kernel in
*/vmlinuz-*) version=${kernel##*/vmlinuz-} ;;
*) version=$(basename "$(dirname "$(realpath "$kernel")")") ;;
esac
modules=${GUEST_MODULES:-/lib/modules/$version}
[ -f "$modules/modules.builtin" ] || die "$modules has no modules for $kernel: give GUEST_MODULES="

# Refuse to clean an existing non-empty directory that does not belong to usb-sim.
if [ -d "$dir" ] && [ ! -f "$dir/.phydre-usb-sim" ]; then
    case $dir in
    "$here/target/"*) ;;
    *) [ -z "$(ls -A "$dir")" ] || die "$dir is not empty and has no .phydre-usb-sim marker; pass an empty or dedicated DIR=" ;;
    esac
fi
mkdir -p "$dir"
: > "$dir/.phydre-usb-sim"

# ---- What there is to try. The text of a session runs in the guest, with the functions of `init` below.
names=()
declare -A with
session() { names+=("$1"); with[$1]=$2; cat > "$dir/sessions/$1"; }
# Looks into the log of `fake-chip` afterwards.
chip() { grep -qE -- "$1" chip.log || { echo "chip.log does not have: $1"; return 1; }; }
never() { ! grep -E -- "$1" chip.log || { echo "chip.log must not have: $1"; return 1; }; }
both='SYNTHETIC=1 FASTBOOT=1 BACK=2'

rm -rf "$dir/sessions"; mkdir -p "$dir/sessions"
case $MODE in
smoke)
    # The released program gets in, reads, does not know the made-up blocks, and writes nothing.
    session refused 'SYNTHETIC=1 FASTBOOT=1' <<'G'
want 1 'checksums differ from 0\.98\.35 in 15 of 15 blocks' phydre unlock --root --yes
also 'nothing will be written'
G
    after_refused() { chip 'RIGHT COUNT' && chip 'PROGRAM: [1-9][0-9]* commands to the disk, 0 writes' && never ' [1-9][0-9]* writes' && chip '^END: 0 blocks differ'; }

    # The same engine with the table that fits them.
    session unlock "$both" <<'G'
want 0 '^RESULT changed' phydre-sim-harness unlock --root
want 0 '^RESULT changed' phydre-sim-harness undo --as-shipped
G
    after_unlock() { chip '^PROGRAM: 23 blocks differ .*system a 22, system b 0, notes 1' && chip '^END: 0 blocks differ'; }

    session lumin 'LUMIN=1 AGREE=1' <<'G'
device 2c55 a100
want 0 'headset +Lumin' phydre doctor
want 0 '^Paired' phydre pair
want 0 'com\.magicleap\.gallery' phydre apps
want 0 '76%' phydre battery
want 0 'is installed \(com\.local\.desktimer\)' phydre first-app
want 0 'com\.local\.desktimer' phydre apps
want 0 'Success' phydre start com.local.desktimer
want 0 'Success' phydre stop com.local.desktimer
want 0 'Success' phydre uninstall com.local.desktimer
want 1 'no such package' phydre start com.local.desktimer
want 0 'uid=0' phydre root id
G
    after_lumin() { chip 'service psv2:' && chip 'shows the question' && never 'PROGRAM'; }
    ;;
extended)
    # No buttons at all: it runs, trusts this computer, and is sent into recovery mode.
    session from-lumin 'SYNTHETIC=1 LUMIN=1 AGREE=1' <<'G'
device 2c55 a100
want 0 '^Paired' phydre pair
want 0 '^RESULT changed' phydre-sim-harness unlock --root
want 0 '^RESULT changed' phydre-sim-harness undo
G
    # A plain undo leaves one thing: changed blocks stay allowed.
    after_from-lumin() { chip 'asked for recovery mode' && never 'fastboot: ' && chip '^PROGRAM: 23 blocks differ' && chip '^END: 1 blocks differ .*notes 1\)'; }

    session misses "$both MISSES=1" <<'G'
want 0 '^RESULT changed' phydre-sim-harness unlock
also '^Missed\(1, "mark [0-9]+ of 10: '
G
    after_misses() { chip 'an ordinary MISS' && chip '^END: 13 blocks differ'; }

    session extra "$both EXTRA=4" <<'G'
want 0 '^RESULT changed' phydre-sim-harness unlock --root
also '^Missed\('
G
    after_extra() { chip 'MISSED' && chip '^END: 23 blocks differ'; }

    session slot-b "$both SLOT=b" <<'G'
want 0 '^RESULT changed' phydre-sim-harness unlock --root
want 0 '^RESULT changed' phydre-sim-harness undo --as-shipped
G
    after_slot-b() { chip '^PROGRAM: 23 blocks differ .*system a 0, system b 22, notes 1' && chip '^END: 0 blocks differ'; }

    # Every block fits, only the name does not. That alone must be enough.
    session no-build-prop "$both NO_BUILD_PROP=1" <<'G'
want 1 'the release name is not where 0\.98\.35 has it; this release is not supported' phydre-sim-harness unlock --root
G
    after_no-build-prop() { chip 'PROGRAM: .* 0 writes' && never ' [1-9][0-9]* writes' && chip '^END: 0 blocks differ'; }

    session other-release "$both RELEASE=ml/phaedra_full/phaedra:0.98.20/X/1:user/release-keys" <<'G'
want 1 'Only 0\.98\.35 is supported' phydre-sim-harness unlock --root
G
    after_other-release() { after_no-build-prop; }

    session nonsense 'LUMIN=1 AGREE=1 NONSENSE=1' <<'G'
device 2c55 a100
want 0 '^Paired' phydre pair
want 0 'restarts' phydre restart
gone 2c55 a100
device 2c55 a100
want 0 'com\.magicleap\.gallery' phydre apps
G
    after_nonsense() { [ "$(grep -c 'nonsense for a read' chip.log)" -ge 2 ] || { echo "too little nonsense"; return 1; }; }

    # It says yes to recovery mode and stays.
    session cling 'SYNTHETIC=1 LUMIN=1 AGREE=1 CLING=1' <<'G'
device 2c55 a100
want 0 '^Paired' phydre pair
want 1 'it still runs after a minute' phydre-sim-harness unlock --root
G
    after_cling() { chip 'asked for recovery mode' && never '^PROGRAM' && ! grep -q 'dark display' guest.log; }

    session bad-apps 'LUMIN=1 AGREE=1 UNANSWERED_INSTALL=1 CRASH_APP=com.local.desktimer' <<'G'
device 2c55 a100
want 0 '^Paired' phydre pair
want 0 'is installed' phydre first-app
want 0 'No user input received for install certificate dialog' phydre log
want 1 'a few seconds later it was not running' phydre start com.local.desktimer
G
    after_bad-apps() { chip 'ends at once'; }

    # The first service of all is that of the first `apps`.
    session pipe 'LUMIN=1 AGREE=1 PIPE_ONCE=1' <<'G'
device 2c55 a100
want 0 '^Paired' phydre pair
want 1 '^Stopped: USB: ' phydre apps
want 0 'com\.magicleap\.gallery' phydre apps
G
    after_pipe() { chip 'a stall instead of an answer'; }
    ;;
own)
    [ -f "${SYSTEM:-}" ] && [ -f "${MDA:-}" ] || die "MODE=own needs SYSTEM= and MDA=, images of a system partition as shipped and of MDA"
    case $(realpath "$SYSTEM")$(realpath "$MDA") in *[[:space:]]*) die "no spaces in the names of the images, please" ;; esac
    session own "SYSTEM=$(realpath "$SYSTEM") MDA=$(realpath "$MDA") FASTBOOT=1 BACK=2" <<'G'
want 0 'phydre finish --root' phydre unlock --root --yes
want 0 '.' phydre undo --as-shipped
G
    after_own() { chip '^PROGRAM: 23 blocks differ' && chip '^END: 0 blocks differ'; }
    ;;
*) die "MODE is smoke, extended or own" ;;
esac

if [ -n "${ONLY:-}" ]; then
    for n in $ONLY; do [ -n "${with[$n]:-}" ] || die "no session $n in MODE=$MODE: ${names[*]}"; done
    read -ra names <<< "$ONLY"
fi

# ---- The guest: a few programs of this computer, their libraries, and the USB part of its kernel.
rm -rf "$root"
mkdir -p "$root"/{proc,sys,dev,tmp,r,bin,modules,etc/udev/rules.d,run/udev/data,usr/lib/udev/rules.d}
ln -s usr/lib "$root/lib"; ln -s usr/lib "$root/lib64"
cp "$PHYDRE" "$root/bin/phydre"; cp "$harness" "$root/bin/"; cp -r "$dir/sessions" "$root/"
for t in bash cat grep insmod mount sleep timeout udevadm yes; do
    cp -L "$(type -P $t || PATH=/usr/sbin:/sbin type -P $t || die "$t is missing")" "$root/bin/$t"
done
# Without a real udevd libusb never hears of a device that comes later, and every try looks like a miss.
ln -s udevadm "$root/bin/systemd-udevd"
for f in "$root"/bin/*; do
    ldd "$f" | grep -o '/[^ ]*' | while read -r l; do cp -Lu "$l" "$root/usr/lib/"; done
done
printf 'root:x:0:0::/r:/bin/bash\n' > "$root/etc/passwd"; printf 'root:x:0:\n' > "$root/etc/group"

declare -A have
count=10
module() { # NAME: also what it needs, in the order for insmod. Nothing for what the kernel has inside.
    local n=${1//_/-} file d
    [ -z "${have[$n]:-}" ] || return 0
    have[$n]=yes
    ! sed 's/_/-/g' "$modules/modules.builtin" | grep "/$n\.ko\$" >/dev/null || return 0
    file=$(find "$modules/" \( -name "$n.ko*" -o -name "${n//-/_}.ko*" \) -type f | head -1)
    [ -n "$file" ] || die "$modules has no $n"
    for d in $(PATH=$PATH:/usr/sbin:/sbin modinfo -F depends "$file" | tr , ' '); do module "$d"; done
    count=$((count + 1))
    case $file in
    *.zst) zstd -dcq "$file" ;;
    *.xz) xz -dc "$file" ;;
    *.gz) gzip -dc "$file" ;;
    *) cat "$file" ;;
    esac > "$root/modules/$count-$n.ko"
}
for m in usbcore xhci-hcd xhci-pci; do module $m; done

cat > "$root/init" <<'G'
#!/bin/bash
export PATH=/bin HOME=/r TERM=dumb LD_LIBRARY_PATH=/usr/lib PHYDRE_SIM_GUEST=1
end() { echo "===== $*"; sleep 1; echo b > /proc/sysrq-trigger; sleep 9; }
bad() { end "FAIL: $*"; }
want() { # CODE WORDS COMMAND...: it ends with this code and says these words
    local code=$1 words=$2 begin=$SECONDS got; shift 2
    echo "===== $*"
    yes yes | timeout "$limit" "$@" > /tmp/out 2>&1; got=${PIPESTATUS[1]}
    cat /tmp/out
    echo "===== code $got after $((SECONDS - begin)) s"
    [ "$got" = "$code" ] || bad "expected code $code"
    also "$words"
}
also() { grep -qE -- "$1" /tmp/out || bad "it did not say: $1"; }
there() { grep -lx "$1" /sys/bus/usb/devices/*/idVendor 2>/dev/null | while read -r f; do grep -x "$2" "${f%idVendor}idProduct"; done | grep -q .; }
# Until a device is on the bus and udevd has told everybody, or until it is away.
device() { for ((i = 0; i < 1200; i++)); do there "$@" && { udevadm settle -t 60; return; }; sleep 0.1; done; bad "no device $*"; }
gone() { for ((i = 0; i < 1200; i++)); do there "$@" || return 0; sleep 0.1; done; bad "$* is still there"; }
mount -t proc p /proc; mount -t sysfs s /sys; mount -t devtmpfs d /dev
systemd-udevd --daemon || bad "no udevd"
for m in /modules/*.ko; do [ ! -e "$m" ] || insmod "$m" || bad "$m"; done
udevadm trigger; udevadm settle -t 60
there 1d6b 0002 || device 1d6b 0002
. "/sessions/$session"
end PASS
G
chmod +x "$root/init"
(cd "$root" && if command -v cpio >/dev/null; then find . | cpio -o -H newc -R 0:0 --quiet; else find . | bsdtar -cf - --format newc --uid 0 --gid 0 -n -T -; fi) > "$dir/initrd"

# ---- One session: `fake-chip`, QEMU, and then the looks at what both left.
# In a process of its own. What it says comes out in one piece at the end.
run() {
    n=$1 begin=$SECONDS code=0 chip='' vm=''
    exec 3>&1 > "$dir/$n.out" 2>&1
    # `timeout` stands outside the reach of Ctrl-C, so nothing may stay behind when this ends early.
    # shellcheck disable=SC2086
    trap 'kill $chip $vm 2>/dev/null || true; cat "$dir/$n.out" >&3' EXIT
    trap 'echo "broken off  $n"; exit 1' INT TERM
    rm -rf "${dir:?}/$n"; mkdir -p "$dir/$n/home"; cd "$dir/$n"
    bad() { echo "FAIL  $n: $*"; echo "--- the end of $dir/$n/chip.log"; tail -n 25 chip.log; echo "--- the end of $dir/$n/guest.log"; tr -d '\r' < guest.log | tail -n 60; exit 1; }
    touch guest.log
    # Nothing of this computer's settings, and no key in this user's home. The name is short: a socket's may not be long.
    # shellcheck disable=SC2086
    env -i HOME="$PWD/home" ${with[$n]} timeout -k 5 $((life + 30)) "$chip_program" usb.sock $((life + 20)) 3 > chip.log 2>&1 &
    chip=$!
    until [ -S usb.sock ]; do kill -0 $chip 2>/dev/null || bad "fake-chip did not start"; sleep 0.1; done
    LD_LIBRARY_PATH=$libraries timeout -k 5 $life "$QEMU" -accel "$ACCEL" -cpu $cpu -m 1G -nodefaults -display none -no-reboot -nic none \
        -kernel "$kernel" -initrd "$dir/initrd" -append "console=ttyS0 loglevel=3 panic=-1 rdinit=/init session=$n limit=$limit" -serial file:guest.log \
        -device qemu-xhci,id=x -chardev socket,id=c,path=usb.sock -device usb-redir,chardev=c,bus=x.0 > qemu.log 2>&1 &
    vm=$!
    wait $vm || code=$?
    [ $code = 0 ] || { cat qemu.log; bad "QEMU ended with $code (124: it took longer than $life s)"; }
    wait $chip || code=$?
    tr -d '\r' < guest.log | grep -x '===== PASS' >/dev/null || bad "the guest did not come to its end"
    [ $code = 0 ] || bad "fake-chip ended with $code"
    ! grep -E 'FAULT|PROGRAM: ERROR' chip.log || bad "something that a real headset does not take"
    "after_$n" || bad "the headset is not as it should be"
    echo "ok    $n: $((SECONDS - begin)) s"
}

[ -n "${JOBS:-}" ] || { JOBS=$(($(nproc) / 2)); [ $JOBS -ge 1 ] || JOBS=1; [ $JOBS -le 4 ] || JOBS=4; }
echo "MODE=$MODE with $ACCEL, kernel $version, $JOBS at a time: ${names[*]}"
SECONDS=0 failed=0 running=0
# shellcheck disable=SC2046
trap 'kill $(jobs -p) 2>/dev/null || true; wait || true' EXIT
trap 'exit 130' INT TERM
for n in "${names[@]}"; do
    [ $running -lt "$JOBS" ] || { wait -n || failed=$((failed + 1)); running=$((running - 1)); }
    run "$n" &
    running=$((running + 1))
done
while [ $running -gt 0 ]; do wait -n || failed=$((failed + 1)); running=$((running - 1)); done
[ $failed = 0 ] || die "$failed of ${#names[@]} sessions failed ($ACCEL, $SECONDS s)"
echo "All ${#names[@]} sessions passed: MODE=$MODE, $ACCEL, $SECONDS s"
