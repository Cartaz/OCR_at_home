# Maintainer: Cartaz
pkgname=glm-ocr
pkgver=2.0.1
pkgrel=1
pkgdesc="OCR locale con GLM-OCR e llama.cpp SYCL (Rust nativo)"
arch=('x86_64')
url="https://github.com/Cartaz/OCR_at_home"
license=('MIT')
depends=(
    'poppler'
    'llama-cpp'
    'ggml-sycl'
)
makedepends=('git' 'cargo')
# L'LTO di makepkg rompe il codice C di ring; Cargo applica già il proprio.
options=(!lto)
source=("$pkgname::git+https://github.com/Cartaz/OCR_at_home.git")
sha256sums=('SKIP')

pkgver() {
    cd "$srcdir/$pkgname"
    printf "2.0.1.r%s.g%s" "$(git rev-list --count HEAD)" "$(git rev-parse --short HEAD)"
}

build() {
    cd "$srcdir/$pkgname"
    cargo build --release --locked --bin glm-ocr
}

package() {
    install -Dm755 "$srcdir/$pkgname/target/release/glm-ocr" "$pkgdir/usr/bin/glm-ocr"

    install -Dm644 "$srcdir/$pkgname/LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"

    install -Dm644 \
        "$srcdir/$pkgname/assets/icons/glm-ocr.svg" \
        "$pkgdir/usr/share/icons/hicolor/scalable/apps/glm-ocr.svg"

    install -dm755 "$pkgdir/usr/share/applications"
    cat > "$pkgdir/usr/share/applications/com.glm-ocr.app.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=GLM OCR
Comment=Riconoscimento ottico locale con GLM-OCR e llama.cpp SYCL
Exec=glm-ocr
Icon=glm-ocr
Terminal=false
Categories=Office;Graphics;
StartupNotify=true
StartupWMClass=com.glm-ocr.app
EOF
}
