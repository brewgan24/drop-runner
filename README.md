# Drop Runner

[![CI](https://github.com/brewgan24/drop-runner/actions/workflows/ci.yml/badge.svg)](https://github.com/brewgan24/drop-runner/actions/workflows/ci.yml)

A small GTK 4 desktop launcher for Linux. Drag and drop an `.AppImage` or a tar archive
onto the window and run it — no terminal needed. If the application needs system
libraries that are not installed yet, Drop Runner finds the packages in your
distribution's repositories, shows you the list, and installs them through the system
Polkit password dialog.

[Bahasa Indonesia](README.id.md)

## Features

- Drag & drop or file picker for `.AppImage` and tar archives (`.tar.gz`, `.tgz`,
  `.tar.xz`, `.txz`, `.tar.bz2`, `.tar.zst`, `.tar`). You can also pass files as
  command line arguments or use "Open with Drop Runner" from a file manager.
- Archives are extracted to `~/.local/share/drop-runner/apps/<name>`; the main program
  is detected automatically and you can pick one when the archive contains several.
  Bundled `lib/` directories are added to `LD_LIBRARY_PATH` automatically.
- Application-menu shortcuts are created for AppImages and extracted apps, including
  the icon extracted from the AppImage (`.DirIcon`, symlinks included).
- Loading indicator while extracting, searching, installing packages and launching.
- Missing shared libraries are detected both at startup and at runtime (`dlopen`
  failures such as `cannot open shared object file`, `Failed to load`,
  `Cannot load library`).
- Package lookup for Arch (`pacman -F`), Debian/Ubuntu (`apt-file` + `apt`), Fedora
  (`dnf`) and openSUSE (`zypper`), with distro detection from `/etc/os-release`.
- The package plan is shown before any password prompt. The Polkit dialog only appears
  after you confirm. Missing sonames that no package provides are reported clearly.
- When an app keeps failing after installing packages, Drop Runner retries automatically
  (at most 5 rounds), then stops with a clear message and log access.
- **Run without installing** and **View log** actions with an explanation of the
  consequences, plus a built-in monospace log viewer.
- **Copy command** buttons for manual installation when automatic installation is not
  possible (for example when `apt-file` is missing, the package search database needs
  a refresh, or the distro is not supported).
- Per-app dependency notes: packages installed for an app are recorded in
  `~/.local/share/drop-runner/state.tsv` so they can be reviewed and uninstalled later.
- Built-in **Installed apps** manager: disk usage per app, open, remove (shortcut, icon,
  log, state and extracted folder; original AppImages are kept), update from a newer
  source archive, and uninstall packages that were added for a specific app.
- `--help` and `--version`.

## Download

Grab the latest AppImage from the
[Releases](https://github.com/brewgan24/drop-runner/releases) page and verify it:

```sh
sha256sum -c DropRunner-<version>-x86_64.AppImage.sha256
chmod +x DropRunner-<version>-x86_64.AppImage
./DropRunner-<version>-x86_64.AppImage
```

- Platform: Linux x86_64, glibc **2.35 or newer** (built on Ubuntu 22.04).
- The AppImage ships a **static type2 runtime**, so `libfuse2` is **not** required.
- GTK 4 and its dependencies are bundled inside the AppImage.

## Requirements

### Runtime

| Component | Needed for |
| --- | --- |
| `tar` | Extracting archives |
| `pkexec` + a Polkit authentication agent (usually part of the desktop) | Installing/removing packages via the GUI password dialog, refreshing search databases |
| Package manager of your distro (`pacman`, `apt`, `dnf` or `zypper`) | Package search and installation |
| `apt-file` (Debian/Ubuntu) | Finding packages that provide a soname; Drop Runner tells you the command if it is missing |
| `xdotool` (optional) | Detecting the application window on X11/XWayland |
| `xdg-desktop-portal` + backend (optional) | Native file picker on Wayland |

### Build

- Rust 1.92 or newer (required by gtk4 0.11.5)
- GTK 4 **4.6 or newer** development files (the only direct crate is `gtk4` 0.11.5 with
  the `v4_6` feature; `gtk::FileChooserNative` is used instead of the GTK 4.10
  `FileDialog`)
- `pkg-config`, a C compiler, `tar`, and for the AppImage build also `curl` and
  `rsvg-convert`

Package names:

| Distro | Build packages |
| --- | --- |
| Arch / CachyOS / Manjaro | `base-devel rust gtk4 tar polkit` (plus `librsvg curl` for AppImage) |
| Debian / Ubuntu | `build-essential pkg-config libgtk-4-dev gir1.2-gtk-4.0 tar pkexec apt-file` (plus `librsvg2-bin curl` for AppImage) |
| Fedora | `gcc pkgconf-pkg-config gtk4-devel rust cargo tar polkit` (plus `librsvg2-tools curl` for AppImage) |
| openSUSE | `gcc pkg-config gtk4-devel rust cargo tar polkit` (plus `rsvg-convert curl` for AppImage) |

## Usage

```text
drop-runner [FILE...]

  -h, --help       Show help
  -V, --version    Show version
```

Without arguments the main window opens and you can drag files onto it or use
**Choose file…**. Drop files from a file manager or pass them directly:

```sh
drop-runner ~/Downloads/SomeApp-1.2-x86_64.AppImage
```

## How missing libraries are handled

1. Drop Runner runs the app and captures its output in
   `~/.local/share/drop-runner/logs/<program>.log`.
2. If it exits with a linker error (or logs a `dlopen`/plugin load failure while still
   running), sonames such as `libayatana-indicator3.so.7` are extracted from the log.
3. Drop Runner searches the distribution repositories for the owning packages and shows
   a plan: which library maps to which package, which sonames were not found, and what
   will be installed.
4. Only after you click the install button does Drop Runner ask for your password through
   the system Polkit dialog (`pkexec`). You can also **Copy command** and run it yourself,
   **Run without installing**, or **View log**.
5. After a successful install the app is relaunched and the packages are recorded as
   dependencies of that app. If new libraries are still missing, the search/install step
   repeats automatically, up to 5 rounds. For runtime `dlopen` failures, Drop Runner
   offers a **Install missing libraries** button and tells you to restart the app.
6. If a soname is not provided by any package in the repositories, or the distro/tool is
   unsupported, the window explains the problem and offers a manual command to copy.

### Package backends

| Distro family | Search | Install / remove / refresh via `pkexec` |
| --- | --- | --- |
| Arch and derivatives (CachyOS, Manjaro, EndeavourOS, …) | `pacman -Fq <lib>` | `pacman -S --noconfirm --needed`, `pacman -R --noconfirm`, `pacman -Fy --noconfirm` |
| Debian, Ubuntu, Mint, Pop!_OS, … | `apt-file search <lib>` | `env DEBIAN_FRONTEND=noninteractive apt-get install -y`, `apt-get remove -y`, `apt-file update` |
| Fedora, RHEL, Rocky, Alma, … | `dnf repoquery --whatprovides <lib>` (fallback `dnf provides`) | `dnf install -y`, `dnf remove -y`, `dnf -q makecache` |
| openSUSE / SLES | `zypper --non-interactive --xmlout search --provides <lib>` | `zypper --non-interactive install`, `remove`, `refresh` |

If the package search database is missing (e.g. `pacman -F` has never been downloaded or
`apt-file` cache is empty), Drop Runner offers to refresh it through the Polkit dialog
first — no packages are installed during that step. The output of every privileged
command is logged to `~/.local/share/drop-runner/logs/install.log`.

## Installed apps manager

Click **Installed apps** on the main window to see every app started through Drop Runner
(plus older `drop-runner-*.desktop` shortcuts):

- **Open** — launch the app again.
- **Remove** — delete the menu shortcut, icon, log and state. For extracted archives the
  folder under `~/.local/share/drop-runner/apps/` is deleted too; original AppImage files
  are never deleted. System packages are **not** removed automatically.
- **Update** — shown when the source archive is newer than the extracted copy; extracts
  it again and replaces the old app.
- **Uninstall dependencies** — shown for apps with recorded dependencies; asks for
  confirmation (and the Polkit password) and removes those packages, then clears the
  note. Packages shared with other software may affect it.

## Files and paths

| Path | Purpose |
| --- | --- |
| `~/.local/share/drop-runner/apps/<name>/` | Extracted archives |
| `~/.local/share/drop-runner/logs/` | Per-app logs and `install.log` |
| `~/.local/share/drop-runner/icons/` | Icons extracted from AppImages |
| `~/.local/share/drop-runner/state.tsv` | Installed apps metadata and recorded dependencies |
| `~/.local/share/applications/drop-runner-<slug>.desktop` | Menu shortcuts for apps run through Drop Runner |

## Build from source

```sh
cargo build --release
cargo test
./target/release/drop-runner
```

User-local install:

```sh
install -Dm755 target/release/drop-runner ~/.local/bin/drop-runner
install -Dm644 assets/drop-runner.svg ~/.local/share/icons/hicolor/scalable/apps/drop-runner.svg
mkdir -p ~/.local/share/applications
sed "s|@EXEC@|$HOME/.local/bin/drop-runner|" packaging/id.ikas.DropRunner.desktop \
  > ~/.local/share/applications/id.ikas.DropRunner.desktop
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor 2>/dev/null || true
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

PNG icon sizes can be generated with `rsvg-convert` into
`~/.local/share/icons/hicolor/<size>x<size>/apps/drop-runner.png`.

## Building the AppImage

```sh
./scripts/build-appimage.sh
```

The script:

1. builds the release binary with Cargo;
2. downloads pinned `linuxdeploy`, `linuxdeploy-plugin-gtk` (GTK 4 mode), `appimagetool`
   and the static `type2-runtime` into `target/appimage/tools`;
3. bundles GTK 4, libraries, GIO modules, GdkPixbuf loaders, schemas, desktop entry,
   icon and AppStream metadata into an AppDir;
4. writes `dist/DropRunner-<version>-x86_64.AppImage` and its `.sha256` file.

Build the official release on **Ubuntu 22.04** (glibc 2.35, GTK 4.6) so the binary runs
on many x86_64 distributions. The helper AppImages are executed with
`APPIMAGE_EXTRACT_AND_RUN=1`, so FUSE is not needed on the build machine either. GitHub
Actions runs the same script for every push (CI artifact) and publishes the AppImage and
checksum on tags `v*`.

## Limitations

- Linux x86_64 only for the released AppImage.
- Window detection uses `xdotool` on X11/XWayland. On native Wayland Drop Runner still
  launches the app and reports that the window could not be confirmed automatically.
- Archives containing only source code need to be compiled first; Drop Runner tells you
  when it detects source markers (`configure`, `Makefile`, `CMakeLists.txt`, `meson.build`,
  `Cargo.toml`, `setup.py`, `pyproject.toml`).
- When `libfuse2` is not available, AppImages are run with `APPIMAGE_EXTRACT_AND_RUN=1`,
  which extracts them to a temporary directory on each start (slower, but works without
  FUSE).
- Package search relies on the distribution's file/provides database; newly added
  packages may require refreshing that database first.

## License

MIT — see [LICENSE](LICENSE). Changelog: [CHANGELOG.md](CHANGELOG.md).
