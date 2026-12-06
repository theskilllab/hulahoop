#!/usr/bin/env bash
# Measure the memory a command needs: the summed RSS of its whole process tree,
# sampled every 0.5 s, and the lowest MemAvailable seen meanwhile.
#
#   scripts/measure-memory.sh <label> -- <command...>
#
# Samples go to .hulahoop/measure/<label>.log, one summary line to
# .hulahoop/measure/results.tsv (both under the directory it is run in), so a
# turn the runner's memory guard stops still leaves its figures behind.
#
# The fuse: when MemAvailable falls under MEASURE_FUSE_KIB (default 3 GiB, above
# the guard's reserve on a 16 GiB host) the command's tree is sent TERM and the
# result is marked `aborted`, so the build ends before the guard stops the turn.
set -uo pipefail

if [ ! -r /proc/meminfo ]; then
    echo "measure-memory: needs Linux's /proc" >&2
    exit 2
fi
if [ $# -lt 3 ] || [ "$2" != "--" ]; then
    echo "usage: $0 <label> -- <command...>" >&2
    exit 2
fi

label=$1
shift 2
fuse_kib=${MEASURE_FUSE_KIB:-3145728}
out_dir=.hulahoop/measure
log=$out_dir/$label.log
mkdir -p "$out_dir"
: >"$log"
page_kib=$(($(getconf PAGESIZE) / 1024))
# "pid:starttime" of every process seen in the tree and still alive. A child
# whose parent exited is reparented away from the tree; remembering it keeps it
# counted, and the start time keeps a reused pid from being mistaken for it.
known=""
tree_pids=""

mem_available_kib() {
    awk '/^MemAvailable:/ { print $2; exit }' /proc/meminfo
}

# Prints the tree's pids on one line, its "pid:starttime" keys on the next and
# its summed RSS in KiB on the last.
walk_tree() {
    cat /proc/[0-9]*/stat 2>/dev/null | awk -v root="$1" -v known="$known" -v page_kib="$page_kib" '
        {
            # The command name sits in parentheses and may hold spaces: read the
            # fields after the last ")".
            rest = substr($0, match($0, /\)[^)]*$/) + 2)
            split(rest, f, " ")
            pid = $1; ppid[pid] = f[2]; start[pid] = f[20]; rss[pid] = f[22]
            pids[++n] = pid
        }
        END {
            split(known, k, " ")
            for (i in k) remembered[k[i]] = 1
            in_tree[root] = 1
            for (i = 1; i <= n; i++) if ((pids[i] ":" start[pids[i]]) in remembered) in_tree[pids[i]] = 1
            do {
                grew = 0
                for (i = 1; i <= n; i++) {
                    p = pids[i]
                    if (!(p in in_tree) && (ppid[p] in in_tree)) { in_tree[p] = 1; grew = 1 }
                }
            } while (grew)
            list = ""; keys = ""; sum = 0
            for (i = 1; i <= n; i++) {
                p = pids[i]
                if (!(p in in_tree)) continue
                list = list " " p; keys = keys " " p ":" start[p]; sum += rss[p] * page_kib
            }
            print list; print keys; print sum
        }'
}

end_tree() {
    # A process forked after the last walk would outlive its parent's TERM, so
    # the tree is stopped first, walked again until nothing new appears (a
    # stopped process cannot fork), and only then ended.
    local before=""
    while [ "$tree_pids" != "$before" ]; do
        before=$tree_pids
        # shellcheck disable=SC2086 # the pid list is meant to split into words
        kill -STOP $tree_pids 2>/dev/null
        { read -r tree_pids; read -r known; } < <(walk_tree "$cmd_pid")
    done
    # shellcheck disable=SC2086
    kill -TERM $tree_pids 2>/dev/null
    # shellcheck disable=SC2086
    kill -CONT $tree_pids 2>/dev/null
    for _ in $(seq 1 20); do
        kill -0 "$cmd_pid" 2>/dev/null || return
        sleep 0.5
    done
    # shellcheck disable=SC2086
    kill -KILL $tree_pids 2>/dev/null
}

started=$(date +%s.%N)
start_avail=$(mem_available_kib)
min_avail=$start_avail
peak_rss=0
status=ok

"$@" &
cmd_pid=$!

while kill -0 "$cmd_pid" 2>/dev/null; do
    {
        read -r tree_pids
        read -r known
        read -r rss
    } < <(walk_tree "$cmd_pid")
    avail=$(mem_available_kib)
    now=$(date +%s.%N)
    awk -v n="$now" -v s="$started" -v r="$rss" -v a="$avail" \
        'BEGIN { printf "%.1f %d %d\n", n - s, r, a }' >>"$log"
    [ "$rss" -gt "$peak_rss" ] && peak_rss=$rss
    [ "$avail" -lt "$min_avail" ] && min_avail=$avail
    if [ "$avail" -lt "$fuse_kib" ]; then
        status=aborted
        echo "measure-memory: MemAvailable ${avail} KiB is under the fuse (${fuse_kib} KiB); ending the command" >&2
        end_tree
        break
    fi
    sleep 0.5
done

wait "$cmd_pid"
exit_code=$?
if [ "$status" = ok ] && [ "$exit_code" -ne 0 ]; then
    status=failed
fi
if [ "$status" = aborted ] && [ "$exit_code" -eq 0 ]; then
    exit_code=1
fi

wall=$(awk -v n="$(date +%s.%N)" -v s="$started" 'BEGIN { printf "%.1f", n - s }')
target_kib=$(du -sk target 2>/dev/null | cut -f1)
line=$(printf '%s\t%s\t%d\t%s\t%d\t%d\t%d\t%d' "$label" "$status" "$exit_code" "$wall" \
    "$peak_rss" "$min_avail" "$start_avail" "${target_kib:-0}")
echo "$line" >>"$out_dir/results.tsv"
echo "$line"
exit "$exit_code"
