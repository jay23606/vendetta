#!/bin/sh
# mke2fs and debugfs 1.47.2 built with libarchive (mke2fs -d FILE.tar), installed into /usr/local/bin.
# DIR (the first argument) keeps the build between runs (actions/cache); a cached build skips the
# download. The source comes from kernel.org's two mirrors in turn, retried.
set -eu
dir=$1
version=1.47.2
sum=7a959221c1b1cc6e28b7d7a4e204a2ffd8ec6d8a2de4461c482b64c5f4463cca
sudo=; [ "$(id -u)" = 0 ] || sudo=sudo
if [ ! -x "$dir/mke2fs" ] || [ ! -x "$dir/debugfs" ]; then
  tarball=/tmp/e2fsprogs.tar.gz
  path=pub/linux/kernel/people/tytso/e2fsprogs/v$version/e2fsprogs-$version.tar.gz
  fetch() {
    for host in cdn.kernel.org mirrors.edge.kernel.org; do
      curl -fsSL --connect-timeout 20 --max-time 300 -o "$tarball" "https://$host/$path" \
        && echo "$sum  $tarball" | sha256sum -c && return 0
    done
    return 1
  }
  n=1
  until fetch; do
    [ "$n" -ge 5 ] && exit 1
    echo "e2fsprogs: download attempt $n failed; again in $((n * 15)) s" >&2
    sleep $((n * 15))
    n=$((n + 1))
  done
  tar xzf "$tarball" -C /tmp
  (cd "/tmp/e2fsprogs-$version" && ./configure -q --disable-nls >/dev/null && make -s -j4 >/dev/null 2>&1)
  mkdir -p "$dir"
  cp "/tmp/e2fsprogs-$version/misc/mke2fs" "/tmp/e2fsprogs-$version/debugfs/debugfs" "$dir/"
fi
$sudo install -m 755 "$dir/mke2fs" "$dir/debugfs" /usr/local/bin/
/usr/local/bin/mke2fs -V
