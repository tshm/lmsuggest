#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export CARGO_INSTALL_ROOT="$tmp/install" CARGO_TARGET_DIR="$PWD/target"

sh install.sh --help
for url in http://example.invalid/source.tar.gz file://remote/source.tar.gz; do
    status=0
    sh install.sh "$url" 2>"$tmp/error" || status=$?
    [ "$status" -eq 2 ] || { cat "$tmp/error" >&2; exit 1; }
done

tar -czf "$tmp/source.tar.gz" --transform 's,^,lmsuggest/,' Cargo.toml Cargo.lock src
sh -s -- "file://$tmp/source.tar.gz" < install.sh
"$CARGO_INSTALL_ROOT/bin/lmsuggest" init zsh > "$tmp/init.zsh"
cmp src/init.zsh "$tmp/init.zsh"
