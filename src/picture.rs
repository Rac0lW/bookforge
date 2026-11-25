use crate::{Result, progress::progress};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::SystemTime,
};

pub struct Picture {
    pub path: PathBuf,
    pub extension: &'static str,
    pub media_type: &'static str,
    pub width: u32,
    pub height: u32,
    pub timestamp: Option<(SystemTime, bool)>, // true: EXIF, false: modification time
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp"
        )
    })
}

fn damaged(path: &Path, reason: impl std::fmt::Display) -> Box<dyn std::error::Error> {
    format!("图片无法解码 {}: {reason}", path.display()).into()
}

fn byte(file: &mut impl Read) -> io::Result<Option<u8>> {
    let mut byte = [0];
    Ok((file.read(&mut byte)? == 1).then_some(byte[0]))
}

/// Walks JPEG segments and entropy-coded scans to EOI, so truncation is caught while
/// trailers after EOI (thumbnails, motion-photo data) are ignored.
fn jpeg_reaches_eoi(file: &mut BufReader<File>) -> io::Result<bool> {
    file.seek(SeekFrom::Start(2))?;
    let mut pending = None;
    loop {
        let marker = match pending.take() {
            Some(marker) => marker,
            None => {
                if byte(file)? != Some(0xFF) {
                    return Ok(false);
                }
                let mut marker = byte(file)?;
                while marker == Some(0xFF) {
                    marker = byte(file)?;
                }
                match marker {
                    Some(marker) => marker,
                    None => return Ok(false),
                }
            }
        };
        match marker {
            0xD9 => return Ok(true),
            0x01 | 0xD0..=0xD7 => continue,
            _ => {}
        }
        let mut length = [0; 2];
        if file.read_exact(&mut length).is_err() || u16::from_be_bytes(length) < 2 {
            return Ok(false);
        }
        file.seek_relative(i64::from(u16::from_be_bytes(length)) - 2)?;
        if marker != 0xDA {
            continue;
        }
        // Scan data ends at the first marker that is neither a stuffed 0x00 nor a restart.
        loop {
            let buffer = file.fill_buf()?;
            if buffer.is_empty() {
                return Ok(false);
            }
            let Some(i) = buffer.iter().position(|&b| b == 0xFF) else {
                let n = buffer.len();
                file.consume(n);
                continue;
            };
            file.consume(i + 1);
            let mut next = byte(file)?;
            while next == Some(0xFF) {
                next = byte(file)?;
            }
            match next {
                None => return Ok(false),
                Some(0x00 | 0xD0..=0xD7) => {}
                Some(marker) => {
                    pending = Some(marker);
                    break;
                }
            }
        }
    }
}

/// Cheap truncation check without decoding pixels: JPEG must reach EOI, PNG chunks must
/// reach IEND and the WebP RIFF size must fit the file.
fn check_container(path: &Path, format: image::ImageFormat) -> Result<()> {
    let mut file = BufReader::with_capacity(1 << 16, File::open(path)?);
    let length = file.get_ref().metadata()?.len();
    match format {
        image::ImageFormat::Png => {
            file.seek(SeekFrom::Start(8))?;
            let mut header = [0; 8];
            loop {
                file.read_exact(&mut header)
                    .map_err(|_| damaged(path, "PNG 缺少 IEND，文件可能不完整"))?;
                if &header[4..] == b"IEND" {
                    return Ok(());
                }
                let size = u32::from_be_bytes(header[..4].try_into().unwrap());
                let next = file.stream_position()? + u64::from(size) + 4;
                if next > length {
                    return Err(damaged(path, "PNG 数据块超出文件末尾，文件可能不完整"));
                }
                file.seek(SeekFrom::Start(next))?;
            }
        }
        image::ImageFormat::WebP => {
            let mut header = [0; 8];
            file.read_exact(&mut header)?;
            let size = u64::from(u32::from_le_bytes(header[4..].try_into().unwrap()));
            if size + 8 > length {
                return Err(damaged(path, "WebP 数据短于文件头声明，文件可能不完整"));
            }
            Ok(())
        }
        image::ImageFormat::Jpeg => {
            if jpeg_reaches_eoi(&mut file)? {
                Ok(())
            } else {
                Err(damaged(path, "JPEG 缺少结束标记，文件可能不完整"))
            }
        }
        _ => Ok(()),
    }
}

/// Validates a page without re-encoding it. By default only headers and container
/// structure are read; `verify` additionally decodes every pixel.
fn picture(path: PathBuf, verify: bool) -> Result<Picture> {
    let reader = image::ImageReader::open(&path)?.with_guessed_format()?;
    let format = reader
        .format()
        .ok_or_else(|| format!("无法识别图片格式：{}", path.display()))?;
    let (extension, media_type) = match format {
        image::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
        image::ImageFormat::Png => ("png", "image/png"),
        image::ImageFormat::WebP => ("webp", "image/webp"),
        _ => return Err(format!("不支持的图片格式：{}", path.display()).into()),
    };
    if format == image::ImageFormat::WebP {
        let decoder = image::codecs::webp::WebPDecoder::new(BufReader::new(File::open(&path)?))
            .map_err(|e| damaged(&path, e))?;
        if decoder.has_animation() {
            return Err(format!("不支持动态 WebP：{}；请先导出为静态图片", path.display()).into());
        }
    }
    check_container(&path, format)?;
    let (width, height) = if verify {
        let decoded = reader.decode().map_err(|e| damaged(&path, e))?;
        (decoded.width(), decoded.height())
    } else {
        reader.into_dimensions().map_err(|e| damaged(&path, e))?
    };
    Ok(Picture {
        width,
        height,
        path,
        extension,
        media_type,
        timestamp: None,
    })
}

pub fn pictures(paths: Vec<PathBuf>, verify: bool, show_progress: bool) -> Result<Vec<Picture>> {
    if paths.is_empty() {
        return Err("输入中没有 JPEG、PNG 或 WebP 图片".into());
    }
    let total = paths.len();
    if show_progress {
        progress("校验", 0, total);
    }
    // Header checks are I/O-bound and --verify decodes one page per core; both use every core.
    // ponytail: --verify holds one decoded page per core in memory; cap workers if pages are huge.
    let workers = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(total);
    if workers == 1 {
        return paths
            .into_iter()
            .enumerate()
            .map(|(i, path)| {
                let result = picture(path, verify)?;
                if show_progress {
                    progress("校验", i + 1, total);
                }
                Ok(result)
            })
            .collect();
    }
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let paths = &paths;
            let next = &next;
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= paths.len() {
                        break;
                    }
                    let result =
                        picture(paths[i].clone(), verify).map_err(|error| error.to_string());
                    if tx.send((i, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut ordered: Vec<Option<std::result::Result<Picture, String>>> =
            (0..total).map(|_| None).collect();
        for (done, (i, result)) in rx.into_iter().enumerate() {
            ordered[i] = Some(result);
            if show_progress {
                progress("校验", done + 1, total);
            }
        }
        ordered
            .into_iter()
            .map(|result| result.unwrap().map_err(Into::into))
            .collect()
    })
}
