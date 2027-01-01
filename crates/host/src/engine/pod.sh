# Runs in a small container that holds the network of one of an app's own containers. It says where anything in there can
# go, before that container starts, and then when something answers at its port. Only this one may change any of it.
set -eu
fail() { echo "cell: no walls: $*" >&2; exit 97; }

route=$(ip -4 route show dev eth0 scope link) || fail "there is no network"
net=${route%% *} bridge=$(ip -4 route show default)
bridge=${bridge#*via }
bridge=${bridge%% *}
[ -n "$net" ] && [ -n "$bridge" ] || fail "it can't tell what the network is like"

rules() {
  echo "*filter"
  # Who comes in: this computer, by way of the ports that it opened, and the app's other containers.
  echo "-A INPUT -i lo -j ACCEPT"
  echo "-A INPUT -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT"
  echo "-A INPUT -s $net -j ACCEPT"
  for port in $CELL_PORTS; do echo "-A INPUT -p tcp --dport $port -j ACCEPT"; done
  echo "-A INPUT -j DROP"
  if [ "$CELL_CLOSED" != nothing ]; then
    # Docker's own names for the other containers are on here too.
    echo "-A OUTPUT -o lo -j ACCEPT"
    echo "-A OUTPUT -m conntrack --ctdir REPLY --ctstate ESTABLISHED,RELATED -j ACCEPT"
    # Which is this computer.
    echo "-A OUTPUT -d $bridge -j REJECT"
    echo "-A OUTPUT -d $net -j ACCEPT"
    for closed in $CELL_CLOSED; do echo "-A OUTPUT -d $closed -j REJECT"; done
  fi
  echo COMMIT
}
rules | iptables-restore -w 5 || fail "its firewall can't do this"
if [ -s /proc/net/if_inet6 ] && [ "$CELL_CLOSED" != nothing ]; then
  printf '*filter\n-A INPUT -i lo -j ACCEPT\n-A INPUT -j DROP\n-A OUTPUT -o lo -j ACCEPT\n-A OUTPUT -j REJECT\nCOMMIT\n' | ip6tables-restore -w 5 || fail "its firewall can't do this"
fi
echo "cell: walls are up"
if [ -n "$CELL_PORT" ]; then
  at=$(printf ':%04X [0-9A-F]+:0000 0A ' "$CELL_PORT")
  while ! grep -qE "$at" /proc/net/tcp /proc/net/tcp6 2>/dev/null; do sleep 0.1; done
fi
echo "cell: it answers"
while :; do sleep 86400; done
