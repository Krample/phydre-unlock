# Security and hardware safety

Magic Leap One headsets are out of support: a bug that writes a wrong block or corrupts system storage can leave a headset permanently unusable.

## Reporting a safety or security issue

- **Do not post backups, private keys, firmware dumps, or headset serial numbers** in public issues or pull requests.
- For bugs in recovery-mode writes, block verification, MPK signature checks, or privilege/agent boundaries, please use GitHub's **Security → Report a vulnerability** flow if enabled on this repository, or open an issue describing the bug without posting private headset data.

## Safety rules for contributors

- Do not modify `data/patches-0.98.35.txt`, `data/ml1-chip.bin`, storage bounds, or verification checks without real-headset proof.
- Keep `docs/STATUS.md` strictly accurate about what was proven on real headsets versus tested only on a computer.
- Never commit serial numbers, backups, keys, captures, or firmware files.
