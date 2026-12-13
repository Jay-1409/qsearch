# QSearch

QSearch indexes text in your local images and searches it from your browser. The Rust app ships as one executable with SQLite, English OCR, and the browser UI built in. It serves the interface on `127.0.0.1` and processes images locally.

## Build and run

Build with stable Rust, CMake 3.16 or newer, and a C/C++ toolchain. Use the Xcode command line tools on macOS, a compiler such as GCC on Linux, or Visual Studio Build Tools with Desktop development with C++ on Windows. The OCR engine and its native dependencies are bundled with the source.

Build and run from the repository root.

```sh
cargo build --release --locked --manifest-path rust/Cargo.toml
./rust/target/release/qsearch "/path/to/images"
```

Run the executable on Windows with PowerShell.

```powershell
.\rust\target\release\qsearch.exe "C:\Pictures"
```

Copy the executable to another machine running the same OS and architecture. A desktop browser is needed for the UI. Use `--index-only` to scan headlessly, `--no-open` to print the URL without launching the browser, or `--help` to list all options.

Search matches whole words, ignoring case. With several terms, the image must contain each word. Click a result to open the original, or use **Load more** to see the next page. Search works while indexing runs. The app recognizes English text in JPEG, PNG, WebP, AVIF, GIF, and TIFF files up to 64 million pixels. Animated and multipage files use the first frame or page.

## Reuse an existing index

Launch QSearch with the same image folder and `--data-dir` you used with the Node app. The default is `.qsearch` relative to the launch directory, so launch the Rust executable from the same directory as before if you used the default. The Rust app opens the existing SQLite database in place. It reuses successful records with unchanged file stamps and the same `--max-edge` setting. A scan retries failed images, adds new ones, updates changed ones, and removes deleted entries after a complete walk. The Node app can also open indexes created or updated by Rust.

The original app and its instructions are in [legacy/](legacy/README.md). From the repository root, `npm ci --prefix legacy` installs its dependencies and `node legacy/cli.js "/path/to/images"` runs it with the original default cache location.

## Verify

```sh
cargo test --locked --manifest-path rust/Cargo.toml
npm ci --prefix legacy
npm test --prefix legacy
node rust/tests/legacy-compat.mjs
```

The standalone test copies the executable to a temporary directory and runs it without tools on `PATH`. The compatibility test creates a real Node index, reuses it in Rust, and checks that Node can reuse Rust's updates. The [build workflow](.github/workflows/rust.yml) runs both checks and uploads native executables for Linux, macOS, and Windows.
