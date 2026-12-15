#!/bin/sh
set -eu

default_archive=https://github.com/tshm/lmsuggest/archive/refs/heads/main.tar.gz

usage() {
    echo 'Usage: sh install.sh [--with-llm] [https://host/source.tar.gz | file:///path/to/source.tar.gz]'
    echo "Default: $default_archive"
}

install_llama_server() {
    version=b12977
    case "$(uname -m)" in
        x86_64) arch=x64; sha=59087e9af2e630a53bc41949c297b69a34d8c2b5aa6b60e1aa1fe11804d0a76b ;;
        aarch64) arch=arm64; sha=529eec8ca95e3efda5bfe0adc5d9b14ea034dfeb43d6916028f75e74aa071b8d ;;
        *) echo 'No bundled llama-server for this architecture. Set LMSUGGEST_LLAMA_SERVER.' >&2; exit 1 ;;
    esac
    package="llama-$version-bin-ubuntu-$arch.tar.gz"
    bundle="$root/lib/llama.cpp-$version"
    if [ ! -d "$bundle" ]; then
        echo "Downloading llama-server ($version, $arch CPU)..." >&2
        curl -q -fsSL --proto '=https' --proto-redir '=https' --retry 3 --connect-timeout 15 \
            -o "$tmp/llama.tar.gz" "https://github.com/ggml-org/llama.cpp/releases/download/$version/$package"
        printf '%s  %s\n' "$sha" "$tmp/llama.tar.gz" | sha256sum -c -
        mkdir "$tmp/llama"
        tar -xzf "$tmp/llama.tar.gz" -C "$tmp/llama"
        mkdir -p "$root/lib"
        mv -T -- "$tmp/llama" "$bundle"
    fi
    server=$(find "$bundle" -name llama-server -type f -print)
    if [ ! -x "$server" ] || ! "$server" --version >/dev/null; then
        echo 'The bundled llama-server cannot run on this system. Set LMSUGGEST_LLAMA_SERVER to a compatible build.' >&2
        exit 1
    fi
    ln -s -- "../lib/llama.cpp-$version/${server#"$bundle/"}" "$root/bin/llama-server"
}

main() {
    with_llm=0
    if [ "${1-}" = --with-llm ]; then
        with_llm=1
        shift
    fi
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

    if [ "$with_llm" -eq 1 ]; then
        root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}
        if [ "${LMSUGGEST_LLAMA_SERVER+x}" = x ]; then
            if ! server=$(command -v "$LMSUGGEST_LLAMA_SERVER") || [ ! -f "$server" ] || [ ! -x "$server" ]; then
                echo 'LMSUGGEST_LLAMA_SERVER must name an executable llama-server.' >&2
                exit 1
            fi
        fi
        if [ "${LMSUGGEST_MODEL+x}" = x ] && [ ! -f "$LMSUGGEST_MODEL" ]; then
            echo 'LMSUGGEST_MODEL must point to an existing GGUF file.' >&2
            exit 1
        fi
        set -- --root "$root"
    else
        set --
    fi

    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    echo 'Downloading lmsuggest source...' >&2
    curl -q -fsSL --proto '=https,file' --proto-redir '=https' --retry 3 --connect-timeout 15 \
        -o "$tmp/source.tar.gz" "$archive"
    tar -xzf "$tmp/source.tar.gz" -C "$tmp" --strip-components=1
    cargo install --locked --path "$tmp" --bin lmsuggest "$@"
    if [ "$with_llm" -eq 1 ]; then
        server=$(command -v llama-server || :)
        if [ "${LMSUGGEST_LLAMA_SERVER+x}" != x ] &&
           [ ! -x "$root/bin/llama-server" ] && { [ ! -f "$server" ] || [ ! -x "$server" ]; }; then
            install_llama_server
        fi
        if [ "${LMSUGGEST_MODEL+x}" != x ]; then
            "$root/bin/lmsuggest" download
        fi
        "$root/bin/lmsuggest" stop
    fi

    printf '%s\n' 'Add the install directory to PATH, then put this at the top of ~/.zshrc:' \
        'eval "$(lmsuggest init zsh)"' 'Open a new terminal to start using lmsuggest.'
}

main "$@"
