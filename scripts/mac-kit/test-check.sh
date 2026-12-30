#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Runs the tests of check.sh on Linux: with stand-ins for bcm and for macOS's programs that tell the truth, then one lie
# at a time. Compiles nothing, makes no image, mounts nothing; small enough to need no lock.
# usage: scripts/mac-kit/test-check.sh
#        (KIT_BASH: the bash that runs check.sh, to try an old one; macOS has 3.2)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
[[ $# -eq 0 ]] || { echo "usage: scripts/mac-kit/test-check.sh" >&2; exit 2; }
# shellcheck source=scripts/lib.sh
. "$ROOT/scripts/lib.sh"
[[ "$(uname -s)" = Linux ]] || die "on a Mac the kit itself is the test"
KIT_BASH=${KIT_BASH:-/bin/bash}
renice -n 19 -p $$ > /dev/null

WORK=$(mktemp -d "$TMPDIR/test-check.XXXXXX")
clean_up() {
  local pid
  for pid in $(jobs -p); do kill -TERM -- "-$pid" 2> /dev/null || true; done # check.sh then ends its own
  wait
  chmod -R u+rwx "${WORK:?}" # the stand-in's mounts are folders without write permission
  rm -rf "${WORK:?}"
}
trap clean_up EXIT

# The stand-ins

mkdir -p "$WORK/fake" "$WORK/kit/samples"
export FAKE_TRUTH=$WORK/truth
stand_in() {
  { echo '#!/bin/bash'; cat; } > "$1"
  chmod +x "$1"
}
# shellcheck disable=SC2016 # the stand-ins expand these
{
  stand_in "$WORK/fake/uname" <<< 'if [[ "$1" = -s ]]; then echo "${FAKE_SYSTEM:-Darwin}"; else echo x86_64; fi'
  stand_in "$WORK/fake/sw_vers" <<< 'if [[ "$1" = -productVersion ]]; then echo "${FAKE_MACOS:-14.4}"; else echo 23E214; fi'
  stand_in "$WORK/fake/sysctl" <<< '[[ "$2" != sysctl.proc_translated ]] || exit 1; echo "a stand-in"'
  stand_in "$WORK/fake/csrutil" <<< 'echo "a stand-in"'
  stand_in "$WORK/fake/xattr" <<< '[[ -n "${FAKE_MARK:-}" ]]'
  stand_in "$WORK/fake/mount" <<< 'cat "$FAKE_STATE"'
}
# Empties the folder that the stand-in for bcm has filled, and only one in a run of these tests
stand_in "$WORK/fake/umount" << 'END'
set -euo pipefail
at=$(sed 's/.* on \(.*\) (.*/\1/' "$FAKE_STATE")
[[ "$at" = "${FAKE_TRUTH%/*}"/runs/*/at ]] || exit 1
chmod -R u+w "${at:?}"
find "${at:?}" -mindepth 1 -delete
: > "$FAKE_STATE"
END
# One lie for the sample `sound`, or for the one that FAKE_NAME names
stand_in "$WORK/kit/bcm" << 'END'
command=$1
[[ "$command" != version ]] || { echo "bcm 0 (a stand-in)"; exit 0; }
shift
[[ "$1" != -R ]] || shift
image=$1
name=$(basename "$image" .img)
truth=$FAKE_TRUTH/$name
read -r list export mount < "$FAKE_TRUTH/$name.codes"
lie=''
[[ "$name" != "${FAKE_NAME:-sound}" ]] || lie=${FAKE_LIE:-}
damaged() { [[ "$name" != damaged || "$lie" = unnamed ]] || echo "bcm: not read: /ghost: a stand-in" >&2; }
[[ "$lie" != "$command-hang" ]] || { sleep 300 & wait; }
[[ "$lie" != "$command-crash" ]] || kill -SEGV $$
[[ "$lie" != "$command-code" ]] || { echo "in $HOME/x and $PWD, $(id -un) at $(hostname -s)" >&2; exit 9; }
[[ "$lie" != "$command-zero" ]] || exit 0
[[ "$lie" != "$command-image" ]] || echo x >> "$image"
case "$command" in
  show-super | list)
    cat "$FAKE_TRUTH/$name.$command"
    [[ "$lie" != "$command-answer" ]] || echo "one line more"
    [[ "$command" = list ]] || exit 0
    damaged
    exit "$list"
    ;;
  cat)
    if [[ "$2" = /ghost ]]; then
      damaged
      [[ "$lie" != cat-data ]] || echo data
      exit 6
    fi
    cat "$truth$2"
    [[ "$lie" != cat-answer ]] || echo x
    ;;
  export)
    cp -a "$truth/." "$2"
    mkdir "$2/lost+found"
    [[ "$export" = 0 ]] || echo "a list" > "$2/bcm-skipped.txt"
    if [[ "$name" = names ]]; then
      mv "$2/hello.txt" "$2/hello (2).txt"
      printf '%s\n' "there already: /x: left as it is" "other name: /hello.txt -> hello (2).txt" > "$2/bcm-skipped.txt"
    fi
    [[ "$lie" != export-unlisted ]] || rm "$2/bcm-skipped.txt"
    [[ "$lie" != export-name ]] || mv "$2/hello (2).txt" "$2/hello (3).txt"
    [[ "$lie" != export-answer ]] || echo x >> "$2/hello.txt"
    [[ "$lie" != export-missing ]] || rm "$2/hello.txt"
    damaged
    exit "$export"
    ;;
  mount)
    at=$2
    cp -a "$truth/." "$at"
    [[ "$name" != damaged ]] || { echo x > "$at/ghost"; chmod 0 "$at/ghost"; }
    [[ "$lie" != mount-answer ]] || echo x >> "$at/hello.txt"
    [[ "$lie" = mount-writable ]] || chmod -R a-w "$at"
    echo "<socket>:/ on $at (nfs, read-only)" > "$FAKE_STATE"
    end() {
      [[ "$lie" = mount-stays ]] || "$BCM_KIT_TEST_PATH/umount"
      exit "$mount"
    }
    if [[ "$lie" = mount-endless ]]; then trap '' INT; else trap end INT; fi
    echo "mounted at $at"
    while :; do sleep 0.05; done
    ;;
esac
END

# The samples: what check.sh must find is written here by hand, not made with its own functions.
sum() { shasum -a 256 < "$1" | cut -d ' ' -f 1; }
sample() {
  local name=$1 truth=$WORK/truth/$1 want=$WORK/kit/samples/$1
  mkdir -p "$truth/folder" "$want"
  printf 'hello\n' > "$truth/hello.txt"
  printf 'odd\n' > "$truth/folder/"$'two\nlines \xc3\xa9'
  ln -s ../hello.txt "$truth/folder/link"
  echo "an image: $name" > "$WORK/image"
  gzip -c "$WORK/image" > "$want.img.gz"
  sum "$WORK/image" > "$want/sha256"
  echo "$2 $3 $4" > "$want/codes"
  cp "$want/codes" "$WORK/truth/$name.codes"
  echo "the superblock of $name" > "$want/show-super"
  echo "the list of $name" > "$want/list"
  cp "$want/show-super" "$WORK/truth/$name.show-super"
  cp "$want/list" "$WORK/truth/$name.list"
  echo "$(sum "$truth/hello.txt") /hello.txt" > "$want/cat"
  : > "$want/refused"
  printf '%s\n' "d ./folder" "f $(sum "$truth/hello.txt") ./hello.txt" \
    "f $(printf 'odd\n' | shasum -a 256 | cut -d ' ' -f 1) ./folder/two\\nlines "$'\xc3\xa9' \
    "l ./folder/link -> ../hello.txt" | LC_ALL=C sort > "$want/export-case"
  echo "for a disk that ignores case, which Linux has not" > "$want/export"
  cp "$want/export-case" "$want/mount"
  : > "$want/names-case"
  echo "for a disk that ignores case, which Linux has not" > "$want/names"
}
sample sound 0 0 0
sample names 0 0 0
sed '/^f/s|\./hello\.txt$|./hello (2).txt|' "$WORK/kit/samples/names/mount" | LC_ALL=C sort > "$WORK/kit/samples/names/export-case"
echo "other name: /hello.txt -> hello (2).txt" > "$WORK/kit/samples/names/names-case"
sample damaged 6 6 6
echo /ghost > "$WORK/kit/samples/damaged/refused"
echo "f unreadable ./ghost" | LC_ALL=C sort -o "$WORK/kit/samples/damaged/mount" - "$WORK/kit/samples/damaged/mount"
cp "$ROOT/scripts/mac-kit/check.sh" "$WORK/kit"

# run DIR [NAME=VALUE...]: check.sh in a kit of its own, whose path has a space; its exit code goes to DIR/code. With
# job control, as Ctrl-C would be ignored in the background otherwise.
run() {
  local dir=$WORK/runs/$1
  shift
  mkdir -p "$dir/home"
  cp -r "$WORK/kit" "$dir/my kit"
  : > "$dir/state"
  set -m
  (
    code=0
    trap : INT TERM # so that it lives to write the code
    env FAKE_STATE="$dir/state" HOME="$dir/home" BCM_KIT_TEST_PATH="$WORK/fake" BCM_KIT_TEST_LIMIT=30 "$@" \
      "$KIT_BASH" "$dir/my kit/check.sh" > "$dir/output" 2>&1 || code=$?
    echo "$code" > "$dir/code"
  ) &
  set +m
}

PROBLEMS=0
problem() {
  PROBLEMS=$((PROBLEMS + 1))
  echo "test-check: $1: $2" >&2
  sed 's/^/    /' "$WORK/runs/$1/output" >&2
}
# found DIR CODE TEXT: that the run ended with CODE, said TEXT, and left nothing but its result file, if it has one
found() {
  local dir=$WORK/runs/$1 result left
  [[ "$(cat "$dir/code")" = "$2" ]] || problem "$1" "exit code $(cat "$dir/code"), not $2"
  grep -qF -- "$3" "$dir/output" || problem "$1" "it does not say: $3"
  left=$(find "$dir/my kit" -maxdepth 1 -name 'work.*')
  [[ -z "$left" ]] || problem "$1" "it left $left"
  [[ ! -s "$dir/state" ]] || problem "$1" "it left a mount"
  result=$(find "$dir/my kit" -maxdepth 1 -name 'bcm-result-*.txt')
  if [[ "$2" = 2 ]]; then
    [[ -z "$result" ]] || problem "$1" "it refused, and yet wrote a result"
  elif [[ ! -f "$result" ]]; then
    problem "$1" "no result file, or several"
  elif [[ "$2" = 1 ]] && ! grep -q '^RESULT: FAILED$' "$result"; then
    problem "$1" "the result file does not say FAILED"
  fi
}

# Each lie, and the line that has to tell it
LIES=(
  "show-super-answer|FAILED  sound: show-super: not as expected"
  "list-answer|FAILED  sound: list: not as expected"
  "list-code|FAILED  sound: list: exit code 9, not 0"
  "list-crash|FAILED  sound: list: exit code 139, not 0"
  "cat-answer|FAILED  sound: cat /hello.txt: other content"
  "cat-image|FAILED  sound: THE IMAGE CHANGED"
  "export-answer|FAILED  sound: export, every file: not as expected"
  "export-missing|FAILED  sound: export, every file: not as expected"
  "mount-code|FAILED  sound: mount: it ended with exit code 9"
  "mount-answer|FAILED  sound: mounted: every file: not as expected"
  "mount-writable|FAILED  sound: mounted: this was NOT refused: a new file"
  "mount-stays|FAILED  sound: unmount: it is still mounted"
  "names:export-unlisted|FAILED  names: export, other names: not as expected"
  "names:export-name|FAILED  names: export, every file: not as expected"
  "damaged:list-zero|FAILED  damaged: list: exit code 0, not 6"
  "damaged:cat-zero|FAILED  damaged: cat of the damaged file: exit code 0, not 6"
  "damaged:cat-data|FAILED  damaged: cat of the damaged file gave data"
  "damaged:unnamed|FAILED  damaged: export does not name the damaged file"
)
HANGS=(
  "list-hang|FAILED  sound: list: no end after 6 seconds"
  "mount-hang|FAILED  sound: mount: not ready after 6 seconds"
  "mount-endless|FAILED  sound: unmount: bcm did not end after 6 seconds"
)

run truth
for lie in "${LIES[@]}" "${HANGS[@]}"; do
  what=${lie%%|*} limit=30
  case "$what" in
    *-hang | *-endless) limit=6 ;;
  esac
  name=sound
  [[ "$what" != *:* ]] || name=${what%%:*}
  # Four at a time
  while [[ "$(jobs -pr | wc -l)" -ge 4 ]]; do sleep 0.1; done
  run "$what" FAKE_LIE="${what#*:}" FAKE_NAME="$name" BCM_KIT_TEST_LIMIT="$limit"
done
run old FAKE_MACOS=14.3.1
run linux FAKE_SYSTEM=Linux
run marked FAKE_MARK=1
# Ctrl-C, which a terminal sends to the whole group, during a step that hangs
run stopped FAKE_LIE=list-hang
stopped=$!
end=$((SECONDS + 60))
until grep -qF 'sound: show-super' "$WORK/runs/stopped/output" 2> /dev/null; do
  [[ $SECONDS -lt $end ]] || die "FAILED: stopped: the first step did not end"
  sleep 0.1
done
sleep 1
kill -INT -- "-$stopped"
wait

found truth 0 "RESULT: OK"
for lie in "${LIES[@]}" "${HANGS[@]}"; do
  found "${lie%%|*}" 1 "${lie#*|}"
  # It goes on after a failure
  [[ "$lie" = damaged:* ]] || grep -qF 'OK      damaged: unmount' "$WORK/runs/${lie%%|*}/output" ||
    problem "${lie%%|*}" "the other samples were not tried"
done
found old 2 "needs macOS 14.4"
found linux 2 "it is for a Mac"
found marked 2 "xattr -dr com.apple.quarantine"
found stopped 130 "RESULT: STOPPED before the end"
# What list-code said has the home folder, the user and the computer in it
result=$(cat "$WORK/runs/list-code/my kit/"bcm-result-*.txt)
grep -qF 'in (home)/x and ' <<< "$result" || problem list-code "the home folder is not taken out"
! grep -qwF -e "$(id -un)" -e "$(hostname -s)" <<< "$result" || problem list-code "a name is in the result"
# Not one of the stand-ins may still run
! pgrep -f "$WORK/runs" > /dev/null || problem truth "a process is left: $(pgrep -fl "$WORK/runs")"

[[ $PROBLEMS -eq 0 ]] || die "FAILED: $PROBLEMS problems"
echo "test-check: ok: the truth, $((${#LIES[@]} + ${#HANGS[@]})) lies, 3 refusals and Ctrl-C"
