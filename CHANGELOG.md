# Changelog

All notable changes to Drop Runner are documented in this file. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project follows
[Semantic Versioning](https://semver.org/).

## [0.1.0] - 2026-12-28

First public release.

### Added

- Drag & drop (or file picker) for `.AppImage` and tar archives (`.tar.gz`, `.tgz`,
  `.tar.xz`, `.txz`, `.tar.bz2`, `.tar.zst`, `.tar`).
- Automatic extraction to `~/.local/share/drop-runner/apps/<name>`, main-executable
  detection with a manual picker when several programs are found, and source-archive
  detection.
- Automatic application-menu shortcuts for AppImages and extracted apps, including icon
  extraction from the AppImage (`.DirIcon`, symlinks supported).
- Loading indicator while extracting, searching, installing packages and launching apps.
- Cross-distro missing-library handling: package lookup via `pacman -F` (Arch),
  `apt-file` + `apt` (Debian/Ubuntu), `dnf` (Fedora) and `zypper` (openSUSE), with distro
  detection from `/etc/os-release`.
- Package plan shown before any privilege prompt; the Polkit password dialog is only
  requested after the user confirms the install. Missing sonames are reported clearly.
- Clear errors and manual instructions when a search tool (e.g. `apt-file`) is not
  installed, a search database needs refreshing (`pacman -Fy`, `apt-file update`), or
  the distro is unsupported — with a **Copy command** button.
- Automatic install loop (up to 5 rounds) when the same app keeps failing on missing
  libraries, then a clear stop message with log access.
- Detection of runtime `dlopen` failures (`cannot open shared object file`,
  `Failed to load`, `Cannot load library`) while the app keeps running, with an offer to
  install the missing libraries.
- **Run without installing** and **View log** actions, with an explanation of the
  consequences, plus a built-in log viewer window.
- `LD_LIBRARY_PATH` automatically includes bundled `lib/` directories of extracted
  archives.
- Per-app dependency notes in `~/.local/share/drop-runner/state.tsv`: packages added for
  an app can be reviewed and uninstalled later.
- Installed apps manager: list apps with disk usage, open, remove shortcuts/logs/extracted
  files (original AppImages are kept), update from a newer source archive, and uninstall
  the packages added for an app.
- `--version` and `--help` command line flags.
- AppImage release built on Ubuntu 22.04 (glibc >= 2.35) with a static type2 runtime, so
  no `libfuse2` is required; `.sha256` checksum published with each release.
- GitHub Actions workflows for CI and tagged releases, MIT license, English and
  Indonesian documentation.

### Fixed

- Crash when a file was dropped or the install button was clicked after the process
  watcher timer had already stopped (timer source was removed twice).
- GTK requirement lowered from 4.10 to 4.6 by replacing `FileDialog` with
  `FileChooserNative` and dropping the `v4_10` feature, allowing builds on
  Ubuntu 22.04 and other LTS distributions.
- "Open with Drop Runner" from a file manager now reuses the existing window instead of
  opening a new one for every request.
- AppImages run without FUSE 2 are launched with `APPIMAGE_EXTRACT_AND_RUN=1`.
