# A Quayside cloud network gateway. $1 is the protocol (wireguard or ipsec).
#
# The container starts with nothing secret. Quayside writes the tunnel's keys and settings into
# /run/quayside, a tmpfs, through `exec -i`; they're gone when the container stops. Progress goes
# to /run/quayside/status, which Quayside reads: installing, waiting, starting, up or failed: <why>.
S=/run/quayside
mkdir -p $S
say() { echo "$1" > $S/status.tmp && mv $S/status.tmp $S/status; echo "quayside: $1"; }
fail() { say "failed: $1"; exec sleep infinity; }

say installing
case "$1" in
  wireguard) PACKAGES="wireguard-tools-wg iptables dnsmasq" ;;
  ipsec) PACKAGES="strongswan iptables dnsmasq" ;;
  *) fail "unknown protocol $1" ;;
esac
apk add --no-cache -q $PACKAGES >/dev/null 2>&1 || fail "the gateway couldn't download its tools from Alpine's package mirror. Check that containers on this engine can reach the internet."

say waiting
while [ ! -f $S/config ]; do sleep 0.2; done
. $S/config
say starting

if [ "$(cat /proc/sys/net/ipv4/ip_forward)" != 1 ]; then
  sysctl -qw net.ipv4.ip_forward=1 2>/dev/null || fail "IP forwarding is off in the gateway and this engine doesn't let Quayside turn it on."
fi
# Traffic for the far side can leave on the interface it arrived on, and Linux would then tell the
# sender to skip this gateway. Never send those redirects.
iptables -A OUTPUT -p icmp --icmp-type redirect -j DROP 2>/dev/null

if [ "$PROTOCOL" = wireguard ]; then
  ip link add wg0 type wireguard 2>/dev/null || fail "this engine's Linux kernel has no WireGuard module."
  wg setconf wg0 $S/tunnel.conf || fail "WireGuard didn't accept the settings. Check the peer's public key and endpoint."
  ip address add "$TUNNEL_ADDRESS" dev wg0 || fail "the tunnel address $TUNNEL_ADDRESS couldn't be set."
  ip link set wg0 mtu "$MTU" up
  for c in $ROUTES; do ip route replace "$c" dev wg0 || fail "the route to $c couldn't be added."; done
  # The far side only needs to know the tunnel address.
  iptables -t nat -A POSTROUTING -o wg0 -j MASQUERADE || fail "iptables couldn't set up address translation."
else
  /usr/lib/strongswan/charon &
  tries=0
  until swanctl --stats >/dev/null 2>&1; do
    tries=$((tries + 1)); [ $tries -gt 50 ] && fail "strongSwan didn't start. Its log is in this container's logs."
    sleep 0.2
  done
  # Policy based: this container network's subnet on this side, the routed networks on the far side.
  swanctl --load-all --file $S/tunnel.conf >/dev/null || fail "strongSwan didn't accept the settings. Its log is in this container's logs."
fi

if [ -n "$DNS_SERVERS" ]; then
  : > $S/dnsmasq.conf
  for d in $DNS_DOMAINS; do for s in $DNS_SERVERS; do echo "server=/$d/$s" >> $S/dnsmasq.conf; done; done
  # Every other name goes to the engine's own resolver, which also knows this network's containers.
  dnsmasq --conf-file=$S/dnsmasq.conf --no-hosts --cache-size=1000 || fail "the DNS forwarder didn't start."
fi

say up
exec sleep infinity
