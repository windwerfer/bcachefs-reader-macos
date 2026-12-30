#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Part of the kit for a Mac without developer tools (scripts/mac-kit/build.sh); GUIDE.txt says how to use it. Tries the
# bcm beside it on the sample images beside it, against the answers known from Linux, and mounts them. Goes on after a
# failure; exit code 1 if anything failed, 2 if it could not start. Everything it finds is in one file beside it,
# bcm-result-DATE.txt, without the names of the user and the computer. Reads no disk, needs no administrator, writes
# only in its own folder. Works with macOS's bash 3.2 and with what every Mac has: no python3, git or xcrun, which
# would offer to install Apple's developer tools.
# usage: ./check.sh
#        (for its tests: BCM_KIT_TEST_PATH, a folder with stand-ins for macOS's programs; BCM_KIT_TEST_LIMIT, the seconds
#        one step may take, 60 by default)
set -euo pipefail
unset CDPATH
export LC_ALL=C
export PATH=${BCM_KIT_TEST_PATH:+$BCM_KIT_TEST_PATH:}/usr/bin:/bin:/usr/sbin:/sbin
LIMIT=${BCM_KIT_TEST_LIMIT:-60}
SAMPLES=(sound names damaged)
KIT=$(cd "$(dirname "$0")" && pwd -P)
BCM=$KIT/bcm

refuse() {
  printf 'This test cannot start: %s\n' "$*" >&2
  exit 2
}

[[ $# -eq 0 ]] || refuse "check.sh takes no arguments."
[[ "$(uname -s)" = Darwin ]] || refuse "it is for a Mac, and this is another system."
MACOS=$(sw_vers -productVersion)
IFS=. read -r major minor _ <<< "$MACOS.0"
[[ "$major" -gt 14 || ("$major" -eq 14 && "$minor" -ge 4) ]] ||
  refuse "this Mac has macOS $MACOS, and bcm needs macOS 14.4 or newer."
[[ "$(id -u)" -ne 0 ]] || refuse "please start it without sudo; it needs no administrator."
[[ -x "$BCM" ]] || refuse "there is no program bcm beside check.sh. Please unpack the kit again."
for name in "${SAMPLES[@]}"; do
  [[ -f "$KIT/samples/$name.img.gz" && -f "$KIT/samples/$name/codes" ]] ||
    refuse "the sample \"$name\" is missing. Please unpack the kit again."
done
if xattr -p com.apple.quarantine "$BCM" > /dev/null 2>&1; then
  refuse "macOS has marked this folder as downloaded and would not let bcm run. This takes the mark off this folder only:
  xattr -dr com.apple.quarantine \"$KIT\"
Then start check.sh again."
fi
WORK=$(mktemp -d "$KIT/work.XXXXXX") || refuse "it cannot write into its own folder, $KIT."

AT=$WORK/at # where the samples are mounted
OUT=$WORK/out
ERR=$WORK/err
LOG=$WORK/mount.log # what the last server said
RESULT=$KIT/bcm-result-$(date +%Y%m%d-%H%M%S).txt
STATUS=0  # of the last step: its exit code, or "hang"
JOB=''    # the step that runs
SERVER='' # the bcm mount that runs
SKIP=''   # set when the rest of the sample cannot be tried: a step hung
STOPPED='' # set by Ctrl-C
PASSED=0
FAILED=0
NEWLINE=$'\n'
NEWLINE_SHOWN='\n'

# The socket of bcm mount goes into its temporary folder: ours, unless its path is too long for a socket (103 bytes, of
# which bcm's part is 25) or has a character that mount_nfs does not take.
if [[ ${#WORK} -le 78 && "$WORK" != *[,:\<\>]* ]]; then export TMPDIR=$WORK; fi

# hide: its input without the paths, the user and the computer that could tell whose Mac this is, and without control
# characters.
hide() {
  tr -d '\000-\010\013-\037\177' |
    HIDE_KIT=$KIT HIDE_HOME=${HOME:-} HIDE_USER=$(id -un) HIDE_HOST=$(hostname -s 2> /dev/null || true) awk '
      function swap(s, what, by, whole,   out, at, before, after, put) {
        if (what == "") return s
        out = ""
        while ((at = index(s, what)) > 0) {
          before = at > 1 ? substr(s, at - 1, 1) : ""
          after = substr(s, at + length(what), 1)
          if (whole && (before ~ /[A-Za-z0-9]/ || after ~ /[A-Za-z0-9]/)) put = what; else put = by
          out = out substr(s, 1, at - 1) put
          s = substr(s, at + length(what))
        }
        return out s
      }
      {
        $0 = swap($0, ENVIRON["HIDE_KIT"], "(kit)", 0)
        $0 = swap($0, ENVIRON["HIDE_HOME"], "(home)", 0)
        $0 = swap($0, ENVIRON["HIDE_USER"], "(user)", 1)
        print swap($0, ENVIRON["HIDE_HOST"], "(computer)", 1)
      }'
}

say() { printf '%s\n' "$*" | tee -a "$RESULT"; }
ok() {
  PASSED=$((PASSED + 1))
  say "OK      $*"
}
# failed WHAT [FILE]: and the end of FILE, which has more
failed() {
  FAILED=$((FAILED + 1))
  say "FAILED  $1"
  [[ $# -lt 2 ]] || tail -n 12 "$2" | cut -c 1-300 | hide | sed 's/^/          /' | tee -a "$RESULT"
}

# stop_job: ends the running step with all it started. It is not waited for: what hangs in the kernel does not end.
stop_job() {
  disown "$JOB" 2> /dev/null || true
  kill -KILL -- "-$JOB" 2> /dev/null || true
  JOB=''
}

# limited OUT ERR COMMAND...: runs it, sets STATUS. In a process group of its own, so that all of it can be stopped.
limited() {
  local out=$1 err=$2 end=$((SECONDS + LIMIT))
  shift 2
  STATUS=0
  set -m
  "$@" < /dev/null > "$out" 2> "$err" &
  JOB=$!
  set +m
  while kill -0 "$JOB" 2> /dev/null; do
    if [[ $SECONDS -ge $end ]]; then
      stop_job
      STATUS=hang
      return 0
    fi
    sleep 0.05
  done
  wait "$JOB" 2> /dev/null || STATUS=$?
  JOB=''
}

# ended WHAT CODE: whether the last step ended with this exit code; it has failed if not.
ended() {
  [[ "$STATUS" != "$2" ]] || return 0
  if [[ "$STATUS" = hang ]]; then
    SKIP=1
    failed "$1: no end after $LIMIT seconds, stopped" "$ERR"
  else
    failed "$1: exit code $STATUS, not $2" "$ERR"
  fi
  return 1
}

# same WHAT EXPECTED: whether the last step wrote what the file EXPECTED has
same() {
  if cmp -s "$2" "$OUT"; then
    ok "$1"
  else
    diff "$2" "$OUT" > "$WORK/diff" || true
    failed "$1: not as expected (<: expected, >: found)" "$WORK/diff"
  fi
}

# names_refused WHAT: whether the last step named each file that cannot be read
names_refused() {
  local path
  while IFS= read -r path; do
    if grep -qF "not read: $path" "$ERR"; then
      ok "$1 names the damaged file"
    else
      failed "$1 does not name the damaged file" "$ERR"
    fi
  done < "$WANT/refused"
}

# tree FOLDER: each entry in it, with the sha256 of files and the target of links, sorted. Without what is not of the
# sample: the folder lost+found, and bcm's list of what an export left out.
# shellcheck disable=SC2317 # called through limited()
tree() {
  cd "$1" || return 1
  local path shown sum
  find . -mindepth 1 \( -path ./lost+found -o -path './bcm-skipped*.txt' \) -prune -o -mindepth 1 -print0 |
    while IFS= read -r -d '' path; do
      shown=${path//$NEWLINE/$NEWLINE_SHOWN}
      if [[ -L "$path" ]]; then
        printf 'l %s -> %s\n' "$shown" "$(readlink "$path")"
      elif [[ -d "$path" ]]; then
        printf 'd %s\n' "$shown"
      elif [[ -f "$path" ]]; then
        sum=$(shasum -a 256 < "$path") || sum=unreadable
        printf 'f %s %s\n' "${sum%% *}" "$shown"
      else
        printf '? %s\n' "$shown"
      fi
    done | sort
}

# other_names FOLDER: what has another name in this export than in the image, by bcm's list, sorted
# shellcheck disable=SC2317 # called through limited()
other_names() {
  local list
  for list in "$1"/bcm-skipped*.txt; do
    [[ ! -e "$list" ]] || sed -n '/^other name: /p' "$list"
  done | sort
}

# shellcheck disable=SC2317 # called through limited()
digest() { shasum -a 256 < "$1"; }

# unchanged WHEN: that the image is still the one of the kit
unchanged() {
  limited "$OUT" "$ERR" digest "$IMAGE"
  ended "$NAME: the image after $1" 0 || return 0
  if [[ "$(cut -d ' ' -f 1 "$OUT")" = "$(cat "$WANT/sha256")" ]]; then
    ok "$NAME: the image is unchanged after $1"
  else
    failed "$NAME: THE IMAGE CHANGED: $1"
  fi
}

# The steps of one sample: the image IMAGE, called NAME, the expected answers in WANT.

unpacked() {
  limited "$IMAGE" "$ERR" gunzip -c "$KIT/samples/$NAME.img.gz"
  ended "$NAME: unpack the image" 0 || { SKIP=1; return 0; }
  unchanged unpacking
}

superblock() {
  limited "$OUT" "$ERR" "$BCM" show-super "$IMAGE"
  ended "$NAME: show-super" 0 || return 0
  same "$NAME: show-super" "$WANT/show-super"
}

listed() {
  limited "$OUT" "$ERR" "$BCM" list -R "$IMAGE"
  ended "$NAME: list" "$LIST_CODE" || return 0
  same "$NAME: list" "$WANT/list"
  names_refused "$NAME: list"
}

files_read() {
  local sha path right=0 all=0
  while read -r sha path; do
    all=$((all + 1))
    limited "$WORK/cat" "$ERR" "$BCM" cat "$IMAGE" "$path"
    ended "$NAME: cat $path" 0 || { [[ -z "$SKIP" ]] || return 0; continue; }
    limited "$OUT" "$ERR" digest "$WORK/cat"
    ended "$NAME: the content of $path" 0 || return 0
    if [[ "$(cut -d ' ' -f 1 "$OUT")" = "$sha" ]]; then
      right=$((right + 1))
    else
      failed "$NAME: cat $path: other content"
    fi
  done < "$WANT/cat"
  if [[ $right -eq $all ]]; then ok "$NAME: cat, $all files"; fi
  while IFS= read -r path; do
    limited "$WORK/cat" "$ERR" "$BCM" cat "$IMAGE" "$path"
    ended "$NAME: cat of the damaged file" 6 || return 0
    if [[ -s "$WORK/cat" ]]; then
      failed "$NAME: cat of the damaged file gave data"
    else
      ok "$NAME: cat refuses the damaged file, exit code 6"
    fi
  done < "$WANT/refused"
}

exported() {
  local to=$WORK/export case=''
  # On a disk that tells README from Readme fewer names are changed.
  [[ -z "$HEEDS_CASE" ]] || case=-case
  mkdir "$to"
  limited "$OUT" "$ERR" "$BCM" export "$IMAGE" "$to"
  if ended "$NAME: export" "$EXPORT_CODE"; then
    names_refused "$NAME: export"
    limited "$OUT" "$ERR" tree "$to"
    if ended "$NAME: read the exported files" 0; then same "$NAME: export, every file" "$WANT/export$case"; fi
    limited "$OUT" "$ERR" other_names "$to"
    if ended "$NAME: read the list of the export" 0; then same "$NAME: export, other names" "$WANT/names$case"; fi
  fi
  remove "$to"
}

# remove FOLDER: also with folders in it that may not be written to
remove() {
  find "${1:?}" -type d -exec chmod u+rwx {} \; 2> /dev/null || true
  rm -rf "${1:?}"
}

# shellcheck disable=SC2317 # called through limited()
append() { echo x >> "$1"; }

# try_change WHAT COMMAND...: that a change of the mounted sample fails; counts it in REFUSED
try_change() {
  local what=$1
  shift
  [[ -z "$SKIP" ]] || return 0
  limited "$OUT" "$ERR" "$@"
  case "$STATUS" in
    0) failed "$NAME: mounted: this was NOT refused: $what" ;;
    hang) ended "$NAME: mounted: $what" 1 || true ;;
    *) REFUSED=$((REFUSED + 1)) ;;
  esac
}

writes_refused() {
  REFUSED=0
  try_change "a new file" touch "$AT/new"
  try_change "a new folder" mkdir "$AT/new"
  try_change "more text in a file" append "$AT/hello.txt"
  try_change "another name for a file" mv "$AT/hello.txt" "$AT/new"
  try_change "a file deleted" rm -f "$AT/hello.txt"
  if [[ $REFUSED -eq 5 ]]; then ok "$NAME: mounted: writing is refused ($(tail -n 1 "$ERR" | sed 's/.*: //'))"; fi
}

# is_mounted: also if macOS does not tell. Sets STATUS.
is_mounted() {
  limited "$WORK/mounts" "$ERR" mount
  [[ "$STATUS" = 0 ]] || return 0
  grep -qF "$AT (" "$WORK/mounts"
}

# server_ended: whether bcm mount ends by itself within the limit; STATUS is its exit code then.
server_ended() {
  local end=$((SECONDS + LIMIT))
  while kill -0 "$SERVER" 2> /dev/null; do
    [[ $SECONDS -lt $end ]] || return 1
    sleep 0.05
  done
  STATUS=0
  wait "$SERVER" 2> /dev/null || STATUS=$?
  SERVER=''
}

mounted() {
  local end=$((SECONDS + LIMIT)) code
  mkdir -p "$AT"
  set -m
  "$BCM" mount "$IMAGE" "$AT" < /dev/null > "$LOG" 2>&1 &
  SERVER=$!
  set +m
  until grep -qF 'mounted at' "$LOG"; do
    if ! kill -0 "$SERVER" 2> /dev/null; then
      server_ended
      failed "$NAME: mount: it ended with exit code $STATUS" "$LOG"
      unmount_by_force
      return 0
    elif [[ $SECONDS -ge $end ]]; then
      SKIP=1
      failed "$NAME: mount: not ready after $LIMIT seconds" "$LOG"
      unmount_by_force
      return 0
    fi
    sleep 0.05
  done
  if is_mounted; then ok "$NAME: mount"; else failed "$NAME: mount: macOS does not show it" "$LOG"; fi

  limited "$OUT" "$ERR" tree "$AT"
  if ended "$NAME: mounted: read every file" 0; then same "$NAME: mounted: every file" "$WANT/mount"; fi
  if [[ -z "$SKIP" && "$NAME" = sound ]]; then writes_refused; fi

  kill -INT "$SERVER" 2> /dev/null || true
  if ! server_ended; then
    SKIP=1
    failed "$NAME: unmount: bcm did not end after $LIMIT seconds" "$LOG"
  else
    code=$STATUS
    if [[ "$code" != "$MOUNT_CODE" ]]; then
      failed "$NAME: unmount: exit code $code, not $MOUNT_CODE" "$LOG"
    elif is_mounted; then
      failed "$NAME: unmount: it is still mounted" "$LOG"
    else
      ok "$NAME: unmount"
    fi
  fi
  unmount_by_force
  unchanged mounting
}

# unmount_by_force: whatever is left of a mount, and its server
unmount_by_force() {
  if is_mounted; then limited "$OUT" "$ERR" umount -f "$AT"; fi
  if [[ -n "$SERVER" ]]; then
    disown "$SERVER" 2> /dev/null || true
    kill -KILL -- "-$SERVER" 2> /dev/null || true
    SERVER=''
  fi
}

# clean_up: no mount and no folder of ours is left, or it says so. Never deletes below a mount.
clean_up() {
  trap - EXIT
  trap : INT TERM HUP
  [[ -z "$JOB" ]] || stop_job
  if [[ -n "$SERVER" ]]; then
    kill -INT "$SERVER" 2> /dev/null || true
    LIMIT=15
    server_ended || true
  fi
  unmount_by_force
  if is_mounted; then
    failed "a sample is still mounted. Please restart the Mac, then delete the kit."
  else
    remove "$WORK"
  fi
}

# finish: the last lines, and the exit code
finish() {
  clean_up
  say ""
  say "$PASSED OK, $FAILED FAILED, $SECONDS seconds"
  if [[ -n "$STOPPED" ]]; then
    say "RESULT: STOPPED before the end"
  elif [[ $FAILED -gt 0 ]]; then
    say "RESULT: FAILED"
  else
    say "RESULT: OK"
  fi
  echo
  echo "Please send back this file: $RESULT"
  [[ -z "$STOPPED" ]] || exit 130
  [[ $FAILED -eq 0 ]] || exit 1
  exit 0
}
trap clean_up EXIT
trap 'STOPPED=1; finish' INT TERM HUP

fact() { say "$1: $(shift; "$@" 2> /dev/null | head -n 1 || true)"; }

echo "This takes a minute or two. Ctrl-C stops it."
echo
say "bcm test kit, $(date '+%Y-%m-%d %H:%M')"
say "macOS: $MACOS ($(sw_vers -buildVersion))"
fact "model" sysctl -n hw.model
fact "processor" sysctl -n machdep.cpu.brand_string
if [[ "$(sysctl -n sysctl.proc_translated 2> /dev/null || true)" = 1 ]]; then
  say "runs as: $(uname -m), under Rosetta"
else
  say "runs as: $(uname -m), not under Rosetta"
fi
# A Mac changed by it can allow what others refuse.
if [[ -e /System/Library/CoreServices/OpenCore-Legacy-Patcher.plist ]]; then
  say "OpenCore Legacy Patcher: has patched this macOS"
else
  say "OpenCore Legacy Patcher: no patches found"
fi
fact "protection" csrutil status
: > "$WORK/case"
HEEDS_CASE=1
[[ ! -e "$WORK/CASE" ]] || HEEDS_CASE=''
say "this disk tells README from Readme: $([[ -z "$HEEDS_CASE" ]] && echo no || echo yes)"
limited "$OUT" "$ERR" "$BCM" version
if ended "bcm version" 0; then ok "$(head -n 1 "$OUT")"; fi

for NAME in "${SAMPLES[@]}"; do
  WANT=$KIT/samples/$NAME
  IMAGE=$WORK/$NAME.img
  SKIP=''
  read -r LIST_CODE EXPORT_CODE MOUNT_CODE < "$WANT/codes"
  say ""
  unpacked
  [[ -n "$SKIP" ]] || superblock
  [[ -n "$SKIP" ]] || listed
  [[ -n "$SKIP" ]] || files_read
  [[ -n "$SKIP" ]] || exported
  [[ -n "$SKIP" ]] || unchanged reading
  [[ -n "$SKIP" ]] || mounted
  [[ -z "$SKIP" ]] || say "        $NAME: what was left of this sample was not tried"
  rm -f "$IMAGE"
done
finish
