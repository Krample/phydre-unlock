# Contributing to Phydre Unlock

**A headset that breaks stays broken.**

You can help without connecting a headset. A clear bug report, a test that runs
on the computer, a UI or accessibility fix, or a correction to the documentation
is valuable on its own. Nobody needs to risk a headset to contribute.

Read [docs/SAFETY.md](docs/SAFETY.md) before proposing any change that affects a
headset.

## Privacy and data rules

- Never post or commit a headset serial number, private key, backup, USB
  capture, or firmware file.
- Read every diagnostic report (`phydre report` or **Help and recovery → Save
  diagnostic report…**) before sharing any part of it. It removes known serial
  numbers and your home folder path, but still contains logs and driver details
  that you should check yourself.
- Do not paste `phydre doctor` output directly into an issue or pull request: it
  prints your headset's serial number.

## Local development

Builds run on **Linux `x86_64`** and need `curl`, a C compiler (`gcc` / `cc`),
and `libudev` development headers (`python3` is also needed for `release` and
`sim`, and `libclang` for `sim`). See [README.md](README.md#build-from-source)
for distribution package commands.

`./build.sh` downloads pinned compiler toolchains, checks their SHA-256 sums,
and keeps everything inside `./vendor`:

```bash
./build.sh             # build target/release/phydre for this machine
./build.sh chip        # rebuild chip/ and check it matches data/ml1-chip.bin byte for byte
./build.sh windows     # cross-build Windows GUI and CLI executables
./build.sh release     # chip check, licence check, host tests, portable Linux + Windows builds
./build.sh sim         # run chip-sim fault-injection tests (~30 min on 8 cores)
./build.sh licenses    # regenerate docs/THIRD-PARTY.txt after changing dependencies
```

To run host workspace tests directly without a full release build, use the
pinned toolchain in `./vendor`:

```bash
tools=$(readlink -f vendor)
RUSTUP_HOME=$tools/rustup CARGO_HOME=$tools/cargo PATH=$tools/cargo/bin:$PATH \
  cargo test --release --locked --workspace
```

### What each test suite covers (and does not cover)

- **`cargo test --workspace`** tests the host program and `mpk` library only.
  It never touches a headset. The root workspace excludes `chip/` and
  `chip-sim/`, and optional VM or private-fixture tests skip themselves when
  those local fixtures are not present.
- **`./build.sh chip`** verifies that `chip/` compiles to the exact bytes in
  `data/ml1-chip.bin`.
- **`./build.sh sim`** tests the chip program against a simulated chip and
  injects storage faults. Run it after any change in `chip/`, `chip-sim/`,
  `src/job.rs`, `src/plan.rs`, or `src/engine.rs`.
- **Real headsets** are never tested by CI. Never run an untested change on
  somebody else's headset without their explicit permission.

## Hardware-safety rules for pull requests

- Do not modify `data/patches-0.98.35.txt`, `data/ml1-chip.bin`, storage
  bounds, or verification checks without proof from a real headset.
- Keep [docs/STATUS.md](docs/STATUS.md) strictly accurate. State clearly what
  ran only on a computer, what ran in simulation or a VM, and what ran on a
  real headset (and with which version).
- Keep dependencies and licences in sync: any change to `Cargo.toml` or
  `Cargo.lock` must keep `chip-sim/Cargo.lock` consistent when versions change
  and keep `docs/THIRD-PARTY.txt` up to date (`./build.sh licenses`).
- Keep pull requests focused on one logical change, with a regression test when
  practical. Do not mix unrelated reformatting into a functional change.

## Licensing and provenance

Phydre Unlock is licensed under the [Apache License 2.0](LICENSE). Contributions
submitted through pull requests are received under Section 5 of that licence.
Only submit code and assets you wrote yourself or have clear permission to
contribute under Apache-2.0.
