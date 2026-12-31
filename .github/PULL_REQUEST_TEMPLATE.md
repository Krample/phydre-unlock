## What changed?

Describe what was wrong or missing, and what this change does.

## What did you test?

- [ ] On the computer only (`cargo test --workspace` / `./build.sh`)
- [ ] On Linux
- [ ] On Windows
- [ ] Chip build check (`./build.sh chip`)
- [ ] Chip simulation (`./build.sh sim`)
- [ ] On a real headset, with its owner's permission
- [ ] Documentation only

State the OS, Phydre Unlock version, what passed, and anything that failed or
was skipped.

## Safety and privacy

- [ ] I explained any effect on storage writes, recovery mode, verification checks, backups, or restore.
- [ ] If this touches a protected file (`data/patches-0.98.35.txt`, `data/ml1-chip.bin`, `chip/`, `src/way_in.rs`, `src/engine.rs`, `src/plan.rs`, `src/job.rs`, `src/backup/`), I noted the evidence and why it is safe.
- [ ] I updated `docs/STATUS.md` if the real-headset or platform testing record changed.
- [ ] I updated `docs/THIRD-PARTY.txt` (`./build.sh licenses`) if dependencies changed.
- [ ] This pull request contains no serial numbers, private keys, backups, captures, or firmware files.

## What remains untested?

List any platforms, paths, or hardware steps that were not verified.
