# Other Lumin releases: how to help, and how a port is made

Phydre only unlocks Lumin OS 0.98.35, build `A4C.220708.01`. Its changes name exact blocks of that build, so on any other one it stops and changes nothing. If your headset runs something else, you can help without knowing how any of this works.

## You have such a headset

You need a Lightpack charged at least half, a data cable without a hub, and about a quarter of an hour. Nothing on the headset is changed, and it does not have to be unlocked.

1. In the window: **Help and recovery > Collect files**. On the command line: `phydre collect`.
2. Follow the instructions for the two buttons. As with an unlock, several tries are normal. Keep the headset dark and on the cable until it says that it is done.
3. It makes one file, `phydre-files-<release>.zip`, in the folder `Files for developers` beside your backups. It is usually smaller than 2 MB.
4. Send it **in a private message** to the person who asked you for it. Do not attach it to an issue and do not put it online: it holds parts of Magic Leap's software. Everybody may see the text in its `about.txt`.

What is inside: the list of versions (`build.prop`), the tables and folders that lead to eight program files, and those of the eight that are not the same as in 0.98.35. They are encrypted, as they lie on the headset. Not inside: a serial number, the signed table of your headset, accounts, or anything that you saved.

If the headset's own notes do not tell which of its two systems it starts, there are two files, one for each. Send both. If it says "not complete", send the file all the same, or try again. Later somebody may ask you for more blocks by number: `phydre collect 5000 5010-5020`.

Please say in your message:

- the exact release, if you know it, and whether it is a Creator Edition or a business edition (A4D)
- whether the headset was ever changed with another tool
- whether you would try a finished port. **That is a real risk: a headset that breaks stays broken.** Collecting files does not oblige you to anything

## What the file tells

`phydre port FILE.zip` needs no headset and no key:

| It says | Meaning |
|---|---|
| the same block at the same place | The change of 0.98.35 fits as it is |
| the same block, now at … | It fits, at the new place. The check bytes are computed for it |
| the pieces to change are the same, the rest of the block is not | The code around it changed. Somebody has to read it |
| another content | The place has to be found anew |
| it is not there, or its name is encrypted in another way | This release uses another key or other names. The file then also holds the tables behind those folders, so somebody with the key can find the program files and ask for their blocks by number |

Below that it prints a draft of a patch table in the format of `data/patches-0.98.35.txt`, with everything that can be told without a key. `phydre port FILE.zip NEW.img` also writes an image of the system partition that holds only the collected blocks and zeros elsewhere, for tools that want one.

## From there to a port

1. **Changes that fit.** Nothing to do but compare.
2. **Changes that do not.** They need the decrypted program file: find the same function, check that the change means the same there, encrypt the changed pieces again. That needs the key for `/system`, which is not in this repository and is never asked for here.
3. **The root shell** (ROOT-1 to ROOT-4) changes a kernel module and holds distances inside the kernel. The kernel lies in another partition, which the program for the chip refuses to read, so `collect` does not bring it. Without the update package of that release, a port means apps, setup and pairing first, and root later or never.
4. **On the computer**: the table's own checks, the tests, and the simulated chip.
5. **On a headset**: first only reading, then with an owner who knows the risk and says yes to the exact list of blocks. Only then does [STATUS](STATUS.md) call it proven.

A draft is not a port. Do not build one into Phydre and run it on a headset: the checks would then protect the wrong bytes.

## What is known so far

| Release | Known |
|---|---|
| 0.98.33 (`A4C.210830.02`) | From an image: every change for apps, setup, native apps and pairing finds its very block. ROOT-1 to ROOT-3 have to be made anew. Never tried on a headset |
| 0.98.36 (`A4D.220708.04`, business edition) | From the file of a headset of [Ari43](https://github.com/ari43), system A: the same layout and the same key for `/system`. All eight changes for apps, setup, native apps, export and pairing find their very block, and so does ROOT-4; four of these nine lie at a new place. The other blocks of those program files were not compared. ROOT-1 to ROOT-3 have to be made anew: the kernel module was built for another kernel, and what ROOT-3 needs from that kernel is missing. Only worked out on the computer, never tried on a headset |
| 0.98.01 (`A1C.190918.04-R.357`, Creator Edition, December 2019) | From the file of Mrvrman's headset ([issue #7](https://github.com/Krample/phydre-unlock/issues/7)), which starts from system B. Its start-up notes hold white space that Phydre up to 0.8.5 could not read past; Mrvrman found that place. The same layout and the same key for `/system`. Only ROOT-4 finds its very block, at a new place. The places of all eight changes for apps, setup, native apps, export and pairing were found by reading the code, with the same logic around them. The kernel module of ROOT-1 to ROOT-3 is byte for byte the one of 0.98.36; what ROOT-3 needs from this release's own kernel is missing. API level 7 instead of 10: apps that ask for a higher one may be refused, and Phydre's own check of an app assumes 10. Only worked out on the computer, never tried on a headset |
| 0.97.0 (`A1C.190524.20-R.444`, most likely a Creator Edition, July 2019) | From the file of Ari43's other headset, system A. The same layout and the same key for `/system`. Here, too, only ROOT-4 finds its very block, at a new place, and the places of the same eight changes were found by reading the code. Its kernel module is not that of 0.98.01, and what ROOT-3 needs from its kernel is missing. API level 6, with the same consequence for apps. Only worked out on the computer, never tried on a headset |
| Others | Nothing. Any file helps |

For 0.98.36, 0.98.01 and 0.97.0 two things are not known. The first is whether the start-up obeys the setting that allows changed blocks. If it does not, the headset may restart endlessly; undoing the change in recovery mode should end that, but nobody has tried it on these releases. The second is whether pairing and installing work as in 0.98.35: not all programs for that are in the collected files. They have to be read before a first try.

In 0.98.01 and 0.97.0 NAT-1 and NAT-2 lie in the same block, so a table for them needs one change that does both.
