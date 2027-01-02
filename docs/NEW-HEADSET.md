# A new headset, step by step

For a Magic Leap One with Lumin OS 0.98.35 that is new, was reset, or stops at the Wi-Fi or Magic Leap ID screen. You need no technical knowledge. Plan for a quarter of an hour, backup included.

> **This program has set up one real headset so far**, from Linux. The changes themselves ran on six, the others with other tools. In the worst case a headset never starts again. [What is proven](#what-is-proven)

## Before

- The headset, charged at least half.
- A computer with Linux, which is better tested, or Windows 10 or 11. From Windows, one user set up two headsets, with auto-pair mode on one of them, on Windows 10; on Windows 11 neither was tried with a real one. Windows 11 crashed once at a restart after an unlock with an earlier version; the cause is only partly known. Save your open work before you begin.
- A USB-C cable that also carries data. Many only charge. No USB hub.
- **Do not give the headset your Wi-Fi**, now or later.
- **Count on the two buttons more than once.** The unlock takes them once for each try. After it the headset has to trust your computer. Many new headsets never show that question; then **auto-pair mode** helps, and it takes the buttons twice more: once to turn it on, once to turn it off. The reason: a hidden setting for developers is off on such a headset, and nothing can switch it on before a computer is trusted.

## In the window

Choose **Set up headset** on the home screen. Returning owners can open **Manage apps**, **Backup and restore** or **Help and recovery** directly.

| Stage | What to expect |
|---|---|
| 1 Preparation | Read the risk notice. **Unlock + backup & root** is recommended and adds about five minutes; it requires separate permission for root access. Choose **Unlock only** to continue without requesting root. |
| 2 Connection | A new headset first runs its own setup: fit, eye calibration and more. Follow it until **Account setup** asks for Wi-Fi, and stop there. Do not connect it. Then plug it in. The window shows the connected headset’s model and serial number when available. |
| 3 Recovery check | Follow the illustration in the window. The lights of the Lightpack flash blue in a moving line, then go completely dark for about two minutes. That is normal. Once a red light blinked after the check, while the computer still saw the headset in recovery mode; nothing was wrong. The system check reads the headset without changing it. |
| 4 Review | Check the proposed changes and device details. Choose **Apply changes** or **Cancel**. |
| 5 Setup | Watch progress and keep the cable connected. The headset starts by itself. If the window does not find it then, pull the cable out of the Lightpack, wait 5 seconds, and plug it in again. A new headset shows a few pages first: choose **On-device** for its map data, and skip the mapping. Press **I see the home menu** when it appears. If the headset asks about **USB debugging**, tick the box to trust this computer and accept. |
| 6 Backup (optional) | Check the destination folder and available space. **Back up now** saves your data and calibration. **Skip backup** leaves root access enabled if you authorized it earlier. |

The completion screen shows the last backup when available. **Manage apps** opens the app list.

The first time, the window may show **Allow USB access**. Press that: your computer needs your permission to use the headset.

**You may need several tries.** On our second headset three of seven tries got in, and four in a row missed. That is normal and harmless. The window then says "Attempt 1 missed" and asks for the two buttons again. Every try needs them; the program cannot press them for you. After twelve misses in a row it stops and tells you what to change.

## If something else happens

| You see | Do this |
|---|---|
| Nothing after the two buttons | Hold Power alone for 15 seconds, let go, then both buttons again. A coloured bar on the lights means that it only charges: press Power once, briefly, and begin again |
| Dark for more than two minutes after the change | Only if the window says that the change is done, never while it says "Do not turn on this headset yet": press Power once, briefly |
| The headset shows a picture, but the window still waits for it | Pull the cable out of the Lightpack, wait 5 seconds, and plug it in again. On our second headset this was needed after at least two of three restarts |
| Still the setup screen | Wait five minutes, then switch off and on once. Still there: choose **Set up headset** again. It repeats nothing that is done |
| No question in the headset | Many new headsets never ask. Press **Enable auto-pair mode** on that page (on the command line: `phydre pairing-help on` and `off`). It takes the two buttons twice: once to turn **Temporary auto-pair mode** on, once to turn it off again |
| "Do not turn on this headset yet" | Leave it dark and choose **Resume setup** again. It goes straight to the two buttons and finishes what is half done. If the message names another headset than yours, press **I'm using a different headset** |
| Anything else | [Troubleshooting](TROUBLESHOOTING.md), or save a report under **Help and recovery** |

## Afterwards

- It lasts. The computer is only needed for new apps.
- Make a new backup now and then: "Backup and restore" on the first page. It goes beside the older ones. Without the root shell the program offers to add it.
- No factory reset. Nobody has tried what happens.
- Keep it off the internet. A server that comes back could update or erase it.
- Only for headsets sold as Magic Leap One or Creator Edition, not for developer prototypes.

## On the command line

```
phydre allow-usb     # once per computer. On Windows: in a terminal of its own, left open
phydre unlock        # --root adds a root shell
phydre finish        # --root checks it
phydre first-app
```

## What is proven

| Step | Proof |
|---|---|
| The changes for apps | Six headsets, one of them with this program, and two more with this program from a user's report |
| Past the setup screen | Two headsets, both factory-new, one of them with this program |
| The root shell | Two headsets |
| Version 0.8.6 | The same unlock as 0.8.5. Not yet on a real 0.98.35 headset itself. It collected files for a port from three headsets with other releases, and the build before it from ours; that only reads |
| Version 0.8.5 | The same unlock as 0.8.4. On a real headset it has so far only saved apps, from Linux |
| Version 0.8.4 | One headset that was set up already: undo and unlock with root from Windows 11, installing a saved script app from Linux |
| Version 0.8.0, which does the same to a 0.98.35 headset | The same headset, from Linux and from Windows 11: undo, unlock with root, saving and installing a script app |
| The two buttons only once: the headset goes back into recovery mode by itself | Our second headset, at each unlock and undo since: it read and changed over one connection. That it also goes back into recovery mode by itself was seen on another owner's headset, with other programs |
| It starts by itself after the change | Ours, after the unlock. The computer found it on the cable only after the cable was plugged in again. With 0.8.4 on Windows 11 it was found without that, after an undo and after an unlock |
| This program, the whole way on this page | One headset, from Linux. From Windows 11 the unlock with root on the same headset, three times, each time after an undo. A user did the setup of two headsets, and auto-pair mode on one, from Windows 10 |
