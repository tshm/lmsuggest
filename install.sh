#!/bin/sh
set -eu

release=${LMSUGGEST_RELEASE_URL:-https://github.com/tshm/lmsuggest/releases/download/main-build}

usage() {
    echo 'Usage: sh install.sh [--with-llm] [https://host/source.tar.gz | file:///path/to/source.tar.gz]'
    echo "Default: Linux binary from $release"
}

make_tmp() {
    tmp=$(mktemp -d "$@")
    trap 'rm -rf -- "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
}

download() {
    curl -q -fsSL --proto '=https,file' --proto-redir '=https' --retry 3 --connect-timeout 15 \
        -o "$tmp/$1" "$2"
}

install_binary() {
    arch=$(uname -m)
    case $arch in
        x86_64|aarch64) ;;
        *) echo "No Linux binary for $arch. Build from source with Cargo." >&2; exit 1 ;;
    esac
    asset="lmsuggest-linux-$arch"
    download "$asset.sha256" "$release/$asset.sha256"
    expected=$(cat "$tmp/$asset.sha256")
    if [ "${2-}" = update ]; then
        current=$(sha256sum < "$1")
        if [ "${current%% *}  $asset" = "$expected" ]; then
            echo 'lmsuggest is already up to date.'
            exit 0
        fi
    fi
    echo "Downloading $asset..." >&2
    download "$asset" "$release/$asset"
    actual=$(cd "$tmp" && sha256sum "$asset")
    if [ "$actual" != "$expected" ]; then
        echo 'lmsuggest checksum mismatch.' >&2
        exit 1
    fi
    chmod 755 "$tmp/$asset"
    if [ "${2-}" = update ]; then
        "$1" stop
    fi
    mv -fT -- "$tmp/$asset" "$1"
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
    mkdir -p "$root/bin"
    ln -s -- "../lib/llama.cpp-$version/${server#"$bundle/"}" "$root/bin/llama-server"
}

validate_llm() {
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
}

install_llm() {
    server=$(command -v llama-server || :)
    if [ "${LMSUGGEST_LLAMA_SERVER+x}" != x ] && { [ ! -f "$server" ] || [ ! -x "$server" ]; }; then
        if [ ! -x "$root/bin/llama-server" ]; then
            install_llama_server
        fi
        echo "Make sure $root/bin is on PATH before starting lmsuggest."
    fi
    if [ "${LMSUGGEST_MODEL+x}" != x ]; then
        "$1" download
    fi
}

main() {
    # The embedded installer receives the running executable's absolute path.
    if [ "${1-}" = --update ] && [ "$#" -eq 2 ]; then
        make_tmp "${2%/*}/.lmsuggest.XXXXXXXX"
        install_binary "$2" update
        echo 'Updated lmsuggest. Open a new terminal to use it.'
        return
    fi

    root=${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}
    if [ "${1-}" = --install-llm ] && [ "$#" -eq 2 ]; then
        validate_llm
        make_tmp
        install_llm "$2"
        "$2" stop
        echo 'Open a new terminal and run lmsuggest check-llm to test inference.'
        return
    fi

    with_llm=0
    if [ "${1-}" = --with-llm ]; then
        with_llm=1
        shift
    fi
    [ "$#" -le 1 ] || { usage >&2; exit 2; }
    if [ "$#" -eq 1 ]; then
        case $1 in
            -h|--help) usage; exit 0 ;;
            https://?*|file:///?*) ;;
            *) usage >&2; exit 2 ;;
        esac
    fi

    [ "$(uname -s)" = Linux ] || { echo 'lmsuggest requires Linux.' >&2; exit 1; }
    for tool in curl sha256sum zsh; do
        command -v "$tool" >/dev/null || { echo "Required command not found: $tool" >&2; exit 1; }
    done
    zsh -fc 'v=(${(s:.:)ZSH_VERSION}); (( v[1] > 5 || (v[1] == 5 && v[2] >= 9) ))' || {
        echo 'lmsuggest requires Zsh 5.9 or later.' >&2
        exit 1
    }

    if [ "$with_llm" -eq 1 ]; then
        validate_llm
    fi

    make_tmp
    if [ "$#" -eq 0 ]; then
        mkdir -p "$root/bin"
        install_binary "$root/bin/lmsuggest"
    else
        echo 'Downloading lmsuggest source...' >&2
        download source.tar.gz "$1"
        tar -xzf "$tmp/source.tar.gz" -C "$tmp" --strip-components=1
        cargo install --locked --path "$tmp" --bin lmsuggest --root "$root"
    fi
    if [ "$with_llm" -eq 1 ]; then
        install_llm "$root/bin/lmsuggest"
    fi
    "$root/bin/lmsuggest" stop

    printf '%s\n' 'Add the install directory to PATH, then put this at the top of ~/.zshrc:' \
        'eval "$(lmsuggest init zsh)"' 'Open a new terminal to start using lmsuggest.'
}

main "$@"
