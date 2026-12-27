# Drop Runner

[![CI](https://github.com/brewgan24/drop-runner/actions/workflows/ci.yml/badge.svg)](https://github.com/brewgan24/drop-runner/actions/workflows/ci.yml)

Peluncur desktop GTK 4 kecil untuk Linux. Seret dan lepaskan file `.AppImage` atau arsip
tar ke jendela Drop Runner untuk menjalankannya tanpa terminal. Jika aplikasi membutuhkan
pustaka sistem yang belum terpasang, Drop Runner mencari paketnya di repositori distro,
menampilkan daftar paket, lalu memasangnya melalui dialog kata sandi Polkit sistem.

[English](README.md)

## Fitur

- Seret & lepas atau pilih file `.AppImage` dan arsip tar (`.tar.gz`, `.tgz`, `.tar.xz`,
  `.txz`, `.tar.bz2`, `.tar.zst`, `.tar`). File juga bisa diberikan lewat argumen command
  line atau lewat "Buka dengan Drop Runner" dari file manager.
- Arsip diekstrak ke `~/.local/share/drop-runner/apps/<nama>`; program utama dideteksi
  otomatis dan Anda bisa memilih bila arsip berisi beberapa program. Folder `lib/` bawaan
  aplikasi otomatis masuk ke `LD_LIBRARY_PATH`.
- Pintasan menu aplikasi dibuat otomatis untuk AppImage dan aplikasi hasil ekstrak,
  termasuk ikon yang diambil dari dalam AppImage (`.DirIcon`, termasuk symlink).
- Indikator loading saat mengekstrak, mencari paket, memasang paket, dan membuka aplikasi.
- Pustaka yang kurang terdeteksi baik saat startup maupun saat aplikasi berjalan
  (kegagalan `dlopen` seperti `cannot open shared object file`, `Failed to load`,
  `Cannot load library`).
- Pencarian paket untuk Arch (`pacman -F`), Debian/Ubuntu (`apt-file` + `apt`), Fedora
  (`dnf`), dan openSUSE (`zypper`), dengan deteksi distro dari `/etc/os-release`.
- Daftar paket ditampilkan sebelum meminta kata sandi. Dialog Polkit baru muncul setelah
  Anda menekan tombol pasang. Soname yang tidak disediakan paket mana pun dijelaskan
  dengan jelas.
- Bila aplikasi masih kekurangan pustaka setelah paket dipasang, Drop Runner mencoba
  otomatis lagi (maksimal 5 putaran), lalu berhenti dengan pesan jelas dan akses ke log.
- Tombol **Jalankan tanpa memasang** dan **Lihat log** disertai penjelasan dampaknya,
  serta jendela penampil log monospace bawaan.
- Tombol **Salin perintah** untuk pemasangan manual bila pemasangan otomatis tidak bisa
  dipakai (misalnya `apt-file` belum terpasang, database pencarian perlu diperbarui, atau
  distro belum didukung).
- Catatan dependensi per aplikasi: paket yang dipasang karena suatu aplikasi dicatat di
  `~/.local/share/drop-runner/state.tsv` sehingga bisa ditinjau dan di-uninstall lagi.
- Manajer **Aplikasi terpasang**: ukuran disk tiap aplikasi, buka, hapus (pintasan, ikon,
  log, catatan, dan folder ekstrak; file AppImage asli tidak dihapus), perbarui dari arsip
  sumber yang lebih baru, serta hapus paket dependensi yang pernah ditambahkan untuk
  aplikasi tersebut.
- Opsi `--help` dan `--version`.

## Unduh

Ambil AppImage terbaru dari halaman
[Releases](https://github.com/brewgan24/drop-runner/releases) dan verifikasi:

```sh
sha256sum -c DropRunner-<versi>-x86_64.AppImage.sha256
chmod +x DropRunner-<versi>-x86_64.AppImage
./DropRunner-<versi>-x86_64.AppImage
```

- Platform: Linux x86_64, glibc **2.35 atau lebih baru** (dibangun di Ubuntu 22.04).
- AppImage memakai **runtime type2 statis**, jadi **tidak** membutuhkan `libfuse2`.
- GTK 4 dan dependensinya sudah dibundel di dalam AppImage.

## Kebutuhan

### Runtime

| Komponen | Kegunaan |
| --- | --- |
| `tar` | Mengekstrak arsip |
| `pkexec` + agen autentikasi Polkit (biasanya sudah ada di desktop) | Memasang/menghapus paket lewat dialog kata sandi GUI, memperbarui database pencarian |
| Manajer paket distro (`pacman`, `apt`, `dnf`, atau `zypper`) | Mencari dan memasang paket |
| `apt-file` (Debian/Ubuntu) | Mencari paket pemilik soname; Drop Runner menampilkan perintahnya bila belum terpasang |
| `xdotool` (opsional) | Mendeteksi jendela aplikasi di X11/XWayland |
| `xdg-desktop-portal` + backend-nya (opsional) | Dialog pilih file native di Wayland |

### Build

- Rust 1.92 atau lebih baru (dibutuhkan oleh gtk4 0.11.5)
- Berkas pengembangan GTK 4 **4.6 atau lebih baru** (satu-satunya crate langsung adalah
  `gtk4` 0.11.5 dengan fitur `v4_6`; `gtk::FileChooserNative` dipakai sebagai pengganti
  `FileDialog` yang butuh GTK 4.10)
- `pkg-config`, kompiler C, `tar`, dan untuk build AppImage juga `curl` serta
  `rsvg-convert`

Nama paket:

| Distro | Paket build |
| --- | --- |
| Arch / CachyOS / Manjaro | `base-devel rust gtk4 tar polkit` (tambah `librsvg curl` untuk AppImage) |
| Debian / Ubuntu | `build-essential pkg-config libgtk-4-dev gir1.2-gtk-4.0 tar pkexec apt-file` (tambah `librsvg2-bin curl` untuk AppImage) |
| Fedora | `gcc pkgconf-pkg-config gtk4-devel rust cargo tar polkit` (tambah `librsvg2-tools curl` untuk AppImage) |
| openSUSE | `gcc pkg-config gtk4-devel rust cargo tar polkit` (tambah `rsvg-convert curl` untuk AppImage) |

## Pemakaian

```text
drop-runner [FILE...]

  -h, --help       Tampilkan bantuan
  -V, --version    Tampilkan versi
```

Tanpa argumen, jendela utama terbuka dan file bisa diseret ke sana atau dipilih lewat
**Pilih file…**. File juga bisa dijatuhkan dari file manager atau diberikan langsung:

```sh
drop-runner ~/Unduhan/Aplikasi-1.2-x86_64.AppImage
```

## Alur penanganan pustaka yang kurang

1. Drop Runner menjalankan aplikasi dan mencatat outputnya di
   `~/.local/share/drop-runner/logs/<program>.log`.
2. Jika aplikasi berhenti dengan error linker (atau mencatat kegagalan `dlopen`/plugin saat
   masih berjalan), soname seperti `libayatana-indicator3.so.7` diambil dari log.
3. Drop Runner mencari paket pemiliknya di repositori distro dan menampilkan rencana:
   pustaka mana dipetakan ke paket mana, soname mana yang tidak ditemukan, dan paket apa
   yang akan dipasang.
4. Baru setelah Anda menekan tombol pasang, Drop Runner meminta kata sandi lewat dialog
   Polkit sistem (`pkexec`). Anda juga bisa **Salin perintah** untuk menjalankannya
   sendiri, **Jalankan tanpa memasang**, atau **Lihat log**.
5. Setelah pemasangan berhasil, aplikasi dijalankan ulang dan paketnya dicatat sebagai
   dependensi aplikasi tersebut. Jika masih ada pustaka yang kurang, pencarian dan
   pemasangan berulang otomatis, maksimal 5 putaran. Untuk kegagalan `dlopen` saat
   aplikasi berjalan, Drop Runner menawarkan tombol **Pasang pustaka yang kurang** dan
   meminta Anda membuka ulang aplikasi setelahnya.
6. Jika soname tidak disediakan paket mana pun di repositori, atau distro/alat tidak
   didukung, jendela menjelaskan masalahnya dan menyediakan perintah manual untuk disalin.

### Backend paket

| Keluarga distro | Pencarian | Pasang / hapus / refresh via `pkexec` |
| --- | --- | --- |
| Arch dan turunannya (CachyOS, Manjaro, EndeavourOS, …) | `pacman -Fq <lib>` | `pacman -S --noconfirm --needed`, `pacman -R --noconfirm`, `pacman -Fy --noconfirm` |
| Debian, Ubuntu, Mint, Pop!_OS, … | `apt-file search <lib>` | `env DEBIAN_FRONTEND=noninteractive apt-get install -y`, `apt-get remove -y`, `apt-file update` |
| Fedora, RHEL, Rocky, Alma, … | `dnf repoquery --whatprovides <lib>` (cadangan `dnf provides`) | `dnf install -y`, `dnf remove -y`, `dnf -q makecache` |
| openSUSE / SLES | `zypper --non-interactive --xmlout search --provides <lib>` | `zypper --non-interactive install`, `remove`, `refresh` |

Jika database pencarian paket belum tersedia (misalnya `pacman -F` belum pernah diunduh
atau cache `apt-file` kosong), Drop Runner menawarkan pembaruannya lewat dialog Polkit
lebih dulu — tidak ada paket yang dipasang pada langkah itu. Output setiap perintah
berhak istimewa dicatat ke `~/.local/share/drop-runner/logs/install.log`.

## Manajer aplikasi terpasang

Tekan **Aplikasi terpasang** di jendela utama untuk melihat semua aplikasi yang pernah
dijalankan lewat Drop Runner (beserta pintasan lama `drop-runner-*.desktop`):

- **Buka** — jalankan aplikasi lagi.
- **Hapus** — hapus pintasan menu, ikon, log, dan catatan. Untuk arsip hasil ekstrak,
  folder di `~/.local/share/drop-runner/apps/` ikut dihapus; file AppImage asli tidak
  pernah dihapus. Paket sistem **tidak** ikut dihapus otomatis.
- **Perbarui** — muncul bila arsip sumber lebih baru daripada hasil ekstrak; arsip
  diekstrak ulang dan aplikasi lama diganti.
- **Hapus dependensi** — muncul untuk aplikasi yang punya catatan dependensi; meminta
  konfirmasi (dan kata sandi Polkit) lalu menghapus paket tersebut dan membersihkan
  catatannya. Paket yang juga dipakai aplikasi lain bisa ikut terdampak.

## Lokasi file

| Path | Kegunaan |
| --- | --- |
| `~/.local/share/drop-runner/apps/<nama>/` | Arsip hasil ekstrak |
| `~/.local/share/drop-runner/logs/` | Log tiap aplikasi dan `install.log` |
| `~/.local/share/drop-runner/icons/` | Ikon hasil ekstrak AppImage |
| `~/.local/share/drop-runner/state.tsv` | Metadata aplikasi terpasang dan catatan dependensinya |
| `~/.local/share/applications/drop-runner-<slug>.desktop` | Pintasan menu untuk aplikasi yang dijalankan lewat Drop Runner |

## Build dari kode sumber

```sh
cargo build --release
cargo test
./target/release/drop-runner
```

Pemasangan lokal untuk pengguna:

```sh
install -Dm755 target/release/drop-runner ~/.local/bin/drop-runner
install -Dm644 assets/drop-runner.svg ~/.local/share/icons/hicolor/scalable/apps/drop-runner.svg
mkdir -p ~/.local/share/applications
sed "s|@EXEC@|$HOME/.local/bin/drop-runner|" packaging/id.ikas.DropRunner.desktop \
  > ~/.local/share/applications/id.ikas.DropRunner.desktop
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor 2>/dev/null || true
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

Ikon PNG berbagai ukuran bisa dibuat dengan `rsvg-convert` ke
`~/.local/share/icons/hicolor/<ukuran>x<ukuran>/apps/drop-runner.png`.

## Membangun AppImage

```sh
./scripts/build-appimage.sh
```

Skrip akan:

1. membangun binary rilis dengan Cargo;
2. mengunduh `linuxdeploy`, `linuxdeploy-plugin-gtk` (mode GTK 4), `appimagetool`, dan
   `type2-runtime` statis versi terpatok ke `target/appimage/tools`;
3. membundel GTK 4, pustaka, modul GIO, loader GdkPixbuf, skema, desktop entry, ikon, dan
   metadata AppStream ke dalam AppDir;
4. menghasilkan `dist/DropRunner-<versi>-x86_64.AppImage` beserta file `.sha256`-nya.

Bangun rilis resmi di **Ubuntu 22.04** (glibc 2.35, GTK 4.6) agar binary bisa berjalan di
banyak distro x86_64. Alat bantu AppImage dijalankan dengan `APPIMAGE_EXTRACT_AND_RUN=1`,
jadi FUSE tidak diperlukan juga di mesin build. GitHub Actions menjalankan skrip yang sama
di setiap push (artefak CI) dan menerbitkan AppImage beserta checksum pada tag `v*`.

## Batasan

- AppImage rilis hanya untuk Linux x86_64.
- Deteksi jendela memakai `xdotool` di X11/XWayland. Di Wayland native, Drop Runner tetap
  menjalankan aplikasi dan melaporkan bahwa jendelanya tidak bisa dipastikan otomatis.
- Arsip yang hanya berisi kode sumber perlu dikompilasi dulu; Drop Runner memberi tahu
  bila menemukan penanda sumber (`configure`, `Makefile`, `CMakeLists.txt`, `meson.build`,
  `Cargo.toml`, `setup.py`, `pyproject.toml`).
- Bila `libfuse2` tidak tersedia, AppImage dijalankan dengan `APPIMAGE_EXTRACT_AND_RUN=1`,
  yang mengekstraknya ke folder sementara setiap kali start (lebih lambat, tetapi tetap
  berjalan tanpa FUSE).
- Pencarian paket bergantung pada database file/provides distro; paket yang baru
  ditambahkan kadang memerlukan pembaruan database lebih dulu.

## Lisensi

MIT — lihat [LICENSE](LICENSE). Riwayat perubahan: [CHANGELOG.md](CHANGELOG.md).
