#!/usr/bin/env bash
# Execute only as root inside a dedicated acceptance VM, never on a host.
set -euo pipefail
umask 077
operation=$1
id=$2
lane=$3
[[ $id =~ ^[a-f0-9]{8}$ && $lane =~ ^[1-3]$ ]]
ns=cs-$id-$lane
outside=co$id$lane
inside=ci$id$lane
address=10.236.$((70 + lane))
base=/run/chat-soak-$id
self=$base/network.sh
log=$base/network-$lane.log
prefix=cs-$id-$lane
nat_table=cs_${id}_$lane
# ip_forward belongs to the Guest. Serialize setup and cleanup across its lanes.
exec 9>"$base/network.lock"
flock -x 9

stamp() {
    printf '%s mono=%s event=%s lane=%s %s\n' "$(date -u +%FT%T.%NZ)" "$(cut -d' ' -f1 /proc/uptime)" "$1" "$lane" "${2:-}" >> "$log"
}
show() {
    tc -s qdisc show dev "$outside" >> "$log"
    ip netns exec "$ns" tc -s qdisc show dev "$inside" >> "$log"
}
lane_nft() {
    ip netns exec "$ns" nft "$@"
}
shape() {
    local mode=$1
    local -a down=() up=()
    case "$mode" in
        A) ;;
        B) down=(delay 20ms 5ms loss 0.05%); up=("${down[@]}");;
        C) down=(delay 60ms 20ms loss 0.3% rate 20mbit); up=(delay 60ms 20ms loss 0.3% rate 5mbit);;
        D) down=(delay 150ms 50ms loss 1% rate 5mbit); up=(delay 150ms 50ms loss 1% rate 1mbit);;
        offline) down=(loss 100%); up=(loss 100%);;
        down-only) down=(loss 100%);;
        *) exit 2;;
    esac
    if [[ $mode =~ ^[BCD]$ && -f $base/delay-$lane ]]; then
        local down_delay down_jitter up_delay up_jitter
        read -r down_delay down_jitter up_delay up_jitter < "$base/delay-$lane"
        down[1]=${down_delay}ms; down[2]=${down_jitter}ms
        up[1]=${up_delay}ms; up[2]=${up_jitter}ms
    fi
    if (( ${#down[@]} )); then tc qdisc replace dev "$outside" root netem "${down[@]}"; else tc qdisc del dev "$outside" root 2>/dev/null || :; fi
    if (( ${#up[@]} )); then ip netns exec "$ns" tc qdisc replace dev "$inside" root netem "${up[@]}"; else ip netns exec "$ns" tc qdisc del dev "$inside" root 2>/dev/null || :; fi
}

case "$operation" in
    setup)
        profile=$4
        lifetime=$5
        endpoint=$6
        chat_port=$7
        silo_port=$8
        [[ $profile =~ ^[BCD]$ && $lifetime =~ ^[0-9]{1,5}$ ]]
        [[ $endpoint =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ && $chat_port =~ ^[0-9]{1,5}$ && $silo_port =~ ^[0-9]{1,5}$ ]]
        [[ ! -e /sys/class/net/$outside && ! -e /run/netns/$ns ]]
        if (( $# != 8 )); then
            [[ $# == 12 ]]
            for value in "${@:9}"; do [[ $value =~ ^[1-9][0-9]{0,2}$ ]]; done
            (( $9 > ${10} && ${11} > ${12} && $9 + ${10} <= 350 && ${11} + ${12} <= 350 ))
            printf '%s %s %s %s\n' "${@:9}" > "$base/delay-$lane"
        fi
        ! ip route show exact "$address.0/30" | grep -q .
        # Ownership and cleanup are established before mutating networking.
        systemd-run --quiet --collect --unit="$prefix-cleanup" --on-active="${lifetime}s" --timer-property=AccuracySec=100ms /bin/bash "$self" cleanup "$id" "$lane"
        if [[ ! -e $base/forward.original ]]; then
            sysctl -n net.ipv4.ip_forward > "$base/forward.original"
        fi
        ip netns add "$ns"
        ip link add "$outside" type veth peer name "$inside" netns "$ns"
        ip address add "$address.1/30" dev "$outside"
        ip link set "$outside" up
        ip -n "$ns" address add "$address.2/30" dev "$inside"
        ip -n "$ns" link set "$inside" up
        ip -n "$ns" link set lo up
        ip -n "$ns" route add default via "$address.1"
        sysctl -q -w net.ipv4.ip_forward=1
        nft add table ip "$nat_table"
        nft add chain ip "$nat_table" outbound '{ type nat hook postrouting priority srcnat; policy accept; }'
        nft add rule ip "$nat_table" outbound ip saddr "$address.2/32" masquerade
        lane_nft add table ip chat_traffic
        lane_nft add chain ip chat_traffic up '{ type filter hook output priority filter; policy accept; }'
        lane_nft add chain ip chat_traffic down '{ type filter hook input priority filter; policy accept; }'
        for service in chat silo; do
            port=$chat_port
            if [[ $service == silo ]]; then port=$silo_port; fi
            lane_nft add counter ip chat_traffic "${service}_up"
            lane_nft add counter ip chat_traffic "${service}_down"
            lane_nft add rule ip chat_traffic up oifname "$inside" ip daddr "$endpoint" tcp dport "$port" counter name "${service}_up"
            lane_nft add rule ip chat_traffic down iifname "$inside" ip saddr "$endpoint" tcp sport "$port" counter name "${service}_down"
        done
        shape "$profile"
        stamp setup "profile=$profile"
        show
        ;;
    calendar)
        event=$4; due=$5; mode=$6; duration=$7; profile=$8
        [[ $event =~ ^[0-9]{1,2}$ && $due =~ ^[0-9]{10}$ && $duration =~ ^(5|30|120)$ && $profile =~ ^[BCD]$ && $mode =~ ^(offline|down-only)$ ]]
        (( due > $(date +%s) + 2 ))
        utc=$(date -u -d "@$due" '+%Y-%m-%d %T UTC')
        systemd-run --quiet --collect --unit="$prefix-e$event" --on-calendar="$utc" --timer-property=AccuracySec=100ms /bin/bash "$self" fault "$id" "$lane" "$event" "$mode" "$duration" "$profile"
        stamp plan "id=$event due=$due mode=$mode duration=$duration"
        ;;
    fault)
        event=$4; mode=$5; duration=$6; profile=$7
        [[ -e /run/netns/$ns && ! -e $base/recovering-$lane ]]
        [[ ! -e $base/active-$lane ]]
        systemd-run --quiet --collect --unit="$prefix-r$event" --on-active="${duration}s" --timer-property=AccuracySec=100ms /bin/bash "$self" restore "$id" "$lane" "$event" "$profile" primary
        systemd-run --quiet --collect --unit="$prefix-w$event" --on-active="$((duration+3))s" --timer-property=AccuracySec=100ms /bin/bash "$self" restore "$id" "$lane" "$event" "$profile" watchdog
        echo "$event" > "$base/active-$lane"
        shape "$mode"
        stamp applied "id=$event mode=$mode"
        show
        ;;
    restore)
        event=$4; profile=$5; source=$6
        if [[ -f $base/active-$lane && $(<"$base/active-$lane") == "$event" && ! -e $base/recovering-$lane ]]; then
            show
            shape "$profile"
            rm "$base/active-$lane"
            stamp restored "id=$event profile=$profile source=$source"
            show
        fi
        ;;
    recover)
        systemctl stop "$prefix-e*.timer" "$prefix-r*.timer" "$prefix-w*.timer" || :
        if [[ -e /run/netns/$ns ]]; then
            if [[ ! -e $base/recovering-$lane ]]; then
                counters=$(lane_nft -j list table ip chat_traffic | python3 -c '
import json, sys
values = [entry["counter"] for entry in json.load(sys.stdin)["nftables"] if "counter" in entry]
print(" ".join("{name}={packets}".format(**counter) for counter in values))
')
                stamp traffic "$counters"
            fi
            touch "$base/recovering-$lane"
            show
            shape A
            stamp clean "profile=A"
        fi
        ;;
    cleanup)
        systemctl stop "$prefix-e*.timer" "$prefix-r*.timer" "$prefix-w*.timer" || :
        if [[ -e /sys/class/net/$outside ]]; then ip link del "$outside"; fi
        if [[ -e /run/netns/$ns ]]; then ip netns del "$ns"; fi
        nft delete table ip "$nat_table" 2>/dev/null || :
        if [[ -f $base/forward.original ]] && ! compgen -G "/run/netns/cs-$id-*" >/dev/null; then
            sysctl -q -w "net.ipv4.ip_forward=$(<"$base/forward.original")"
            rm -- "$base/forward.original"
        fi
        stamp cleanup
        ;;
    *) exit 2;;
esac
