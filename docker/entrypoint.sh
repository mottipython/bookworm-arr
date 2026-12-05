#!/bin/sh
# Runs the bookworm as PUID:PGID (linuxserver.io style): owns /config, then drops root.
set -eu
if [ "$(id -u)" != 0 ]; then
    exec /usr/local/bin/bookworm-arr "$@"
fi
case "$PUID$PGID" in
    *[!0-9]*|"") echo "PUID and PGID must be numbers" >&2; exit 1 ;;
esac
if [ "$PUID" = 0 ]; then
    echo "Refusing to run as root; set PUID to your user's id" >&2
    exit 1
fi
mkdir -p /config
chown -R "$PUID:$PGID" /config
chmod 700 /config
# Freed books must stay readable by Audiobookshelf; /config is 700 anyway.
umask 022
exec setpriv --reuid="$PUID" --regid="$PGID" --clear-groups --inh-caps=-all --bounding-set=-all --no-new-privs \
    /usr/local/bin/bookworm-arr "$@"
