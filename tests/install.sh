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

# An existing model skips the download; the installer stops the old daemon.
export LMSUGGEST_HOME="$tmp/state" LMSUGGEST_MODEL="$tmp/model.gguf"
unset LMSUGGEST_LLAMA_SERVER
mkdir "$tmp/existing"
ln -s "$(command -v zsh)" "$tmp/existing/llama-server"
export PATH="$tmp/existing:$PATH"
touch "$LMSUGGEST_MODEL"
bin="$CARGO_INSTALL_ROOT/bin/lmsuggest"
trap '"$bin" stop; rm -rf -- "$tmp"' EXIT
socket=$("$bin" start)
[ -S "$socket" ]
if "$bin" check-llm > "$tmp/probe" 2>&1; then
    echo 'Unexpected inference success with an empty model' >&2
    exit 1
fi
grep -q 'LLM inference failed' "$tmp/probe"
sh install.sh --with-llm "file://$tmp/source.tar.gz"
[ ! -S "$socket" ]
[ ! -e "$CARGO_INSTALL_ROOT/bin/llama-server" ]
