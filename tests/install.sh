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

asset="lmsuggest-linux-$(uname -m)"
cp "${1:-target/release/lmsuggest}" "$tmp/$asset"
(cd "$tmp" && sha256sum "$asset" > "$asset.sha256")
export LMSUGGEST_RELEASE_URL="file://$tmp"
export LMSUGGEST_HOME="$tmp/state"
socket=$("${1:-target/release/lmsuggest}" start)
sh -s < install.sh
[ ! -S "$socket" ]
"$CARGO_INSTALL_ROOT/bin/lmsuggest" init zsh > "$tmp/init.zsh"
zsh -n "$tmp/init.zsh"
python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$socket"
sh -s < install.sh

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
./install.sh --with-llm
[ ! -S "$socket" ]
[ ! -e "$CARGO_INSTALL_ROOT/bin/llama-server" ]

# LLM-only setup must use the invoked binary, even outside the Cargo root.
socket=$("$bin" start)
if LMSUGGEST_MODEL="$tmp/missing" "$bin" install-llm; then
    echo 'Accepted a missing model' >&2
    exit 1
fi
if LMSUGGEST_LLAMA_SERVER="$tmp/missing" "$bin" install-llm; then
    echo 'Accepted a missing server' >&2
    exit 1
fi
[ -S "$socket" ]
ln "$bin" "$tmp/original"
CARGO_INSTALL_ROOT="$tmp/other" LMSUGGEST_RELEASE_URL="file://$tmp/missing" "$bin" install-llm
[ ! -S "$socket" ]
[ ! -e "$tmp/other/bin/lmsuggest" ]
[ "$bin" -ef "$tmp/original" ]
cmp "$tmp/$asset" "$bin"

# A file in place of the state directory makes stop fail. Keep the old build for retry.
printf 'old build' >> "$bin"
cp "$bin" "$tmp/old"
socket=$("$bin" start)
if LMSUGGEST_HOME="$tmp/old" "$bin" update; then
    echo 'Updated despite a failed daemon stop' >&2
    exit 1
fi
cmp "$tmp/old" "$bin"
[ -S "$socket" ]

# Retry against the real daemon, updating the invoked binary, not a different Cargo root.
CARGO_INSTALL_ROOT="$tmp/other" "$bin" update
cmp "$tmp/$asset" "$bin"
[ ! -S "$socket" ]
socket=$("$bin" start)
mv "$tmp/$asset" "$tmp/offline"
"$bin" update
[ -S "$socket" ]

expect_checksum_failure() {
    if "$@" 2>"$tmp/error"; then
        echo "Accepted a corrupt binary: $*" >&2
        exit 1
    fi
    grep -q 'checksum mismatch' "$tmp/error"
    cmp "$tmp/offline" "$bin"
    [ -S "$socket" ]
}

echo corrupt > "$tmp/$asset"
expect_checksum_failure ./install.sh

(cd "$tmp" && sha256sum "$asset" > "$asset.sha256")
echo tampered >> "$tmp/$asset"
expect_checksum_failure "$bin" update
"$bin" stop

tar -czf "$tmp/source.tar.gz" --transform 's,^,lmsuggest/,' Cargo.toml Cargo.lock src install.sh
CARGO_INSTALL_ROOT="$tmp/source" sh install.sh "file://$tmp/source.tar.gz"
"$tmp/source/bin/lmsuggest" init zsh > "$tmp/source.zsh"
cmp "$tmp/init.zsh" "$tmp/source.zsh"
