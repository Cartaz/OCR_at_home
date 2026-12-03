# GLM OCR

GLM OCR is a native Rust desktop OCR application for Linux (first-class KDE Plasma / Wayland on CachyOS/Arch Linux). The Dark Neumorphism interface is built with `iced` (`tiny-skia` CPU renderer); OCR inference is performed locally by an app-owned `llama-server` built with Intel SYCL and the pinned `ggml-org/GLM-OCR-GGUF` model.

## Runtime assumptions

The supported production path is:

- Linux desktop, first-class CachyOS/Arch Linux on Wayland;
- Intel GPU exposed through SYCL / Level Zero;
- Intel oneAPI available at `/opt/intel/oneapi/setvars.sh` when `llama-server` must be built;
- Poppler CLI tools (`pdfinfo`, `pdftoppm`) for crash-isolated PDF rendering;
- local `llama-server` only, bound to `127.0.0.1` and owned by this application;
- no CPU or Vulkan inference fallback.

## Install

From a clean checkout:

```bash
chmod +x install.sh
./install.sh
```

`install.sh`:

- builds the stripped `--release` binary `glm-ocr` and installs it to `~/Programmi/OCR_at_home/glm-ocr` (with symlink `~/.local/bin/glm-ocr`);
- reuses a `llama-server` built from the pinned `llama.cpp` revision, or compiles it with `GGML_SYCL=ON` and installs `llama-server` + SYCL shared libraries into `~/Programmi/OCR_at_home/{bin,lib}`;
- installs the per-user desktop entry (`com.glm-ocr.app.desktop`) and SVG icon.

On machines with more than one Intel GPU, export `ONEAPI_DEVICE_SELECTOR` (default `level_zero:0`) before running the installer or the app.

### Arch package (alternative)

`PKGBUILD` builds a `glm-ocr` package from git relying on the system `poppler`, `llama-cpp`, and `ggml-sycl` packages.

## Launch

```bash
glm-ocr
# or directly:
~/Programmi/OCR_at_home/glm-ocr
```

Only one instance runs per user: launching it again shows the existing window.

Inputs: PNG, JPEG, BMP, TIFF (all pages), WebP, GIF (first frame) and PDF. Drag and drop works on X11; on Wayland use the file dialog (`Ctrl+O`) or paste an image (`Ctrl+V`).

## Application data

All existing user data from v1.x is preserved with 100% compatibility:

- settings: `${XDG_CONFIG_HOME:-~/.config}/glm-ocr/settings.json`;
- application log: `${XDG_CONFIG_HOME:-~/.config}/glm-ocr/glm-ocr.log`;
- llama-server log: `${XDG_CONFIG_HOME:-~/.config}/glm-ocr/llama-server.log`;
- GGUF model cache: `${XDG_CACHE_HOME:-~/.cache}/glm-ocr/models/gguf`;
- clipboard images staged for OCR: `${XDG_CACHE_HOME:-~/.cache}/glm-ocr/inputs` (`flock`-locked per session, removed on exit, orphans purged at next start);
- OCR output: `glm-ocr-output` in the XDG documents folder, unless changed in Settings.

## Workspace layout

- `crates/ocr-core`: pure domain logic (settings, models, cancellation, event bus, collision-free `hard_link` output writer with multi-page rollback, session staging, batch manager, controller);
- `crates/ocr-image`: in-place BT.601 contrast preprocessing, JPEG Q80/Base64 payload prep, multi-page TIFF, and bounded Poppler PDF rendering;
- `crates/ocr-runtime`: SYCL `llama-server` discovery/probing, pinned Hugging Face GGUF downloader with SHA-256 `.verified` sidecar compatibility, REST `/v1/chat/completions` client, and process-group backend;
- `crates/ocr-ui`: `iced::daemon` + `tiny-skia` Dark Neumorphism desktop shell (`glm-ocr`).

## Development

```bash
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --bin glm-ocr
```

Open work is listed in [ROADMAP.md](ROADMAP.md); the last audit is in [ANALISI.md](ANALISI.md). Planning documents of the Python releases are in `docs/archive/`.

## License

[MIT](LICENSE)
