#!/usr/bin/env bash
# Builds the tool from source on Linux. Never touches a headset. Safe to run again.
#   ./build.sh            the tool for this computer: target/release/phydre
#   ./build.sh chip       the headset's program from chip/, and compares it with data/ml1-chip.bin
#   ./build.sh portable   the same for older Linux systems too
#   ./build.sh windows    target/x86_64-pc-windows-gnullvm/phydre-unlock.exe, and phydre.exe without a window
#   ./build.sh release    all of this with tests, packed into dist/
#   ./build.sh sim-fast   the real engine and chip program against synthetic blocks (about 2 min)
#   ./build.sh sim        the headset's program against an imitation chip, with every fault of its storage.
#                         Every release needs it. Half an hour on eight processors
#   ./build.sh usb-sim    end-to-end Linux USB tests in QEMU against fake-chip (needs qemu-system-x86 + usb-redir)
#   ./build.sh licenses   writes docs/THIRD-PARTY.txt anew, after a change of the libraries
# Everything it fetches lands in ./vendor.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
here=$PWD
RUSTUP_URL=https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-unknown-linux-gnu/rustup-init
RUSTUP_SUM=4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10
MINGW_URL=https://github.com/mstorsjo/llvm-mingw/releases/download/20261215/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64.tar.xz
MINGW_SUM=7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be
ZIG_URL=https://files.pythonhosted.org/packages/59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-0.17.1-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
ZIG_SUM=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54
CMAKE_URL=https://files.pythonhosted.org/packages/f4/2e/cefc60143950ca1a8dda26d4c8484e6fc406db16e7ca098ebae549de35f9/cmake-3.31.10-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
CMAKE_SUM=2f766bb46367e5e0559fa33184653754bce044583a06014dcaebf8e6dff8a1f1
WINDOWS=x86_64-pc-windows-gnullvm

die() { echo "Stopped: $*" >&2; exit 1; }
fetch() { # URL SUM FILE
    curl -fsSL --proto '=https' -o "$3" "$1" || die "cannot fetch $1"
    echo "$2  $3" | sha256sum -c --quiet || { rm -f "$3"; die "$1 is not the expected file"; }
}
[ "$(uname -s) $(uname -m)" = "Linux x86_64" ] || die "this script needs Linux on a 64-bit Intel or AMD computer"
for t in curl cc sha256sum; do
    command -v $t >/dev/null || die "'$t' is missing. Debian/Ubuntu: sudo apt install curl build-essential libudev-dev   Fedora: sudo dnf install curl gcc systemd-devel   Arch: sudo pacman -S curl base-devel"
done

# A compiler of our own, so that everybody builds with the same one.
# By its real name: vendor may be a link to that of another copy, and the compiler notes the real one.
tools=$(readlink -f vendor)
export RUSTUP_HOME=$tools/rustup CARGO_HOME=$tools/cargo
export PATH=$CARGO_HOME/bin:$PATH
unset RUSTUP_TOOLCHAIN CARGO_TARGET_DIR CARGO_BUILD_TARGET
# No folder names of this computer in the result.
export RUSTFLAGS="--remap-path-prefix=$CARGO_HOME=/cargo --remap-path-prefix=$here=/src --remap-path-prefix=$tools=/src/vendor"
export CFLAGS="-ffile-prefix-map=$CARGO_HOME=/cargo"
mkdir -p vendor
if [ ! -x vendor/cargo/bin/rustup ]; then
    echo "Fetching the Rust compiler, only for this folder"
    fetch "$RUSTUP_URL" "$RUSTUP_SUM" vendor/rustup-init
    chmod +x vendor/rustup-init
    RUSTUP_INIT_SKIP_PATH_CHECK=yes vendor/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain none
    rm vendor/rustup-init
fi
rustup -q toolchain install

chip() {
    (cd chip && env -u RUSTFLAGS cargo build -q --release --locked)
    cmp chip/target/armv7r-none-eabi/release/ml1-chip data/ml1-chip.bin ||
        die "the chip's program differs from the tested one, data/ml1-chip.bin"
    echo "The chip's program is the same, byte for byte."
}
linux() {
    cargo build -q --release --locked
    echo "Ready: $here/target/release/phydre"
}
# Runs on every distribution since about 2020, not only on ones as new as this computer.
portable() {
    if [ ! -x vendor/zig/zigcc ]; then
        fetch "$ZIG_URL" "$ZIG_SUM" vendor/zig.whl
        rm -rf vendor/zig && mkdir -p vendor/zig/lib
        python3 -I -m zipfile -e vendor/zig.whl vendor/zig
        rm vendor/zig.whl
        chmod +x vendor/zig/ziglang/zig
        # Only libudev comes from this computer; everybody has it.
        ln -s "$(ldconfig -p | sed -n 's/.*libudev.so.1 (libc6,x86-64.* => //p' | head -1)" vendor/zig/lib/libudev.so
        cp /usr/include/libudev.h vendor/zig/lib/
        # It may want a newer C library than the result does (Ubuntu's does), so what libudev itself
        # still needs is not the linker's business.
        cat > vendor/zig/zigcc <<'Z'
#!/usr/bin/env bash
here=$(dirname "$(readlink -f "$0")")
args=()
while [ $# != 0 ]; do
    case $1 in
        --target=*|-lgcc|-I/usr/include|-L/usr/lib*) ;;
        # This computer's own headers and libraries belong to its own, newer C library.
        -I|-L|-isystem) case $2 in /usr/*) ;; *) args+=("$1" "$2") ;; esac; shift ;;
        -lgcc_s) args+=(-lunwind) ;;
        *) args+=("$1") ;;
    esac
    shift
done
exec "$here/ziglang/zig" cc -target x86_64-linux-gnu.2.31 -I"$here/lib" -L"$here/lib" -Wl,--allow-shlib-undefined "${args[@]}"
Z
        chmod +x vendor/zig/zigcc
    fi
    ZIG_GLOBAL_CACHE_DIR=$here/vendor/zig/cache ZIG_LOCAL_CACHE_DIR=$here/vendor/zig/cache \
    CC_x86_64_unknown_linux_gnu=$here/vendor/zig/zigcc CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=$here/vendor/zig/zigcc \
        cargo build -q --release --locked --target x86_64-unknown-linux-gnu --target-dir target/portable
    portable=target/portable/x86_64-unknown-linux-gnu/release/phydre
    newest=$(objdump -T $portable | grep -v " w " | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)
    [ "$(printf '%s\n' GLIBC_2.31 "$newest" | sort -V | tail -1)" = GLIBC_2.31 ] || die "the result needs $newest"
    echo "Ready: $here/$portable"
}
windows_program() { # NAME [OPTION OF CARGO...]
    PATH=$here/vendor/mingw/bin:$PATH \
    CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang AR_x86_64_pc_windows_gnullvm=llvm-ar \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang \
    RUSTFLAGS="$RUSTFLAGS -Ctarget-feature=+crt-static" \
        cargo rustc -q --release --locked --target $WINDOWS --bin phydre "${@:2}" -- -C "link-arg=target/$WINDOWS/icon.o" -C link-arg=-Wl,--no-insert-timestamp
    cp "target/$WINDOWS/release/phydre.exe" "target/$WINDOWS/$1"
    echo "Ready: $here/target/$WINDOWS/$1"
}
windows_tools() {
    if [ ! -x vendor/mingw/bin/x86_64-w64-mingw32-clang ]; then
        fetch "$MINGW_URL" "$MINGW_SUM" vendor/mingw.tar.xz
        rm -rf vendor/mingw && mkdir vendor/mingw
        tar xf vendor/mingw.tar.xz -C vendor/mingw --strip-components=1
        rm vendor/mingw.tar.xz
    fi
}
windows() {
    windows_tools
    rustup -q target add $WINDOWS
    # Explorer uses the executable's icon, independently of the running window.
    mkdir -p "target/$WINDOWS"
    vendor/mingw/bin/x86_64-w64-mingw32-windres data/slate/icon.rc -O coff -o "target/$WINDOWS/icon.o"
    # Without the time of the build in it, the same source gives the same file.
    windows_program phydre-unlock.exe
    # Its shells do not wait for a program with a window, so commands get one of their own.
    windows_program phydre.exe --no-default-features
}
cmake_tools() {
    if [ ! -x vendor/cmake/cmake/data/bin/cmake ]; then
        fetch "$CMAKE_URL" "$CMAKE_SUM" vendor/cmake.whl
        rm -rf vendor/cmake && mkdir -p vendor/cmake
        python3 -I -m zipfile -e vendor/cmake.whl vendor/cmake
        rm vendor/cmake.whl
        chmod +x vendor/cmake/cmake/data/bin/*
    fi
}
# Not in `cargo test --workspace`: it is a workspace of its own, because it builds an emulator.
sim() {
    chip
    cmake_tools
    (cd chip-sim && PATH=$here/vendor/cmake/cmake/data/bin:$PATH cargo test --release --locked)
}
# Fast synthetic Engine + chip-sim suite: runs on every PR in CI.
sim_fast() {
    chip
    cmake_tools
    (cd chip-sim && PATH=$here/vendor/cmake/cmake/data/bin:$PATH cargo test --release --locked --test unlock)
}
# End-to-end USB tests in a Linux QEMU guest with fake-chip + chip-sim.
usb_sim() {
    chip
    cmake_tools
    if [ -z "${PHYDRE:-}" ]; then
        cargo build -q --release --locked --no-default-features --target-dir target/cli
        PHYDRE=$here/target/cli/release/phydre
    fi
    (cd usb-sim && PATH=$here/vendor/cmake/cmake/data/bin:$PATH cargo test --release --locked)
    (cd usb-sim && PATH=$here/vendor/cmake/cmake/data/bin:$PATH cargo build -q --release --locked --bins)
    PHYDRE=$PHYDRE "$here/usb-sim/vm-session.sh"
}
# The licence texts of all libraries that end up in the programs.
licenses() {
    cargo fetch -q --locked
    for t in x86_64-unknown-linux-gnu $WINDOWS; do
        cargo tree -q --locked --offline -e normal --target $t --prefix none -f '{p}|{l}'
    done | python3 -I licenses.py "$CARGO_HOME"/registry/src/index.crates.io-*/ vendor/mingw/LICENSE.TXT
}
release() {
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
    # The simulator workspaces have lockfiles of their own and would fail only later.
    for lock in chip-sim/Cargo.lock usb-sim/Cargo.lock; do
        grep -A1 '^name = "phydre-unlock"' "$lock" | grep -qxF "version = \"$version\"" || die "$lock names another version than Cargo.toml"
    done
    chip
    windows_tools
    licenses | cmp - docs/THIRD-PARTY.txt || die "docs/THIRD-PARTY.txt is not up to date: ./build.sh licenses"
    cargo test -q --release --locked --workspace
    portable
    windows
    name=phydre-unlock-$version
    rm -rf dist && mkdir -p "dist/$name"
    d=dist/$name
    cp $portable README.md AGENTS.md LICENSE data/70-magic-leap-one.rules "$d"
    cp -r docs "$d"
    # The same content gives the same file.
    tar -C dist --sort=name --owner=0 --group=0 --numeric-owner --mode=u+rwX,go+rX,go-w --mtime=2026-01-01 -c "$name" | gzip -9n > "dist/$name-linux-x86_64.tar.gz"
    cp target/$WINDOWS/phydre-unlock.exe "dist/$name-windows-x86_64.exe"
    rm "$d/phydre" "$d/70-magic-leap-one.rules"
    cp target/$WINDOWS/phydre.exe "$d"
    python3 -I - "$d" "dist/phydre-$version-windows-x86_64-command-line.zip" <<'P'
import pathlib, sys, zipfile
folder = pathlib.Path(sys.argv[1])
with zipfile.ZipFile(sys.argv[2], "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for p in sorted(p for p in folder.rglob("*") if p.is_file()):
        i = zipfile.ZipInfo(str(p.relative_to(folder.parent)), (2026, 1, 1, 0, 0, 0))
        i.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(i, p.read_bytes())
P
    rm -r "$d"
    # libusb is in the programs (LGPL): its source goes with them.
    cp "$CARGO_HOME"/registry/cache/index.crates.io-*/libusb1-sys-"$(sed -n '/^name = "libusb1-sys"/{n;s/version = "\(.*\)"/\1/p}' Cargo.lock)".crate dist/
    if strings dist/*.exe target/$WINDOWS/phydre.exe $portable | grep -F "$HOME/" >/dev/null; then die "a folder name of this computer is in the result"; fi
    (cd dist && sha256sum -- * > SHA256SUMS && cat SHA256SUMS)
}

case ${1:-linux} in
    linux|chip|portable|windows|release|sim) ${1:-linux} ;;
    sim-fast) sim_fast ;;
    usb-sim) usb_sim ;;
    licenses) windows_tools; licenses > docs/THIRD-PARTY.new && mv docs/THIRD-PARTY.new docs/THIRD-PARTY.txt ;;
    *) die "unknown word: $1" ;;
esac
