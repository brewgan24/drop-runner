# Drop Runner

A small GTK 4 desktop launcher for Linux. Drag and drop an `.AppImage` or a tar archive onto the window and run it — no terminal needed.

## Features

- Drag & drop or pick `.AppImage`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.bz2`, `.tar.zst`, `.tar`
- Extracts archives to `~/.local/share/drop-runner/apps/` and auto-detects the main executable; lets you choose when there are several candidates
- Loading indicator while extracting, installing packages, and opening the app
- Creates or refreshes application-menu shortcuts (`drop-runner-*.desktop`) for extracted apps and AppImages, including extracting the AppImage icon
- On Arch-based distros, detects missing shared libraries, shows a Polkit password dialog, installs the owning packages via `pacman -F` / `pacman -S`, then relaunches the app
- Logs to `~/.local/share/drop-runner/logs/`

## Requirements

- Linux with GTK 4 (developed on CachyOS/Arch with KDE Plasma Wayland)
- Rust toolchain (edition 2024) and GTK 4 development files (`gtk4`)
- `tar`
- Optional: `xdotool` for window detection on X11/XWayland
- For automatic dependency installation: Arch-based distro with `pacman`, `pkexec`, and a Polkit authentication agent

## Build

```sh
cargo build --release
```

## Run

```sh
./target/release/drop-runner
```

You can also pass a file path to open it directly:

```sh
./target/release/drop-runner ~/Downloads/App.AppImage
```

## Install (user-local)

```sh
install -Dm755 target/release/drop-runner ~/.local/bin/drop-runner
install -Dm644 assets/drop-runner.svg ~/.local/share/icons/hicolor/scalable/apps/drop-runner.svg

mkdir -p ~/.local/share/applications
sed "s|@EXEC@|$HOME/.local/bin/drop-runner|" packaging/id.ikas.DropRunner.desktop \
  > ~/.local/share/applications/id.ikas.DropRunner.desktop

gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor 2>/dev/null || true
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

Optional: generate PNG icon sizes from the SVG with `rsvg-convert`:

```sh
for s in 16 22 24 32 48 64 128 256; do
  install -Dm644 <(rsvg-convert -w $s -h $s assets/drop-runner.svg) \
    ~/.local/share/icons/hicolor/${s}x${s}/apps/drop-runner.png
done
```

## How it works

- AppImages are detected by their ELF header and `AI` marker, made executable if needed, and run with `APPIMAGE_EXTRACT_AND_RUN=1` when FUSE 2 is unavailable.
- Tar archives are extracted with `tar`, scanned for executable candidates, and the program matching the archive name (or the only candidate) is launched automatically.
- Menu shortcuts are written to `~/.local/share/applications/drop-runner-<slug>.desktop`.
- Window detection uses `xdotool` on X11/XWayland; on native Wayland the app still launches and Drop Runner reports that the window could not be confirmed automatically.
