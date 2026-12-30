# Safety

## What can go wrong

- **Your headset can be damaged, and nobody repairs it any more.** None of the six changed so far was lost. One hung at its start after an early version of the patches wrote a wrong block; it was repaired the same way it had been changed. That block is now out of reach for this tool.
- The steps never touch the parts that start the headset (boot loader, kernel, partition table). As long as those are whole, fastboot and recovery mode stay reachable, and a wrong block in the system partition can be put back.
- The unlock does not erase your data. After an undo the headset itself deletes the script apps that Phydre signed, with everything saved in them.

## Rules

The tool enforces most of these. Do not work around them.

1. **Do not start the headset normally between the look and the change.** It starts by itself when a change is done completely, and only then. Every change is made for the state that was just read, normally over the same connection. If the headset left its waiting state in between, the program reads again. If nobody could see that, the program on the chip still compares the start-up notes, the system's signed table and every block that it is about to change with what was read, and changes nothing if one differs.
   **After a change without a certain end the program says "Do not turn on this headset yet".** It keeps that in mind for this headset, also after you close it, until the change is proven or a later look finds everything whole. Every look is judged this way, whatever it was for.
2. **Never send a job from another headset's records.** The checks would refuse it; do not rely on that.
3. **Do not unplug or switch off while the program works on the headset.** Wait for the tool.
4. **Do not change the block list, the limits or the checks.** They were measured, not guessed.
5. **Do not flash firmware files.** Magic Leap signed them for one serial number each. One from another headset can leave yours unable to start.
6. **Do not send unknown commands to the headset's USB service.** One of them burns a permanent fuse in the chip. The tool has no way to send it.
7. **Undo without `--as-shipped`, unless `phydre check-system` found nothing else.** That option forbids changed blocks again. If another tool left one, the headset restarts endlessly until a plain undo allows it again.
8. **Do not factory-reset after the unlock.** It has not been tried, and the root shell keeps a file among the headset's data.
9. **With root: never write to partitions or to `/dev/block`, and make a backup first** ("Backup and restore" on the first page). Everything that this program refuses, root does.
10. **After a restore, restart the headset at once.** Until then its programs work with what they had read before, and may write that over the restored files.

## Keep it off the internet

Lumin can still be told to erase itself by a management server, and would install a system update if one were offered. The servers are off today; nobody knows who will own their names later. An update would also undo the unlock, or stop halfway.

If you want Wi-Fi, use a network that has no way to the internet.

## What it opens

After the unlock the headset accepts apps from anyone whose computer it trusts, with any signature, and starts with a changed system partition. With root, whoever has a trusted computer and the cable can do anything to it. That is the purpose, but it also means that Magic Leap's protection against bad apps is gone.

**Temporary auto-pair mode** (`phydre pairing-help`) goes further: the headset then trusts **any** computer without asking. Turn it off again right after pairing.

## Your backups

They lie in `Magic Leap One backups` in your home folder and are not encrypted. Its folder `Apps` holds app files that you saved with "Save a copy"; those contain nothing private, but they belong to their makers. They hold your Wi-Fi passwords, room maps, what apps have saved, and the headset's keys. Do not pass them on, not even for help. Keep a second copy on another disk.

The **Saved backups** tab can delete them, and that is for good: they do not go to the recycle bin. Keep at least one complete backup of each headset. The calibration in it was measured once in the factory and cannot be made again.

Restore refuses a backup of another headset or another release. Do not work around that by hand: another headset's calibration spoils the picture and the tracking, and old keys can lock the new data.

## Your records

Everything the program reads and does is kept in `~/.local/share/phydre/<serial number>/` (Windows: `%LOCALAPPDATA%\phydre`). Up to version 0.5.1 the folder was called `ml1-unlock`; it stays in use if you have one. Keep that folder: it helps with undoing and with finding errors. `about.txt` there holds the model, the version and whether the headset trusts this computer. Before you show a file to others, remember that your serial number is in the names and texts. The file `agents` beside those folders lists the last commands of AI agents, root commands included. Only you can read it on Linux, and it is never part of a report.
