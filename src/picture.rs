use crate::{Result, progress::progress};
use std::{
    fs::File,
    io::BufReader,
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
    pub convert_png: bool,
    pub timestamp: Option<(SystemTime, bool)>, // true: EXIF, false: modification time
}

pub fn decode_picture(path: &Path) -> Result<(image::DynamicImage, image::ImageFormat)> {
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let format = reader
        .format()
        .ok_or_else(|| format!("无法识别图片格式：{}", path.display()))?;
    if format == image::ImageFormat::WebP {
        let decoder = image::codecs::webp::WebPDecoder::new(BufReader::new(File::open(path)?))
            .map_err(|e| format!("图片无法解码 {}: {e}", path.display()))?;
        if decoder.has_animation() {
            return Err(format!("不支持动态 WebP：{}；请先导出为静态图片", path.display()).into());
        }
    }
    let decoded = reader
        .decode()
        .map_err(|e| format!("图片无法解码 {}: {e}", path.display()))?;
    Ok((decoded, format))
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp"
        )
    })
}

fn picture(path: PathBuf) -> Result<Picture> {
    // Validate before creating output; JPEG/PNG retain their original bytes.
    let (decoded, format) = decode_picture(&path)?;
    let (extension, media_type) = match format {
        image::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
        image::ImageFormat::Png | image::ImageFormat::WebP => ("png", "image/png"),
        _ => return Err(format!("不支持的图片格式：{}", path.display()).into()),
    };
    Ok(Picture {
        width: decoded.width(),
        height: decoded.height(),
        convert_png: format == image::ImageFormat::WebP,
        path,
        extension,
        media_type,
        timestamp: None,
    })
}

pub fn pictures(paths: Vec<PathBuf>, show_progress: bool) -> Result<Vec<Picture>> {
    if paths.is_empty() {
        return Err("输入中没有 JPEG、PNG 或 WebP 图片".into());
    }
    let total = paths.len();
    if show_progress {
        progress("校验", 0, total);
    }
    // ponytail: cap concurrent full-image decodes at 4 to bound peak memory; tune if pages are small.
    let workers = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(total)
        .min(4);
    if workers == 1 {
        return paths
            .into_iter()
            .enumerate()
            .map(|(i, path)| {
                let result = picture(path)?;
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
                    let result = picture(paths[i].clone()).map_err(|error| error.to_string());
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
