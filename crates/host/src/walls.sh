# Runs first in the small container that workerd puts beside each of an app's. The two share one network, and this says
# where anything in it can go, before either of them does anything. workerd's own program comes after, as it was asked for.
#
# An app's container goes out through that program, which asks workerd. So what gets by here is what the worker decides on,
# and never an address on this computer or its network. The program itself goes by its control group: a container can't be
# in someone else's, whatever user it is.
set -eu
fail() { echo "cell: no walls: $*" >&2; exit 97; }

gate='' me=''
while read -r address name _; do
  case "$name/$address" in host.docker.internal/*:*) ;; host.docker.internal/*) gate=$address ;; esac
done < /etc/hosts
while IFS=: read -r _ kind path; do
  if [ -z "$kind" ]; then me=${path#/}; fi
done < /proc/self/cgroup
route=$(ip -4 route show dev eth0 scope link) || fail "there is no network"
net=${route%% *} self=${route##* src } bridge=$(ip -4 route show default)
self=${self%% *} bridge=${bridge#*via }
bridge=${bridge%% *}
[ -n "$gate" ] && [ -n "$net" ] && [ -n "$self" ] && [ -n "$bridge" ] || fail "it can't tell what the network is like"

rules() {
  echo "*filter"
  # Who comes in: workerd, by way of this computer, to the one port that is for it. No other container, and not the one
  # beside this, which could tell that program what to let out.
  echo "-A INPUT -i lo -p tcp --dport 39001 -d $self -j DROP"
  echo "-A INPUT -i lo -p tcp --dport 39001 -d 127.0.0.0/8 -j DROP"
  echo "-A INPUT -i lo -j ACCEPT"
  echo "-A INPUT -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT"
  echo "-A INPUT -p tcp --dport 39001 -s $bridge -j ACCEPT"
  echo "-A INPUT -s $net -j DROP"
  echo "-A INPUT -p tcp --dport 39001 -j ACCEPT"
  echo "-A INPUT -j DROP"
  if [ "$CELL_CLOSED" != nothing ]; then
    echo "-A OUTPUT -d 127.0.0.0/8 -j ACCEPT"
    echo "-A OUTPUT -d $self -j ACCEPT"
    echo "-A OUTPUT -m conntrack --ctdir REPLY --ctstate ESTABLISHED,RELATED -j ACCEPT"
    echo "-A OUTPUT -d $gate -p tcp -m cgroup --path $me -j ACCEPT"
    for closed in $net $CELL_CLOSED; do
      echo "-A OUTPUT -d $closed -p tcp -j REJECT --reject-with tcp-reset"
      echo "-A OUTPUT -d $closed -j REJECT"
    done
    echo "-A OUTPUT -m cgroup --path $me -j ACCEPT"
    # What that program takes on has its mark by now. A container may not set marks.
    echo "-A OUTPUT -p tcp -m mark --mark 0x1/0x1 -j ACCEPT"
    echo "-A OUTPUT -p udp --dport 53 -m mark --mark 0x1/0x1 -j ACCEPT"
    echo "-A OUTPUT -j REJECT"
  fi
  echo COMMIT
}
# It has to be this container's own. One that others share, or the one of everything, would let them all out.
case "$me" in
  *"$(hostname)"*) ;;
  *) [ "$CELL_CLOSED" = nothing ] || fail "this Docker has no control groups of version 2" ;;
esac
rules | iptables-restore -w 5 || fail "its firewall can't do this"
if [ -s /proc/net/if_inet6 ] && [ "$CELL_CLOSED" != nothing ]; then
  printf '*filter\n-A INPUT -i lo -j ACCEPT\n-A INPUT -j DROP\n-A OUTPUT -o lo -j ACCEPT\n-A OUTPUT -j REJECT\nCOMMIT\n' | ip6tables-restore -w 5 || fail "its firewall can't do this"
fi
echo "cell: walls are up"
exec /proxy-everything "$@"
