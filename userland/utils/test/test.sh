failed=0
check() {
	if [ "$2" = "$3" ]; then :; else echo "hxutils-test: $1: got [$2] want [$3]"; failed=1; fi
}
lines=$(printf 'one\ntwo\nthree\n')
check "sed print" "$(echo "$lines" | sed -n 2p)" "two"
check "sed last" "$(echo "$lines" | sed -n '$p')" "three"
check "sed global" "$(echo "aaa" | sed 's/a/b/g')" "bbb"
check "sed nth" "$(echo "aaa" | sed 's/a/b/2')" "aba"
check "sed groups" "$(echo "key=value" | sed 's/\(.*\)=\(.*\)/\2=\1/')" "value=key"
check "sed extended" "$(echo "abc123" | sed -E 's/[0-9]+$/<&>/')" "abc<123>"
check "sed delete range" "$(echo "$lines" | sed '1,2d')" "three"
check "sed regex range" "$(echo "$lines" | sed -n '/one/,/two/p' | tr '\n' ' ')" "one two "
check "sed negate" "$(echo "$lines" | sed '/two/!d')" "two"
check "sed translate" "$(echo "hello" | sed 'y/hel/HEL/')" "HELLo"
check "sed hold" "$(echo "$lines" | sed -n '1h;1!H;${x;s/\n/,/g;p}')" "one,two,three"
check "sed join" "$(echo "$lines" | sed 'N;s/\n/+/')" "one+two
three"
check "sed branch" "$(echo "a.b.c" | sed ':x;s/\./-/;tx')" "a-b-c"
check "sed insert append" "$(echo mid | sed -e 'i\
top' -e 'a\
end' | tr '\n' ' ')" "top mid end "
check "sed change" "$(echo "$lines" | sed '2c\
TWO' | tr '\n' ' ')" "one TWO three "
check "sed quit" "$(echo "$lines" | sed 2q | tr '\n' ' ')" "one two "
check "sed line numbers" "$(echo "$lines" | sed -n '$=')" "3"
check "sed empty regex" "$(echo "foo bar" | sed '/bar/s//BAR/')" "foo BAR"
echo "x=1" > /tmp/sed-file
sed -i 's/1/2/' /tmp/sed-file
check "sed in place" "$(cat /tmp/sed-file)" "x=2"
sed -i.orig 's/2/3/' /tmp/sed-file
check "sed in place backup" "$(cat /tmp/sed-file /tmp/sed-file.orig | tr '\n' ' ')" "x=3 x=2 "
check "netstat header" "$(netstat -an | sed -n 1p | cut -d" " -f1)" "Proto"
check "ps header" "$(ps -o pid,command | sed -n 1p | tr -s ' ' | sed 's/^ //')" "PID COMMAND"
check "ps self" "$(ps -p $$ -o pid= | tr -d ' ')" "$$"
check "ps args" "$(sleep 5 & ps -p $! -o args=; kill $!)" "sleep 5"
check "ps all" "$(ps ax | grep -c '[h]xvfs')" "1"
printf 'a\nb\nc\nd\ne\n' > /tmp/diff-old
printf 'a\nB\nc\nd\ne\nf\n' > /tmp/diff-new
check "diff same" "$(diff /tmp/diff-old /tmp/diff-old; echo $?)" "0"
check "diff normal" "$(diff /tmp/diff-old /tmp/diff-new | tr '\n' '|')" "2c2|< b|---|> B|5a6|> f|"
check "diff status" "$(diff /tmp/diff-old /tmp/diff-new > /dev/null; echo $?)" "1"
check "diff unified" "$(diff -U1 /tmp/diff-old /tmp/diff-new | sed 1,2d | tr '\n' '|')" "@@ -1,3 +1,3 @@| a|-b|+B| c|@@ -5 +5,2 @@| e|+f|"
check "diff ed" "$(diff -e /tmp/diff-old /tmp/diff-new | tr '\n' '|')" "5a|f|.|2c|B|.|"
check "diff brief" "$(diff -q /tmp/diff-old /tmp/diff-new)" "Files /tmp/diff-old and /tmp/diff-new differ"
check "diff blanks" "$(printf 'x  y\n' > /tmp/diff-a; printf 'x y\n' > /tmp/diff-b; diff -b /tmp/diff-a /tmp/diff-b; echo $?)" "0"
check "diff missing" "$(diff /tmp/diff-old /tmp/no-such-file 2>/dev/null; echo $?)" "2"
mkdir -p /tmp/diff-l/sub /tmp/diff-r/sub
echo 1 > /tmp/diff-l/sub/x; echo 2 > /tmp/diff-r/sub/x; echo only > /tmp/diff-l/y
check "diff recursive" "$(diff -r /tmp/diff-l /tmp/diff-r | tr '\n' '|')" "diff /tmp/diff-l/sub/x /tmp/diff-r/sub/x|1c1|< 1|---|> 2|Only in /tmp/diff-l: y|"
check "more through a pipe" "$(printf 'p\nq\n' | more | tr '\n' ' ')" "p q "
check "ulimit files" "$(sh -c 'ulimit -n 20; ulimit -n')" "20"
check "ulimit file size" "$(sh -c ulimit)" "unlimited"
check "ulimit refuses a raise" "$(sh -c 'ulimit -n 30; ulimit -n 40 2>/dev/null; echo $?')" "1"
check "times" "$(times | sed -n 1p | sed 's/[0-9]/0/g')" "0m0.000000s 0m0.000000s"
check "awk fields" "$(printf 'a b c\nd e f\n' | awk '{ print $2, NF, NR }' | tr '\n' '|')" "b 3 1|e 3 2|"
check "awk separator" "$(awk -F: '$1 == "root" { print $3 }' /etc/passwd)" "0"
check "awk arrays" "$(printf 'x 1\ny 2\nx 3\n' | awk '{ s[$1] += $2 } END { for (k in s) printf "%s=%d ", k, s[k] }')" "x=4 y=2 "
check "awk functions" "$(awk 'function f(n) { return n < 2 ? 1 : n * f(n - 1) } BEGIN { print f(10) }')" "3628800"
check "awk strings" "$(awk 'BEGIN { s = "banana"; n = gsub(/an/, "<&>", s); print n, s, substr(s, 2, 4), index(s, "n"), toupper("ab") }')" "2 b<an><an>a <an> 4 AB"
check "awk printf" "$(awk 'BEGIN { printf "%5.2f|%-4s|%04d|%x|%e", 3.14159, "ab", 42, 255, 12345.678 }')" " 3.14|ab  |0042|ff|1.234568e+04"
check "awk ranges" "$(echo "$lines" | awk '/one/,/two/ { print NR }' | tr '\n' ' ')" "1 2 "
check "awk getline" "$(awk 'BEGIN { while (("echo a; echo b" | getline line) > 0) printf "%s.", line; close("echo a; echo b") }')" "a.b."
check "awk pipes" "$(awk 'BEGIN { print "b" | "sort"; print "a" | "sort"; close("sort"); print "c" }' | tr '\n' ' ')" "a b c "
check "awk files" "$(awk 'BEGIN { print "kept" > "/tmp/awk-out"; close("/tmp/awk-out"); getline x < "/tmp/awk-out"; print x }')" "kept"
check "awk paragraphs" "$(printf 'a\nb\n\n\nc\n' | awk 'BEGIN { RS = "" } { print NR ":" $1 }' | tr '\n' ' ')" "1:a 2:c "
check "awk assignment" "$(echo q | awk -v a=1 '{ print a b }' b=2 -)" "12"
check "awk exit" "$(awk 'BEGIN { exit 3 } END { printf "end" }'; echo $?)" "end3"
check "awk syntax error" "$(awk 'BEGIN { print 1 + }' 2>/dev/null; echo $?)" "2"
rm -rf /tmp/tar-in /tmp/tar-out /tmp/t.tar
mkdir -p /tmp/tar-in/sub /tmp/tar-out
echo body > /tmp/tar-in/file
ln /tmp/tar-in/file /tmp/tar-in/twin
ln -s file /tmp/tar-in/link
echo deep > /tmp/tar-in/sub/deep
long=/tmp/tar-in/$(printf '%0120d' 7)
echo long > "$long"
chmod 640 /tmp/tar-in/file
touch -t 202001020304.05 /tmp/tar-in/file
tar -cf /tmp/t.tar -C /tmp tar-in
check "tar create" "$?" "0"
check "tar list" "$(tar tf /tmp/t.tar | sed 's/0\{119\}/~/' | tr '\n' ' ')" "tar-in/ tar-in/~7 tar-in/file tar-in/link tar-in/sub/ tar-in/sub/deep tar-in/twin "
check "tar extract" "$(tar xf /tmp/t.tar -C /tmp/tar-out; echo $?)" "0"
check "tar same tree" "$(diff -r /tmp/tar-in /tmp/tar-out/tar-in; echo $?)" "0"
check "tar links" "$(readlink /tmp/tar-out/tar-in/link; ls -l /tmp/tar-out/tar-in/file | awk '{ print $1, $2 }')" "file
-rw-r----- 2"
check "tar time" "$(tar tvf /tmp/t.tar tar-in/file | awk '{ print $5, $6, $7, $8 }')" "Jan 2 03:04 2020"
check "tar to stdout" "$(tar -xOf /tmp/t.tar tar-in/sub/deep)" "deep"
check "tar through a pipe" "$(tar -c -f - -C /tmp/tar-in sub | tar -tf - | tr '\n' ' ')" "sub/ sub/deep "
check "tar refuses rubbish" "$(tar -tf /etc/passwd 2>/dev/null; echo $?)" "1"
mkdir -p /tmp/tar-trap
ln -s /tmp/tar-in /tmp/tar-trap/tar-in
rm -f /tmp/tar-in/sub/deep
tar -xf /tmp/t.tar -C /tmp/tar-trap tar-in/sub/deep 2>/dev/null
check "tar does not follow links" "$(ls /tmp/tar-in/sub)" ""
rm -rf /tmp/tar-a /tmp/tar-b /tmp/tar-x /tmp/tar-victim
mkdir -p /tmp/tar-a/d /tmp/tar-b /tmp/tar-x /tmp/tar-victim
chmod 777 /tmp/tar-a/d
chmod 700 /tmp/tar-victim
ln -s /tmp/tar-victim /tmp/tar-b/d
tar -cf /tmp/tar-dir.tar -C /tmp/tar-a d
tar -cf /tmp/tar-link.tar -C /tmp/tar-b d
{ dd if=/tmp/tar-dir.tar bs=512 count=1 2>/dev/null; cat /tmp/tar-link.tar; } > /tmp/tar-swap.tar
tar -xpf /tmp/tar-swap.tar -C /tmp/tar-x 2>/dev/null
check "tar swaps a directory for a link" "$(readlink /tmp/tar-x/d)" "/tmp/tar-victim"
check "tar leaves the target of the link alone" "$(ls -ld /tmp/tar-victim | awk '{ print $1 }')" "drwx------"
printf 'a\nb\nd\n' > /tmp/c1; printf 'b\nc\nd\n' > /tmp/c2
check "comm" "$(comm /tmp/c1 /tmp/c2 | tr '\t\n' '>|')" "a|>>b|>c|>>d|"
check "comm common" "$(comm -12 /tmp/c1 /tmp/c2 | tr '\n' ' ')" "b d "
check "paste" "$(paste -d, /tmp/c1 /tmp/c2 | tr '\n' ' ')" "a,b b,c d,d "
check "paste serial" "$(paste -s -d+ /tmp/c1)" "a+b+d"
printf '1 x\n2 y\n' > /tmp/j1; printf '2 p\n3 q\n' > /tmp/j2
check "join" "$(join /tmp/j1 /tmp/j2)" "2 y p"
check "join outer" "$(join -a1 -a2 -e- -o 0,1.2,2.2 /tmp/j1 /tmp/j2 | tr '\n' '|')" "1 x -|2 y p|3 - q|"
check "expand" "$(printf 'a\tb\n' | expand -t 4)" "a   b"
check "unexpand" "$(printf '        a\n' | unexpand | tr '\t' '>')" ">a"
check "fold" "$(echo abcdef | fold -w 4 | tr '\n' '|')" "abcd|ef|"
check "fold at blanks" "$(echo 'ab cd ef' | fold -s -w 6 | tr '\n' '|')" "ab cd |ef|"
check "nl" "$(printf 'a\n\nb\n' | nl -w 1 -s: | tr '\n' '|')" "1:a| |2:b|"
check "rev" "$(echo abc | rev)" "cba"
check "cksum" "$(printf 123456789 | cksum)" "930766865 9"
check "cmp" "$(cmp /tmp/c1 /tmp/c2; echo $?)" "/tmp/c1 /tmp/c2 differ: char 1, line 1
1"
check "tsort" "$(printf 'a b\nb c\n' | tsort | tr '\n' ' ')" "a b c "
check "split" "$(cd /tmp; printf '1\n2\n3\n' | split -l 2 - part.; cat part.ab; rm part.a?)" "3"
check "expr" "$(expr 2 + 3 \* 4; expr abc : 'a\(.*\)c'; expr 5 \> 10)" "14
b
0"
check "du" "$(mkdir -p /tmp/du/a; du /tmp/du | awk '{ print $2 }' | tr '\n' ' ')" "/tmp/du/a /tmp/du "
made=$(mktemp /tmp/m.XXXXXX)
check "mktemp" "$(test -f "$made" && ls -l "$made" | cut -c1-10; rm "$made")" "-rw-------"
mkfifo /tmp/pipe-test
check "mkfifo" "$(echo through > /tmp/pipe-test & cat /tmp/pipe-test; rm /tmp/pipe-test)" "through"
check "mount" "$(mount | grep -c '^tmpfs on /tmp (tmpfs, nosuid)$')" "1"
check "df" "$(df -h /tmp/. | tail -n 1 | tr -s ' ' | cut -d ' ' -f 1,6)" "tmpfs /tmp"
check "df without operands" "$(df | grep -c /dev/shm)" "1"
check "nice" "$(nice; nice -n 5 nice; nice -7 sh -c nice)" "0
5
7"
check "renice" "$(sleep 5 & renice 3 $! | cut -d ' ' -f 2-; renice -n 2 -p $! | cut -d ' ' -f 2-; ps -o ni= -p $! | tr -d ' '; kill $!)" "old priority 0, new priority 3
old priority 3, new priority 5
5"
check "env becomes the program" "$(sh -c 'echo $$; exec env sh -c "echo \$\$"' | uniq | wc -l | tr -d ' ')" "1"
check "hostname" "$(old=$(hostname); hostname midnight; hostname; hostname "$old"; test "$(uname -n)" = "$old" && echo back)" "midnight
back"
check "date" "$(now=$(date +%Y%m%d%H%M.%S); date 202801020304.05 >/dev/null; date '+%Y-%m-%d %H:%M'; sh -c 'date +%j'; date "$now" >/dev/null; test "$(date +%Y)" -lt 2028 && echo back; date 13010000 2>/dev/null || echo refused)" "2028-01-02 03:04
002
back
refused"
check "which" "$(which ls)" "/bin/ls"
check "realpath" "$(realpath /tmp/tar-in/link)" "/tmp/tar-in/file"
check "time" "$(time -p sh -c 'exit 4' 2>&1 | cut -d' ' -f1 | tr '\n' ' ')" "real user sys "
check "nohup" "$(nohup sh -c 'kill -HUP $$; echo alive')" "alive"
check "dd" "$(printf abcdefgh | dd bs=2 skip=1 count=2 2>/dev/null)" "cdef"
check "dd obs" "$(printf abcdefg | dd ibs=1 obs=3 conv=ucase status=noxfer 2>&1 | tr '\n' ' ')" "ABCDEFG7+0 records in 2+1 records out "
printf 0123456789 > /tmp/dd.out
printf XY | dd of=/tmp/dd.out bs=1 seek=4 conv=notrunc status=none
check "dd notrunc" "$(cat /tmp/dd.out)" "0123XY6789"
check "dd swab sync" "$(printf abc | dd bs=4 conv=swab,sync status=none | od -An -c | tr -s ' ')" " b a \\0 c"
rm -rf /tmp/inst && install -d -m 750 /tmp/inst/a/b
printf 'one\n' > /tmp/src1
install -m 640 /tmp/src1 /tmp/inst/a/b && install -m u=rx /tmp/src1 /tmp/inst/named
check "install" "$(cat /tmp/inst/a/b/src1) $(ls -l /tmp/inst/a/b/src1 | cut -c1-10) $(ls -l /tmp/inst/named | cut -c1-10) $(ls -ld /tmp/inst/a/b | cut -c1-10)" "one -rw-r----- -r-x------ drwxr-x---"
link /tmp/src1 /tmp/src2 && unlink /tmp/src1
check "link" "$(cat /tmp/src2) $(test -e /tmp/src1 || echo gone)" "one gone"
check "cal" "$(cal 2 2024 | tr '\n' '|')" "   February 2024|Su Mo Tu We Th Fr Sa|             1  2  3| 4  5  6  7  8  9 10|11 12 13 14 15 16 17|18 19 20 21 22 23 24|25 26 27 28 29||"
check "cal reform" "$(cal sep 1752 | sed -n 3,4p | tr '\n' '|')" "       1  2 14 15 16|17 18 19 20 21 22 23|"
check "cal monday" "$(cal -m 12 2026 | sed -n 2,3p | tr '\n' '|')" "Mo Tu We Th Fr Sa Su|    1  2  3  4  5  6|"
check "cal year" "$(cal 2025 | wc -l | tr -d ' ')" "34"
check "sha256" "$(sha256 -q -s abc)" "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
check "sha512sum" "$(printf abc | sha512sum | cut -c1-32)" "ddaf35a193617abacc417349ae204131"
printf abc > /tmp/abc && sha256 /tmp/abc > /tmp/sums && sha256sum /tmp/abc >> /tmp/sums
check "sha256 -c" "$(sha256 -c /tmp/sums | tr '\n' ' ')" "/tmp/abc: OK /tmp/abc: OK "
printf abd > /tmp/abc
check "sha256 mismatch" "$(sha256sum -c /tmp/sums; echo $?)" "/tmp/abc: FAILED
/tmp/abc: FAILED
2"
check "strings" "$(printf 'ab\001hello\000world wide\002x' | strings -t d | tr '\n' '|')" "      3 hello|      9 world wide|"
rm -f /tmp/xx*
printf '1\n2\nmark a\n3\nmark b\n4\n' > /tmp/parts
check "csplit" "$(cd /tmp && csplit parts 2 '/mark/' '{1}' | tr '\n' ' ')$(tr '\n' '|' < /tmp/xx02)" "2 2 9 9 mark a|3|"
check "csplit missing" "$(cd /tmp && rm -f xx* && csplit -s parts /none/ 2>/dev/null; echo $? $(ls /tmp | grep -c '^xx'))" "1 0"
check "getconf" "$(getconf PAGESIZE) $(getconf NAME_MAX /tmp) $(getconf PATH) $(getconf CLK_TCK)" "4096 255 /bin:/usr/bin 100"
check "pathchk" "$(pathchk -p 'a b' 2>/dev/null; echo $?) $(pathchk -P -- /ok/name; echo $?)" "1 0"
printf 'a\nb\nc\nd\ne\nf\ng\nh\n' > /tmp/p1
sed -e 's/^c$/C/' -e '/^g$/d' /tmp/p1 > /tmp/p2
(cd /tmp && diff -u p1 p2 > p.diff; cp p1 p3; patch -s p3 p.diff)
check "patch" "$(cmp /tmp/p2 /tmp/p3 && echo same)" "same"
(cd /tmp && patch -R -s p3 p.diff)
check "patch -R" "$(cmp /tmp/p1 /tmp/p3 && echo same)" "same"
(printf 'new\nlines\n'; cat /tmp/p1) > /tmp/p3
check "patch offset" "$(cd /tmp && patch -s p3 p.diff; tail -n +3 p3 | cmp - p2 && echo same)" "same"
printf 'x\ny\n' > /tmp/p3
check "patch reject" "$(cd /tmp && patch -s p3 p.diff >/dev/null 2>&1; echo $?; test -s p3.rej && echo saved)" "1
saved"
rm -rf /tmp/ptree && mkdir -p /tmp/ptree/d && printf 'old\n' > /tmp/ptree/d/gone
printf -- '--- /dev/null\n+++ b/d/made\n@@ -0,0 +1,2 @@\n+one\n+two\n\\ No newline at end of file\n--- a/d/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n--- a/x\n+++ b/../../escape\n@@ -0,0 +1 @@\n+bad\n' > /tmp/tree.diff
check "patch tree" "$(patch -s -p1 -d /tmp/ptree -i /tmp/tree.diff 2>/dev/null; cat /tmp/ptree/d/made; ls /tmp/ptree/d; test -e /escape || echo safe)" "one
twomade
safe"
check "printf --" "$(printf -- '-%s' a)" "-a"
check "test in a subshell" "$(cd /etc; test -s passwd && [ passwd -ef /etc/passwd ] && echo found)" "found"
check "test -t in a pipeline" "$(echo | { test -t 0; echo $?; })" "1"
printf 'x' > /tmp/n1; printf 'x\n' > /tmp/n2
check "diff newline" "$(diff -U0 /tmp/n1 /tmp/n2 | tail -n +3 | tr '\n' '|')" "@@ -1 +1 @@|-x|\\ No newline at end of file|+x|"
check "ping" "$(ping -c 2 -i 0.01 127.0.0.1 | grep -c 'bytes from 127.0.0.1: icmp_seq=')" "2"
check "ping six" "$(ping -q -c 1 ::1 | grep -c ' 0.0% packet loss')" "1"
check "ifconfig" "$(ifconfig lo0 | grep -c -e 'UP,LOOPBACK' -e 'inet 127.0.0.1/8' -e 'inet6 ::1/128')" "3"
check "ifconfig missing" "$(ifconfig none0 2>&1; echo $?)" "ifconfig: interface none0 does not exist
1"
f=/tmp/vi.txt
v() { printf "$1" > $f; printf "$2" | vi $f 2>/tmp/vi.err; r=$(cat $f | tr '\n' '|'); [ "$r" = "$3" ] || { echo "hxutils-test: vi [$2] on [$1]: got [$r] want [$3] $(cat /tmp/vi.err)"; failed=1; }; }
e() { printf "$1" > $f; printf "$2\nw!\nq!\n" | ex -s $f >/tmp/vi.out 2>/tmp/vi.err; r="$(tr '\n' '|' < $f)#$(tr '\n' '|' < /tmp/vi.out)"; [ "$r" = "$3" ] || { echo "hxutils-test: ex [$2] on [$1]: got [$r] want [$3] $(cat /tmp/vi.err)"; failed=1; }; }
v 'one two three\n' 'dw:wq\r' 'two three|'
v 'one two three\n' 'wcwTWO\033:wq\r' 'one TWO three|'
v 'one two three\n' 'wcwX\033w.ZZ' 'one X X|'
v 'one two three\n' '$x:wq\r' 'one two thre|'
v 'a\nb\nc\nd\n' 'jddp:wq\r' 'a|c|b|d|'
v 'a\nb\nc\nd\n' '2ddGp:wq\r' 'c|d|a|b|'
v 'a\nb\n' 'ofirst\rsecond\033:wq\r' 'a|first|second|b|'
v 'a b\n' '3ix\033:wq\r' 'xxxa b|'
v 'a b\n' 'ddu:wq\r' 'a b|'
v 'a\nb\nc\n' 'dddduu:wq\r' 'a|b|c|'
v 'a\nb\nc\n' 'dduu\022:wq\r' 'b|c|'
v 'f(a, b(c), d)\n' 'fad%%:wq\r' 'f(, d)|'
v 'f(a, b(c), d) x\n' 'ld%%:wq\r' 'f x|'
v 'alpha beta\nalpha gamma\n' '/gam\rdwx:wq\r' 'alpha beta|alpha|'
v 'x y z\n' 'yyP3p:wq\r' 'x y z|x y z|x y z|x y z|x y z|'
v 'hello\n' 'xp~:wq\r' 'eHllo|'
v 'a\nb\nc\n' 'JJ:wq\r' 'a b c|'
v 'a\n\tb\n' '>>j>>:wq\r' '	a|		b|'
v 'one two\nthree\n' 'wDjA!\033:wq\r' 'one |three!|'
v 'abc abc\n' 'fbrX;.:wq\r' 'aXc aXc|'
v 'abcdef\n' 'lRXY\177Z\033:wq\r' 'aXZdef|'
v 'p1\np1\n\np2\np2\n' 'd}:wq\r' '|p2|p2|'
v 'a b\nc d\n' 'wdw:wq\r' 'a |c d|'
v 'a b\n' 'x"ayyj"aP:%%s/b/B/\r:wq\r' ' B| B|'
v 'привіт світ\n' 'xwrСx:wq\r' 'ривіт віт|'
v 'c\nb\na\n' '1G!Gsort\r:wq\r' 'a|b|c|'
v 'a\nb\n' 'maj'"'"'ax:q!\r' 'a|b|'
v 'x\n' 'Oa\033jddu:wq\r' 'a|x|'
v 'a.b.c\n' 'lcf.-\033:wq\r' 'a-c|'
v 'a a a\n' '2x3.:wq\r' '|'
v 'abc\n' 'xZQ' 'abc|'
v 'w1 w2\nw3\n' 'dGihey\033:wq\r' 'hey|'
v 'one\n' 'cclast\033:x\r' 'last|'
v 'if (x) {\n}\n' '$%%x:wq\r' 'if (x) {||'
v 'tab\n' '3l:s/tab/a\\nb/\r:wq\r' 'a|b|'
e 'a\nb\nc\n' '1,2p\n$d' 'a|b|#a|b|'
e 'a1\nb1\nc2\n' 'g/1/s//X/' 'aX|bX|c2|#'
e 'a\nb\nc\n' 'g/./m0' 'c|b|a|#'
e 'a\nb\nc\nd\n' 'v/[bc]/d' 'b|c|#'
e 'a\nb\n' '1a\nx\ny\n.' 'a|x|y|b|#'
e 'aaa\n' 's/a/b/2' 'aba|#'
e 'foo bar\n' 's/\\(foo\\) \\(bar\\)/\\2 \\1&/' 'bar foofoo bar|#'
e 'a\nb\nc\nd\n' '2,3t$\n1m2' 'b|a|c|d|b|c|#'
e 'a\nb\nc\n' '$=\n/b/=\n1,2j' 'a b|c|#3|2|'
e 'a\tb\n' 'l' 'a	b|#a^Ib$|'
e 'x\nx\nx\n' '%%s/x/y/g|2d' 'y|y|#'
e 'b\na\n' '%%!sort' 'a|b|#'
e 'a\nb\nc\n' 'g/b/d\nu' 'a|b|c|#'
e 'a/b\n' 's/\\//-/' 'a-b|#'
e 'abc\n' 's/x*/-/g' '-a-b-c-|#'
e '' '0a\nnew\n.' 'new|#'
mkdir -p /tmp/confined/inner
echo word > /tmp/confined/inner/file
check "confined find" "$(find /tmp/confined -name file)" "/tmp/confined/inner/file"
check "confined find exec" "$(find /tmp/confined -name file -exec cat {} \;)" "word"
check "confined xargs" "$(echo /tmp/confined/inner/file | xargs cat)" "word"
check "confined awk pipe" "$(echo 2 | awk '{ print $1 | "cat" }')" "2"
check "confined mkfifo" "$(mkfifo /tmp/confined/pipe && test -p /tmp/confined/pipe && echo made)" "made"
check "confined logger" "$(logger confined; echo $?)" "0"
check "confined uptime" "$(uptime | cut -d' ' -f1)" "up"
check "confined uptime load" "$(uptime | grep -c 'load averages')" "1"
check "confined sysctl" "$(sysctl kern.ostype | cut -d: -f1)" "kern.ostype"
check "confined sysctl list" "$(sysctl -a >/dev/null 2>&1; echo $?)" "0"
check "confined df" "$(df / >/dev/null 2>&1; echo $?)" "0"
check "confined date" "$(date +%Y | grep -cE '^[0-9]{4}$')" "1"
check "confined tty" "$(tty </dev/null)" "not a tty"
check "confined time" "$(time true 2>/dev/null; echo $?)" "0"
find /tmp/confined -type p -exec rm {} \;
check "confined find rm" "$(find /tmp/confined -type p)" ""
rm -r /tmp/confined
if [ $failed = 0 ]; then echo "hxutils-test: PASS"; else echo "hxutils-test: FAIL"; fi
