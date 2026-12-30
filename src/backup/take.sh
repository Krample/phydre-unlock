# Runs as root on the headset, beside the root shell. d: the folder this computer reads. w: the
# folders to pack, without the first slash.
# Leaves in $d/ud, for that folder's owner only: the archive in pieces, a sum for each file, owner,
# mode and label of everything, and last "sums" and "ready".
u=$d/ud
echo "$(cat /proc/sys/kernel/random/boot_id) $$" >$u.pid
umask 077
cd /
o=$(stat -c %u:%g $d/rS); c=$(ls -Z $d/rS | cut -d' ' -f1)
for r in $w; do find $r -xdev; done | grep -v "^${u#/}" >$u/list
# This toybox writes a link's size but not its target, which breaks the archive. "meta" has both.
while read -r f; do [ -L "$f" ] || echo "$f"; done <$u/list >$u/clist
cpio -o -H newc <$u/clist 2>$u/err | (cd $u; split -a 3 -b 8388608)
while read -r f; do [ -f "$f" ] && [ ! -L "$f" ] && echo "$f"; done <$u/list | tr '\n' '\0' | xargs -0 sha1sum >$u/sha1 2>>$u/err
tr '\n' '\0' <$u/list | xargs -0 ls -dlnZ >$u/meta 2>>$u/err
cd $u
for f in *; do echo "F $f $(stat -c %s $f) $(sha1sum <$f | cut -d' ' -f1)"; done >$u.s
mv $u.s sums
chcon $c $u $u/*; chown $o $u/* $u
touch $u/ready
