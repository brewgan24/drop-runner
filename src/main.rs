use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    env,
    fs::{self, File},
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

const TAR_EXTS: [&str; 7] = [".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst", ".tar"];
const SOURCE_MARKERS: [&str; 7] = [
    "configure", "Makefile", "CMakeLists.txt", "meson.build", "Cargo.toml", "setup.py", "pyproject.toml",
];

/// Dijalankan sebagai root lewat pkexec: cari paket pemilik soname (pacman -F), lalu pasang.
/// Soname diterima sebagai argumen posisi sehingga tidak pernah diinterpolasi ke shell.
const INSTALL_SCRIPT: &str = r#"
set -u
PACMAN=/usr/bin/pacman
if ! "$PACMAN" -Fq "$1" >/dev/null 2>&1; then
  "$PACMAN" -Fy --noconfirm >/dev/null || true
fi
pkgs=""
missing=""
for s in "$@"; do
  p=$("$PACMAN" -Fq "$s" 2>/dev/null | head -n 1)
  p=${p##*/}
  if [ -n "$p" ]; then
    case " $pkgs " in *" $p "*) ;; *) pkgs="$pkgs $p" ;; esac
  else
    missing="$missing $s"
  fi
done
if [ -n "$missing" ]; then
  echo "Paket untuk pustaka ini tidak ditemukan:$missing" >&2
fi
if [ -z "$pkgs" ]; then
  exit 4
fi
echo "Paket yang akan dipasang:$pkgs"
"$PACMAN" -S --noconfirm --needed $pkgs
echo "TERPASANG:$pkgs"
"#;

#[derive(Clone)]
struct Ui {
    status: gtk::Label,
    spinner: gtk::Spinner,
    choices: gtk::Box,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Ui {
    /// Tampilkan pesan akhir dan hentikan indikator loading.
    fn say(&self, msg: &str) {
        self.spinner.stop();
        self.spinner.set_visible(false);
        self.status.set_text(msg);
    }

    /// Tampilkan pesan proses yang sedang berjalan dengan indikator loading.
    fn busy(&self, msg: &str) {
        self.status.set_text(msg);
        self.spinner.set_visible(true);
        self.spinner.start();
    }

    fn set_timer(&self, id: glib::SourceId) {
        if let Some(old) = self.timer.borrow_mut().replace(id) {
            old.remove();
        }
    }

    fn cancel_timer(&self) {
        if let Some(old) = self.timer.borrow_mut().take() {
            old.remove();
        }
    }
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("id.ikas.DropRunner")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_activate(|app| {
        build(app);
    });
    // "Buka dengan Drop Runner" dari file manager
    app.connect_open(|app, files, _| {
        let ui = build(app);
        if let Some(p) = files.first().and_then(|f| f.path()) {
            handle(&ui, p);
        }
    });
    app.run()
}

fn build(app: &gtk::Application) -> Ui {
    let hint = gtk::Label::new(Some("Lepaskan file .AppImage atau .tar.gz di sini"));
    hint.add_css_class("title-3");
    let area = gtk::Frame::builder().child(&hint).height_request(160).build();
    let pick = gtk::Button::with_label("Pilih file…");
    let status = gtk::Label::builder().wrap(true).selectable(true).xalign(0.0).hexpand(true).build();
    let spinner = gtk::Spinner::builder().visible(false).valign(gtk::Align::Start).margin_top(4).build();
    let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    status_row.append(&spinner);
    status_row.append(&status);
    let choices = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let scroll = gtk::ScrolledWindow::builder().child(&choices).vexpand(true).build();

    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_margin_top(24);
    root.set_margin_bottom(24);
    root.set_margin_start(24);
    root.set_margin_end(24);
    root.append(&area);
    root.append(&pick);
    root.append(&status_row);
    root.append(&scroll);

    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Drop Runner")
        .default_width(480)
        .default_height(440)
        .child(&root)
        .build();
    win.set_icon_name(Some("drop-runner"));
    let ui = Ui { status, spinner, choices, timer: Rc::new(RefCell::new(None)) };

    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let u = ui.clone();
    drop.connect_drop(move |_, value, _, _| {
        let path = value
            .get::<gdk::FileList>()
            .ok()
            .and_then(|l| l.files().first().and_then(|f| f.path()));
        match path {
            Some(p) => {
                handle(&u, p);
                true
            }
            None => false,
        }
    });
    win.add_controller(drop);

    let u = ui.clone();
    pick.connect_clicked(move |btn| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("AppImage / arsip tar"));
        filter.add_suffix("appimage");
        for e in TAR_EXTS {
            filter.add_suffix(&e[1..]);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder().title("Pilih aplikasi").filters(&filters).build();
        let parent = btn.root().and_downcast::<gtk::Window>();
        let u = u.clone();
        dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |res| {
            if let Some(p) = res.ok().and_then(|f| f.path()) {
                handle(&u, p);
            }
        });
    });

    win.present();
    ui
}

fn clear_choices(ui: &Ui) {
    while let Some(c) = ui.choices.first_child() {
        ui.choices.remove(&c);
    }
}

fn handle(ui: &Ui, path: PathBuf) {
    clear_choices(ui);
    ui.cancel_timer();
    let lower = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if is_appimage(&path) {
        run(ui, path, true);
    } else if let Some(ext) = TAR_EXTS.iter().find(|e| lower.ends_with(*e)) {
        let stem = lower[..lower.len() - ext.len()].to_string();
        ui.busy(&format!("Mengekstrak {lower}…"));
        let ui = ui.clone();
        glib::spawn_future_local(async move {
            let s = stem.clone();
            match gio::spawn_blocking(move || extract(&path, &s)).await {
                Ok(Ok(dir)) => offer(&ui, &dir, &stem),
                Ok(Err(e)) => ui.say(&e),
                Err(_) => ui.say("Ekstraksi gagal."),
            }
        });
    } else if lower.ends_with(".appimage") {
        ui.say("File ini bukan AppImage yang valid.");
    } else {
        ui.say("Format tidak didukung. Gunakan .AppImage atau arsip .tar.gz/.tar.xz/.tar.bz2/.tar.zst.");
    }
}

fn is_appimage(p: &Path) -> bool {
    let mut b = [0u8; 10];
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b[..4] == *b"\x7fELF" && b[8..10] == *b"AI"
}

fn data_dir() -> PathBuf {
    glib::user_data_dir().join("drop-runner")
}

fn extract(archive: &Path, stem: &str) -> Result<PathBuf, String> {
    if stem.trim_matches('.').is_empty() {
        return Err("Nama arsip tidak valid.".into());
    }
    let dest = data_dir().join("apps").join(stem);
    // ponytail: arsip dengan nama sama dipakai ulang tanpa ekstrak ulang; hapus folder di ~/.local/share/drop-runner/apps untuk refresh.
    if dest.is_dir() {
        return Ok(dest);
    }
    let tmp = dest.with_file_name(format!("{stem}.partial"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let out = Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(&tmp)
        .output()
        .map_err(|e| format!("tar tidak bisa dijalankan: {e}"))?;
    if !out.status.success() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(format!("Gagal mengekstrak: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

fn offer(ui: &Ui, dir: &Path, stem: &str) {
    let (mut cands, mut source) = (Vec::new(), false);
    scan(dir, 0, &mut cands, &mut source);
    cands.sort_by_key(|p| (p.components().count(), p.clone()));

    let auto = pick(&cands, stem).or(if cands.len() == 1 && !source { cands.first() } else { None });
    if let Some(exe) = auto {
        return run(ui, exe.clone(), false);
    }
    if source {
        return ui.say("Arsip ini berisi kode sumber yang perlu dikompilasi terlebih dahulu.");
    }
    if cands.is_empty() {
        return ui.say("Tidak ditemukan program yang bisa dijalankan di arsip ini.");
    }
    ui.say("Pilih program yang ingin dijalankan:");
    // ponytail: maksimal 30 tombol; tambah pencarian kalau arsip berisi lebih banyak program.
    for exe in cands.into_iter().take(30) {
        let b = gtk::Button::with_label(&exe.strip_prefix(dir).unwrap_or(&exe).display().to_string());
        let u = ui.clone();
        b.connect_clicked(move |_| run(&u, exe.clone(), false));
        ui.choices.append(&b);
    }
}

fn scan(dir: &Path, depth: usize, cands: &mut Vec<PathBuf>, source: &mut bool) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            if depth < 4 {
                scan(&p, depth + 1, cands, source);
            }
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if depth <= 1 && SOURCE_MARKERS.contains(&name.as_str()) {
            *source = true;
        }
        if is_program(&p, &name) {
            cands.push(p);
        }
    }
}

fn is_program(p: &Path, name: &str) -> bool {
    if name.ends_with(".so") || name.contains(".so.") {
        return false;
    }
    let Ok(m) = fs::metadata(p) else { return false };
    if !m.is_file() || m.permissions().mode() & 0o111 == 0 {
        return false;
    }
    let mut b = [0u8; 4];
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && (b == *b"\x7fELF" || b[..2] == *b"#!")
}

/// Program yang namanya sama dengan kata pertama nama arsip, mis. "firefox-130.0" -> "firefox".
fn pick<'a>(cands: &'a [PathBuf], stem: &str) -> Option<&'a PathBuf> {
    let key = stem.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
    cands
        .iter()
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == key))
}

fn run(ui: &Ui, exe: PathBuf, appimage: bool) {
    clear_choices(ui);
    ui.cancel_timer();
    let file_name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = if appimage { app_name_from_filename(&file_name) } else { file_name.clone() };
    if let Err(e) = make_executable(&exe) {
        return ui.say(&format!("Tidak bisa memberi izin eksekusi: {e}"));
    }
    let logs = data_dir().join("logs");
    let log_path = logs.join(format!("{file_name}.log"));
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    if let Ok(f) = fs::create_dir_all(&logs).and_then(|_| File::create(&log_path)) {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f2);
        }
        cmd.stderr(f);
    }
    if appimage && !has_fuse2() {
        cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    // AppImage dan aplikasi hasil ekstrak arsip disimpan ke menu aplikasi agar bisa dicari & dibuka lagi.
    let pin_note = if appimage || exe.starts_with(data_dir().join("apps")) {
        Some(match pin_to_menu(&exe, &name, appimage) {
            Ok(_) => format!("Pintasan {name} tersedia di menu aplikasi."),
            Err(e) => format!("Gagal membuat pintasan menu: {e}"),
        })
    } else {
        None
    };
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ui.say(&format!("Gagal menjalankan {name}: {e}")),
    };
    let pid = child.id();
    ui.busy(&format!("Membuka {name}…"));

    // Pantau proses dan (di X11/XWayland) jendela aplikasi sampai terbuka atau gagal.
    let child = Rc::new(RefCell::new(Some(child)));
    let tick_ui = ui.clone();
    let exe = Rc::new(exe);
    let name = Rc::new(name);
    let log_path = Rc::new(log_path);
    let started = Instant::now();
    let detect = can_detect_windows();
    let window_seen = Rc::new(Cell::new(false));
    let informed = Rc::new(Cell::new(false));
    let pin_note = Rc::new(pin_note);
    let id = glib::timeout_add_local(Duration::from_millis(250), move || {
        let status = child.borrow_mut().as_mut().map(|c| c.try_wait());
        match status {
            None => glib::ControlFlow::Break,
            Some(Err(e)) => {
                child.borrow_mut().take();
                tick_ui.say(&format!("Gagal memantau {}: {e}", name));
                glib::ControlFlow::Break
            }
            Some(Ok(Some(st))) => {
                child.borrow_mut().take();
                on_exit(&tick_ui, &name, &log_path, &exe, appimage, st);
                glib::ControlFlow::Break
            }
            Some(Ok(None)) => {
                if !window_seen.get() && detect {
                    let pids = process_tree(pid);
                    if pids.iter().take(10).any(|p| window_open(*p)) {
                        window_seen.set(true);
                        tick_ui.say(&with_note(format!("{} sudah terbuka.", name), &pin_note));
                    }
                }
                if !window_seen.get() && !informed.get() {
                    let limit = if detect { Duration::from_secs(8) } else { Duration::from_millis(1500) };
                    if started.elapsed() >= limit {
                        informed.set(true);
                        let msg = if detect {
                            format!(
                                "{} sudah dijalankan, tetapi jendelanya belum terdeteksi.\nAplikasi mungkin masih dimuat.",
                                name
                            )
                        } else {
                            format!(
                                "{} sudah dijalankan.\nJendela tidak dapat dikonfirmasi otomatis di desktop ini.",
                                name
                            )
                        };
                        tick_ui.say(&with_note(msg, &pin_note));
                    }
                }
                glib::ControlFlow::Continue
            }
        }
    });
    ui.set_timer(id);
}

fn on_exit(ui: &Ui, name: &str, log_path: &Path, exe: &Path, appimage: bool, st: ExitStatus) {
    if st.success() {
        return ui.say(&format!("{name} sudah ditutup."));
    }
    let log = String::from_utf8_lossy(&fs::read(log_path).unwrap_or_default()).into_owned();
    let libs = missing_libs(&log);
    if !libs.is_empty() {
        ui.say(&format!(
            "{name} butuh pustaka sistem yang belum terpasang:\n{}\n\nPasang otomatis tanpa terminal? Kata sandi diminta lewat dialog sistem.",
            libs.join(", ")
        ));
        let btn = gtk::Button::with_label("Pasang pustaka & jalankan lagi");
        let u = ui.clone();
        let exe = exe.to_path_buf();
        btn.connect_clicked(move |_| start_install(&u, exe.clone(), appimage, libs.clone()));
        ui.choices.append(&btn);
        return;
    }
    let lines: Vec<&str> = log.lines().collect();
    let tail = lines[lines.len().saturating_sub(8)..].join("\n");
    ui.say(&format!("{name} berhenti dengan error ({st}).\n{tail}\n\nLog lengkap: {}", log_path.display()));
}

fn with_note(msg: String, note: &Option<String>) -> String {
    match note {
        Some(n) => format!("{msg}\n{n}"),
        None => msg,
    }
}

/// Nama tampilan AppImage dari nama file, mis. "MangoDisk-latest-x64.appimage" -> "MangoDisk".
fn app_name_from_filename(file_name: &str) -> String {
    let stem = if file_name.to_lowercase().ends_with(".appimage") {
        &file_name[..file_name.len() - ".appimage".len()]
    } else {
        file_name
    };
    let mut parts: Vec<&str> = Vec::new();
    for tok in stem.split(['-', '_']) {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let tl = t.to_lowercase();
        let stop = matches!(
            tl.as_str(),
            "latest" | "portable" | "linux" | "x86" | "x64" | "amd64" | "arm64" | "aarch64" | "universal" | "x86_64"
        ) || t.chars().next().is_some_and(|c| c.is_ascii_digit());
        if stop {
            break;
        }
        parts.push(t);
    }
    let picked = parts.join("-");
    if picked.is_empty() { file_name.to_string() } else { picked }
}

fn slugify(name: &str) -> String {
    let mut s = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !s.is_empty() {
            s.push('-');
            dash = true;
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "app".into() } else { s }
}

/// Kutip argumen Exec sesuai aturan Desktop Entry (field code `%` di-escape jadi `%%`).
fn desktop_exec_arg(s: &str) -> String {
    let pct = s.replace('%', "%%");
    let safe = !pct.is_empty()
        && pct.chars().all(|c| !c.is_whitespace() && !"\"'\\><~|&;$*?#()`".contains(c));
    if safe {
        pct
    } else {
        format!(
            "\"{}\"",
            pct.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('`', "\\`")
                .replace('$', "\\$")
        )
    }
}

/// Cari ikon milik aplikasi di sekitar folder program (mis. assets/images/*logo*.png).
fn find_icon(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let target = exe.file_name()?.to_string_lossy().to_lowercase();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut best: Option<(u8, PathBuf)> = None;
    let mut seen = 0;
    while let Some((d, depth)) = stack.pop() {
        if depth > 5 || seen > 4000 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 4000 {
                break;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push((p, depth + 1));
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_lowercase();
            if !(fname.ends_with(".png") || fname.ends_with(".svg")) {
                continue;
            }
            let has_app = fname.contains(&target);
            if !has_app && !fname.contains("logo") {
                continue;
            }
            let score = if fname == format!("{target}.png") || fname == format!("{target}.svg") {
                0
            } else if has_app && fname.contains("logo") {
                1
            } else if has_app {
                2
            } else {
                3
            };
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Tulis/refresh entri menu aplikasi untuk AppImage atau program hasil ekstrak.
fn write_shortcut(apps_dir: &Path, exe: &Path, name: &str, icon: Option<&Path>) -> Result<PathBuf, String> {
    fs::create_dir_all(apps_dir).map_err(|e| e.to_string())?;
    let path = apps_dir.join(format!("drop-runner-{}.desktop", slugify(name)));
    let name = name.replace(['\n', '\r'], " ");
    let exec = desktop_exec_arg(&exe.to_string_lossy());
    let workdir = exe.parent().unwrap_or(Path::new("/")).to_string_lossy().into_owned();
    let icon = icon
        .map(Path::to_path_buf)
        .or_else(|| find_icon(exe))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "application-x-executable".into());
    let content = format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={name}\nComment=Jalankan {name}\nExec={exec}\nPath={workdir}\nIcon={icon}\nTerminal=false\nCategories=Utility;\nStartupNotify=true\n"
    );
    fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(path)
}

fn pin_to_menu(exe: &Path, name: &str, appimage: bool) -> Result<PathBuf, String> {
    let icon = if appimage { appimage_icon(exe, &slugify(name)) } else { None };
    write_shortcut(&glib::user_data_dir().join("applications"), exe, name, icon.as_deref())
}

fn normalize_rel(base: &Path, target: &Path) -> PathBuf {
    let joined = if target.is_absolute() {
        target.strip_prefix("/").unwrap_or(target).to_path_buf()
    } else {
        base.join(target)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s),
            _ => {}
        }
    }
    out
}

fn icon_fresh(icon: &Path, appimage: &Path) -> bool {
    let (Ok(i), Ok(a)) = (
        fs::metadata(icon).and_then(|m| m.modified()),
        fs::metadata(appimage).and_then(|m| m.modified()),
    ) else {
        return false;
    };
    icon.is_file() && i >= a
}

/// Ambil ikon dari dalam AppImage (`.DirIcon`, termasuk jika berupa symlink) lalu simpan
/// di folder data Drop Runner. Jika runtime tidak mendukung ekstraksi, pakai ikon bawaan.
fn appimage_icon(appimage: &Path, slug: &str) -> Option<PathBuf> {
    let icons_dir = data_dir().join("icons");
    let candidates = [icons_dir.join(format!("{slug}.png")), icons_dir.join(format!("{slug}.svg"))];
    if let Some(p) = candidates.iter().find(|p| icon_fresh(p, appimage)) {
        return Some(p.clone());
    }

    let tmp = data_dir().join("tmp").join(format!("icon-{slug}"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).ok()?;

    let mut rel = PathBuf::from(".DirIcon");
    let mut found: Option<PathBuf> = None;
    for _ in 0..5 {
        let ok = Command::new(appimage)
            .arg("--appimage-extract")
            .arg(&rel)
            .current_dir(&tmp)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            break;
        }
        let p = tmp.join("squashfs-root").join(&rel);
        let Ok(meta) = fs::symlink_metadata(&p) else { break };
        if meta.file_type().is_symlink() {
            let Ok(link) = fs::read_link(&p) else { break };
            rel = normalize_rel(rel.parent().unwrap_or(Path::new("")), &link);
            continue;
        }
        if meta.is_file() {
            found = Some(p);
        }
        break;
    }

    let result = found.and_then(|src| {
        let ext = src.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        let ext = if ext == "svg" { "svg" } else { "png" };
        fs::create_dir_all(&icons_dir).ok()?;
        let dest = icons_dir.join(format!("{slug}.{ext}"));
        fs::copy(&src, &dest).ok()?;
        Some(dest)
    });
    let _ = fs::remove_dir_all(&tmp);
    result
}

fn install_log_path() -> PathBuf {
    data_dir().join("logs").join("install.log")
}

/// Pasang pustaka lewat dialog kata sandi sistem sambil menampilkan progress,
/// lalu jalankan ulang aplikasi.
fn start_install(ui: &Ui, exe: PathBuf, appimage: bool, libs: Vec<String>) {
    clear_choices(ui);
    ui.cancel_timer();
    ui.busy("Mencari paket… Masukkan kata sandi pada dialog yang muncul.");

    let log_path = install_log_path();
    let done = Rc::new(Cell::new(false));
    let shown = Rc::new(Cell::new(false));
    let u = ui.clone();
    let done_poll = done.clone();
    let shown_poll = shown.clone();
    let log_poll = log_path.clone();
    let id = glib::timeout_add_local(Duration::from_millis(250), move || {
        if done_poll.get() {
            return glib::ControlFlow::Break;
        }
        if let Ok(log) = fs::read_to_string(&log_poll)
            && let Some(pkgs) = log.lines().find_map(|l| l.strip_prefix("Paket yang akan dipasang:"))
            && !shown_poll.replace(true)
        {
            u.busy(&format!("Memasang {}…", pkgs.trim()));
        }
        glib::ControlFlow::Continue
    });
    ui.set_timer(id);

    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || install_libs(&libs)).await;
        done.set(true);
        match res {
            Ok(Ok(_)) => run(&ui, exe, appimage),
            Ok(Err(e)) => ui.say(&e),
            Err(_) => ui.say("Pemasangan gagal."),
        }
    });
}

fn can_detect_windows() -> bool {
    env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        && Command::new("xdotool")
            .arg("version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// PID proses dan turunannya (mis. AppImage/launcher yang mem-fork aplikasi).
fn process_tree(root: u32) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let pid = out[i];
        i += 1;
        if let Ok(s) = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) {
            for c in s.split_whitespace().filter_map(|x| x.parse::<u32>().ok()) {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
    }
    out
}

fn window_open(pid: u32) -> bool {
    Command::new("xdotool")
        .args(["search", "--onlyvisible", "--pid"])
        .arg(pid.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn missing_libs(log: &str) -> Vec<String> {
    let mut libs: Vec<String> = Vec::new();
    for line in log.lines() {
        let Some(i) = line.find("error while loading shared libraries: ") else { continue };
        let rest = &line[i + "error while loading shared libraries: ".len()..];
        if let Some(soname) = rest.split(':').next() {
            let soname = soname.trim();
            if (soname.ends_with(".so") || soname.contains(".so.")) && !libs.iter().any(|l| l == soname) {
                libs.push(soname.to_string());
            }
        }
    }
    libs
}

/// Pasang paket pemilik soname lewat pkexec (dialog kata sandi Polkit), tanpa terminal.
fn install_libs(libs: &[String]) -> Result<String, String> {
    let log_path = install_log_path();
    if let Some(logs) = log_path.parent() {
        fs::create_dir_all(logs).map_err(|e| e.to_string())?;
    }
    let out = File::create(&log_path).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .arg("--disable-internal-agent")
        .arg("/bin/sh")
        .arg("-c")
        .arg(INSTALL_SCRIPT)
        .arg("drop-runner")
        .args(libs)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .status()
        .map_err(|e| format!("pkexec tidak bisa dijalankan: {e}"))?;
    let log = String::from_utf8_lossy(&fs::read(&log_path).unwrap_or_default()).into_owned();
    if status.success() {
        let installed = log
            .lines()
            .find_map(|l| l.strip_prefix("TERPASANG:"))
            .unwrap_or("")
            .trim()
            .to_string();
        return Ok(installed);
    }
    let tail: Vec<&str> = log.lines().collect();
    let tail = tail[tail.len().saturating_sub(6)..].join("\n");
    match status.code() {
        Some(126) => Err("Pemasangan dibatalkan: dialog kata sandi ditutup.".into()),
        Some(127) => Err("Pemasangan gagal: autentikasi ditolak atau tidak tersedia.".into()),
        _ => Err(format!("Pemasangan gagal ({status}).\n{tail}")),
    }
}

fn make_executable(p: &Path) -> std::io::Result<()> {
    let mut perm = fs::metadata(p)?.permissions();
    if perm.mode() & 0o100 == 0 {
        perm.set_mode(perm.mode() | 0o100);
        fs::set_permissions(p, perm)?;
    }
    Ok(())
}

fn has_fuse2() -> bool {
    ["/usr/lib/libfuse.so.2", "/usr/lib64/libfuse.so.2", "/usr/lib/x86_64-linux-gnu/libfuse.so.2"]
        .iter()
        .any(|p| Path::new(p).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_main_program_by_archive_name() {
        let c: Vec<PathBuf> = ["a/firefox/firefox", "a/firefox/firefox-bin", "a/firefox/updater"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(pick(&c, "firefox-130.0").unwrap(), &c[0]);
        assert_eq!(pick(&c, "zed-linux-x86_64"), None);
    }

    #[test]
    fn finds_missing_shared_libraries() {
        let log = "/opt/AppFlowy/AppFlowy: error while loading shared libraries: libkeybinder-3.0.so.0: cannot open shared object file: No such file or directory\n\
                   /opt/AppFlowy/AppFlowy: error while loading shared libraries: libkeybinder-3.0.so.0: cannot open shared object file\n\
                   /opt/AppFlowy/AppFlowy: error while loading shared libraries: libfoo.so.1: cannot open shared object file\n\
                   unrelated: error while loading shared libraries: bad\n";
        assert_eq!(missing_libs(log), vec!["libkeybinder-3.0.so.0", "libfoo.so.1"]);
        assert!(missing_libs("semuanya normal").is_empty());
    }

    #[test]
    fn writes_menu_shortcut_with_icon_and_working_dir() {
        let base = std::env::temp_dir().join(format!("dr-shortcut-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app = base.join("Demo App");
        fs::create_dir_all(app.join("assets/images")).unwrap();
        let exe = app.join("Demo");
        fs::write(&exe, b"#!/bin/sh\n").unwrap();
        let logo = app.join("assets/images/demo_logo.png");
        fs::write(&logo, b"png").unwrap();
        let apps = base.join("applications");
        let entry = write_shortcut(&apps, &exe, "Demo App", None).unwrap();
        assert_eq!(entry, apps.join("drop-runner-demo-app.desktop"));
        let text = fs::read_to_string(&entry).unwrap();
        assert!(text.contains("Name=Demo App\n"));
        assert!(text.contains(&format!("Exec=\"{}\"\n", exe.display())));
        assert!(text.contains(&format!("Path={}\n", app.display())));
        assert!(text.contains(&format!("Icon={}\n", logo.display())));
        let custom = base.join("custom.png");
        fs::write(&custom, b"png").unwrap();
        let entry2 = write_shortcut(&apps, &exe, "Demo App", Some(&custom)).unwrap();
        assert!(fs::read_to_string(entry2).unwrap().contains(&format!("Icon={}\n", custom.display())));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn derives_app_name_from_appimage_filename() {
        assert_eq!(app_name_from_filename("MangoDisk-latest-x64.appimage"), "MangoDisk");
        assert_eq!(app_name_from_filename("AppFlowy-0.16.0-linux-x86_64.AppImage"), "AppFlowy");
        assert_eq!(app_name_from_filename("my-cool-tool_2.1_x86_64.AppImage"), "my-cool-tool");
        assert_eq!(app_name_from_filename("Plain.AppImage"), "Plain");
        assert_eq!(app_name_from_filename(".AppImage"), ".AppImage");
    }

    #[test]
    fn normalizes_appimage_icon_symlink_targets() {
        assert_eq!(
            normalize_rel(Path::new(""), Path::new("usr/share/icons/a.png")),
            PathBuf::from("usr/share/icons/a.png")
        );
        assert_eq!(
            normalize_rel(Path::new("a/b"), Path::new("../../c.png")),
            PathBuf::from("c.png")
        );
        assert_eq!(
            normalize_rel(Path::new("a"), Path::new("/usr/share/d.png")),
            PathBuf::from("usr/share/d.png")
        );
    }

    #[test]
    fn escapes_desktop_exec_arguments() {
        assert_eq!(desktop_exec_arg("/opt/AppFlowy/AppFlowy"), "/opt/AppFlowy/AppFlowy");
        assert_eq!(desktop_exec_arg("/home/a b/100%/app"), "\"/home/a b/100%%/app\"");
        assert_eq!(desktop_exec_arg("/home/$x/app"), "\"/home/\\$x/app\"");
    }
}
