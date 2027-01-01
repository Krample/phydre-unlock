"""Prints the licence texts of the libraries in the programs. Used by build.sh.

stdin: "name vVERSION|licence" lines of `cargo tree`. Arguments: the folder with the sources of the
libraries, and the licence of the compiler for Windows, whose small runtime is part of the .exe.
"""
import pathlib, re, sys

sources, compiler = map(pathlib.Path, sys.argv[1:])
OWN = {"phydre-unlock", "ml1-mpk"}
# May be taken under the Apache License 2.0, whose text is in LICENSE.
apache = re.compile(r"^Apache-2\.0$|(^|OR |/)Apache-2\.0( OR|/|$)")
# Comes without a licence text. The text is in another library of the same author, under the same licence.
ELSEWHERE = {("clipboard-win", "BSL-1.0"): "error-code"}

crates = set()
for line in sys.stdin:
    name, _, licence = line.strip().removesuffix(" (*)").partition("|")
    name, version = name.split()[:2]
    if name not in OWN:
        crates.add((name, version[1:], licence.removesuffix(" (*)")))

easy, texts = [], {}
for name, version, licence in sorted(crates):
    folder = sources / f"{name}-{version}"
    title = f"{name} {version} ({licence})"
    files = [p for p in sorted(folder.iterdir()) if p.is_file() and re.search(r"licen|copying|notice", p.name, re.I)]
    if apache.search(licence) and " AND " not in licence:
        easy.append(title)
        # The Apache License asks to pass such a file on.
        files = [p for p in files if "notice" in p.name.lower()]
    else:
        # Fonts come with their own.
        files += [p for p in sorted(folder.glob("fonts/*.txt"))]
        if not files and (other := ELSEWHERE.get((name, licence))):
            files = [sources / f"{n}-{v}" / "LICENSE" for n, v, l in sorted(crates) if (n, l) == (other, licence)]
        if not files:
            sys.exit(f"no licence text in {folder}")
    # Code by yet others inside a library, such as libusb.
    files += [p for p in sorted(folder.glob("*/**/*")) if p.is_file() and re.search(r"^(licen[sc]e|copying|notice)", p.name, re.I)]
    for p in files:
        text = p.read_text("utf-8", "replace").replace("\r", "").strip()
        if text.startswith("Apache License") or "Apache License" in text[:300] and p.name.upper().find("APACHE") >= 0:
            continue
        inside = "" if p.parent in (folder, folder / "fonts") or not p.is_relative_to(folder) else f", for {p.parent.relative_to(folder)}/ in it"
        texts.setdefault(" ".join(text.split()), (text, []))[1].append(title + inside)

print("Phydre Unlock contains libraries by other people. Made by ./build.sh licenses.\n")
print("Used under the Apache License 2.0, whose text is in the file LICENSE, also where a library")
print("offers a choice. They belong to their authors, named at https://crates.io/crates/NAME:\n")
print("\n".join(f"  {e}" for e in easy))
print("  the standard library of Rust (MIT OR Apache-2.0), https://github.com/rust-lang/rust")
print("\nlibusb (https://libusb.info, in libusb1-sys) is under the GNU Lesser General Public License 2.1 or")
print("later. It is built into the programs without changes. You may replace it by your own version: the whole")
print("source of Phydre Unlock and the script that builds it, build.sh, are public for that.")
for text, names in sorted(texts.values(), key=lambda t: t[1]):
    print("\n" + "=" * 78 + "\n" + "\n".join(names) + "\n" + "-" * 78 + "\n" + text)
print("\n" + "=" * 78 + "\nRuntime of the compilers: llvm-mingw (Windows), LLVM's libunwind and compiler-rt (Linux)\n" + "-" * 78)
print(compiler.read_text("utf-8", "replace").replace("\r", "").strip())
