# Security and hardware safety

Magic Leap One headsets are out of support: a bug that writes a wrong block or corrupts system storage can leave a headset permanently unusable.

## Reporting a safety or security issue

- **Do not post backups, private keys, firmware dumps, or headset serial numbers** anywhere on GitHub.
- For bugs in recovery-mode writes, block verification, MPK signature checks, backup/restore safety, or privilege/agent boundaries, report them privately through GitHub's **Security → Advisories → Report a vulnerability** page:
  https://github.com/Krample/phydre-unlock/security/advisories/new
- Do not open a public issue for an unpatched hardware-safety hazard or security vulnerability.

## Safety rules for contributors

- Do not modify `data/patches-0.98.35.txt`, `data/ml1-chip.bin`, storage bounds, or verification checks without real-headset proof.
- Keep `docs/STATUS.md` strictly accurate about what was proven on real headsets versus tested only on a computer.
- Never commit serial numbers, backups, keys, captures, or firmware files.
