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

mod pkgs;
mod state;

const TAR_EXTS: [&str; 7] = [
    ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst", ".tar",
];
const SOURCE_MARKERS: [&str; 7] = [
    "configure",
    "Makefile",
    "CMakeLists.txt",
    "meson.build",
    "Cargo.toml",
    "setup.py",
    "pyproject.toml",
];
/// Batas putaran pemasangan pustaka otomatis sebelum menyerah dan bertanya ke pengguna.
const MAX_INSTALL_ROUNDS: u32 = 5;

const HELP_TEXT: &str = "\
Drop Runner — jalankan file AppImage dan arsip tar dengan drag-and-drop.

Pemakaian:
  drop-runner [FILE...]

Opsi:
  -h, --help       Tampilkan bantuan ini
  -V, --version    Tampilkan versi

Tanpa argumen, jendela Drop Runner terbuka dan file bisa diseret ke jendela.
";

type TimerSlot = Rc<RefCell<Option<glib::SourceId>>>;

#[derive(Clone)]
struct Ui {
    window: gtk::ApplicationWindow,
    stack: gtk::Stack,
    status: gtk::Label,
    spinner: gtk::Spinner,
    choices: gtk::Box,
    apps_box: gtk::Box,
    apps_status: gtk::Label,
    apps_spinner: gtk::Spinner,
    timer: TimerSlot,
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

    /// Untuk dipanggil dari dalam callback timer yang akan mengembalikan `Break`:
    /// GLib sudah menghapus source-nya sendiri, jadi slot cukup dikosongkan tanpa `remove()`
    /// (memanggil `SourceId::remove()` pada source yang sudah selesai akan panic).
    fn clear_timer(&self) {
        self.timer.borrow_mut().take();
    }
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("drop-runner {}", env!("CARGO_PKG_VERSION"));
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP_TEXT}");
        return glib::ExitCode::SUCCESS;
    }

    let app = gtk::Application::builder()
        .application_id("id.ikas.DropRunner")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_activate(|app| {
        let _ = main_ui(app);
    });
    // "Buka dengan Drop Runner" dari file manager; pakai jendela yang sama bila sudah terbuka.
    app.connect_open(|app, files, _| {
        let ui = main_ui(app);
        if let Some(p) = files.first().and_then(|f| f.path()) {
            handle(&ui, p);
        }
    });
    app.run()
}

thread_local! {
    static MAIN_UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Kembalikan jendela utama yang sudah ada (dan tampilkan), atau buat baru sekali saja.
fn main_ui(app: &gtk::Application) -> Ui {
    MAIN_UI.with(|slot| {
        let existing = slot.borrow().clone();
        if let Some(ui) = existing {
            ui.window.present();
            return ui;
        }
        let ui = build(app);
        *slot.borrow_mut() = Some(ui.clone());
        ui
    })
}

fn build(app: &gtk::Application) -> Ui {
    let hint = gtk::Label::new(Some("Lepaskan file .AppImage atau .tar.gz di sini"));
    hint.add_css_class("title-3");
    let area = gtk::Frame::builder()
        .child(&hint)
        .height_request(160)
        .build();
    let pick = gtk::Button::with_label("Pilih file…");
    let apps_btn = gtk::Button::with_label("Aplikasi terpasang");
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.append(&pick);
    buttons.append(&apps_btn);

    let status = gtk::Label::builder()
        .wrap(true)
        .selectable(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let spinner = gtk::Spinner::builder()
        .visible(false)
        .valign(gtk::Align::Start)
        .margin_top(4)
        .build();
    let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    status_row.append(&spinner);
    status_row.append(&status);
    let choices = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&choices)
        .vexpand(true)
        .min_content_height(180)
        .build();

    let main_page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    main_page.append(&area);
    main_page.append(&buttons);
    main_page.append(&status_row);
    main_page.append(&scroll);

    // Halaman "Aplikasi terpasang"
    let manager_title = gtk::Label::builder()
        .label("Aplikasi terpasang")
        .xalign(0.0)
        .hexpand(true)
        .build();
    manager_title.add_css_class("title-4");
    let back_btn = gtk::Button::with_label("Kembali");
    let manager_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    manager_header.append(&manager_title);
    manager_header.append(&back_btn);
    let apps_status = gtk::Label::builder()
        .wrap(true)
        .selectable(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let apps_spinner = gtk::Spinner::builder()
        .visible(false)
        .valign(gtk::Align::Start)
        .margin_top(4)
        .build();
    let apps_status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    apps_status_row.append(&apps_spinner);
    apps_status_row.append(&apps_status);
    let apps_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let apps_scroll = gtk::ScrolledWindow::builder()
        .child(&apps_box)
        .vexpand(true)
        .min_content_height(300)
        .build();
    let apps_page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    apps_page.append(&manager_header);
    apps_page.append(&apps_status_row);
    apps_page.append(&apps_scroll);

    let stack = gtk::Stack::new();
    stack.add_named(&main_page, Some("main"));
    stack.add_named(&apps_page, Some("apps"));

    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Drop Runner")
        .default_width(540)
        .default_height(580)
        .child(&stack)
        .build();
    win.set_icon_name(Some("drop-runner"));
    let ui = Ui {
        window: win.clone(),
        stack,
        status,
        spinner,
        choices,
        apps_box,
        apps_status,
        apps_spinner,
        timer: Rc::new(RefCell::new(None)),
    };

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
    pick.connect_clicked(move |_| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("AppImage / arsip tar"));
        filter.add_suffix("appimage");
        for e in TAR_EXTS {
            filter.add_suffix(&e[1..]);
        }
        // FileChooserNative dipakai (bukan FileDialog) agar cukup GTK 4.6 untuk AppImage rilis.
        let dialog = gtk::FileChooserNative::builder()
            .title("Pilih aplikasi")
            .transient_for(&u.window)
            .action(gtk::FileChooserAction::Open)
            .accept_label("Pilih")
            .cancel_label("Batal")
            .build();
        dialog.add_filter(&filter);
        let u2 = u.clone();
        dialog.connect_response(move |d, resp| {
            if resp == gtk::ResponseType::Accept
                && let Some(p) = d.file().and_then(|f| f.path())
            {
                handle(&u2, p);
            }
            d.destroy();
        });
        dialog.show();
    });

    let u = ui.clone();
    apps_btn.connect_clicked(move |_| show_manager(&u));
    let u = ui.clone();
    back_btn.connect_clicked(move |_| {
        u.stack.set_visible_child_name("main");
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
    ui.stack.set_visible_child_name("main");
    clear_choices(ui);
    ui.cancel_timer();
    let lower = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if is_appimage(&path) {
        launch(ui, path, true, None);
    } else if let Some(ext) = TAR_EXTS.iter().find(|e| lower.ends_with(*e)) {
        let stem = lower[..lower.len() - ext.len()].to_string();
        ui.busy(&format!("Mengekstrak {lower}…"));
        let ui = ui.clone();
        let source = path.clone();
        glib::spawn_future_local(async move {
            let s = stem.clone();
            match gio::spawn_blocking(move || extract(&path, &s)).await {
                Ok(Ok(dir)) => offer(&ui, &dir, &stem, &source),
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
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok()
        && b[..4] == *b"\x7fELF"
        && b[8..10] == *b"AI"
}

fn data_dir() -> PathBuf {
    glib::user_data_dir().join("drop-runner")
}

fn desktop_dir() -> PathBuf {
    glib::user_data_dir().join("applications")
}

fn extract(archive: &Path, stem: &str) -> Result<PathBuf, String> {
    if stem.trim_matches('.').is_empty() {
        return Err("Nama arsip tidak valid.".into());
    }
    let dest = data_dir().join("apps").join(stem);
    // Arsip dengan nama sama dipakai ulang; hapus folder di menu "Aplikasi terpasang" atau
    // tombol "Perbarui" untuk mengekstrak ulang.
    if dest.is_dir() {
        return Ok(dest);
    }
    unpack_archive(archive, &dest, None)?;
    Ok(dest)
}

fn unpack_archive(archive: &Path, dest: &Path, expected: Option<&Path>) -> Result<(), String> {
    let base = dest.parent().ok_or("Folder tujuan tidak valid")?;
    fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let tmp = base.join(format!(".partial-{}", glib::uuid_string_random()));
    fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let out = Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(&tmp)
        .output()
        .map_err(|e| format!("tar tidak bisa dijalankan: {e}"))?;
    if !out.status.success() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(format!(
            "Gagal mengekstrak: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    if let Some(exe) = expected {
        let rel = exe.strip_prefix(dest).map_err(|e| e.to_string())?;
        if !tmp.join(rel).is_file() {
            let _ = fs::remove_dir_all(&tmp);
            return Err(
                "Program utama tidak ditemukan di arsip baru. Versi lama tetap tersedia.".into(),
            );
        }
        let backup = base.join(format!(".backup-{}", glib::uuid_string_random()));
        fs::rename(dest, &backup).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(&tmp, dest) {
            fs::rename(&backup, dest)
                .map_err(|err| format!("{e}; cadangan di {}: {err}", backup.display()))?;
            return Err(e.to_string());
        }
        fs::remove_dir_all(backup).map_err(|e| e.to_string())
    } else {
        fs::rename(&tmp, dest).map_err(|e| e.to_string())
    }
}

fn offer(ui: &Ui, dir: &Path, stem: &str, source: &Path) {
    let (mut cands, mut source_code) = (Vec::new(), false);
    scan(dir, 0, &mut cands, &mut source_code);
    cands.sort_by_key(|p| (p.components().count(), p.clone()));

    let auto = pick(&cands, stem).or(if cands.len() == 1 && !source_code {
        cands.first()
    } else {
        None
    });
    if let Some(exe) = auto {
        return launch(ui, exe.clone(), false, Some(source.to_path_buf()));
    }
    if source_code {
        return ui.say("Arsip ini berisi kode sumber yang perlu dikompilasi terlebih dahulu.");
    }
    if cands.is_empty() {
        return ui.say("Tidak ditemukan program yang bisa dijalankan di arsip ini.");
    }
    ui.say("Pilih program yang ingin dijalankan:");
    // ponytail: maksimal 30 tombol; tambah pencarian kalau arsip berisi lebih banyak program.
    for exe in cands.into_iter().take(30) {
        let b =
            gtk::Button::with_label(&exe.strip_prefix(dir).unwrap_or(&exe).display().to_string());
        let u = ui.clone();
        let src = source.to_path_buf();
        b.connect_clicked(move |_| launch(&u, exe.clone(), false, Some(src.clone())));
        ui.choices.append(&b);
    }
}

fn scan(dir: &Path, depth: usize, cands: &mut Vec<PathBuf>, source: &mut bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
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
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok()
        && (b == *b"\x7fELF" || b[..2] == *b"#!")
}

/// Program yang namanya sama dengan kata pertama nama arsip, mis. "firefox-130.0" -> "firefox".
fn pick<'a>(cands: &'a [PathBuf], stem: &str) -> Option<&'a PathBuf> {
    let key = stem
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("");
    cands.iter().find(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase() == key)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallGoal {
    /// Aplikasi gagal jalan / berhenti karena pustaka kurang; setelah pasang, jalankan lagi.
    Relaunch,
    /// Aplikasi masih berjalan tetapi ada komponen (dlopen) yang gagal dimuat.
    Runtime,
}

#[derive(Clone, Debug)]
struct AppInfo {
    exe: PathBuf,
    appimage: bool,
    name: String,
    slug: String,
    source: Option<PathBuf>,
    /// Jumlah putaran pemasangan otomatis yang sudah dilakukan untuk aplikasi ini.
    round: u32,
    /// Boleh melanjutkan pemasangan otomatis bila putaran > 0.
    auto_install: bool,
}

impl AppInfo {
    fn from_exe(exe: PathBuf, appimage: bool, source: Option<PathBuf>) -> Self {
        let file_name = exe
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let name = if appimage {
            app_name_from_filename(&file_name)
        } else {
            file_name
        };
        let slug = slugify(&name);
        Self {
            exe,
            appimage,
            name,
            slug,
            source,
            round: 0,
            auto_install: true,
        }
    }

    fn from_meta(m: &state::AppMeta) -> Self {
        Self {
            exe: m.exe.clone(),
            appimage: m.kind == state::Kind::AppImage,
            name: m.name.clone(),
            slug: m.slug.clone(),
            source: m.source.clone(),
            round: 0,
            auto_install: true,
        }
    }

    fn log_path(&self) -> PathBuf {
        let file_name = self.exe.file_name().unwrap_or_default().to_string_lossy();
        data_dir().join("logs").join(format!("{file_name}.log"))
    }
}

fn launch(ui: &Ui, exe: PathBuf, appimage: bool, source: Option<PathBuf>) {
    ui.stack.set_visible_child_name("main");
    let info = AppInfo::from_exe(exe, appimage, source);
    run_app(ui, &info);
}

fn install_log_path() -> PathBuf {
    data_dir().join("logs").join("install.log")
}

/// Folder `lib/` bawaan aplikasi (mis. arsip yang menyertakan pustakanya sendiri) ikut
/// dimasukkan ke `LD_LIBRARY_PATH` sebelum aplikasi dijalankan.
fn library_path_for(exe: &Path) -> Option<String> {
    let parent = exe.parent()?;
    let mut candidates = vec![
        parent.join("lib"),
        parent.join("lib64"),
        parent.join("usr/lib"),
        parent.join("lib/x86_64-linux-gnu"),
        parent.join("lib/aarch64-linux-gnu"),
    ];
    if let Some(grand) = parent.parent() {
        candidates.push(grand.join("lib"));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    for c in candidates {
        if c.is_dir() && !dirs.iter().any(|d| d == &c) {
            dirs.push(c);
        }
    }
    if dirs.is_empty() {
        return None;
    }
    let mut paths: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    if let Some(existing) = env::var_os("LD_LIBRARY_PATH").filter(|v| !v.is_empty()) {
        paths.push(existing.to_string_lossy().into_owned());
    }
    Some(paths.join(":"))
}

fn run_app(ui: &Ui, info: &AppInfo) {
    clear_choices(ui);
    ui.cancel_timer();
    let logs = data_dir().join("logs");
    let log_path = info.log_path();
    if let Err(e) = make_executable(&info.exe) {
        return ui.say(&format!("Tidak bisa memberi izin eksekusi: {e}"));
    }
    let mut cmd = Command::new(&info.exe);
    cmd.stdin(Stdio::null());
    if let Some(dir) = info.exe.parent() {
        cmd.current_dir(dir);
    }
    if fs::create_dir_all(&logs).is_ok()
        && let Ok(f) = File::create(&log_path)
    {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f2);
        }
        cmd.stderr(f);
    }
    if !info.appimage
        && let Some(lp) = library_path_for(&info.exe)
    {
        cmd.env("LD_LIBRARY_PATH", lp);
    }
    if info.appimage && !has_fuse2() {
        cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
    // AppImage dan aplikasi hasil ekstrak arsip disimpan ke menu aplikasi agar bisa dicari & dibuka lagi.
    let pin_note = if info.appimage || info.exe.starts_with(data_dir().join("apps")) {
        Some(match pin_to_menu(&info.exe, &info.name, info.appimage) {
            Ok(_) => {
                let kind = if info.appimage {
                    state::Kind::AppImage
                } else {
                    state::Kind::Archive
                };
                state::upsert_launch(
                    &data_dir(),
                    &info.slug,
                    &info.name,
                    kind,
                    &info.exe,
                    info.source.as_deref(),
                );
                format!("Pintasan {} tersedia di menu aplikasi.", info.name)
            }
            Err(e) => format!("Gagal membuat pintasan menu: {e}"),
        })
    } else {
        None
    };
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ui.say(&format!("Gagal menjalankan {}: {e}", info.name)),
    };
    let pid = child.id();
    ui.busy(&format!("Membuka {}…", info.name));

    // Pantau proses, jendela (di X11/XWayland), dan log untuk kegagalan dlopen saat aplikasi berjalan.
    let child = Rc::new(RefCell::new(Some(child)));
    let tick_ui = ui.clone();
    let info = Rc::new(info.clone());
    let log_path = Rc::new(log_path);
    let pin_note = Rc::new(pin_note);
    let started = Instant::now();
    let detect = can_detect_windows();
    let window_seen = Rc::new(Cell::new(false));
    let informed = Rc::new(Cell::new(false));
    let runtime_libs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let runtime_button_added = Rc::new(Cell::new(false));
    let last_log_len = Rc::new(Cell::new(0u64));
    let id = glib::timeout_add_local(Duration::from_millis(250), move || {
        let status = child.borrow_mut().as_mut().map(|c| c.try_wait());
        match status {
            None => {
                tick_ui.clear_timer();
                glib::ControlFlow::Break
            }
            Some(Err(e)) => {
                child.borrow_mut().take();
                tick_ui.say(&format!("Gagal memantau {}: {e}", info.name));
                tick_ui.clear_timer();
                glib::ControlFlow::Break
            }
            Some(Ok(Some(st))) => {
                child.borrow_mut().take();
                on_exit(&tick_ui, &info, &log_path, st);
                tick_ui.clear_timer();
                glib::ControlFlow::Break
            }
            Some(Ok(None)) => {
                let mut runtime_changed = false;
                if let Ok(meta) = fs::metadata(&*log_path) {
                    let len = meta.len();
                    if len > last_log_len.get() {
                        last_log_len.set(len);
                        let log =
                            String::from_utf8_lossy(&fs::read(&*log_path).unwrap_or_default())
                                .into_owned();
                        let found = runtime_missing_libs(&log);
                        let mut known = runtime_libs.borrow_mut();
                        for lib in found {
                            if !known.contains(&lib) {
                                known.push(lib);
                                runtime_changed = true;
                            }
                        }
                    }
                }
                let mut force_update = false;
                if !window_seen.get() && detect {
                    let pids = process_tree(pid);
                    if pids.iter().take(10).any(|p| window_open(*p)) {
                        window_seen.set(true);
                        force_update = true;
                    }
                }
                if !window_seen.get() && !informed.get() {
                    let limit = if detect {
                        Duration::from_secs(8)
                    } else {
                        Duration::from_millis(1500)
                    };
                    if started.elapsed() >= limit {
                        informed.set(true);
                        force_update = true;
                    }
                }
                if (force_update || runtime_changed) && (window_seen.get() || informed.get()) {
                    let libs = runtime_libs.borrow().clone();
                    tick_ui.say(&running_status(
                        &info.name,
                        window_seen.get(),
                        detect,
                        &pin_note,
                        &libs,
                    ));
                    if !libs.is_empty() && !runtime_button_added.get() {
                        runtime_button_added.set(true);
                        let btn = gtk::Button::with_label("Pasang pustaka yang kurang");
                        let u = tick_ui.clone();
                        let info_c = info.clone();
                        let lp = (*log_path).clone();
                        let libs_rc = runtime_libs.clone();
                        btn.connect_clicked(move |_| {
                            let libs = libs_rc.borrow().clone();
                            if !libs.is_empty() {
                                begin_search(&u, &info_c, libs, &lp, InstallGoal::Runtime, false);
                            }
                        });
                        tick_ui.choices.append(&btn);
                    }
                }
                glib::ControlFlow::Continue
            }
        }
    });
    ui.set_timer(id);
}

fn running_status(
    name: &str,
    opened: bool,
    detect: bool,
    pin_note: &Option<String>,
    libs: &[String],
) -> String {
    let mut msg = if opened {
        format!("{name} sudah terbuka.")
    } else if detect {
        format!(
            "{name} sudah dijalankan, tetapi jendelanya belum terdeteksi.\nAplikasi mungkin masih dimuat."
        )
    } else {
        format!(
            "{name} sudah dijalankan.\nJendela tidak dapat dikonfirmasi otomatis di desktop ini."
        )
    };
    if let Some(n) = pin_note {
        msg.push('\n');
        msg.push_str(n);
    }
    if !libs.is_empty() {
        msg.push_str(&format!(
            "\nSebagian fitur mungkin tidak berfungsi karena pustaka gagal dimuat: {}.",
            libs.join(", ")
        ));
    }
    msg
}

fn on_exit(ui: &Ui, info: &AppInfo, log_path: &Path, st: ExitStatus) {
    clear_choices(ui);
    if st.success() {
        return ui.say(&format!("{} sudah ditutup.", info.name));
    }
    let log = String::from_utf8_lossy(&fs::read(log_path).unwrap_or_default()).into_owned();
    let libs = missing_libs(&log);
    if !libs.is_empty() {
        if !info.auto_install {
            // Pengguna memilih "Jalankan tanpa memasang": jangan tawarkan pemasangan berulang,
            // tampilkan penyebab kegagalan dan biarkan pengguna memilih sendiri.
            ui.say(&format!(
                "{} berhenti karena pustaka yang dibutuhkan belum terpasang:\n{}\n\nAplikasi dijalankan tanpa memasang pustaka, jadi kemungkinan tidak bisa terbuka.",
                info.name,
                libs.join(", ")
            ));
            let b = gtk::Button::with_label("Cari & pasang pustaka");
            b.add_css_class("suggested-action");
            let u = ui.clone();
            let mut next = info.clone();
            next.auto_install = true;
            next.round = 0;
            let libs_v = libs.clone();
            let lp = log_path.to_path_buf();
            b.connect_clicked(move |_| {
                begin_search(&u, &next, libs_v.clone(), &lp, InstallGoal::Relaunch, false);
            });
            ui.choices.append(&b);
            add_log_button(ui, "Lihat log", log_path);
            return;
        }
        if info.auto_install && info.round >= MAX_INSTALL_ROUNDS {
            show_round_limit(ui, info, &libs, log_path);
        } else {
            let auto = info.auto_install && info.round > 0;
            begin_search(ui, info, libs, log_path, InstallGoal::Relaunch, auto);
        }
        return;
    }
    let lines: Vec<&str> = log.lines().collect();
    let tail = lines[lines.len().saturating_sub(8)..].join("\n");
    ui.say(&format!(
        "{} berhenti dengan error ({st}).\n{tail}\n\nLog lengkap: {}",
        info.name,
        log_path.display()
    ));
    add_log_button(ui, "Lihat log", log_path);
}

fn show_round_limit(ui: &Ui, info: &AppInfo, libs: &[String], log_path: &Path) {
    clear_choices(ui);
    ui.say(&format!(
        "{} masih kekurangan pustaka setelah {} kali pemasangan otomatis:\n{}\n\nPeriksa log atau coba cara lain.",
        info.name,
        MAX_INSTALL_ROUNDS,
        libs.join(", ")
    ));
    let retry = gtk::Button::with_label("Cari & pasang lagi");
    let u = ui.clone();
    let mut reset = info.clone();
    reset.round = 0;
    reset.auto_install = true;
    let libs_v = libs.to_vec();
    let lp = log_path.to_path_buf();
    retry.connect_clicked(move |_| {
        begin_search(
            &u,
            &reset,
            libs_v.clone(),
            &lp,
            InstallGoal::Relaunch,
            false,
        );
    });
    ui.choices.append(&retry);
    add_skip_button(ui, info, InstallGoal::Relaunch);
    add_log_button(ui, "Lihat log", log_path);
}

/// Cari paket lalu tampilkan daftar paket (atau langsung pasang bila bagian dari auto-loop).
fn begin_search(
    ui: &Ui,
    info: &AppInfo,
    libs: Vec<String>,
    log_path: &Path,
    goal: InstallGoal,
    auto: bool,
) {
    clear_choices(ui);
    ui.busy(&format!("Mencari paket untuk {}…", libs.join(", ")));
    let u = ui.clone();
    let info = info.clone();
    let log_path = log_path.to_path_buf();
    let libs_task = libs.clone();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || pkgs::search_packages(&libs_task)).await;
        match res {
            Ok(Ok(plan)) => {
                if auto && !plan.packages.is_empty() {
                    start_install(&u, &info, plan, &log_path, goal);
                } else {
                    offer_plan(&u, &info, plan, &log_path, goal);
                }
            }
            Ok(Err(e)) => show_search_error(&u, &info, e, libs, &log_path, goal, auto),
            Err(_) => {
                u.say("Pencarian paket gagal.");
                add_retry_search_button(&u, &info, libs, &log_path, goal, auto);
                add_skip_button(&u, &info, goal);
                add_log_button(&u, "Lihat log", &log_path);
            }
        }
    });
}

fn add_retry_search_button(
    ui: &Ui,
    info: &AppInfo,
    libs: Vec<String>,
    log_path: &Path,
    goal: InstallGoal,
    auto: bool,
) {
    let b = gtk::Button::with_label("Cari lagi");
    let u = ui.clone();
    let info = info.clone();
    let lp = log_path.to_path_buf();
    b.connect_clicked(move |_| begin_search(&u, &info, libs.clone(), &lp, goal, auto));
    ui.choices.append(&b);
}

fn add_skip_button(ui: &Ui, info: &AppInfo, goal: InstallGoal) {
    match goal {
        InstallGoal::Relaunch => {
            let b = gtk::Button::with_label("Jalankan tanpa memasang");
            let u = ui.clone();
            let mut next = info.clone();
            next.auto_install = false;
            next.round = 0;
            b.connect_clicked(move |_| run_app(&u, &next));
            ui.choices.append(&b);
        }
        InstallGoal::Runtime => {
            let b = gtk::Button::with_label("Nanti saja");
            let u = ui.clone();
            b.connect_clicked(move |_| {
                clear_choices(&u);
                u.say("Pustaka tidak dipasang. Aplikasi tetap berjalan; sebagian fitur mungkin tidak lengkap.");
            });
            ui.choices.append(&b);
        }
    }
}

fn add_log_button(ui: &Ui, label: &str, path: &Path) {
    let b = gtk::Button::with_label(label);
    let u = ui.clone();
    let p = path.to_path_buf();
    b.connect_clicked(move |_| {
        let title = match p.file_name() {
            Some(n) => format!("Log — {}", n.to_string_lossy()),
            None => "Log Drop Runner".to_string(),
        };
        show_log_window(&u, &title, &p);
    });
    ui.choices.append(&b);
}

fn add_copy_button(ui: &Ui, label: &str, text: &str) {
    let b = gtk::Button::with_label(label);
    let text = text.to_string();
    let b2 = b.clone();
    b.connect_clicked(move |_| {
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&text);
            b2.set_label("Perintah disalin");
        }
    });
    ui.choices.append(&b);
}

fn show_search_error(
    ui: &Ui,
    info: &AppInfo,
    err: pkgs::SearchError,
    libs: Vec<String>,
    log_path: &Path,
    goal: InstallGoal,
    auto: bool,
) {
    match err {
        pkgs::SearchError::NeedsRefresh => {
            clear_choices(ui);
            ui.say(
                "Database pencarian paket belum tersedia.\nDrop Runner perlu memperbarui database pencarian (belum memasang paket) lewat dialog kata sandi sistem.",
            );
            let b = gtk::Button::with_label("Perbarui database & cari lagi");
            let u = ui.clone();
            let info_c = info.clone();
            let lp = log_path.to_path_buf();
            b.connect_clicked(move |_| {
                refresh_search_flow(&u, &info_c, libs.clone(), &lp, goal, auto)
            });
            ui.choices.append(&b);
            add_skip_button(ui, info, goal);
            add_log_button(ui, "Lihat log", log_path);
        }
        pkgs::SearchError::MissingTool { message, command } => {
            clear_choices(ui);
            let mut msg = message;
            if let Some(cmd) = &command {
                msg.push_str(&format!(
                    "\n\nPerintah untuk memasang alat pencarian paket:\n{cmd}"
                ));
            }
            ui.say(&msg);
            if let Some(cmd) = &command {
                add_copy_button(ui, "Salin perintah", cmd);
            }
            add_retry_search_button(ui, info, libs, log_path, goal, auto);
            add_skip_button(ui, info, goal);
            add_log_button(ui, "Lihat log", log_path);
        }
        pkgs::SearchError::Unsupported(msg) => {
            clear_choices(ui);
            ui.say(&msg);
            add_skip_button(ui, info, goal);
            add_log_button(ui, "Lihat log", log_path);
        }
        pkgs::SearchError::Failed(msg) => {
            clear_choices(ui);
            ui.say(&format!("Gagal mencari paket: {msg}"));
            add_retry_search_button(ui, info, libs, log_path, goal, auto);
            add_skip_button(ui, info, goal);
            add_log_button(ui, "Lihat log", log_path);
        }
    }
}

fn refresh_search_flow(
    ui: &Ui,
    info: &AppInfo,
    libs: Vec<String>,
    log_path: &Path,
    goal: InstallGoal,
    auto: bool,
) {
    clear_choices(ui);
    ui.busy("Memperbarui database pencarian paket…");
    let u = ui.clone();
    let info = info.clone();
    let lp = log_path.to_path_buf();
    let ip = install_log_path();
    glib::spawn_future_local(async move {
        let res = gio::spawn_blocking(move || pkgs::refresh_search_db(&ip)).await;
        let outcome: Result<(), String> = match res {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("Tugas latar belakang gagal.".into()),
        };
        match outcome {
            Ok(()) => begin_search(&u, &info, libs, &lp, goal, auto),
            Err(e) => {
                clear_choices(&u);
                u.say(&format!("Gagal memperbarui database paket.\n{e}"));
                let b = gtk::Button::with_label("Coba perbarui lagi");
                let u2 = u.clone();
                let info2 = info.clone();
                let libs2 = libs.clone();
                let lp2 = lp.clone();
                b.connect_clicked(move |_| {
                    refresh_search_flow(&u2, &info2, libs2.clone(), &lp2, goal, auto);
                });
                u.choices.append(&b);
                add_skip_button(&u, &info, goal);
                add_log_button(&u, "Lihat log pemasangan", &install_log_path());
            }
        }
    });
}

fn plan_message(info: &AppInfo, plan: &pkgs::PackagePlan) -> String {
    let mut lines = vec![format!(
        "{} butuh pustaka sistem yang belum terpasang:",
        info.name
    )];
    for m in &plan.mappings {
        match &m.package {
            Some(p) => lines.push(format!("- {} → paket {p}", m.lib)),
            None => lines.push(format!("- {} → tidak ditemukan di repositori", m.lib)),
        }
    }
    lines.push(String::new());
    if plan.packages.is_empty() {
        lines.push("Tidak ada paket yang bisa dipasang otomatis untuk pustaka tersebut.".into());
        lines.push(
            "Kamu bisa mencari paketnya secara manual atau menjalankan aplikasi tanpa memasang."
                .into(),
        );
    } else {
        lines.push(format!(
            "Paket yang akan dipasang: {}",
            plan.packages.join(", ")
        ));
        lines.push(
            "Paket berasal dari repositori resmi distro. Memasangnya bisa memengaruhi aplikasi lain di sistem."
                .into(),
        );
        lines.push(
            "Tanpa memasang, aplikasi kemungkinan tetap gagal dibuka atau sebagian fiturnya tidak berfungsi."
                .into(),
        );
    }
    lines.join("\n")
}

fn offer_plan(
    ui: &Ui,
    info: &AppInfo,
    plan: pkgs::PackagePlan,
    log_path: &Path,
    goal: InstallGoal,
) {
    clear_choices(ui);
    ui.say(&plan_message(info, &plan));
    if !plan.packages.is_empty() {
        let label = match goal {
            InstallGoal::Relaunch => "Pasang & jalankan lagi",
            InstallGoal::Runtime => "Pasang pustaka",
        };
        let b = gtk::Button::with_label(label);
        if goal == InstallGoal::Relaunch {
            b.add_css_class("suggested-action");
        }
        let u = ui.clone();
        let info = info.clone();
        let plan_c = plan.clone();
        let lp = log_path.to_path_buf();
        b.connect_clicked(move |_| start_install(&u, &info, plan_c.clone(), &lp, goal));
        ui.choices.append(&b);
        add_copy_button(ui, "Salin perintah manual", &plan.manual_command());
    }
    add_skip_button(ui, info, goal);
    add_log_button(ui, "Lihat log", log_path);
}

fn start_install(
    ui: &Ui,
    info: &AppInfo,
    plan: pkgs::PackagePlan,
    log_path: &Path,
    goal: InstallGoal,
) {
    clear_choices(ui);
    ui.busy(&format!("Memasang {}…", plan.packages.join(", ")));
    let u = ui.clone();
    let info = info.clone();
    let plan_c = plan;
    let lp = log_path.to_path_buf();
    glib::spawn_future_local(async move {
        let ip = install_log_path();
        let pkgs_c = plan_c.packages.clone();
        let res = gio::spawn_blocking(move || pkgs::install_packages(&pkgs_c, &ip)).await;
        let outcome = res.unwrap_or_else(|_| Err("Tugas latar belakang gagal.".into()));
        match outcome {
            Ok(added) => {
                state::add_deps(&data_dir(), &info.slug, &added);
                match goal {
                    InstallGoal::Relaunch => {
                        let mut next = info.clone();
                        next.round += 1;
                        next.auto_install = true;
                        run_app(&u, &next);
                    }
                    InstallGoal::Runtime => {
                        u.say(&format!(
                            "Pustaka terpasang: {}.\nTutup lalu buka ulang {} agar fiturnya lengkap.",
                            plan_c.packages.join(", "),
                            info.name
                        ));
                    }
                }
            }
            Err(e) => show_install_error(&u, &info, plan_c, &e, &lp, goal),
        }
    });
}

fn show_install_error(
    ui: &Ui,
    info: &AppInfo,
    plan: pkgs::PackagePlan,
    err: &str,
    log_path: &Path,
    goal: InstallGoal,
) {
    clear_choices(ui);
    ui.say(&format!("Pemasangan paket gagal.\n{err}"));
    let retry = gtk::Button::with_label("Coba pasang lagi");
    let u = ui.clone();
    let info_c = info.clone();
    let plan_c = plan.clone();
    let lp = log_path.to_path_buf();
    retry.connect_clicked(move |_| start_install(&u, &info_c, plan_c.clone(), &lp, goal));
    ui.choices.append(&retry);
    add_copy_button(ui, "Salin perintah manual", &plan.manual_command());
    add_skip_button(ui, info, goal);
    add_log_button(ui, "Lihat log pemasangan", &install_log_path());
}

fn show_log_window(ui: &Ui, title: &str, path: &Path) {
    let win = gtk::Window::builder()
        .title(title)
        .transient_for(&ui.window)
        .default_width(700)
        .default_height(480)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    let content = fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_else(|_| "(log belum ada)".to_string());
    let view = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    view.buffer().set_text(&content);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&view)
        .vexpand(true)
        .hexpand(true)
        .build();
    let close = gtk::Button::with_label("Tutup");
    close.set_halign(gtk::Align::End);
    let w = win.clone();
    close.connect_clicked(move |_| w.close());
    body.append(&scroll);
    body.append(&close);
    win.set_child(Some(&body));
    win.present();
}

fn confirm_dialog(
    ui: &Ui,
    title: &str,
    message: &str,
    action_label: &str,
    destructive: bool,
    on_confirm: impl Fn() + 'static,
) {
    let win = gtk::Window::builder()
        .title(title)
        .transient_for(&ui.window)
        .modal(true)
        .resizable(false)
        .default_width(440)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_top(20);
    body.set_margin_bottom(20);
    body.set_margin_start(20);
    body.set_margin_end(20);
    let label = gtk::Label::builder()
        .label(message)
        .wrap(true)
        .xalign(0.0)
        .max_width_chars(60)
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Batal");
    let confirm = gtk::Button::with_label(action_label);
    if destructive {
        confirm.add_css_class("destructive-action");
    } else {
        confirm.add_css_class("suggested-action");
    }
    row.append(&cancel);
    row.append(&confirm);
    body.append(&label);
    body.append(&row);
    win.set_child(Some(&body));
    let w = win.clone();
    cancel.connect_clicked(move |_| w.close());
    let w = win.clone();
    confirm.connect_clicked(move |_| {
        w.close();
        on_confirm();
    });
    win.present();
}

// ---------------------------------------------------------------------------
// Manajer aplikasi terpasang
// ---------------------------------------------------------------------------

fn show_manager(ui: &Ui) {
    refresh_manager(ui, None);
    ui.stack.set_visible_child_name("apps");
}

fn refresh_manager(ui: &Ui, note: Option<&str>) {
    ui.apps_spinner.stop();
    ui.apps_spinner.set_visible(false);
    ui.apps_status.set_text(note.unwrap_or(""));
    while let Some(c) = ui.apps_box.first_child() {
        ui.apps_box.remove(&c);
    }
    let apps = state::list_apps(&data_dir(), &desktop_dir());
    if apps.is_empty() {
        let empty = gtk::Label::new(Some(
            "Belum ada aplikasi yang dijalankan lewat Drop Runner.\nSeret file .AppImage atau arsip tar ke halaman utama.",
        ));
        empty.set_xalign(0.0);
        empty.add_css_class("dim-label");
        ui.apps_box.append(&empty);
        return;
    }
    for meta in apps {
        let row = build_app_row(ui, meta);
        ui.apps_box.append(&row);
    }
}

fn build_app_row(ui: &Ui, meta: state::AppMeta) -> gtk::Frame {
    let frame = gtk::Frame::new(None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    body.set_margin_start(12);
    body.set_margin_end(12);

    let exists = meta.exe.is_file();
    let name_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let name = gtk::Label::builder()
        .label(&meta.name)
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .build();
    name.add_css_class("title-4");
    let size = gtk::Label::new(Some(&state::human_size(state::app_size(
        &data_dir(),
        &meta,
    ))));
    size.add_css_class("dim-label");
    size.set_valign(gtk::Align::Start);
    name_row.append(&name);
    name_row.append(&size);
    body.append(&name_row);

    let kind_label = match meta.kind {
        state::Kind::AppImage => "AppImage",
        state::Kind::Archive => "Arsip",
    };
    let path_text = meta.exe.display().to_string();
    let info = gtk::Label::builder()
        .label(format!("{kind_label} • {path_text}"))
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .build();
    info.set_tooltip_text(Some(&path_text));
    info.add_css_class("dim-label");
    body.append(&info);

    if !exists {
        let missing = gtk::Label::new(Some("File program tidak ditemukan."));
        missing.set_xalign(0.0);
        body.append(&missing);
    }
    if !meta.deps.is_empty() {
        let deps = gtk::Label::builder()
            .label(format!(
                "Dependensi ditambahkan lewat Drop Runner: {}",
                meta.deps.join(", ")
            ))
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .build();
        body.append(&deps);
    }
    if state::update_available(&meta) {
        let upd = gtk::Label::new(Some("Arsip sumber lebih baru daripada hasil ekstrak."));
        upd.set_xalign(0.0);
        upd.add_css_class("dim-label");
        body.append(&upd);
    }

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let open = gtk::Button::with_label("Buka");
    open.add_css_class("suggested-action");
    open.set_sensitive(exists);
    {
        let u = ui.clone();
        let m = meta.clone();
        open.connect_clicked(move |_| {
            u.stack.set_visible_child_name("main");
            let info = AppInfo::from_meta(&m);
            run_app(&u, &info);
        });
    }
    actions.append(&open);

    if state::update_available(&meta) {
        let update = gtk::Button::with_label("Perbarui");
        let u = ui.clone();
        let m = meta.clone();
        update.connect_clicked(move |_| {
            let Some(src) = m.source.clone() else { return };
            let msg = format!(
                "Ekstrak ulang {} dari arsip? Folder aplikasi akan diganti. Catatan dependensi tetap tersimpan.",
                m.name
            );
            let u = u.clone();
            let u_confirm = u.clone();
            let m = m.clone();
            confirm_dialog(&u, "Perbarui aplikasi", &msg, "Perbarui", false, move || {
                let Some(root) = state::archive_root(&data_dir(), &m) else { return };
                let (ui, mut meta, src) = (u_confirm.clone(), m.clone(), src.clone());
                let exe = meta.exe.clone();
                ui.stack.set_visible_child_name("main");
                ui.busy("Memperbarui aplikasi…");
                glib::spawn_future_local(async move {
                    let stamp = state::mtime_secs(&src);
                    match gio::spawn_blocking(move || unpack_archive(&src, &root, Some(&exe))).await {
                        Ok(Ok(())) => {
                            let mut apps = state::load(&data_dir());
                            if let Some(app) = apps.iter_mut().find(|app| app.slug == meta.slug) {
                                app.source_mtime = stamp;
                                meta = app.clone();
                                if let Err(e) = state::save(&data_dir(), &apps) { return ui.say(&e.to_string()); }
                            }
                            run_app(&ui, &AppInfo::from_meta(&meta));
                        }
                        Ok(Err(e)) => ui.say(&e),
                        Err(_) => ui.say("Pembaruan gagal."),
                    }
                });
            });
        });
        actions.append(&update);
    }

    if !meta.deps.is_empty() {
        let remove_deps = gtk::Button::with_label("Hapus dependensi");
        let u = ui.clone();
        let m = meta.clone();
        remove_deps.connect_clicked(move |_| {
            let pkgs = m.deps.clone();
            let msg = format!(
                "Hapus paket sistem berikut?\n{}\n\nPaket yang juga dipakai aplikasi lain bisa ikut terdampak. Drop Runner akan meminta kata sandi lewat dialog sistem.",
                pkgs.join(", ")
            );
            let u = u.clone();
            let u_confirm = u.clone();
            let slug = m.slug.clone();
            confirm_dialog(&u, "Hapus dependensi", &msg, "Hapus paket", true, move || {
                remove_deps_flow(&u_confirm, slug.clone(), pkgs.clone());
            });
        });
        actions.append(&remove_deps);
    }

    let delete = gtk::Button::with_label("Hapus");
    delete.add_css_class("destructive-action");
    {
        let u = ui.clone();
        let m = meta.clone();
        delete.connect_clicked(move |_| {
            let msg = match m.kind {
                state::Kind::Archive => format!(
                    "Hapus {} dari Drop Runner?\nFolder ekstrak, pintasan menu, log, dan catatannya akan dihapus.\nPaket dependensi yang pernah dipasang tidak ikut dihapus.",
                    m.name
                ),
                state::Kind::AppImage => format!(
                    "Hapus {} dari Drop Runner?\nPintasan menu, ikon, log, dan catatannya akan dihapus. File AppImage asli tidak dihapus.\nPaket dependensi yang pernah dipasang tidak ikut dihapus.",
                    m.name
                ),
            };
            let u = u.clone();
            let u_confirm = u.clone();
            let m = m.clone();
            confirm_dialog(&u, "Hapus aplikasi", &msg, "Hapus", true, move || {
                match state::remove_app(&data_dir(), &desktop_dir(), &m) {
                    Ok(()) => refresh_manager(&u_confirm, Some(&format!("{} dihapus.", m.name))),
                    Err(e) => refresh_manager(&u_confirm, Some(&format!("Gagal menghapus {}: {e}", m.name))),
                }
            });
        });
    }
    actions.append(&delete);
    body.append(&actions);
    frame.set_child(Some(&body));
    frame
}

fn remove_deps_flow(ui: &Ui, slug: String, packages: Vec<String>) {
    ui.apps_spinner.set_visible(true);
    ui.apps_spinner.start();
    ui.apps_status
        .set_text(&format!("Menghapus paket: {}…", packages.join(", ")));
    let u = ui.clone();
    let ip = install_log_path();
    glib::spawn_future_local(async move {
        let pkgs_c = packages.clone();
        let res = gio::spawn_blocking(move || pkgs::remove_packages(&pkgs_c, &ip)).await;
        let outcome: Result<(), String> = match res {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("Tugas latar belakang gagal.".into()),
        };
        match outcome {
            Ok(()) => {
                state::remove_deps(&data_dir(), &slug, &packages);
                refresh_manager(
                    &u,
                    Some(&format!("Paket dihapus: {}.", packages.join(", "))),
                );
            }
            Err(e) => refresh_manager(&u, Some(&format!("Gagal menghapus paket: {e}"))),
        }
    });
}

// ---------------------------------------------------------------------------
// Utilitas nama, pintasan menu, ikon
// ---------------------------------------------------------------------------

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
            "latest"
                | "portable"
                | "linux"
                | "x86"
                | "x64"
                | "amd64"
                | "arm64"
                | "aarch64"
                | "universal"
                | "x86_64"
        ) || t.chars().next().is_some_and(|c| c.is_ascii_digit());
        if stop {
            break;
        }
        parts.push(t);
    }
    let picked = parts.join("-");
    if picked.is_empty() {
        file_name.to_string()
    } else {
        picked
    }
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
        && pct
            .chars()
            .all(|c| !c.is_whitespace() && !"\"'\\><~|&;$*?#()`".contains(c));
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
fn write_shortcut(
    apps_dir: &Path,
    exe: &Path,
    name: &str,
    icon: Option<&Path>,
) -> Result<PathBuf, String> {
    fs::create_dir_all(apps_dir).map_err(|e| e.to_string())?;
    let path = apps_dir.join(format!("drop-runner-{}.desktop", slugify(name)));
    let name = name.replace(['\n', '\r'], " ");
    let exec = desktop_exec_arg(&exe.to_string_lossy());
    let workdir = exe
        .parent()
        .unwrap_or(Path::new("/"))
        .to_string_lossy()
        .into_owned();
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
    let icon = if appimage {
        appimage_icon(exe, &slugify(name))
    } else {
        None
    };
    write_shortcut(&desktop_dir(), exe, name, icon.as_deref())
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
    let candidates = [
        icons_dir.join(format!("{slug}.png")),
        icons_dir.join(format!("{slug}.svg")),
    ];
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
        let Ok(meta) = fs::symlink_metadata(&p) else {
            break;
        };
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
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let ext = if ext == "svg" { "svg" } else { "png" };
        fs::create_dir_all(&icons_dir).ok()?;
        let dest = icons_dir.join(format!("{slug}.{ext}"));
        fs::copy(&src, &dest).ok()?;
        Some(dest)
    });
    let _ = fs::remove_dir_all(&tmp);
    result
}

// ---------------------------------------------------------------------------
// Deteksi jendela & pemindaian log
// ---------------------------------------------------------------------------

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

/// Ambil token nama pustaka berpola `lib*.so[.versi]` dari sebuah baris log.
fn so_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in
        line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '.')))
    {
        let tok = raw.trim_matches('.');
        let Some(pos) = tok.find(".so") else { continue };
        // Tolak token yang menyerupai opsi (mis. "-lfoo.so") atau tanpa nama sebelum ".so".
        if pos == 0 || tok.starts_with('-') {
            continue;
        }
        let rest = &tok[pos + 3..];
        let valid_rest = rest.is_empty()
            || (rest.starts_with('.')
                && rest[1..].chars().all(|c| c.is_ascii_digit() || c == '.')
                && rest.chars().any(|c| c.is_ascii_digit()));
        if valid_rest {
            let name = tok.to_string();
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Pustaka yang gagal dimuat menurut log, baik dari linker saat startup maupun
/// dlopen/plugin yang dimuat belakangan saat aplikasi berjalan.
fn runtime_missing_libs(log: &str) -> Vec<String> {
    let mut libs: Vec<String> = Vec::new();
    for line in log.lines() {
        let low = line.to_ascii_lowercase();
        let relevant = low.contains("cannot open shared object file")
            || low.contains("error while loading shared libraries")
            || low.contains("failed to load")
            || low.contains("cannot load library");
        if !relevant {
            continue;
        }
        for tok in so_tokens(line) {
            if !libs.contains(&tok) {
                libs.push(tok);
            }
        }
    }
    libs
}

fn missing_libs(log: &str) -> Vec<String> {
    runtime_missing_libs(log)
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
    [
        "/usr/lib/libfuse.so.2",
        "/usr/lib64/libfuse.so.2",
        "/usr/lib/x86_64-linux-gnu/libfuse.so.2",
    ]
    .iter()
    .any(|p| Path::new(p).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_update_preserves_working_copy_if_new_program_is_missing() {
        let base = env::temp_dir().join(glib::uuid_string_random().as_str());
        let root = base.join("installed");
        let input = base.join("input");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&input).unwrap();
        let exe = root.join("Demo");
        fs::write(&exe, "old").unwrap();
        let archive = base.join("update.tar");
        let pack = || {
            assert!(
                Command::new("tar")
                    .arg("-cf")
                    .arg(&archive)
                    .arg("-C")
                    .arg(&input)
                    .arg(".")
                    .status()
                    .unwrap()
                    .success()
            )
        };
        pack();
        assert!(unpack_archive(&archive, &root, Some(&exe)).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        fs::write(input.join("Demo"), "new").unwrap();
        pack();
        unpack_archive(&archive, &root, Some(&exe)).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn picks_main_program_by_archive_name() {
        let c: Vec<PathBuf> = [
            "a/firefox/firefox",
            "a/firefox/firefox-bin",
            "a/firefox/updater",
        ]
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
        assert_eq!(
            missing_libs(log),
            vec!["libkeybinder-3.0.so.0", "libfoo.so.1"]
        );
        assert!(missing_libs("semuanya normal").is_empty());
    }

    #[test]
    fn finds_runtime_dlopen_failures() {
        let log = "Qt: Cannot load library /usr/lib/libqxcb.so: (libxcb-icccm.so.4: cannot open shared object file: No such file or directory)\n\
                   Gtk-WARNING: Failed to load module: libayatana-indicator3.so.7: cannot open shared object file\n\
                   info: some text mentioning libnotreal.so.9 without an error\n\
                   /opt/AppFlowy/AppFlowy: error while loading shared libraries: libkeybinder-3.0.so.0: cannot open shared object file\n";
        assert_eq!(
            runtime_missing_libs(log),
            vec![
                "libqxcb.so",
                "libxcb-icccm.so.4",
                "libayatana-indicator3.so.7",
                "libkeybinder-3.0.so.0"
            ]
        );
        assert_eq!(
            so_tokens("see libfoo.so.1.2.3 and libbar.so and libbaz.so.x"),
            vec!["libfoo.so.1.2.3", "libbar.so"]
        );
    }

    #[test]
    fn builds_library_path_from_bundled_lib_dirs() {
        let base = std::env::temp_dir().join(format!("dr-libpath-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app = base.join("Demo-1");
        fs::create_dir_all(app.join("lib")).unwrap();
        let exe = app.join("Demo");
        fs::write(&exe, b"x").unwrap();
        let lp = library_path_for(&exe).unwrap();
        let first = lp.split(':').next().unwrap();
        assert_eq!(Path::new(first), app.join("lib"));
        let empty = base.join("NoLib");
        fs::create_dir_all(&empty).unwrap();
        let exe2 = empty.join("App");
        fs::write(&exe2, b"x").unwrap();
        assert_eq!(library_path_for(&exe2), None);
        let _ = fs::remove_dir_all(&base);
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
        assert!(
            fs::read_to_string(entry2)
                .unwrap()
                .contains(&format!("Icon={}\n", custom.display()))
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn derives_app_name_from_appimage_filename() {
        assert_eq!(
            app_name_from_filename("MangoDisk-latest-x64.appimage"),
            "MangoDisk"
        );
        assert_eq!(
            app_name_from_filename("AppFlowy-0.16.0-linux-x86_64.AppImage"),
            "AppFlowy"
        );
        assert_eq!(
            app_name_from_filename("my-cool-tool_2.1_x86_64.AppImage"),
            "my-cool-tool"
        );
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
        assert_eq!(
            desktop_exec_arg("/opt/AppFlowy/AppFlowy"),
            "/opt/AppFlowy/AppFlowy"
        );
        assert_eq!(
            desktop_exec_arg("/home/a b/100%/app"),
            "\"/home/a b/100%%/app\""
        );
        assert_eq!(desktop_exec_arg("/home/$x/app"), "\"/home/\\$x/app\"");
    }
}
