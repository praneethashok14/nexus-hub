//! File handling shared by every NEXUS Drop backend: checking incoming names,
//! private staging, never overwriting, and listing what to send.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Most folder levels an incoming name may have.
const MAX_DEPTH: usize = 32;
/// Longest file name, in bytes (ext4/btrfs limit).
const MAX_NAME_BYTES: usize = 255;

/// Turn a name a sender gave us (it may contain `/` for files inside a folder) into
/// safe path parts. Refuses absolute paths, `.`/`..`, empty parts and over-deep
/// paths; removes control and bidi-override characters; trims trailing dots and
/// spaces; shortens long names while keeping the extension.
pub fn sanitize_rel_path(name: &str) -> Result<Vec<String>, String> {
    let name = name.replace('\\', "/");
    if name.starts_with('/') {
        return Err(format!("Refused absolute path \"{name}\""));
    }
    let mut parts = Vec::new();
    for raw in name.split('/') {
        if raw.is_empty() {
            return Err(format!("Refused name with an empty folder: \"{name}\""));
        }
        if raw == "." || raw == ".." {
            return Err(format!("Refused name that leaves the download folder: \"{name}\""));
        }
        let cleaned = clean_component(raw);
        if cleaned.is_empty() {
            return Err(format!("Refused unusable name \"{name}\""));
        }
        parts.push(cleaned);
    }
    if parts.is_empty() {
        return Err("Refused empty name".into());
    }
    if parts.len() > MAX_DEPTH {
        return Err(format!("Refused name with more than {MAX_DEPTH} folders"));
    }
    Ok(parts)
}

fn clean_component(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}')
        })
        .collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.chars().all(|c| c == '.') {
        return String::new();
    }
    truncate_name(&s, MAX_NAME_BYTES)
}

/// Shorten `name` to `max` bytes on a char boundary, keeping a short extension.
fn truncate_name(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    let ext = if ext.len() <= 16 { ext } else { "" };
    let mut keep = max - ext.len();
    while !stem.is_char_boundary(keep) {
        keep -= 1;
    }
    format!("{}{}", &stem[..keep], ext)
}

/// ("photo", ".jpg"); hidden files like ".bashrc" have no extension.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// `name`, `name (1)`, `name (2)`… keeping the extension.
fn numbered(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    truncate_name(&format!("{stem} ({n}){ext}"), MAX_NAME_BYTES)
}

/// Where the parts of one incoming transfer go. A folder sent as `Photos/…` whose name
/// is already taken in the download folder becomes `Photos (1)/…` for the whole
/// transfer, so a transfer never mixes into an existing folder.
#[derive(Default)]
pub struct Placement {
    roots: HashMap<String, String>,
}

impl Placement {
    /// The folder a file will be written into, created if needed (only inside `dest`).
    pub fn parent_for(&mut self, dest: &Path, parts: &[String]) -> io::Result<PathBuf> {
        if parts.len() == 1 {
            return Ok(dest.to_path_buf());
        }
        let root = match self.roots.get(&parts[0]) {
            Some(r) => r.clone(),
            None => {
                let mut n = 0;
                let chosen = loop {
                    let cand = numbered(&parts[0], n);
                    let p = dest.join(&cand);
                    match fs::create_dir(&p) {
                        Ok(()) => break cand,
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                        Err(e) => return Err(e),
                    }
                    if n > 9999 {
                        return Err(io::Error::other("too many folders with this name"));
                    }
                };
                self.roots.insert(parts[0].clone(), chosen.clone());
                chosen
            }
        };
        let mut dir = dest.join(root);
        for p in &parts[1..parts.len() - 1] {
            dir.push(p);
        }
        fs::create_dir_all(&dir)?;
        // Refuse to write through a symlink that something else placed in the tree.
        let canon = dir.canonicalize()?;
        let base = dest.canonicalize()?;
        if !canon.starts_with(&base) {
            return Err(io::Error::other("folder points outside the download folder"));
        }
        Ok(dir)
    }
}

/// Move a finished, checked file from staging into `dir` under `name`, never
/// replacing anything: a hard link fails if the name exists (then we try
/// `name (1)` and so on); across file systems the copy uses create-new.
pub fn place_file(staged: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 0..10_000 {
        let target = dir.join(numbered(name, n));
        match fs::hard_link(staged, &target) {
            Ok(()) => {
                let _ = fs::remove_file(staged);
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                // Different file system (or no hard links): copy without clobbering.
                match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
                    Ok(mut out) => {
                        let mut src = fs::File::open(staged)?;
                        if let Err(e) = io::copy(&mut src, &mut out).and_then(|_| out.sync_all()) {
                            let _ = fs::remove_file(&target);
                            return Err(e);
                        }
                        let _ = fs::remove_file(staged);
                        return Ok(target);
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Err(io::Error::other("too many files with this name"))
}

/// Move a received folder (already in staging) into `dir`, never merging into or
/// replacing an existing folder: `Album`, `Album (1)`… Symlinks inside are dropped.
pub fn place_dir(staged: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    remove_symlinks(staged)?;
    for n in 0..10_000 {
        let target = dir.join(numbered(name, n));
        match rename_noreplace(staged, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists || e.raw_os_error() == Some(libc::ENOTEMPTY) => continue,
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                match fs::create_dir(&target) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
                copy_tree(staged, &target)?;
                let _ = fs::remove_dir_all(staged);
                return Ok(target);
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many folders with this name"))
}

fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(from.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let b = std::ffi::CString::new(to.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // SAFETY: both are valid NUL-terminated paths.
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    // SAFETY: as above. macOS spells it renamex_np(RENAME_EXCL).
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
    if r == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    if matches!(err.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)) {
        // File system without RENAME_NOREPLACE: check, then rename.
        if to.exists() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        return fs::rename(from, to);
    }
    Err(err)
}

fn remove_symlinks(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() {
            fs::remove_file(e.path())?;
        } else if ft.is_dir() {
            remove_symlinks(&e.path())?;
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    for e in fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        let target = to.join(e.file_name());
        if ft.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&e.path(), &target)?;
        } else if ft.is_file() {
            let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&target)?;
            io::copy(&mut fs::File::open(e.path())?, &mut out)?;
        }
    }
    Ok(())
}

/// A private folder for one transfer's partial files: `~/.cache/nexus/drop/<id>`, 0700.
pub fn staging_dir(id: &str) -> io::Result<PathBuf> {
    let base = staging_root();
    fs::create_dir_all(&base)?;
    set_private(&base);
    let dir = base.join(id);
    fs::create_dir_all(&dir)?;
    set_private(&dir);
    Ok(dir)
}

pub fn staging_root() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("nexus").join("drop")
}

/// Remove staging folders left behind by a crash (older than a day).
pub fn clean_stale_staging() {
    let Ok(rd) = fs::read_dir(staging_root()) else { return };
    for e in rd.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d.as_secs() > 86_400);
        if old && e.file_name().to_string_lossy() != "airdrop-config" {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn set_private(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
    }
}

/// Where received files go: the setting, or ~/Downloads.
pub fn receive_dir(setting: &str) -> PathBuf {
    let s = setting.trim();
    if !s.is_empty() {
        if let Some(rest) = s.strip_prefix("~/") {
            if let Some(h) = dirs::home_dir() {
                return h.join(rest);
            }
        }
        return PathBuf::from(s);
    }
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// One file to send: where it is, and the name the receiver sees (with `/` for
/// files inside a sent folder).
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mime: String,
}

/// Expand the user's selection: files as they are, folders walked (symlinked folders
/// are not followed, so loops can't happen). Hidden files inside folders are sent too.
pub fn collect(paths: &[String]) -> Result<Vec<Outgoing>, String> {
    let mut out = Vec::new();
    for p in paths {
        let path = PathBuf::from(p);
        let meta = fs::metadata(&path).map_err(|e| format!("{p}: {e}"))?;
        let base = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        if meta.is_dir() {
            walk(&path, &base, &mut out, 0)?;
        } else if meta.is_file() {
            out.push(Outgoing { mime: mime_for(&base).into(), name: base, size: meta.len(), path });
        }
        if out.len() > 50_000 {
            return Err("That's more than 50,000 files. Send fewer at a time.".into());
        }
    }
    if out.is_empty() {
        return Err("Nothing to send (empty folders can't be sent).".into());
    }
    Ok(out)
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<Outgoing>, depth: usize) -> Result<(), String> {
    if depth >= MAX_DEPTH {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        let ft = match e.file_type() {
            Ok(t) => t,
            Err(_) => continue,
        };
        let child_rel = format!("{rel}/{name}");
        if ft.is_dir() {
            walk(&e.path(), &child_rel, out, depth + 1)?;
        } else {
            // Regular files, and symlinks that point at regular files.
            let Ok(m) = fs::metadata(e.path()) else { continue };
            if m.is_file() {
                out.push(Outgoing { path: e.path(), mime: mime_for(&name).into(), name: child_rel, size: m.len() });
            }
        }
    }
    Ok(())
}

/// A MIME type from the extension (LocalSend uses it for icons and previews).
pub fn mime_for(name: &str) -> &'static str {
    let ext = split_ext(name).1.trim_start_matches('.').to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        "tar" => "application/x-tar",
        "apk" => "application/vnd.android.package-archive",
        "txt" | "md" | "log" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "json" => "application/json",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert_eq!(sanitize_rel_path("photo.jpg").unwrap(), vec!["photo.jpg"]);
        assert_eq!(sanitize_rel_path("Photos/2024/a.jpg").unwrap(), vec!["Photos", "2024", "a.jpg"]);
        assert_eq!(sanitize_rel_path("Folder\\x.txt").unwrap(), vec!["Folder", "x.txt"]);
        assert!(sanitize_rel_path("../etc/passwd").is_err());
        assert!(sanitize_rel_path("a/../../b").is_err());
        assert!(sanitize_rel_path("/etc/passwd").is_err());
        assert!(sanitize_rel_path("a//b").is_err());
        assert!(sanitize_rel_path("").is_err());
        assert!(sanitize_rel_path("...").is_err());
        assert_eq!(sanitize_rel_path("evil\u{202E}gpj.exe").unwrap(), vec!["evilgpj.exe"]);
        assert_eq!(sanitize_rel_path("bad\nname.txt").unwrap(), vec!["badname.txt"]);
        assert_eq!(sanitize_rel_path("trail. . ").unwrap(), vec!["trail"]);
        assert_eq!(sanitize_rel_path(".bashrc").unwrap(), vec![".bashrc"]);
        let long = format!("{}.jpg", "é".repeat(200));
        let p = sanitize_rel_path(&long).unwrap();
        assert!(p[0].len() <= 255 && p[0].ends_with(".jpg"));
        assert!(sanitize_rel_path(&"a/".repeat(40).trim_end_matches('/').to_string()).is_err());
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("nexus-drop-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "old").unwrap();
        let st = dir.join("staged");
        fs::write(&st, "new").unwrap();
        let placed = place_file(&st, &dir, "a.txt").unwrap();
        assert_eq!(placed.file_name().unwrap(), "a (1).txt");
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "old");
        assert!(!st.exists());

        fs::create_dir(dir.join("Photos")).unwrap();
        let mut pl = Placement::default();
        let parts = sanitize_rel_path("Photos/x/b.jpg").unwrap();
        let parent = pl.parent_for(&dir, &parts).unwrap();
        assert!(parent.ends_with("Photos (1)/x"));
        let again = pl.parent_for(&dir, &sanitize_rel_path("Photos/c.jpg").unwrap()).unwrap();
        assert!(again.ends_with("Photos (1)"));
        let staged_dir = dir.join("stagedalbum");
        fs::create_dir_all(staged_dir.join("in")).unwrap();
        fs::write(staged_dir.join("in/x.txt"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", staged_dir.join("link")).unwrap();
        let moved = place_dir(&staged_dir, &dir, "Photos").unwrap();
        assert!(moved.ends_with("Photos (2)"));
        assert!(moved.join("in/x.txt").exists() && !moved.join("link").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collects_folders() {
        let dir = std::env::temp_dir().join(format!("nexus-drop-col-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("Album/sub")).unwrap();
        fs::write(dir.join("Album/a.jpg"), "1").unwrap();
        fs::write(dir.join("Album/sub/b.txt"), "22").unwrap();
        fs::write(dir.join("c.pdf"), "333").unwrap();
        let out = collect(&[dir.join("Album").to_string_lossy().into(), dir.join("c.pdf").to_string_lossy().into()]).unwrap();
        let names: Vec<_> = out.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, vec!["Album/a.jpg", "Album/sub/b.txt", "c.pdf"]);
        assert_eq!(out[2].mime, "application/pdf");
        fs::remove_dir_all(&dir).unwrap();
    }
}
