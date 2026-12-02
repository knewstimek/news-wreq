# news-wreq

news-wreq is an independently maintained fork of [wreq](https://github.com/0x676e67/wreq).
It brings wreq, wreq-util, btls, and the wreq Python bindings into one Cargo
workspace and retains the existing crate and Python import names.

## Why this fork exists

We use this fork to ship updates quickly on our own release schedule. We take
responsibility for reviewing, testing, and supporting the changes we ship,
including AI-assisted work. When we contribute upstream, we follow that
project's contribution guidelines.

## Browser profile platforms

Rust and Python profiles are intended for use on Windows, macOS, and Linux
hosts. The emulation platform controls the User-Agent and Client Hints
independently of the host. For example, a client running on Ubuntu can select
either the Linux or Windows profile.

Chrome 158 provides presets for Windows, macOS, desktop Linux (including
Ubuntu), and Android. Use Rust `Profile::Chrome158` or Python
`Emulation.Chrome158` with the desired platform. In Python, for example:

```python
from wreq.emulation import Emulation, Platform

profile = Emulation(profile=Emulation.Chrome158, platform=Platform.Linux)
```

When updating a Chrome profile, carry forward the existing desktop and
Android presets, verify the headers for each supported platform, and record
the operating systems on which native builds and browser comparisons were
actually verified. The Linux wheel workflow below provides a Linux x86-64
artifact. Building a wheel for another host uses the source-build steps.

## Source revisions

| Component | Upstream commit |
| --- | --- |
| [wreq](https://github.com/0x676e67/wreq/tree/a7029ea84f7e79858da7cde7c9dc6be4903bebbd) | a7029ea84f7e79858da7cde7c9dc6be4903bebbd |
| [wreq-util](https://github.com/0x676e67/wreq-util/tree/917d2581d6761a94db66466caa6c2eb4d4cdbd43) | 917d2581d6761a94db66466caa6c2eb4d4cdbd43 |
| [btls](https://github.com/0x676e67/btls/tree/3c1dd080ba617d78c63cd09285d2ce31abcdcbf9) | 3c1dd080ba617d78c63cd09285d2ce31abcdcbf9 |
| [wreq-python](https://github.com/0x676e67/wreq-python/tree/0e0849338162527721529c0c07cfe8f86d2e04cc) | 0e0849338162527721529c0c07cfe8f86d2e04cc |

Each component retains its upstream license files. BoringSSL is pinned by the
gitlink under btls. Cargo dependency versions are recorded in the root lockfile.

## Local checkout

```sh
git submodule update --init --depth 1
cargo metadata --locked --format-version 1
```

## Python wheel

With Python 3.11 or later and maturin installed, build the wheel from the
workspace root after initializing the BoringSSL submodule.

```sh
maturin build --locked --release --manifest-path bindings/python/Cargo.toml
```

The wheel retains `import wreq` and uses this checkout's `wreq`, `wreq-util`,
and `btls`. Install the generated wheel from `target/wheels`. The Python
distribution version carries this fork's local version suffix.

### Windows x64

Use the MSVC C++ build tools and Windows SDK, CMake, and LLVM's libclang.
The default BoringSSL build uses NASM for x64 assembly. If bindgen cannot
find libclang, set its search path to the LLVM bin directory that contains
both clang and libclang.dll.

```powershell
$env:LIBCLANG_PATH = Split-Path (Get-Command clang.exe).Source
```

If NASM is unavailable, configure BoringSSL without assembly through a
temporary CMake toolchain file. From the workspace root in PowerShell:

```powershell
$toolchain = Join-Path ([IO.Path]::GetTempPath()) ("btls-" + [guid]::NewGuid() + ".cmake")
$previousToolchain = $env:CMAKE_TOOLCHAIN_FILE
try {
    @(
        'set(OPENSSL_NO_ASM ON CACHE BOOL "" FORCE)'
        'set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreadedDLL CACHE STRING "" FORCE)'
    ) | Set-Content -LiteralPath $toolchain -Encoding Ascii
    $env:CMAKE_TOOLCHAIN_FILE = $toolchain
    maturin build --locked --release --manifest-path bindings/python/Cargo.toml
} finally {
    $env:CMAKE_TOOLCHAIN_FILE = $previousToolchain
    Remove-Item -LiteralPath $toolchain
}
```

Apply the toolchain on the first CMake configure for this build. If an earlier
release build already created a CMake cache without it, run
`cargo clean -p btls-sys --release` before retrying. To run the focused
Rust TLS tests with the same toolchain, replace the maturin command with
`cargo test --locked -p wreq-util --features emulation-chromium-pki --lib --test trust_anchors`.

### Linux CI

The [Linux Python wheel workflow](.github/workflows/linux-wheel.yml) builds
and tests the Linux x86-64 wheel. Download the `wreq-manylinux-x86_64`
artifact from a successful workflow run and install the wheel inside the ZIP.
The workflow uses sccache to reuse compiled objects across runs.

`wreq.TlsOptions` accepts `client_hello_padding`, `post_handshake_auth`,
and `sigalgs_list`. For TLS 1.3 cipher ordering, pass
`tls13_cipher_list` with `wreq.Tls13Cipher` values. The upstream Python
binding's AES hardware overrides and `preserve_tls13_cipher_list` are
unavailable in this workspace's TLS API.

## C library

`bindings/c` builds `wreq_c.dll` (`libwreq_c.so` on Linux) so C, C++ and C#
programs can send requests with wreq's browser emulation. Four functions,
declared in [`bindings/c/wreq.h`](bindings/c/wreq.h), take and return UTF-8
JSON:

| Function | Purpose |
| --- | --- |
| `wreq_client_new(options)` | Client for `{"profile", "platform", "timeout_ms", "redirects"}`; names are wreq-util's serde names such as `chrome_157` and `windows` |
| `wreq_client_request(client, request)` | `{"method", "url", "headers": [[name, value]], "body": base64}` to `{"status", "url", "headers", "body": base64}` or `{"error"}` |
| `wreq_string_free(value)` | Frees a request result |
| `wreq_client_free(client)` | Frees a client |

The client keeps no cookies; callers send them as headers. Requests on one
client run one at a time. Set `retries: false` to disable automatic request
replays, and `max_response_bytes` to a positive byte limit enforced while
streaming the response. Omitting these options retains the existing defaults.

```sh
cargo build --locked --release -p wreq-c
cargo test --locked --release -p wreq-c
```

On Windows set `LIBCLANG_PATH` and, without NASM, the same no-assembly CMake
toolchain file as for the Python wheel. Keep that file at one path: the
BoringSSL CMake cache refers to it on later builds.
