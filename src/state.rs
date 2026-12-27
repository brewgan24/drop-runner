//! Daftar aplikasi yang pernah dijalankan Drop Runner beserta catatan
//! dependensi yang ditambahkan untuk masing-masing aplikasi.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    AppImage,
    Archive,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::AppImage => "appimage",
            Kind::Archive => "archive",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "appimage" => Some(Kind::AppImage),
            "archive" => Some(Kind::Archive),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppMeta {
    pub slug: String,
    pub name: String,
    pub kind: Kind,
    pub exe: PathBuf,
    /// Arsip sumber untuk aplikasi hasil ekstrak (bila diketahui).
    pub source: Option<PathBuf>,
    /// Waktu modifikasi arsip sumber saat diekstrak (detik epoch).
    pub source_mtime: Option<u64>,
    /// Paket sistem yang pernah dipasang Drop Runner untuk aplikasi ini.
    pub deps: Vec<String>,
}

fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join("state.tsv")
}

fn clean_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

pub fn mtime_secs(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

pub fn parse_state(text: &str) -> Vec<AppMeta> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 4 {
            continue;
        }
        let Some(kind) = Kind::parse(f[2]) else {
            continue;
        };
        let slug = f[0].trim();
        let name = f[1].trim();
        let exe = f[3].trim();
        if slug.is_empty()
            || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || name.is_empty()
            || exe.is_empty()
        {
            continue;
        }
        let source = f
            .get(4)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let source_mtime = f.get(5).and_then(|s| s.trim().parse::<u64>().ok());
        let deps = f
            .get(6)
            .map(|s| {
                s.split(',').map(str::trim).filter(|p| !p.is_empty()).fold(
                    Vec::new(),
                    |mut acc: Vec<String>, p| {
                        if !acc.iter().any(|x| x == p) {
                            acc.push(p.to_string());
                        }
                        acc
                    },
                )
            })
            .unwrap_or_default();
        out.push(AppMeta {
            slug: slug.to_string(),
            name: name.to_string(),
            kind,
            exe: PathBuf::from(exe),
            source,
            source_mtime,
            deps,
        });
    }
    out
}

pub fn serialize_state(apps: &[AppMeta]) -> String {
    let mut out = String::new();
    for a in apps {
        let source = a
            .source
            .as_ref()
            .map(|p| clean_field(&p.to_string_lossy()))
            .unwrap_or_default();
        let mtime = a.source_mtime.map(|m| m.to_string()).unwrap_or_default();
        let deps = a.deps.join(",");
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            clean_field(&a.slug),
            clean_field(&a.name),
            a.kind.as_str(),
            clean_field(&a.exe.to_string_lossy()),
            source,
            mtime,
            clean_field(&deps),
        ));
    }
    out
}

pub fn load(data_dir: &Path) -> Vec<AppMeta> {
    let text = fs::read_to_string(state_file(data_dir)).unwrap_or_default();
    parse_state(&text)
}

pub fn save(data_dir: &Path, apps: &[AppMeta]) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = state_file(data_dir);
    let tmp = data_dir.join("state.tsv.tmp");
    fs::write(&tmp, serialize_state(apps))?;
    fs::rename(&tmp, &path)
}

/// Catat/segarkan aplikasi yang baru dijalankan. Dependensi yang sudah tercatat dipertahankan.
pub fn upsert_launch(
    data_dir: &Path,
    slug: &str,
    name: &str,
    kind: Kind,
    exe: &Path,
    source: Option<&Path>,
) {
    let mut apps = load(data_dir);
    if let Some(a) = apps.iter_mut().find(|a| a.slug == slug) {
        a.name = name.to_string();
        a.kind = kind;
        a.exe = exe.to_path_buf();
        if let Some(s) = source
            && a.source.as_deref() != Some(s)
        {
            a.source = Some(s.to_path_buf());
            a.source_mtime = mtime_secs(s);
        }
    } else {
        apps.push(AppMeta {
            slug: slug.to_string(),
            name: name.to_string(),
            kind,
            exe: exe.to_path_buf(),
            source: source.map(Path::to_path_buf),
            source_mtime: source.and_then(mtime_secs),
            deps: Vec::new(),
        });
    }
    let _ = save(data_dir, &apps);
}

/// Tambahkan paket ke catatan dependensi aplikasi.
pub fn add_deps(data_dir: &Path, slug: &str, packages: &[String]) {
    let mut apps = load(data_dir);
    let Some(a) = apps.iter_mut().find(|a| a.slug == slug) else {
        return;
    };
    let mut changed = false;
    for p in packages {
        if !a.deps.iter().any(|x| x == p) {
            a.deps.push(p.clone());
            changed = true;
        }
    }
    if changed {
        let _ = save(data_dir, &apps);
    }
}

/// Hapus paket tertentu dari catatan dependensi aplikasi (mis. setelah di-uninstall).
pub fn remove_deps(data_dir: &Path, slug: &str, packages: &[String]) {
    let mut apps = load(data_dir);
    let Some(a) = apps.iter_mut().find(|a| a.slug == slug) else {
        return;
    };
    let before = a.deps.len();
    a.deps.retain(|p| !packages.iter().any(|x| x == p));
    if a.deps.len() != before {
        let _ = save(data_dir, &apps);
    }
}

pub fn remove_meta(data_dir: &Path, slug: &str) {
    let mut apps = load(data_dir);
    let before = apps.len();
    apps.retain(|a| a.slug != slug);
    if apps.len() != before {
        let _ = save(data_dir, &apps);
    }
}

/// Gabungkan catatan state dengan entri `.desktop` lama yang belum tercatat di state.
pub fn list_apps(data_dir: &Path, desktop_dir: &Path) -> Vec<AppMeta> {
    let mut apps = load(data_dir);
    if let Ok(rd) = fs::read_dir(desktop_dir) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            let Some(slug) = fname
                .strip_prefix("drop-runner-")
                .and_then(|s| s.strip_suffix(".desktop"))
            else {
                continue;
            };
            if apps.iter().any(|a| a.slug == slug) {
                continue;
            }
            let Ok(text) = fs::read_to_string(e.path()) else {
                continue;
            };
            let d = parse_desktop(&text);
            let (Some(name), Some(exec)) = (d.name, d.exec) else {
                continue;
            };
            let exe = PathBuf::from(desktop_exec_unescape(&exec));
            if exe.as_os_str().is_empty() {
                continue;
            }
            let kind = if exe.starts_with(data_dir.join("apps")) {
                Kind::Archive
            } else {
                Kind::AppImage
            };
            apps.push(AppMeta {
                slug: slug.to_string(),
                name,
                kind,
                exe,
                source: None,
                source_mtime: None,
                deps: Vec::new(),
            });
        }
    }
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.slug.cmp(&b.slug))
    });
    apps
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DesktopInfo {
    pub name: Option<String>,
    pub exec: Option<String>,
    pub path: Option<String>,
    pub icon: Option<String>,
}

pub fn parse_desktop(text: &str) -> DesktopInfo {
    let mut info = DesktopInfo::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim() {
            "Name" => info.name = Some(v),
            "Exec" => info.exec = Some(v),
            "Path" => info.path = Some(v),
            "Icon" => info.icon = Some(v),
            _ => {}
        }
    }
    info
}

/// Kebalikan dari `desktop_exec_arg`: buka kutip dan escape untuk membaca Exec.
pub fn desktop_exec_unescape(raw: &str) -> String {
    let v = raw.trim();
    let inner = if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let mut out = String::new();
        let mut chars = v[1..v.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('$') => out.push('$'),
                Some('`') => out.push('`'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        }
        out
    } else {
        v.to_string()
    };
    inner.replace("%%", "%")
}

pub fn archive_root(data_dir: &Path, app: &AppMeta) -> Option<PathBuf> {
    let apps_dir = data_dir.join("apps");
    let rel = app.exe.strip_prefix(&apps_dir).ok()?;
    match rel.components().next()? {
        Component::Normal(s) => Some(apps_dir.join(s)),
        _ => None,
    }
}

pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    if let Ok(rd) = fs::read_dir(path) {
        for e in rd.flatten() {
            total = total.saturating_add(dir_size(&e.path()));
        }
    }
    total
}

pub fn app_size(data_dir: &Path, app: &AppMeta) -> u64 {
    match app.kind {
        Kind::Archive => archive_root(data_dir, app)
            .map(|p| dir_size(&p))
            .unwrap_or(0),
        Kind::AppImage => fs::metadata(&app.exe).map(|m| m.len()).unwrap_or(0),
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut val = bytes as f64;
    let mut unit = 0usize;
    while val >= 1024.0 && unit < UNITS.len() - 1 {
        val /= 1024.0;
        unit += 1;
    }
    format!("{:.1} {}", val, UNITS[unit]).replace('.', ",")
}

/// Apakah arsip sumber lebih baru daripada saat aplikasi diekstrak.
pub fn update_available(app: &AppMeta) -> bool {
    if app.kind != Kind::Archive {
        return false;
    }
    let (Some(src), Some(old)) = (&app.source, app.source_mtime) else {
        return false;
    };
    mtime_secs(src).is_some_and(|new| new > old)
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Hapus aplikasi dari daftar Drop Runner: pintasan, folder ekstrak (untuk arsip),
/// ikon, log, dan catatannya. File AppImage asli tidak dihapus.
pub fn remove_app(data_dir: &Path, desktop_dir: &Path, app: &AppMeta) -> Result<(), String> {
    remove_if_exists(&desktop_dir.join(format!("drop-runner-{}.desktop", app.slug)))?;
    if app.kind == Kind::Archive
        && let Some(root) = archive_root(data_dir, app)
    {
        let apps_dir = data_dir.join("apps");
        if root != apps_dir && root.exists() {
            let res = if root.is_dir() {
                fs::remove_dir_all(&root)
            } else {
                fs::remove_file(&root)
            };
            if let Err(e) = res
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.to_string());
            }
        }
    }
    let icons = data_dir.join("icons");
    remove_if_exists(&icons.join(format!("{}.png", app.slug)))?;
    remove_if_exists(&icons.join(format!("{}.svg", app.slug)))?;
    if let Some(file_name) = app.exe.file_name() {
        let log = data_dir
            .join("logs")
            .join(format!("{}.log", file_name.to_string_lossy()));
        remove_if_exists(&log)?;
    }
    remove_meta(data_dir, &app.slug);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dr-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn roundtrips_state_and_keeps_deps() {
        let base = tmp("roundtrip");
        let data = base.join("data");
        let exe = data.join("apps/demo-1/Demo");
        upsert_launch(
            &data,
            "demo",
            "Demo",
            Kind::Archive,
            &exe,
            Some(Path::new("/tmp/demo-1.tar.gz")),
        );
        add_deps(&data, "demo", &["libfoo1".into(), "libbar2".into()]);
        add_deps(&data, "demo", &["libfoo1".into()]);
        // Dijalankan lagi tanpa sumber: dependensi dan source lama tetap ada.
        upsert_launch(&data, "demo", "Demo", Kind::Archive, &exe, None);
        let apps = load(&data);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].deps, vec!["libfoo1", "libbar2"]);
        assert_eq!(
            apps[0].source.as_deref(),
            Some(Path::new("/tmp/demo-1.tar.gz"))
        );
        remove_deps(&data, "demo", &["libfoo1".into()]);
        assert_eq!(load(&data)[0].deps, vec!["libbar2"]);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_and_unescapes_desktop_files() {
        let d = parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Demo App\nExec=\"/home/a b/100%%/x\"\nPath=/home/a b\nIcon=/tmp/i.png\n",
        );
        assert_eq!(d.name.as_deref(), Some("Demo App"));
        assert_eq!(
            desktop_exec_unescape(d.exec.as_deref().unwrap()),
            "/home/a b/100%/x"
        );
        assert_eq!(desktop_exec_unescape("\"/home/\\$x/app\""), "/home/$x/app");
        assert_eq!(
            desktop_exec_unescape("/opt/AppFlowy/AppFlowy"),
            "/opt/AppFlowy/AppFlowy"
        );
    }

    #[test]
    fn lists_state_and_legacy_desktop_apps() {
        let base = tmp("list");
        let data = base.join("data");
        let desk = base.join("applications");
        fs::create_dir_all(&desk).unwrap();
        let exe = data.join("apps/demo-1/Demo");
        upsert_launch(&data, "demo", "Demo", Kind::Archive, &exe, None);
        fs::write(
            desk.join("drop-runner-appflowy.desktop"),
            "[Desktop Entry]\nName=AppFlowy\nExec=/opt/AppFlowy/AppFlowy\nIcon=/tmp/x.png\n",
        )
        .unwrap();
        fs::write(
            desk.join("id.ikas.DropRunner.desktop"),
            "Name=Drop Runner\n",
        )
        .unwrap();
        let apps = list_apps(&data, &desk);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "AppFlowy");
        assert_eq!(apps[0].kind, Kind::AppImage);
        assert_eq!(apps[1].name, "Demo");
        assert_eq!(apps[1].kind, Kind::Archive);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn measures_and_removes_extracted_app() {
        let base = tmp("remove");
        let data = base.join("data");
        let desk = base.join("applications");
        fs::create_dir_all(&desk).unwrap();
        let root = data.join("apps/demo-1");
        fs::create_dir_all(root.join("lib")).unwrap();
        let exe = root.join("Demo");
        fs::write(&exe, b"1234567890").unwrap();
        fs::write(root.join("lib/a.bin"), vec![0u8; 100]).unwrap();
        let slot = root.join("link");
        std::os::unix::fs::symlink(&exe, &slot).unwrap();
        fs::create_dir_all(data.join("logs")).unwrap();
        fs::write(data.join("logs/Demo.log"), b"log").unwrap();
        fs::write(desk.join("drop-runner-demo.desktop"), "Name=Demo\n").unwrap();
        upsert_launch(&data, "demo", "Demo", Kind::Archive, &exe, None);
        let apps = list_apps(&data, &desk);
        assert_eq!(app_size(&data, &apps[0]), 110);
        remove_app(&data, &desk, &apps[0]).unwrap();
        assert!(!root.exists());
        assert!(!desk.join("drop-runner-demo.desktop").exists());
        assert!(!data.join("logs/Demo.log").exists());
        assert!(list_apps(&data, &desk).is_empty());
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1,5 KB");
        assert_eq!(human_size(1024 * 1024 * 100), "100,0 MB");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn removing_appimage_keeps_original_file() {
        let base = tmp("remove-appimage");
        let data = base.join("data");
        let desk = base.join("applications");
        fs::create_dir_all(data.join("icons")).unwrap();
        fs::create_dir_all(data.join("logs")).unwrap();
        fs::create_dir_all(&desk).unwrap();
        let original = base.join("Demo-1.0.AppImage");
        fs::write(&original, b"appimage-bytes").unwrap();
        fs::write(data.join("icons/demo.png"), b"png").unwrap();
        fs::write(data.join("logs/Demo-1.0.AppImage.log"), b"log").unwrap();
        fs::write(desk.join("drop-runner-demo.desktop"), "Name=Demo\n").unwrap();
        upsert_launch(&data, "demo", "Demo", Kind::AppImage, &original, None);
        add_deps(&data, "demo", &["libfoo1".into()]);
        let apps = list_apps(&data, &desk);
        assert_eq!(app_size(&data, &apps[0]), 14);
        remove_app(&data, &desk, &apps[0]).unwrap();
        assert!(original.exists(), "file AppImage asli tidak boleh dihapus");
        assert!(!data.join("icons/demo.png").exists());
        assert!(!data.join("logs/Demo-1.0.AppImage.log").exists());
        assert!(!desk.join("drop-runner-demo.desktop").exists());
        assert!(list_apps(&data, &desk).is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn detects_newer_source_archive() {
        let base = tmp("update");
        let src = base.join("demo.tar.gz");
        fs::write(&src, b"x").unwrap();
        let mtime = mtime_secs(&src).unwrap();
        let mut app = AppMeta {
            slug: "demo".into(),
            name: "Demo".into(),
            kind: Kind::Archive,
            exe: base.join("data/apps/demo/Demo"),
            source: Some(src.clone()),
            source_mtime: Some(mtime.saturating_sub(10)),
            deps: vec![],
        };
        assert!(update_available(&app));
        app.source_mtime = Some(mtime);
        assert!(!update_available(&app));
        app.kind = Kind::AppImage;
        app.source_mtime = Some(0);
        assert!(!update_available(&app));
        let _ = fs::remove_dir_all(&base);
    }
}
