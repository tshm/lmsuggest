#!/bin/sh
set -eu

main() {
    case ${1:-} in
        https://*|file:///*) archive=$1 ;;
        *) echo 'Usage: sh install.sh <HTTPS source tar.gz URL>' >&2; exit 2 ;;
    esac
    for tool in curl tar cargo rustc cc zsh; do
        command -v "$tool" >/dev/null || { echo "Required command not found: $tool" >&2; exit 1; }
    done
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    curl -q -fsSL --proto '=https,file' --proto-redir '=https' -o "$tmp/source.tar.gz" "$archive"
    tar -xzf "$tmp/source.tar.gz" -C "$tmp" --strip-components=1
    cargo install --locked --path "$tmp" --bin lmsuggest
    printf '%s\n' 'Add the install directory to PATH, then put this at the top of ~/.zshrc:' 'eval "$(lmsuggest init zsh)"'
}

main "$@"
