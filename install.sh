#!/bin/sh
set -eu

default_archive=https://github.com/tshm/lmsuggest/archive/refs/heads/main.tar.gz

usage() {
    echo 'Usage: sh install.sh [https://host/source.tar.gz | file:///path/to/source.tar.gz]'
    echo "Default: $default_archive"
}

main() {
    [ "$#" -le 1 ] || { usage >&2; exit 2; }
    archive=${1-$default_archive}
    case $archive in
        -h|--help) usage; exit 0 ;;
        https://?*|file:///?*) ;;
        *) usage >&2; exit 2 ;;
    esac

    [ "$(uname -s)" = Linux ] || { echo 'lmsuggest requires Linux.' >&2; exit 1; }
    for tool in curl tar gzip cargo cc zsh; do
        command -v "$tool" >/dev/null || { echo "Required command not found: $tool" >&2; exit 1; }
    done
    zsh -fc 'v=(${(s:.:)ZSH_VERSION}); (( v[1] > 5 || (v[1] == 5 && v[2] >= 9) ))' || {
        echo 'lmsuggest requires Zsh 5.9 or later.' >&2
        exit 1
    }

    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    echo 'Downloading lmsuggest source...' >&2
    curl -q -fsSL --proto '=https,file' --proto-redir '=https' --retry 3 --connect-timeout 15 \
        -o "$tmp/source.tar.gz" "$archive"
    tar -xzf "$tmp/source.tar.gz" -C "$tmp" --strip-components=1
    cargo install --locked --path "$tmp" --bin lmsuggest

    printf '%s\n' 'Add the install directory to PATH, then put this at the top of ~/.zshrc:' \
        'eval "$(lmsuggest init zsh)"' 'Open a new terminal to start using lmsuggest.'
}

main "$@"
