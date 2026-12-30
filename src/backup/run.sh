# ml1-restore, the part that runs as root on the headset (mksh and toybox of Lumin 0.98.35).
# R: root of the file system. W: our private work folder. O: folder the laptop can read from.
# Steps: survey, stage, commit, abort. Writes only below W and O, except stage and commit.
# stage puts every new file next to its target and checks it; commit only renames. A rename
# cannot cross folders here: ext4 refuses it between folders with different encryption.
step=$1
T='	'
# who is working, for halt in main.rs; the boot ID, because process numbers start again
echo "$(cat /proc/sys/kernel/random/boot_id) $$" >$W/pid
# the laptop reads this file at any moment, so it appears with its line already in it
end() { sync; echo "$*" >$W/st; rename $W/st $W/st.$step; exit 0; }
fail() { end "FAIL $*"; }
cd $R || fail "no $R"
P=$(readlink -f .); P=${P%/}
set -f

# hand a finished folder over to the app whose files the laptop may read
publish() (
  set +f
  cd $O || exit 1
  for f in *; do echo "F $f $(stat -c %s $f) $(sha1sum <$f | cut -d' ' -f1)"; done >$W/sums
  c=$(ls -Z ../rS | cut -d' ' -f1); o=$(stat -c %u:%g ../rS)
  chcon $c $O $O/*; chown $o $O/* $O
)
fresh() { rm -rf $O; mkdir $O && chmod 700 $O || fail "cannot make $O"; }
# Which of the files in $O/ino ("device:inode path") are open? Compared by file, not by name:
# an app in a jail knows the same file by another path. This toybox has no "stat -L", so
# "ls -Li" gives the inode behind each descriptor and the shell's -ef confirms the match.
# "F path": open. "M device inode": mapped, matched by the laptop.
# Two controls must be found every time, or the check itself is broken: a file this script
# holds open, and the running shell.
opened() (
  : >$W/control; exec 9<$W/control
  stat -c '%d:%i %n' $W/control /system/bin/sh >>$O/ino
  set +f
  echo /proc/[0-9]*/fd/* | tr ' ' '\n' | xargs ls -1Lid 2>/dev/null >$W/fds
  cat /proc/[0-9]*/maps 2>/dev/null | while read -r a b c d i n; do [ "$i" = 0 ] || echo "M $d $i"; done | sort -u
  set -f
  while read -r i q; do h[$i]="${h[$i]} $q"; done <$W/fds
  while read -r i f; do
    for q in ${h[${i#*:}]}; do [ "$f" -ef "$q" ] && { echo "F $f"; break; }; done
  done <$O/ino
)
# Starting a program costs far more than the work it does here, and /data has thousands of
# files. So: shell builtins (rename and realpath are) or one program for a whole list.
all() { f=$1; shift; [ -s $f ] || return 0; tr '\n' '\0' <$f | xargs -0 "$@"; }
# This xargs returns 0 even when its command failed, so look at the messages.
quiet() { [ -s $W/xerr ] && fail "$1: $(head -n 1 $W/xerr)"; }
# $1: "command value<tab>path", equal ones next to each other. The shell passes up to 200
# paths itself, so each group costs one program start.
attrs() {
  f=$1; K=; set --
  while IFS=$T read -r k p; do
    if [ "$k" != "$K" ] || [ $# = 200 ]; then give "$@"; set --; K=$k; fi
    set -- "$@" "$p"
  done <$f
  give "$@"
}
give() { [ $# = 0 ] || { $K "$@" 2>$W/xerr && [ ! -s $W/xerr ]; } || fail "attributes: $(head -n 1 $W/xerr)"; }
# Every folder listed in $1 must be where its name says, not behind a link. (Variables are
# shared with the caller here, so this one has a name of its own. Full path: standing in /, the
# shell's realpath answers "//data" to "data", and the headset refused every folder.)
real() { while read -r folder; do [ "$(realpath "$P/$folder" 2>/dev/null)" = "$P/$folder" ] || fail "folder is a link or missing: $folder"; done <$1; }

case $step in
survey) # $W/scope: folders to look at; $W/above: the folders they are in
  fresh; umask 077
  { while read -r f; do [ -e "$f" ] && echo "$f"; done <$W/above
    while read -r f; do [ -e "$f" ] && find "$f" -xdev; done <$W/scope; } >$O/list
  [ -s $O/list ] || fail "nothing there"
  while read -r f; do [ -f "$f" ] && [ ! -L "$f" ] && echo "$f"; done <$O/list | tr '\n' '\0' >$W/files
  : >$O/sha1; : >$O/ino
  if [ -s $W/files ]; then
    xargs -0 sha1sum <$W/files >$O/sha1 2>$O/err
    xargs -0 stat -c '%d:%i %n' <$W/files >$O/ino 2>>$O/err
  fi
  tr '\n' '\0' <$O/list | xargs -0 ls -dlnZ >$O/meta 2>>$O/err
  opened >$O/open
  publish; end OK ;;

stage) # $W/man: the plan. $W/att, $W/att2: commands for owner, mode and label, for stage and commit
  fresh; umask 077
  for f in dirs newdirs have old check temps sum; do : >$W/$f; done; : >$O/ino
  l=
  while IFS=$T read -r a i m u g c h b p; do
    case $p in data|persist) ;; data/?*|persist/?*) ;; *) fail "path $p" ;; esac
    case /$p/ in */../*|*/./*|*//*) fail "path $p" ;; esac
    [ -L "$p" ] && fail "is a link: $p"
    d=${p%/*}
    if [ "$d" != "$l" ] && [ "$d" != "$p" ]; then
      echo "$d" >>$W/dirs; l=$d
      [ -d "$d" ] && { echo "$d" >$W/one; real $W/one; }
    fi
    case $a in
    D) [ -d "$p" ] || echo "$p" >>$W/newdirs; echo "$p" >>$W/check ;;
    A) [ -e "$p" ] || fail "gone since the plan: $p" ;;
    F|O)
      if [ -e "$p" ]; then [ -f "$p" ] || fail "not a file: $p"; echo "$b $h $p" >>$W/have
      else [ $b = - ] || fail "gone since the plan: $p"; fi
      n=$d/.ml1rs-$i; echo "$n" >>$W/temps; echo "$n" >>$W/check; echo "$h  $n" >>$W/sum ;;
    *) fail "action $a" ;;
    esac
  done <$W/man
  # a file there now must be the one the plan saw, or already the restored one
  while read -r b h p; do echo "$p"; done <$W/have >$W/files
  all $W/files sha1sum >$W/got; all $W/files stat -c '%d:%i %n' >$O/ino
  exec 3<$W/have 4<$W/got
  while read -r b h p <&3; do
    read -r k q <&4; [ "$p" = "$q" ] || fail "cannot read $p"
    [ "$k" = "$h" ] || { [ "$k" = "$b" ] || fail "changed since the plan: $p"; echo "$p" >>$W/old; }
  done
  exec 3<&- 4<&-
  cat $W/newdirs >>$W/made
  all $W/newdirs mkdir 2>$W/xerr; quiet "new folder"
  real $W/dirs
  if [ -s $W/temps ]; then
    all $W/temps rm -f
    (set +f; cat $W/in/p.* | cpio -i 2>$W/xerr) || fail "cannot unpack: $(head -n 1 $W/xerr)"
    quiet "cannot unpack"; rm -rf $W/in
  fi
  attrs $W/att
  all $W/temps sha1sum >$W/got; cmp -s $W/sum $W/got || fail "wrong content next to a target"
  : >$O/meta; all $W/check ls -dlnZ >$O/meta
  sync
  # what we are about to replace goes to the laptop first
  if [ -s $W/old ]; then cpio -o -H newc <$W/old 2>$W/cpio.err | (cd $O && split -a 3 -b 8388608); fi
  opened >$O/open
  publish; end OK ;;

commit)
  while IFS=$T read -r a i m u g c h b p; do
    n=${p%/*}/.ml1rs-$i
    case $a in F|O) [ ! -f "$n" ] || rename "$n" "$p" || fail "rename $p" ;; esac
  done <$W/man
  attrs $W/att2; end OK ;;

abort) # take back what stage left behind; files already renamed by commit stay
  if [ -f $W/man ]; then
    while IFS=$T read -r a i m u g c h b p; do n=${p%/*}/.ml1rs-$i; [ ! -f "$n" ] || echo "$n"; done <$W/man >$W/temps
    all $W/temps rm -f
    [ -f $W/made ] && sort -r $W/made >$W/files && all $W/files rmdir 2>/dev/null
  fi
  end OK ;;
esac
