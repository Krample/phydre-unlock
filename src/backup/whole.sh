# Runs as root on the headset, beside the root shell. Reads the whole system through the kernel's own
# block check, which names every block that Magic Leap did not sign. Changes nothing.
# u: our files. The kernel names at most ten blocks in five seconds, so: 256 MB, a look, a pause.
echo "$(cat /proc/sys/kernel/random/boot_id) $$" >$u.pid
d=$(grep ' /system ' /proc/mounts|head -n 1|cut -d' ' -f1); n=${d##*/}
s=$(ls /sys/block/$n/slaves|head -n 1); v=$(cat /sys/block/$n/slaves/$s/dev)
z=$(cat /sys/block/$n/size)
[ "$s" ] && [ "$v" ] && [ "$z" ] || { echo "BAD $d $s">$u.r; mv $u.r $u.all; exit; }
m=$(((z+2047)/2048)); i=0; : >$u.l
read t _ </proc/uptime; echo "S $z $t" >$u.r
look() { dmesg | grep -e "verity: $v: " -e 'verity_handle_err: ' | cat - $u.l | sort -u >$u.n; cmp -s $u.n $u.l || { mv $u.n $u.l; sleep 5; }; }
# What was read before would come from memory now, unchecked.
blockdev --flushbufs $d
look
while [ $i -lt $m ]; do
  echo "R $i $(dd if=$d of=/dev/null bs=1048576 skip=$i count=256 2>&1 | grep bytes | cut -d' ' -f1)" >>$u.r
  look
  i=$((i+256))
done
# These two stay in memory since the start whatever we do: compared from the storage itself.
blockdev --flushbufs /dev/block/$s
echo "F $(dd if=/dev/block/$s bs=4096 count=2 2>/dev/null | sha1sum | cut -d' ' -f1)" >>$u.r
head -n 400 $u.l >>$u.r
mv $u.r $u.all
