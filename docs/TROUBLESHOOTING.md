# Troubleshooting

In the window, **Help and recovery** reads the headset without writing and saves a report for a request for help. On the command line: `status`, `doctor` and `report`.

After a check the headset waits with a dark display. The program says whether you may start it: hold Power for 15 seconds, then press it once, briefly.

## During the unlock

| You see | Do this |
|---|---|
| Keeps waiting after the two buttons | Is it off? Hold Power for about 15 seconds first. Then hold Volume Down + Power for 15 seconds or longer; a short press starts it normally. When it worked, a blue line runs along the lights of the Lightpack |
| "Missed", again and again | Another USB port directly on the computer, a shorter cable, no hub. Four or five in a row are normal; twelve are not |
| "Linux USB permission needed" does not go away | Press **Allow USB access**, then plug the cable in again. Linux by hand: `sudo cp 70-magic-leap-one.rules /etc/udev/rules.d/ && sudo udevadm control --reload` |
| Windows: "Windows USB driver needed" or "no driver" stays | Windows needs an administrator's yes to give the headset's recovery mode a driver. Click "Allow USB access" and leave the program open. Windows may ask again at another USB port: that is how Windows works, nothing is broken. A running headset got its driver without a question, also after a restart. It worked on the one real computer where it was tried. The window says what Windows answered, and the report has all of it. Please send one. Until it works for you: [Zadig](https://zadig.akeo.ie), choose the device `0955:7818`, WinUSB, "Install Driver". Check the numbers: never replace the driver of another device |
| Windows, version 0.5.4 or older: every try misses with "recovery mode did not come up (0 chips in recovery mode)" | Recovery mode is there, but Windows has no driver for it, and those versions did not notice. Pressing the buttons again does not help: use the newest version |
| Windows, version 0.5.5: every try misses with "mark 4 of 10: Operation timed out" | That version probably went on after the chip had stopped answering, because Windows does not report that. Use 0.6.1 or newer: 0.6.0 got in on that computer. Several misses in a row are normal there too: about 4 of 10 tries miss |
| Windows: twelve misses or more in a row | Perhaps Phydre has learned a wrong number of USB questions. Close it and delete the files `way-in` and `way-in-cable`, if they are there, in `%APPDATA%\phydre`. Then it begins from the start. Please send us the report |
| Windows, version 0.6.0: "invalid packet header" while pairing, or "unexpected packet" at a restart | A false alarm: the headset leaves the cable for a moment then, and that version took it for an error. It is paired, or restarts, all the same. 0.6.1 waits for it |
| Windows, after the unlock: the headset runs, but the window keeps waiting for it | Not while the program says "Do not turn on this headset yet": then see below. Otherwise pull the cable out, wait 5 seconds and plug it in again. That is often needed and enough |
| Windows still shows the headset although the cable is out | Seen once, after an unlock with 0.7.1, and not again after an undo and an unlock with 0.8.0 and with 0.8.4; the change was complete and the headset was fine. First keep a report: **Save report…** in the window, or `phydre report`. Then save your open work, close Phydre and restart Windows. That restart hung, with the crash 0x9F (`DRIVER_POWER_STATE_FAILURE`), and the computer had to be switched off by its button; after that everything was normal. The crash file shows that Windows was waiting for the headset's leftover USB entry, held by its own driver WinUSB; why is not known. Please send us the report |
| Linux: the window does not open | Start it from a terminal and read the message. Everything also works there: `phydre help` |
| Windows: the window does not open, or an error box says the window cannot be opened | The window needs OpenGL, which an old or missing graphics driver, a virtual machine or a remote desktop session may not offer. Update the graphics driver, or use `phydre.exe` from the zip with "command-line" in its name: it does everything the window does. Since 0.5.8 a box shows the reason; before that, nothing appeared at all |
| "neither the shipped nor the patched" | Somebody changed this headset with another tool, or the release differs. Nothing was written. Undo it with that other tool first |
| "is not supported", "Only 0.98.35", or "not where 0.98.35 has it" | See [STATUS](STATUS.md) for other releases. The business edition also has a 0.98.35, with a build that begins with A4D instead of A4C: it does not fit either. We know no way to update without Magic Leap's servers. To help us with another release, run **Help and recovery > Check the headset**, which only reads, then send us **Save diagnostic report…**. On the command line: `phydre status`, then `phydre report` |
| "Start the headset once normally" | The headset's notes do not say which of its two systems it uses. Start it once, let it stand for two minutes, begin again |
| "cannot be read reliably" | Up to 0.8.5 this can be harmless white space in the headset's start-up notes: use a newer version. If it stays there, send us the report. Nothing was written |
| "cannot keep its boot verification settings" | Its system has a signature that Lumin itself cannot note down correctly. So the headset forgets at every start that changed blocks are allowed, and after an unlock it would restart for ever. Phydre changes nothing there, and trying again does not help. Please send us the report: nobody has seen such a headset yet |
| "Do not turn on this headset yet" after a write | Do **not** start the headset. Let the program read again, or choose "Resume setup" or "Undo the unlock" once more: it finishes what is missing. The warning stays until then |
| "noted a storage error" | The headset itself found a bad block before. Start it once normally and run `status`. If the message stays, do not go on: this case was never tried. The program itself changes nothing then |

## The headset restarts for ever

The system partition is changed, but the notes forbid that. It cannot damage itself this way. Put it into fastboot (from off, hold Volume Down + Power for 15 seconds or longer) and choose **Undo the unlock**, without the tick "Also forbid system changes again", or run `phydre undo`. Since 0.7.2 that allows changed blocks again even if nothing of ours is left on the headset; so far this was tried only on the computer. **Set up headset** allows them as well. If the program refuses, save a report and ask for help.

This can happen after an undo with 0.7.1 or older, or with `--as-shipped`, if another tool had changed something that this program does not know. To find out beforehand: with the headset on and its root shell working, `phydre check-system` reads the whole system in a few minutes and names every changed block that is not from the unlock.

## Pairing

The headset does not agree when you connect:

1. Wear the headset, so that it is awake, at its home menu. Press **Try again** and look for a question about USB debugging. It can also come late, when you put the headset on or some minutes after a restart, even when the program has already given up: tick the box to trust this computer, accept, and try again.
2. Pull the cable out and put it in again, wait 10 seconds, try again.
3. Still no question? Many new headsets never ask, because a hidden setting for developers is off on them. Press **Enable auto-pair mode** (the two buttons, like the unlock), connect when it has started, and then **Turn off auto-pair mode** (the two buttons again). Do not forget the last one: while it is on, no app can be installed. The same is under **Help and recovery**, **Temporary auto-pair mode** (**Turn on** and **Turn off**; on the command line: `phydre pairing-help on` and `off`).

The headset remembers the computer afterwards.

## Root shell

"Connected, but root access did not respond", while apps can be installed:

1. Give the headset two minutes after its start, keep it awake, and try again.
2. Start it once more normally and try again. The channel starts with the headset.
3. Check the headset. All lines that begin with ROOT and EXP must say "changed". If not, unlock again; it adds what is missing. SPOT says "as shipped", or "changed" if a version up to 0.6.1 unlocked this headset; both are fine.
4. The app `com.magicleap.dcapairing` must be in the list of apps.

A command gets 90 seconds here. For longer work let it run in the background and write to a file.

## Backup and restore

| You see | Do this |
|---|---|
| "Backup and restore require root access" | Right after a start wait two minutes and press **Try again**. If this headset never had the root shell, press **Review setup** and allow root there. It is like the first unlock, with the two buttons |
| "The headset needs … of temporary free space" | The headset first packs all its data on its own storage, so it must be less than about half full. **Do not remove an app that you cannot get again.** Save the apps with **Save all apps** (up to about 940 MB each, without what was saved in them), and remove only what you can install again |
| "Folder unavailable" | The backups lie on a disk that is not plugged in. Plug it in and press **Refresh**, or press **Change…** |
| "Headset disconnected" | Is the cable in, and the headset awake? Put it on for a moment to wake it. The work goes on by itself when it is back. If this happens again, open **Settings > Device > Sleep** in the headset and switch sleep off. Switch it on again afterwards |
| The time left jumps | It is a guess from the pace so far. The headset copies some parts for itself first, up to a minute, and the bar waits meanwhile. At the end of each large partition it compares everything once more |
| The computer runs out of room | Open the **Saved backups** tab and delete old ones, or press **Change…** and choose a larger disk |
| "A restore … was cut off and may still need this backup" when deleting | Finish that restore first. Then the backup can go |
| "Previous restore was interrupted" | Choose the same backup and restore it once more. It goes on with what is missing |
| Files "in use and not put back" | Often they do not matter. If they do, tick "Also replace files currently in use" and restart the headset right afterwards |
| "made with another version of the system" or "belongs to the headset" | This backup does not fit. Nothing was written |
| Something is worse after a restore | Restore the backup called "previous files replaced by restore" |

## Apps

| You see | Do this |
|---|---|
| Black screen, or it closes at once | Native app: uninstall, install again **wearing the headset**, and accept the certificate |
| "nobody answered its question whether to trust" | The app is there, but most likely cannot start. Try it. If it closes at once, remove it (what it had saved is lost), put the headset on, install it again, and accept the question about its developer |
| "a few seconds later it was not running" after **Start** | Look into the headset. Either the app was done, or the headset does not trust the app's developer (see the line above), or the app crashed: some old apps need servers that are gone |
| "Copied", but nothing can be pasted | A fault of 0.8.4 and older, on Windows and Linux: the text stayed inside the program. Use **Save log…** there. Newer versions copy it, and say "Could not copy" if that fails |
| "Too large to be saved as a file" | Apps above about 940 MB cannot be saved one by one yet. A backup holds them, if the headset has room for it, see above. Keep the app on the headset until then |
| A saved or exported app is empty, or "came with the headset as a part of its system" | Such apps lie in the system and not among the added ones, so other tools find an empty folder. Every headset with this system has them. Of **Dr. Grordbort's Invaders** the system only has an announcement ("coming this year"). The game itself was a download from the store with the same name: it can be saved only from a headset on which it was installed |
| "data of its own on the headset, which is not in the file" | An `.mpk` file holds the app, not what it saved or downloaded later. An app that fetched levels after its first start may not work from the file alone. Keep it on the headset, and make a backup of the headset if it has room |
| "Save a copy" says that the app was not published in the store | The headset keeps no complete copy of another developer's native app. Only the original `.mpk` file can be installed again |
| "on the headset already, with another signature" | It was installed from another computer, or is a copy made with "Save a copy" over the original. Remove it in the list of apps, then install it again. What it had saved is lost |
| "The headset is in fastboot mode", or "in recovery mode", "so it is not running" | If it also says "Do not turn on this headset yet", resume the setup or the undo first. In recovery mode check the headset first: that says whether it may be started. Otherwise hold Power for 15 seconds, then press it once, briefly, and wait for the home menu |
| "The USB connection keeps dropping" | Another cable and another port first. For one user a USB hub helped. That is fine for apps and backups, but the setup, the undo and **Check the headset** need the headset directly on the computer |
| "did not arrive whole on this disk" (up to 0.8.3), "this computer's disk did not give back what was written to it", or "changed in this computer's memory" | This computer spoiled the copy, not the headset or its cable, and the copy was thrown away. **Do not remove the app from the headset.** Restart the computer, check its memory (on Windows: Windows Memory Diagnostic) and its disk, or choose a backup folder on another drive. Then check the copies that you saved before: `phydre check FILE.mpk` notices a single wrong bit |
| "no headset found" right after a start | The headset must be awake. Pull the cable out of the Lightpack, wait 5 seconds, plug it in again, and give it 10 seconds |
| The headset shows a wrong date or time | It sets its clock only online. A new one showed 8 July; pairing, apps and backups worked all the same |
| "the headset is busy" | Another window, a terminal or an AI agent works with it, and the message says who. Wait until that is done. If it hangs, stop that program; nothing else has to be cleaned up |
| Something else | `phydre log --save` right after the failure. Read it before you share it |

## The headset stays dark

**Never turn it on while Phydre is still working or says "Do not turn on this headset yet"**, see above. Otherwise:

- After the change it should start by itself. If not after two minutes: press Power once, briefly.
- Switched off with the cable in, it goes into charging mode: dark and not on USB. Press Power once, briefly, and wait two minutes.
- Otherwise pull the cable, hold Power until it is off, start it, and plug in when the display is on.
