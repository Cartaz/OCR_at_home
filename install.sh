#!/usr/bin/env bash
# Installazione nativa Rust + llama.cpp SYCL-only di GLM OCR per CachyOS/Arch Linux.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALL_DIR="${GLM_OCR_INSTALL_DIR:-$HOME/Programmi/OCR_at_home}"
BIN_LINK_DIR="$HOME/.local/bin"
LLAMA_BIN_DIR="$INSTALL_DIR/bin"
LLAMA_LIB_DIR="$INSTALL_DIR/lib"
CACHE_DIR="$SCRIPT_DIR/.cache"
LLAMA_SRC="$CACHE_DIR/llama.cpp"
LLAMA_BUILD="$LLAMA_SRC/build-glm-ocr-sycl"
LLAMA_CPP_REPO="https://github.com/ggml-org/llama.cpp.git"
LLAMA_CPP_COMMIT="07822bddf80d73f1168e592c52e69caaff820f9c"
APP_ID="com.glm-ocr.app"
SYCL_DEVICE_SELECTOR="${ONEAPI_DEVICE_SELECTOR:-level_zero:0}"

log() { printf '\n==> %s\n' "$*"; }
warn() { printf '\nATTENZIONE: %s\n' "$*" >&2; }

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
    warn "Toolchain Rust (cargo) non trovata. Installa rustup prima di proseguire."
    exit 1
fi

log "Compilazione binario Rust (--release)"
cargo build --manifest-path "$SCRIPT_DIR/Cargo.toml" --release --locked --bin glm-ocr

mkdir -p "$INSTALL_DIR" "$LLAMA_BIN_DIR" "$LLAMA_LIB_DIR" "$BIN_LINK_DIR"
install -m755 "$SCRIPT_DIR/target/release/glm-ocr" "$INSTALL_DIR/glm-ocr"
ln -sfn "$INSTALL_DIR/glm-ocr" "$BIN_LINK_DIR/glm-ocr"

for doc in README.md CHANGELOG.md; do
    if [[ -f "$SCRIPT_DIR/$doc" ]]; then
        install -m644 "$SCRIPT_DIR/$doc" "$INSTALL_DIR/$doc"
    fi
done

sycl_llama_works() {
    local bin="$1"
    local lib_dir="$2"
    [[ -x "$bin" ]] || return 1
    local output
    if ! output="$(
        ZES_ENABLE_SYSMAN=1 \
        ONEAPI_DEVICE_SELECTOR="$SYCL_DEVICE_SELECTOR" \
        LD_LIBRARY_PATH="$lib_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
            "$bin" --list-devices 2>&1
    )"; then
        return 1
    fi
    grep -Eiq '(^|[[:space:]])SYCL[0-9]+[[:space:]]*:' <<<"$output"
}

# Vero se il binario è stato compilato dalla revisione pinnata.
llama_is_pinned() {
    local bin="$1"
    local lib_dir="$2"
    [[ -x "$bin" ]] || return 1
    local commit
    commit="$(
        LD_LIBRARY_PATH="$lib_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$bin" --version 2>&1 |
            sed -nE 's/.*commit ([0-9a-f]{7,40}).*/\1/p;s/^version: [0-9]+ \(([0-9a-f]{7,40})\).*/\1/p' |
            head -n1
    )" || return 1
    [[ -n "$commit" && "$LLAMA_CPP_COMMIT" == "$commit"* ]]
}

install_llama() {
    local src_bin="$1"
    local src_lib="$2"
    local lib
    # I file vengono sostituiti, mai sovrascritti: un server in esecuzione tiene i suoi.
    shopt -s nullglob
    for lib in "$src_lib"/libggml*.so* "$src_lib"/libllama*.so* "$src_lib"/libmtmd*.so*; do
        cp -a --remove-destination "$lib" "$LLAMA_LIB_DIR/" || return 1
    done
    shopt -u nullglob
    install -m755 "$src_bin/llama-server" "$LLAMA_BIN_DIR/llama-server"
}

# Copia il primo llama-server SYCL funzionante che supera anche il controllo "$1".
copy_existing_sycl_llama() {
    local check="$1"
    local prefix
    for prefix in "$INSTALL_DIR/.venv" "$SCRIPT_DIR/.venv" \
        "${XDG_DATA_HOME:-$HOME/.local/share}/glm-ocr"; do
        if "$check" "$prefix/bin/llama-server" "$prefix/lib" \
            && sycl_llama_works "$prefix/bin/llama-server" "$prefix/lib"; then
            install_llama "$prefix/bin" "$prefix/lib"
            return
        fi
    done
    return 1
}

# Chiamata in una condizione, dove `set -e` non vale: ogni passo controlla il proprio esito.
build_sycl_llama() {
    if [[ ! -f /opt/intel/oneapi/setvars.sh ]]; then
        warn "Intel oneAPI non trovato: impossibile costruire il backend SYCL."
        return 1
    fi
    for cmd in git cmake make; do
        if ! command -v "$cmd" >/dev/null 2>&1; then
            warn "$cmd non trovato: impossibile compilare llama.cpp SYCL."
            return 1
        fi
    done

    log "Compilazione llama.cpp SYCL (pinned a $LLAMA_CPP_COMMIT)"
    mkdir -p "$CACHE_DIR"
    if [[ ! -d "$LLAMA_SRC/.git" ]]; then
        git clone --filter=blob:none "$LLAMA_CPP_REPO" "$LLAMA_SRC" || return 1
    fi
    git -C "$LLAMA_SRC" fetch --depth 1 origin "$LLAMA_CPP_COMMIT" || return 1
    git -C "$LLAMA_SRC" checkout --detach --force "$LLAMA_CPP_COMMIT" || return 1
    git -C "$LLAMA_SRC" clean -fdx || return 1

    rm -rf "$LLAMA_BUILD"
    local jobs="$(( ($(nproc) + 1) / 2 ))"
    (( jobs < 1 )) && jobs=1

    bash -c "
        set -eo pipefail
        export OCL_ICD_FILENAMES=\"\${OCL_ICD_FILENAMES:-}\"
        export ZES_ENABLE_SYSMAN=1
        source /opt/intel/oneapi/setvars.sh --force >/dev/null
        cmake -S '$LLAMA_SRC' -B '$LLAMA_BUILD' \
            -DGGML_SYCL=ON \
            -DCMAKE_C_COMPILER=icx \
            -DCMAKE_CXX_COMPILER=icpx \
            -DCMAKE_BUILD_TYPE=Release \
            -DLLAMA_OPENSSL=OFF
        cmake --build '$LLAMA_BUILD' --config Release --target llama-server -j'$jobs'
    " || return 1

    # Il server installato viene sostituito solo da uno che funziona.
    if ! llama_is_pinned "$LLAMA_BUILD/bin/llama-server" "$LLAMA_BUILD/bin" \
        || ! sycl_llama_works "$LLAMA_BUILD/bin/llama-server" "$LLAMA_BUILD/bin"; then
        warn "llama-server appena compilato non utilizzabile."
        return 1
    fi
    install_llama "$LLAMA_BUILD/bin" "$LLAMA_BUILD/bin"
}

if llama_is_pinned "$LLAMA_BIN_DIR/llama-server" "$LLAMA_LIB_DIR" \
    && sycl_llama_works "$LLAMA_BIN_DIR/llama-server" "$LLAMA_LIB_DIR"; then
    log "llama-server SYCL già presente in $LLAMA_BIN_DIR"
elif copy_existing_sycl_llama llama_is_pinned; then
    log "llama-server SYCL esistente copiato in $INSTALL_DIR"
elif build_sycl_llama \
    && sycl_llama_works "$LLAMA_BIN_DIR/llama-server" "$LLAMA_LIB_DIR"; then
    log "llama-server SYCL compilato in $LLAMA_BIN_DIR"
elif sycl_llama_works "$LLAMA_BIN_DIR/llama-server" "$LLAMA_LIB_DIR" \
    || copy_existing_sycl_llama sycl_llama_works; then
    warn "llama-server funziona ma non è la revisione $LLAMA_CPP_COMMIT: mantenuto quello esistente."
else
    warn "Installazione interrotta: nessun llama-server SYCL funzionante disponibile."
    warn "CPU e Vulkan non sono fallback consentiti da GLM OCR."
    exit 1
fi

log "Integrazione desktop utente"
DESKTOP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
mkdir -p "$DESKTOP_DIR" "$ICON_DIR"

cat > "$DESKTOP_DIR/$APP_ID.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=GLM OCR
Comment=Riconoscimento ottico locale con GLM-OCR e llama.cpp SYCL
Exec="$INSTALL_DIR/glm-ocr"
Icon=glm-ocr
Terminal=false
Categories=Office;Graphics;
StartupNotify=true
StartupWMClass=$APP_ID
EOF

if [[ -f "$SCRIPT_DIR/assets/icons/glm-ocr.svg" ]]; then
    install -m644 "$SCRIPT_DIR/assets/icons/glm-ocr.svg" "$ICON_DIR/glm-ocr.svg"
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi

log "Installazione nativa Rust completata"
printf 'Directory installazione:\n  %s\n' "$INSTALL_DIR"
printf 'Binario:\n  %s (symlink: %s)\n' "$INSTALL_DIR/glm-ocr" "$BIN_LINK_DIR/glm-ocr"
printf 'Runtime SYCL:\n  %s\n' "$LLAMA_BIN_DIR/llama-server"
