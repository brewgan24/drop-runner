//! Pencarian dan pemasangan paket sistem untuk pustaka yang hilang.
//!
//! Backend yang didukung: pacman (Arch), apt (Debian/Ubuntu), dnf (Fedora),
//! dan zypper (openSUSE). Semua operasi yang butuh root dijalankan lewat
//! `pkexec` sehingga kata sandi diminta lewat dialog Polkit, bukan terminal.

use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Pacman,
    Apt,
    Dnf,
    Zypper,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibMapping {
    pub lib: String,
    pub package: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackagePlan {
    pub manager: Manager,
    /// Paket yang akan dipasang (unik, urut sesuai pustaka).
    pub packages: Vec<String>,
    /// Pemetaan setiap pustaka ke paket pemiliknya (atau `None` bila tidak ditemukan).
    pub mappings: Vec<LibMapping>,
}

impl PackagePlan {
    /// Perintah manual untuk disalin pengguna bila pemasangan otomatis tidak bisa dipakai.
    pub fn manual_command(&self) -> String {
        manual_command(self.manager, Action::Install, &self.packages)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// Database pencarian paket belum ada; perlu diperbarui lewat pkexec dulu.
    NeedsRefresh,
    /// Alat pencarian paket belum terpasang.
    MissingTool {
        message: String,
        command: Option<String>,
    },
    /// Distro tidak dikenal / belum didukung.
    Unsupported(String),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Install,
    Remove,
    Refresh,
}

/// Baca ID dan ID_LIKE dari isi `/etc/os-release`.
pub fn parse_os_release(text: &str) -> (String, String) {
    let mut id = String::new();
    let mut like = String::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim_matches('\'').to_lowercase();
        match k.trim() {
            "ID" => id = v,
            "ID_LIKE" => like = v,
            _ => {}
        }
    }
    (id, like)
}

/// Tentukan manajer paket dari ID distro (murni, mudah diuji).
pub fn manager_for(id: &str, like: &str) -> Option<Manager> {
    let mut tokens: Vec<&str> = vec![id];
    tokens.extend(like.split_whitespace());
    for t in tokens {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("arch")
            || matches!(
                t,
                "cachyos"
                    | "endeavouros"
                    | "manjaro"
                    | "garuda"
                    | "artix"
                    | "arcolinux"
                    | "rebornos"
            )
        {
            return Some(Manager::Pacman);
        }
        if matches!(
            t,
            "debian"
                | "ubuntu"
                | "linuxmint"
                | "pop"
                | "elementary"
                | "kali"
                | "raspbian"
                | "zorin"
                | "neon"
                | "mx"
        ) {
            return Some(Manager::Apt);
        }
        if matches!(
            t,
            "fedora"
                | "rhel"
                | "centos"
                | "rocky"
                | "almalinux"
                | "nobara"
                | "bazzite"
                | "ultramarine"
        ) {
            return Some(Manager::Dnf);
        }
        if t.starts_with("opensuse") || matches!(t, "suse" | "sles" | "sled" | "sles_sap") {
            return Some(Manager::Zypper);
        }
    }
    None
}

/// Deteksi manajer paket dari `/etc/os-release`, dengan cadangan berdasarkan
/// binary yang tersedia di PATH.
pub fn detect_manager() -> Option<Manager> {
    if let Ok(text) = fs::read_to_string("/etc/os-release") {
        let (id, like) = parse_os_release(&text);
        if let Some(m) = manager_for(&id, &like) {
            return Some(m);
        }
    }
    let probes: [(Manager, &str, &str); 4] = [
        (Manager::Pacman, "pacman", "pacman"),
        (Manager::Apt, "apt-get", "apt-file"),
        (Manager::Dnf, "dnf", "dnf"),
        (Manager::Zypper, "zypper", "zypper"),
    ];
    // Utamakan yang alat pencariannya juga tersedia.
    if probes
        .iter()
        .any(|(m, bin, tool)| *m == Manager::Pacman && has_bin(bin) && has_bin(tool))
    {
        return Some(Manager::Pacman);
    }
    for (m, bin, _) in probes {
        if has_bin(bin) {
            return Some(m);
        }
    }
    None
}

fn has_bin(name: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| {
            let p = dir.join(name);
            fs::metadata(&p).is_ok_and(|m| m.is_file())
        })
    })
}

/// Jalankan perintah pencarian dan kembalikan stdout+stderr; `None` bila binary tidak ada.
fn run_output(program: &str, args: &[&str]) -> Result<Output, std::io::Error> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
}

fn is_not_found(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Cari paket pemilik soname di repositori distro.
pub fn search_packages(libs: &[String]) -> Result<PackagePlan, SearchError> {
    let Some(manager) = detect_manager() else {
        return Err(SearchError::Unsupported(
            "Distro ini belum dikenali untuk pemasangan otomatis.\nCari dan pasang paket yang menyediakan pustaka di atas lewat pengelola paket distro Anda, lalu jalankan aplikasi lagi.".into(),
        ));
    };
    let pairs = match manager {
        Manager::Pacman => search_pacman(libs)?,
        Manager::Apt => search_apt(libs)?,
        Manager::Dnf => search_dnf(libs)?,
        Manager::Zypper => search_zypper(libs)?,
    };
    let mut packages: Vec<String> = Vec::new();
    let mut mappings = Vec::new();
    for (lib, pkg) in pairs {
        let pkg = pkg.filter(|name| valid_package(name));
        if let Some(p) = &pkg
            && !packages.iter().any(|x| x == p)
        {
            packages.push(p.clone());
        }
        mappings.push(LibMapping { lib, package: pkg });
    }
    Ok(PackagePlan {
        manager,
        packages,
        mappings,
    })
}

/// `pacman -Fq lib` -> baris `repo/paket versi`; ambil nama paket unik.
pub fn parse_pacman_fq(stdout: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in stdout.lines() {
        let Some(first) = line.split_whitespace().next() else {
            continue;
        };
        let name = first.rsplit('/').next().unwrap_or(first).trim();
        if !name.is_empty() && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn pacman_needs_refresh(stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    s.contains("database file")
        || s.contains("no files database")
        || s.contains("-fy")
        || (s.contains("database") && (s.contains("does not exist") || s.contains("not found")))
}

fn search_pacman(libs: &[String]) -> Result<Vec<(String, Option<String>)>, SearchError> {
    let mut out = Vec::new();
    for lib in libs {
        let res = run_output("pacman", &["-Fq", lib]);
        let output = match res {
            Ok(o) => o,
            Err(e) if is_not_found(&e) => {
                return Err(SearchError::Unsupported(
                    "Pacman tidak ditemukan di sistem ini, jadi pencarian paket otomatis tidak bisa dipakai.".into(),
                ));
            }
            Err(e) => return Err(SearchError::Failed(e.to_string())),
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() && pacman_needs_refresh(&stderr) {
            return Err(SearchError::NeedsRefresh);
        }
        let pkgs = parse_pacman_fq(&stdout);
        out.push((lib.clone(), pkgs.into_iter().next()));
    }
    Ok(out)
}

/// `apt-file search libfoo.so.1` -> baris `paket: /path/libfoo.so.1`.
pub fn parse_apt_file(stdout: &str, lib: &str) -> Option<String> {
    let mut fallback: Option<String> = None;
    for line in stdout.lines() {
        let Some((pkg, path)) = line.split_once(':') else {
            continue;
        };
        let pkg = pkg.trim();
        if pkg.is_empty() || pkg.contains(' ') {
            continue;
        }
        let base = path.trim().rsplit('/').next().unwrap_or("").trim();
        if base == lib {
            return Some(pkg.to_string());
        }
        if fallback.is_none() && base.starts_with(lib) {
            fallback = Some(pkg.to_string());
        }
    }
    fallback
}

fn search_apt(libs: &[String]) -> Result<Vec<(String, Option<String>)>, SearchError> {
    let mut out = Vec::new();
    for lib in libs {
        let res = run_output("apt-file", &["search", lib]);
        let output = match res {
            Ok(o) => o,
            Err(e) if is_not_found(&e) => {
                return Err(SearchError::MissingTool {
                    message: "Pencarian paket di Debian/Ubuntu membutuhkan apt-file.".into(),
                    command: Some("sudo apt-get install apt-file && sudo apt-file update".into()),
                });
            }
            Err(e) => return Err(SearchError::Failed(e.to_string())),
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let low = stderr.to_ascii_lowercase();
        if !output.status.success()
            && (low.contains("apt-file update")
                || low.contains("cache is empty")
                || low.contains("no cache"))
        {
            return Err(SearchError::NeedsRefresh);
        }
        out.push((lib.clone(), parse_apt_file(&stdout, lib)));
    }
    Ok(out)
}

/// Ambil nama paket dari output `dnf repoquery --whatprovides`.
pub fn parse_dnf_repoquery(stdout: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let name = line.split_whitespace().next().unwrap_or("");
        if name.is_empty() || name.starts_with('"') || name.contains(':') {
            continue;
        }
        if !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Cadangan: parse output `dnf provides` (`nama-versi-rilis.arch : ringkasan`).
pub fn parse_dnf_provides(stdout: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in stdout.lines() {
        let Some((left, _)) = line.split_once(" : ") else {
            continue;
        };
        let nevra = left.trim();
        if nevra.is_empty() || nevra.contains(char::is_whitespace) || !nevra.contains('-') {
            continue;
        }
        let noarch = nevra.rsplit_once('.').map(|(a, _)| a).unwrap_or(nevra);
        let Some(name) = noarch.rsplitn(3, '-').last() else {
            continue;
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_+-.".contains(c))
        {
            continue;
        }
        if !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn search_dnf(libs: &[String]) -> Result<Vec<(String, Option<String>)>, SearchError> {
    let mut out = Vec::new();
    for lib in libs {
        let query = run_output(
            "dnf",
            &[
                "-q",
                "repoquery",
                "--whatprovides",
                lib,
                "--queryformat",
                "%{name}\n",
            ],
        );
        let pkg = match query {
            Ok(o)
                if o.status.success()
                    && !parse_dnf_repoquery(&String::from_utf8_lossy(&o.stdout)).is_empty() =>
            {
                parse_dnf_repoquery(&String::from_utf8_lossy(&o.stdout))
                    .into_iter()
                    .next()
            }
            Ok(_) => {
                // dnf4 tanpa plugin repoquery, atau tidak ada hasil: coba `dnf provides`.
                let o = run_output("dnf", &["-q", "provides", lib]).map_err(|e| {
                    if is_not_found(&e) {
                        SearchError::Unsupported("dnf tidak ditemukan di sistem ini.".into())
                    } else {
                        SearchError::Failed(e.to_string())
                    }
                })?;
                parse_dnf_provides(&String::from_utf8_lossy(&o.stdout))
                    .into_iter()
                    .next()
            }
            Err(e) if is_not_found(&e) => {
                return Err(SearchError::Unsupported(
                    "dnf tidak ditemukan di sistem ini.".into(),
                ));
            }
            Err(e) => return Err(SearchError::Failed(e.to_string())),
        };
        out.push((lib.clone(), pkg));
    }
    Ok(out)
}

/// Ambil nama paket dari output XML `zypper search --provides`.
pub fn parse_zypper_xml(xml: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<solvable") {
        let after = &rest[start..];
        let Some((tag, next)) = after.split_once('>') else {
            break;
        };
        if let Some((_, attr)) = tag.split_once(" name=\"")
            && let Some((name, _)) = attr.split_once('"')
        {
            if valid_package(name) && !out.iter().any(|s| s == name) {
                out.push(name.to_string());
            }
            rest = next;
            continue;
        }
        if tag != "<solvable" {
            rest = next;
            continue;
        }
        let Some(end) = after.find("</solvable>") else {
            break;
        };
        let block = &after[..end];
        if let Some(ns) = block.find("<name>")
            && let Some(ne) = block[ns + 6..].find("</name>")
        {
            let raw = &block[ns + 6..ns + 6 + ne];
            let name = raw
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'");
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
        rest = &after[end + "</solvable>".len()..];
    }
    out
}

fn search_zypper(libs: &[String]) -> Result<Vec<(String, Option<String>)>, SearchError> {
    let mut out = Vec::new();
    for lib in libs {
        let res = run_output(
            "zypper",
            &["--non-interactive", "--xmlout", "search", "--provides", lib],
        );
        let output = match res {
            Ok(o) => o,
            Err(e) if is_not_found(&e) => {
                return Err(SearchError::Unsupported(
                    "zypper tidak ditemukan di sistem ini.".into(),
                ));
            }
            Err(e) => return Err(SearchError::Failed(e.to_string())),
        };
        let pkgs = parse_zypper_xml(&String::from_utf8_lossy(&output.stdout));
        out.push((lib.clone(), pkgs.into_iter().next()));
    }
    Ok(out)
}

/// Argumen yang diberikan ke `pkexec` untuk aksi tertentu.
pub fn pkexec_args(manager: Manager, action: Action, packages: &[String]) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match (manager, action) {
        (Manager::Pacman, Action::Install) => {
            args.extend(["pacman", "-S", "--noconfirm", "--needed"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Pacman, Action::Remove) => {
            args.extend(["pacman", "-R", "--noconfirm"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Pacman, Action::Refresh) => {
            args.extend(["pacman", "-Fy", "--noconfirm"].map(String::from));
        }
        (Manager::Apt, Action::Install) => {
            args.extend(
                [
                    "env",
                    "DEBIAN_FRONTEND=noninteractive",
                    "apt-get",
                    "install",
                    "-y",
                ]
                .map(String::from),
            );
            args.extend(packages.iter().cloned());
        }
        (Manager::Apt, Action::Remove) => {
            args.extend(
                [
                    "env",
                    "DEBIAN_FRONTEND=noninteractive",
                    "apt-get",
                    "remove",
                    "-y",
                ]
                .map(String::from),
            );
            args.extend(packages.iter().cloned());
        }
        (Manager::Apt, Action::Refresh) => {
            args.extend(["apt-file", "update"].map(String::from));
        }
        (Manager::Dnf, Action::Install) => {
            args.extend(["dnf", "install", "-y"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Dnf, Action::Remove) => {
            args.extend(["dnf", "remove", "-y"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Dnf, Action::Refresh) => {
            args.extend(["dnf", "-q", "makecache"].map(String::from));
        }
        (Manager::Zypper, Action::Install) => {
            args.extend(["zypper", "--non-interactive", "install"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Zypper, Action::Remove) => {
            args.extend(["zypper", "--non-interactive", "remove"].map(String::from));
            args.extend(packages.iter().cloned());
        }
        (Manager::Zypper, Action::Refresh) => {
            args.extend(["zypper", "--non-interactive", "refresh"].map(String::from));
        }
    }
    args
}

/// Perintah manual yang bisa disalin pengguna (tanpa pkexec).
pub fn manual_command(manager: Manager, action: Action, packages: &[String]) -> String {
    let args = pkexec_args(manager, action, packages);
    format!("sudo {}", args.join(" "))
}

fn action_title(action: Action) -> (&'static str, &'static str) {
    match action {
        Action::Install => ("Pemasangan", "memasang"),
        Action::Remove => ("Penghapusan", "menghapus"),
        Action::Refresh => ("Pembaruan database", "memperbarui database"),
    }
}

fn run_privileged(
    manager: Manager,
    action: Action,
    packages: &[String],
    log_path: &Path,
) -> Result<(), String> {
    if !packages.iter().all(|name| valid_package(name)) {
        return Err("Nama paket tidak valid.".into());
    }
    if let Some(logs) = log_path.parent() {
        fs::create_dir_all(logs).map_err(|e| e.to_string())?;
    }
    let mut file = fs::File::create(log_path).map_err(|e| e.to_string())?;
    let args = pkexec_args(manager, action, packages);
    let _ = writeln!(file, "pkexec {}\n", args.join(" "));
    let err = file.try_clone().map_err(|e| e.to_string())?;
    let status = Command::new("pkexec")
        .arg("--disable-internal-agent")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(err)
        .status();
    let (title, verb) = action_title(action);
    let status = match status {
        Ok(s) => s,
        Err(e) if is_not_found(&e) => {
            return Err(format!(
                "{title} otomatis tidak bisa dipakai: pkexec tidak ditemukan.\nGunakan perintah manual: {}",
                manual_command(manager, action, packages)
            ));
        }
        Err(e) => return Err(format!("{title} gagal: pkexec tidak bisa dijalankan: {e}")),
    };
    if status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&fs::read(log_path).unwrap_or_default()).into_owned();
    let tail = tail(&log, 8);
    match status.code() {
        Some(126) => Err(format!("{title} dibatalkan: dialog kata sandi ditutup.")),
        Some(127) => Err(format!(
            "{title} gagal: autentikasi ditolak atau tidak tersedia."
        )),
        _ => Err(format!("{title} gagal ({status} saat {verb}).\n{tail}")),
    }
}

fn valid_package(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+._-".contains(&b))
        && !name.ends_with(['+', '-'])
}

/// Pasang paket lewat dialog kata sandi Polkit; output dicatat ke `log_path`.
pub fn install_packages(packages: &[String], log_path: &Path) -> Result<Vec<String>, String> {
    if packages.is_empty() {
        return Ok(vec![]);
    }
    let Some(manager) = detect_manager() else {
        return Err("Distro ini belum dikenali untuk pemasangan otomatis.".into());
    };
    let mut added = Vec::new();
    for pkg in packages {
        if !valid_package(pkg) {
            return Err("Nama paket tidak valid.".into());
        }
        let output = match manager {
            Manager::Pacman => run_output("pacman", &["-Q", pkg]),
            Manager::Dnf | Manager::Zypper => run_output("rpm", &["-q", pkg]),
            Manager::Apt => run_output("dpkg-query", &["-W", "-f=${db:Status-Status}", pkg]),
        }
        .map_err(|e| format!("Gagal memeriksa paket {pkg}: {e}"))?;
        if output.status.code() == Some(1)
            || (manager == Manager::Apt && output.status.success() && output.stdout != b"installed")
        {
            added.push(pkg.clone());
        } else if !output.status.success() {
            return Err(format!(
                "Gagal memeriksa paket {pkg}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    run_privileged(manager, Action::Install, packages, log_path)?;
    Ok(added)
}

/// Hapus paket yang pernah dipasang Drop Runner lewat dialog Polkit.
pub fn remove_packages(packages: &[String], log_path: &Path) -> Result<(), String> {
    if packages.is_empty() {
        return Ok(());
    }
    let Some(manager) = detect_manager() else {
        return Err("Distro ini belum dikenali untuk penghapusan paket otomatis.".into());
    };
    run_privileged(manager, Action::Remove, packages, log_path)
}

/// Perbarui database pencarian paket (mis. `pacman -Fy`, `apt-file update`).
pub fn refresh_search_db(log_path: &Path) -> Result<(), String> {
    let Some(manager) = detect_manager() else {
        return Err("Distro ini belum dikenali.".into());
    };
    run_privileged(manager, Action::Refresh, &[], log_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_manager_from_os_release() {
        assert_eq!(manager_for("cachyos", ""), Some(Manager::Pacman));
        assert_eq!(manager_for("arch", ""), Some(Manager::Pacman));
        assert_eq!(manager_for("ubuntu", "debian"), Some(Manager::Apt));
        assert_eq!(
            manager_for("linuxmint", "ubuntu debian"),
            Some(Manager::Apt)
        );
        assert_eq!(manager_for("fedora", ""), Some(Manager::Dnf));
        assert_eq!(
            manager_for("rocky", "rhel centos fedora"),
            Some(Manager::Dnf)
        );
        assert_eq!(
            manager_for("opensuse-tumbleweed", "opensuse suse"),
            Some(Manager::Zypper)
        );
        assert_eq!(manager_for("gentoo", ""), None);

        let (id, like) = parse_os_release("NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=\"arch\"\n");
        assert_eq!(id, "cachyos");
        assert_eq!(like, "arch");
    }

    #[test]
    fn parses_pacman_file_owners() {
        let out = "extra/libfoo 1.2-1\ncachyos-extra-v3/libfoo 1.2-1.1\n";
        assert_eq!(parse_pacman_fq(out), vec!["libfoo"]);
        assert!(parse_pacman_fq("").is_empty());
        assert!(pacman_needs_refresh(
            "error: database file for 'core' does not exist (use '-Fy' to download)"
        ));
        assert!(pacman_needs_refresh(
            "error: no files database found, use '-Fy' to download"
        ));
        assert!(!pacman_needs_refresh("error: package 'x' was not found"));
    }

    #[test]
    fn parses_apt_file_output() {
        let out = "libfoo-dev: /usr/lib/x86_64-linux-gnu/libfoo.so\nlibfoo1: /usr/lib/x86_64-linux-gnu/libfoo.so.1\nlibfoo1: /usr/share/doc/foo\n";
        assert_eq!(
            parse_apt_file(out, "libfoo.so.1").as_deref(),
            Some("libfoo1")
        );
        assert_eq!(
            parse_apt_file("libfoo1: /usr/lib/libfoo.so.1.2\n", "libfoo.so.1").as_deref(),
            Some("libfoo1")
        );
        assert_eq!(parse_apt_file("", "libfoo.so.1"), None);
    }

    #[test]
    fn parses_dnf_and_zypper_outputs() {
        assert_eq!(
            parse_zypper_xml(
                r#"<solvable-list><solvable status="available" name="libfoo1" kind="package"/></solvable-list>"#
            ),
            vec!["libfoo1"]
        );
        assert_eq!(
            parse_dnf_repoquery("libxcb-icccm\nlibxcb-icccm\n"),
            vec!["libxcb-icccm"]
        );
        let provides = "libxcb-1.13.1-5.fc30.x86_64 : A C library\nRepo        : fedora\nProvide     : libxcb-icccm.so.4\npython3-foo-2.0-1.fc40.noarch : Tool\n";
        assert_eq!(parse_dnf_provides(provides), vec!["libxcb", "python3-foo"]);

        let xml = "<search-result><solvable><name>libfoo1</name></solvable><solvable><name>libfoo1</name></solvable><solvable><name>libfoo-common</name></solvable></search-result>";
        assert_eq!(parse_zypper_xml(xml), vec!["libfoo1", "libfoo-common"]);
    }

    #[test]
    fn builds_pkexec_and_manual_commands() {
        let pkgs = vec!["libfoo1".to_string(), "libbar2".to_string()];
        assert_eq!(
            pkexec_args(Manager::Pacman, Action::Install, &pkgs),
            vec![
                "pacman",
                "-S",
                "--noconfirm",
                "--needed",
                "libfoo1",
                "libbar2"
            ]
        );
        assert_eq!(
            pkexec_args(Manager::Pacman, Action::Remove, &pkgs),
            vec!["pacman", "-R", "--noconfirm", "libfoo1", "libbar2"]
        );
        assert_eq!(
            pkexec_args(Manager::Apt, Action::Install, &pkgs),
            vec![
                "env",
                "DEBIAN_FRONTEND=noninteractive",
                "apt-get",
                "install",
                "-y",
                "libfoo1",
                "libbar2"
            ]
        );
        assert_eq!(
            pkexec_args(Manager::Dnf, Action::Install, &pkgs),
            vec!["dnf", "install", "-y", "libfoo1", "libbar2"]
        );
        assert_eq!(
            pkexec_args(Manager::Zypper, Action::Remove, &pkgs),
            vec![
                "zypper",
                "--non-interactive",
                "remove",
                "libfoo1",
                "libbar2"
            ]
        );
        assert_eq!(
            manual_command(Manager::Pacman, Action::Install, &pkgs),
            "sudo pacman -S --noconfirm --needed libfoo1 libbar2"
        );
    }

    #[test]
    fn summarizes_plan_mappings_and_missing() {
        let plan = PackagePlan {
            manager: Manager::Pacman,
            packages: vec!["libfoo1".into()],
            mappings: vec![
                LibMapping {
                    lib: "libfoo.so.1".into(),
                    package: Some("libfoo1".into()),
                },
                LibMapping {
                    lib: "libbar.so.2".into(),
                    package: None,
                },
            ],
        };
        assert_eq!(
            plan.mappings.iter().filter(|m| m.package.is_none()).count(),
            1
        );
        assert_eq!(
            plan.manual_command(),
            "sudo pacman -S --noconfirm --needed libfoo1"
        );
    }
}
