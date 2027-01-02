#!/usr/bin/env bash
# Runs scenarios one after another: run.sh <folder of scenarios.py> <folder for results> <trial> <lt>, as root.
set -euo pipefail
plans=$(realpath "$1") results=$2 trial=$(realpath "$3") lt=$(realpath "$4")
here=$(dirname "$(realpath "$0")")
work=$plans/work
others=
trap '[ -z "$others" ] || kill "$others" 2> /dev/null || true' EXIT
ulimit -n 65536

for scenario in "$plans"/*/runs.txt; do
    plan=$(dirname "$scenario") name=$(basename "$(dirname "$scenario")")
    echo "::group::$name"
    mkdir -p "$results/$name" "$plan/data"
    while read -r total piece seed torrent data; do
        "$trial" make "$total" "$piece" "$seed" "$torrent" ${data:+"$data"}
    done < "$plan/make.txt"
    bash "$here/net.sh" "$plan/net.tsv"
    while read -r engine as; do
        rm -rf "$work" && mkdir -p "$work/state"
        [ -s "$plan/seeds.txt" ] || ! [ -e "$plan/data/content" ] || ln -s "$plan/data" "$work/data"
        mkdir -p "$work/data"
        sed "1i out $work" "$plan/$engine.txt" > "$work/plan.txt"
        : > "$work/ready"
        if [ -e "$plan/peers.txt" ]; then
            ip netns exec swarm "$trial" peers "$plan/peers.txt" > "$work/ready" &
            others=$!
        elif [ -e "$plan/seeds.txt" ]; then
            ip netns exec swarm "$lt" seed "$plan/seeds.txt" > "$work/ready" 2> "$results/$name/$as.seed.log" &
            others=$!
        fi
        if [ -n "$others" ]; then
            for _ in $(seq 600); do
                grep -q ready "$work/ready" && break
                kill -0 "$others"
                sleep 0.1
            done
            grep -q ready "$work/ready"
        fi
        sync
        echo 3 > /proc/sys/vm/drop_caches
        rows=$results/$name/$as.jsonl
        if [ "$engine" = rqbit ]; then
            ip netns exec app "$trial" rqbit "$work/plan.txt" "$rows" 2> "$results/$name/$as.log"
        else
            ip netns exec app "$lt" get "$work/plan.txt" "$rows" 2> "$results/$name/$as.log"
        fi || echo "$name $as ended with an error: $(tail -n 3 "$results/$name/$as.log")"
        cut -d' ' -f2 "$work/ready" > "$results/$name/$as.born"
        if [ -n "$others" ]; then
            echo "$as: the other side had a processor for $(awk '{ print ($14 + $15) * 10 }' "/proc/$others/stat") ms"
            kill "$others" && wait "$others" 2> /dev/null || true
            others=
        fi
        echo "$as: $(tail -n 1 "$rows" 2> /dev/null)"
    done < "$scenario"
    cp "$plan"/*.txt "$plan/net.tsv" "$results/$name/"
    rm -rf "$work" "$plan/data"
    echo "::endgroup::"
done
