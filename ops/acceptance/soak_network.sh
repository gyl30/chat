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
exec 9>"$base/network-$lane.lock"
flock -x 9

stamp() {
    printf '%s mono=%s event=%s lane=%s %s\n' "$(date -u +%FT%T.%NZ)" "$(cut -d' ' -f1 /proc/uptime)" "$1" "$lane" "${2:-}" >> "$log"
}
show() {
    tc -s qdisc show dev "$outside" >> "$log"
    ip netns exec "$ns" tc -s qdisc show dev "$inside" >> "$log"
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
        [[ $profile =~ ^[BCD]$ && $lifetime =~ ^[0-9]{1,5}$ ]]
        [[ ! -e /sys/class/net/$outside && ! -e /run/netns/$ns ]]
        if (( $# != 5 )); then
            [[ $# == 9 ]]
            for value in "$6" "$7" "$8" "$9"; do [[ $value =~ ^[1-9][0-9]{0,2}$ ]]; done
            (( $6 > $7 && $8 > $9 && $6 + $7 <= 350 && $8 + $9 <= 350 ))
            printf '%s %s %s %s\n' "$6" "$7" "$8" "$9" > "$base/delay-$lane"
        fi
        ! ip route show exact "$address.0/30" | grep -q .
        # Ownership and cleanup are established before mutating networking.
        systemd-run --quiet --collect --unit="$prefix-cleanup" --on-active="${lifetime}s" --timer-property=AccuracySec=100ms /bin/bash "$self" cleanup "$id" "$lane"
        sysctl -n net.ipv4.ip_forward > "$base/forward-$lane.original"
        ip netns add "$ns"
        ip link add "$outside" type veth peer name "$inside" netns "$ns"
        ip address add "$address.1/30" dev "$outside"
        ip link set "$outside" up
        ip -n "$ns" address add "$address.2/30" dev "$inside"
        ip -n "$ns" link set "$inside" up
        ip -n "$ns" link set lo up
        ip -n "$ns" route add default via "$address.1"
        sysctl -q -w net.ipv4.ip_forward=1
        nft add table ip "cs_$id"
        nft add chain ip "cs_$id" outbound '{ type nat hook postrouting priority srcnat; policy accept; }'
        nft add rule ip "cs_$id" outbound ip saddr "$address.2/32" masquerade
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
            stamp restored "id=$event source=$source"
        fi
        ;;
    recover)
        systemctl stop "$prefix-e*.timer" "$prefix-r*.timer" "$prefix-w*.timer" || :
        if [[ -e /run/netns/$ns ]]; then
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
        nft delete table ip "cs_$id" 2>/dev/null || :
        if [[ -f $base/forward-$lane.original ]]; then
            sysctl -q -w "net.ipv4.ip_forward=$(<"$base/forward-$lane.original")"
        fi
        stamp cleanup
        ;;
    *) exit 2;;
esac
