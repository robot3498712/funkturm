#!/bin/bash
set -euo pipefail
root="$HOME/.local/share/funkturm-icecast"
mkdir -p "$root"
cd "$root"
bin="$root/usr/bin/icecast2"
export LD_LIBRARY_PATH="$root/usr/lib/x86_64-linux-gnu"
running() {
    [[ -s server.pid ]] && read -r pid <server.pid &&
        [[ "$pid" =~ ^[0-9]+$ && "$(readlink "/proc/$pid/exe")" == "$bin" ]]
}
case ${1:-start} in
stop)
    if running; then
        kill "$pid"
        for i in {1..50}; do running || exit 0; sleep .1; done
        exit 1
    fi
    exit 0 ;;
start) if running; then exit 0; fi ;;
*) echo "Use start or stop" >&2; exit 2 ;;
esac
if [[ ! -x "$bin" ]] || ldd "$bin" | grep -q 'not found'; then
    packages=('icecast2=2.4.4*')
    for lib in libcurl4t64 libogg0 libspeex1 libssl3t64 libtheora0 libvorbis0a libxml2 libxslt1.1 \
        libcairo2 libfontconfig1 libfreetype6 libpixman-1-0 libpng16-16t64 libx11-6 libxcb-render0 \
        libxcb-shm0 libxcb1 libxext6 libxrender1 libxau6 libxdmcp6 libbrotli1; do
        dpkg-query -W -f='${Status}' "$lib" 2>/dev/null | grep -q 'install ok installed' || packages+=("$lib")
    done
    apt-get download "${packages[@]}"
    for file in *.deb; do dpkg-deb -x "$file" .; done
fi
"$bin" -v
cat >local.xml <<EOF
<icecast>
 <location>Local</location><admin>test@localhost</admin>
 <limits><sources>3</sources><clients>20</clients><source-timeout>10</source-timeout><burst-size>8192</burst-size></limits>
 <authentication><source-password>local-test</source-password><relay-password>local-relay</relay-password>
 <admin-user>admin</admin-user><admin-password>local-admin</admin-password></authentication>
 <hostname>localhost</hostname>
 <listen-socket><port>18000</port><bind-address>127.0.0.1</bind-address></listen-socket>
 <listen-socket><port>18001</port><bind-address>127.0.0.1</bind-address><shoutcast-compat>1</shoutcast-compat></listen-socket>
 <shoutcast-mount>/stream</shoutcast-mount>
 <mount><mount-name>/auto</mount-name><hidden>1</hidden></mount>
 <mount><mount-name>/dj</mount-name><charset>UTF-8</charset><fallback-mount>/auto</fallback-mount><fallback-override>1</fallback-override></mount>
 <mount><mount-name>/stream</mount-name><charset>UTF-8</charset></mount>
 <relay><server>127.0.0.1</server><port>18000</port><mount>/dj</mount><local-mount>/radio</local-mount><on-demand>1</on-demand><relay-shoutcast-metadata>1</relay-shoutcast-metadata></relay>
 <paths><basedir>$root</basedir><logdir>$root</logdir><webroot>$root/usr/share/icecast2/web</webroot><adminroot>$root/usr/share/icecast2/admin</adminroot><pidfile>$root/server.pid</pidfile></paths>
 <logging><accesslog>access.log</accesslog><errorlog>error.log</errorlog><loglevel>2</loglevel></logging>
</icecast>
EOF
"$bin" -c "$root/local.xml" -b
for i in {1..50}; do
    if running && curl -fsS -u admin:local-admin http://127.0.0.1:18000/admin/stats >/dev/null; then exit 0; fi
    sleep .1
done
if running; then kill "$pid"; fi
tail error.log
exit 1
