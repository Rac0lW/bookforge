use crate::{
    Result, jm,
    picture::is_picture,
    progress::{progress, progress_end},
};
use chrono::{Local, NaiveDate, TimeZone};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use zip::ZipArchive;

pub enum Source {
    Directory(PathBuf),
    Archive(PathBuf),
    Url(String),
    Jm(jm::Request),
}

pub struct Fetched {
    /// Set only when the title is not known before downloading.
    pub title: Option<String>,
    pub root: PathBuf,
    pub paths: Vec<PathBuf>,
    _temp: Option<TempDir>,
}

impl Fetched {
    fn temporary(title: Option<String>, temp: TempDir, paths: Vec<PathBuf>) -> Self {
        Self {
            title,
            root: temp.0.clone(),
            paths,
            _temp: Some(temp),
        }
    }
}

fn local_title(name: Option<&std::ffi::OsStr>) -> String {
    name.and_then(|s| s.to_str()).unwrap_or("book").to_string()
}

impl Source {
    pub fn resolve(input: &Path) -> Result<Self> {
        // An existing local path wins over a JM id that happens to look the same.
        if !input.exists()
            && let Some(jm) = input.to_str().and_then(jm::Request::parse)
        {
            return Ok(Self::Jm(jm));
        }
        if let Some(url) = input
            .to_str()
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        {
            return Ok(Self::Url(url.into()));
        }
        let path = input
            .canonicalize()
            .map_err(|e| format!("无法读取输入 {}：{e}", input.display()))?;
        if !path.is_file() {
            return Ok(Self::Directory(path));
        }
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("cbz"))
        {
            return Err(format!("只支持 ZIP／CBZ 压缩包：{}", path.display()).into());
        }
        Ok(Self::Archive(path))
    }

    /// The book title when it can be told without fetching; JM titles come from the download.
    pub fn title(&self) -> Option<String> {
        match self {
            Self::Directory(directory) => Some(local_title(directory.file_name())),
            Self::Archive(archive) => Some(local_title(archive.file_stem())),
            Self::Url(url) => Some(url_title(url)),
            Self::Jm(_) => None,
        }
    }

    pub fn is_archive(&self) -> bool {
        matches!(self, Self::Archive(_))
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Url(_) | Self::Jm(_))
    }

    pub fn fetch(&self, show_progress: bool) -> Result<Fetched> {
        match self {
            Self::Directory(directory) => Ok(Fetched {
                title: None,
                root: directory.clone(),
                paths: directory_paths(directory)?,
                _temp: None,
            }),
            Self::Archive(archive) => {
                let extracted = extract(archive, show_progress);
                if show_progress {
                    progress_end();
                }
                let (temp, paths) = extracted?;
                Ok(Fetched::temporary(None, temp, paths))
            }
            Self::Url(url) => {
                let (temp, paths) = download(url)?;
                Ok(Fetched::temporary(None, temp, paths))
            }
            Self::Jm(jm) => {
                let python = jm::python()?;
                let temp = temporary_directory()?;
                let (title, paths) = jm.download(&python, &temp.0)?;
                Ok(Fetched::temporary(Some(title), temp, paths))
            }
        }
    }

    /// How a page is named in the --dry-run listing.
    pub fn describe(&self, picture: &Path, root: &Path) -> Result<String> {
        Ok(match self {
            Self::Directory(_) => picture.display().to_string(),
            Self::Archive(archive) => format!(
                "{}!{}",
                archive.display(),
                picture.strip_prefix(root)?.display()
            ),
            Self::Url(_) | Self::Jm(_) => picture.strip_prefix(root)?.display().to_string(),
        })
    }
}

struct TempDir(PathBuf);

fn temporary_directory() -> Result<TempDir> {
    loop {
        let candidate = std::env::temp_dir().join(format!(
            "bookforge-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(TempDir(candidate)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("无法清理临时图片 {}: {error}", self.0.display());
        }
    }
}

pub fn directory_paths(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && is_picture(&entry.path()) {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

fn url_title(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let name: String = name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect();
    if name.is_empty() || name == "." || name == ".." || name.contains('@') {
        "book".into()
    } else {
        name
    }
}

fn ensure_gallery_dl() -> Result<()> {
    match Command::new("gallery-dl").arg("--version").output() {
        Ok(result) if result.status.success() => return Ok(()),
        Ok(result) => return Err(format!("gallery-dl 无法运行（{}）", result.status).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("无法启动 gallery-dl：{error}").into()),
    }
    if !cfg!(target_os = "macos") || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("未找到 gallery-dl；请先安装（macOS 可运行 brew install gallery-dl）".into());
    }
    eprint!("未找到 gallery-dl，是否使用 Homebrew 安装？[y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return Err("已取消安装 gallery-dl".into());
    }
    let status = Command::new("brew")
        .args(["install", "gallery-dl"])
        .status()
        .map_err(|e| format!("无法运行 brew：{e}；请手动安装 gallery-dl"))?;
    if !status.success() {
        return Err(format!("brew install gallery-dl 失败（{status}）").into());
    }
    if !Command::new("gallery-dl")
        .arg("--version")
        .status()?
        .success()
    {
        return Err("安装后 gallery-dl 仍无法运行".into());
    }
    Ok(())
}

fn download(url: &str) -> Result<(TempDir, Vec<PathBuf>)> {
    ensure_gallery_dl()?;
    let temp = temporary_directory()?;
    let status = Command::new("gallery-dl")
        .arg("-D")
        .arg(&temp.0)
        .arg("--")
        .arg(url)
        .status()?;
    if !status.success() {
        return Err(format!("gallery-dl 下载失败（{status}）").into());
    }
    let paths = directory_paths(&temp.0)?;
    Ok((temp, paths))
}

fn extract(archive: &Path, show_progress: bool) -> Result<(TempDir, Vec<PathBuf>)> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    let root = temporary_directory()?;
    let mut paths = Vec::new();
    let mut total = 0u64;
    let fallback_time = fs::metadata(archive)?.modified()?;
    let entries = zip.len();
    if show_progress && entries > 0 {
        progress("解压", 0, entries);
    }
    for i in 0..entries {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() || !is_picture(Path::new(entry.name())) {
            if show_progress {
                progress("解压", i + 1, entries);
            }
            continue;
        }
        let relative = entry.enclosed_name().ok_or("ZIP 中存在不安全的图片路径")?;
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("ZIP 中不能包含图片符号链接".into());
        }
        // ponytail: 512 MiB/image and 2 GiB/book cap decompression bombs; raise for larger books.
        if entry.size() > 512 * 1024 * 1024 || total + entry.size() > 2 * 1024 * 1024 * 1024 {
            return Err(format!("ZIP 图片过大：{}", entry.name()).into());
        }
        let path = root.0.join(relative);
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let copied = io::copy(&mut entry.by_ref().take(512 * 1024 * 1024 + 1), &mut file)?;
        total += copied;
        if total > 2 * 1024 * 1024 * 1024 {
            return Err("ZIP 图片总大小超过 2 GiB".into());
        }
        let modified = entry
            .last_modified()
            .and_then(|date| {
                NaiveDate::from_ymd_opt(date.year().into(), date.month().into(), date.day().into())
                    .and_then(|day| {
                        day.and_hms_opt(
                            date.hour().into(),
                            date.minute().into(),
                            date.second().into(),
                        )
                    })
                    .and_then(|local| Local.from_local_datetime(&local).single())
                    .map(SystemTime::from)
            })
            .unwrap_or(fallback_time);
        file.set_modified(modified)?;
        paths.push(path);
        if show_progress {
            progress("解压", i + 1, entries);
        }
    }
    Ok((root, paths))
}

pub fn clipboard_inputs() -> Result<Vec<PathBuf>> {
    if !cfg!(target_os = "macos") {
        return Err("--paste 仅支持 macOS".into());
    }
    let output = Command::new("pbpaste")
        .output()
        .map_err(|e| format!("无法读取剪贴板：{e}"))?;
    if !output.status.success() {
        return Err("无法读取剪贴板".into());
    }
    parse_clipboard(&String::from_utf8(output.stdout).map_err(|_| "剪贴板内容不是 UTF-8 文本")?)
}

/// One input per non-empty line, so a pasted list becomes a batch.
fn parse_clipboard(text: &str) -> Result<Vec<PathBuf>> {
    let inputs: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect();
    if inputs.is_empty() {
        return Err("剪贴板为空".into());
    }
    for input in &inputs {
        println!("剪贴板输入：{}", input.display());
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text() {
        assert_eq!(
            parse_clipboard("  https://example.org/a \n").unwrap(),
            [PathBuf::from("https://example.org/a")]
        );
        assert!(parse_clipboard(" \n").is_err());
        assert_eq!(
            parse_clipboard("a\r\n\n  b.zip \n").unwrap(),
            [PathBuf::from("a"), PathBuf::from("b.zip")]
        );
    }
}
