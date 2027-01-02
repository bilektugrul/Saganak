#!/usr/bin/env bash
# The swarm's network: a namespace for the engine, one with an address per peer, and a cable between them whose
# far end slows every address down by its own rule.
# net.sh <file>: address, kbit/s ("0" for no limit, "drop" to never answer), round trip in ms, loss in percent.
set -euo pipefail
ip netns del app 2> /dev/null || true
ip netns del swarm 2> /dev/null || true
ip netns add app
ip netns add swarm
ip link add to-swarm netns app type veth peer name to-app netns swarm
ip -n app addr add 10.77.0.1/16 dev to-swarm
ip -n app link set to-swarm up
ip -n app link set lo up
ip -n swarm link set to-app up
ip -n swarm link set lo up
in_swarm() { ip netns exec swarm "$@"; }
in_swarm tc qdisc add dev to-app root handle 1: htb default 1
in_swarm tc class add dev to-app parent 1: classid 1:1 htb rate 40gbit quantum 60000
n=16
while IFS=$'\t' read -r address rate delay loss; do
    ip -n swarm addr add "$address/16" dev to-app
    if [ "$rate" = drop ]; then
        in_swarm iptables -A INPUT -d "$address" -j DROP
    elif [ "$rate" != 0 ]; then
        id=$(printf %x "$n")
        in_swarm tc class add dev to-app parent 1: classid "1:$id" htb rate "${rate}kbit" ceil "${rate}kbit" burst 64k quantum 3000
        in_swarm tc qdisc add dev to-app parent "1:$id" netem delay "${delay}ms" loss "${loss}%" limit 20000
        in_swarm tc filter add dev to-app parent 1: protocol ip prio 1 u32 match ip src "$address/32" flowid "1:$id"
        n=$((n + 1))
    fi
done < "$1"
