# Building STRILA from source

## Requirements

- Windows 10 or 11, 64-bit.
- [Rust](https://rustup.rs/), current stable. Either toolchain works:
  - `x86_64-pc-windows-gnu`: no Visual Studio needed; this is what `build.bat` installs;
  - `x86_64-pc-windows-msvc`: needs *Build Tools for Visual Studio* with the C++ workload.
- Git, if you clone the repository.

STRILA has no C dependencies beyond what the Rust toolchain provides: audio uses WASAPI through `cpal`, TLS uses
Windows SChannel through `native-tls`, graphics use OpenGL through `glow`.

## One-click build

```bat
git clone https://github.com/yevheniikhan/strila.git
cd strila
build.bat
```

`build.bat` installs Rust (GNU host) if `cargo` is missing, runs `cargo build --release` and copies
`target\release\strila.exe` next to the script. The first build takes 3–8 minutes; later builds take seconds.

`run_tests.bat` runs the test suite.

## Manual build

```bat
cargo test --release
cargo build --release
target\release\strila.exe
```

`build.rs` embeds the icon (`assets/strila.ico`) and version details into `strila.exe`. This needs a resource compiler:
`rc.exe` from the Windows SDK (MSVC toolchain, used in CI) or `windres` (MinGW). Without one the build still succeeds,
only the `.exe` file has the default icon in Explorer; the window icon is set at runtime either way.

Release builds use thin LTO and strip symbols (about 15 MB). In release builds the console window is hidden
(`windows_subsystem = "windows"`); debug builds keep it for log output.

## Linux (development only)

The code builds and tests on Linux, which is handy for development and screenshots, but Windows is the only supported
platform. You need ALSA and GTK development packages:

```bash
sudo apt install libasound2-dev libgtk-3-dev libxkbcommon-dev
cargo test
STRILA_DEMO=1 STRILA_PAGE=subtitles cargo run
```

`STRILA_DEMO=1` fills the window with sample data; `STRILA_PAGE` opens an inspector page
(`connection`, `audio`, `subtitles`, `session`, `dialogue`, `log`).

## Continuous integration

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs on every push and pull request:

1. sets up stable Rust on `windows-latest` with a dependency cache;
2. `cargo test --release --locked`;
3. `cargo build --release --locked`;
4. packages `strila-<version>-windows-x64.zip` (exe, README, LICENSE, CHANGELOG, docs) with a SHA-256 checksum;
5. uploads it as the `strila-windows-x64` artefact (kept for 90 days).

## Releases

Versions follow [SemVer](https://semver.org/); the version lives in `Cargo.toml` and is shown in the window title
(for example `0.1.2-beta` is displayed as "0.1.2 beta"; CI builds also show the commit, e.g. "· fd40bc4").

To publish a release:

1. update `version` in `Cargo.toml` and add a section `## [x.y.z]` to [CHANGELOG.md](../CHANGELOG.md);
2. commit, then tag and push:

   ```bash
   git tag v0.1.2-beta
   git push origin v0.1.2-beta
   ```

3. CI builds and tests the tag, then the `release` job creates a GitHub release with the zip, the checksum and the
   CHANGELOG section as release notes. Tags containing a hyphen (`-beta`, `-rc`) are marked as pre-releases.

## Project layout

```
src/
  main.rs          entry point
  config.rs        settings, presets, migration
  i18n.rs          UA / EN strings
  secrets.rs       key storage
  logging.rs       log file and redaction
  audio.rs         capture, loopback, playback, resampling, files
  gemini.rs        Live API client and session engine
  controller.rs    one translation run
  transcript.rs    line assembly, dialogue store, exporters
  ui/              main window, design system, overlay and panel, fonts, shared state
docs/              user guides (uk, en), architecture, this file
```

See [architecture.md](architecture.md) for how the pieces fit together.
