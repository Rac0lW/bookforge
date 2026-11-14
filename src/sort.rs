use crate::{Result, picture::Picture};
use chrono::{Local, NaiveDateTime, TimeZone};
use clap::ValueEnum;
use std::{
    cmp::Ordering,
    collections::HashSet,
    fs::{self, File},
    io::BufReader,
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Sort {
    Auto,
    Name,
    Time,
}

fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    while !a.is_empty() && !b.is_empty() {
        if a[0].is_ascii_digit() && b[0].is_ascii_digit() {
            let an = a.iter().take_while(|c| c.is_ascii_digit()).count();
            let bn = b.iter().take_while(|c| c.is_ascii_digit()).count();
            let av = &a[..an];
            let bv = &b[..bn];
            let av = &av[av.iter().take_while(|&&c| c == b'0').count()..];
            let bv = &bv[bv.iter().take_while(|&&c| c == b'0').count()..];
            let order = av.len().cmp(&bv.len()).then_with(|| av.cmp(bv));
            if order != Ordering::Equal {
                return order;
            }
            a = &a[an..];
            b = &b[bn..];
        } else {
            let order = a[0].cmp(&b[0]);
            if order != Ordering::Equal {
                return order;
            }
            a = &a[1..];
            b = &b[1..];
        }
    }
    a.len().cmp(&b.len())
}

// ponytail: only a single numeric run with a shared prefix/suffix counts as a sequence;
// use --sort name for chapter/page names with multiple numeric runs.
fn sequence_parts(path: &Path) -> Option<(&str, &str, &str)> {
    let name = path.file_stem()?.to_str()?;
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let end = start + name[start..].bytes().take_while(u8::is_ascii_digit).count();
    if name[end..].bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((&name[..start], &name[start..end], &name[end..]))
}

fn numbered_sequence(pictures: &[Picture]) -> bool {
    let Some(first) = pictures.first().and_then(|p| sequence_parts(&p.path)) else {
        return false;
    };
    let mut numbers = HashSet::new();
    pictures.iter().all(|p| {
        sequence_parts(&p.path).is_some_and(|(prefix, number, suffix)| {
            prefix == first.0 && suffix == first.2 && numbers.insert(number.trim_start_matches('0'))
        })
    })
}

fn exif_text(exif: &exif::Exif, tag: exif::Tag) -> Option<&str> {
    match &exif.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Ascii(values) => std::str::from_utf8(values.first()?).ok(),
        _ => None,
    }
}

fn capture_time(date: &str, offset: Option<&str>, subsecond: Option<&str>) -> Option<SystemTime> {
    let date = if let Some(subsecond) = subsecond {
        if subsecond.is_empty() || !subsecond.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        format!("{date}.{}", &subsecond[..subsecond.len().min(9)])
    } else {
        date.to_owned()
    };
    let date = NaiveDateTime::parse_from_str(&date, "%Y:%m:%d %H:%M:%S%.f").ok()?;
    if let Some(offset) = offset {
        let offset: chrono::FixedOffset = offset.parse().ok()?;
        Some(offset.from_local_datetime(&date).single()?.into())
    } else {
        // A missing EXIF timezone means local time; DST ambiguity falls back to mtime.
        Some(Local.from_local_datetime(&date).single()?.into())
    }
}

fn picture_time(path: &Path) -> Result<(SystemTime, bool)> {
    let mut file = BufReader::new(File::open(path)?);
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut file)
        && let Some(date) = exif_text(&exif, exif::Tag::DateTimeOriginal)
        && let Some(timestamp) = capture_time(
            date,
            exif_text(&exif, exif::Tag::OffsetTimeOriginal),
            exif_text(&exif, exif::Tag::SubSecTimeOriginal),
        )
    {
        return Ok((timestamp, true));
    }
    Ok((fs::metadata(path)?.modified()?, false))
}

pub fn sort_pictures(
    pictures: &mut [Picture],
    sort: Sort,
    root: &Path,
    archive: bool,
) -> Result<String> {
    pictures.sort_by(|a, b| {
        let an = a.path.strip_prefix(root).unwrap().to_string_lossy();
        let bn = b.path.strip_prefix(root).unwrap().to_string_lossy();
        natural_cmp(&an, &bn).then_with(|| a.path.cmp(&b.path))
    });
    if sort == Sort::Name {
        return Ok("name：文件名自然排序".into());
    }
    if sort == Sort::Auto && archive {
        return Ok("auto → name：压缩包按内部路径自然排序（时间戳可能不可靠）".into());
    }
    if sort == Sort::Auto && (pictures.len() < 2 || numbered_sequence(pictures)) {
        return Ok("auto → name：单张图片或统一且不重复的文件名序号".into());
    }
    for picture in pictures.iter_mut() {
        picture.timestamp = Some(picture_time(&picture.path)?);
    }
    let distinct: HashSet<_> = pictures.iter().map(|p| p.timestamp.unwrap().0).collect();
    let exif_count = pictures.iter().filter(|p| p.timestamp.unwrap().1).count();
    let sources = format!(
        "EXIF {exif_count} 张，修改时间 {} 张；无时区 EXIF 按本机时区解释",
        pictures.len() - exif_count
    );
    if sort == Sort::Auto && distinct.len() != pictures.len() {
        return Ok(format!(
            "auto → name：无可靠序号且存在相同时间，退回自然排序（{sources}）；请检查预览"
        ));
    }
    // Stable sort retains natural filename ordering for equal timestamps.
    pictures.sort_by_key(|p| p.timestamp.unwrap().0);
    Ok(format!(
        "{}time：从早到晚，同时间按自然名称排序（{sources}）{}",
        if sort == Sort::Auto { "auto → " } else { "" },
        if sort == Sort::Auto {
            "；时间可能因复制或编辑改变，请检查预览"
        } else {
            ""
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = ["10.png", "2.png", "1.png", "0002.png"];
        names.sort_by(|a, b| natural_cmp(a, b).then_with(|| a.cmp(b)));
        assert_eq!(names, ["1.png", "0002.png", "2.png", "10.png"]);
        assert_eq!(
            natural_cmp("999999999999999999999999", "1000000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn capture_times() {
        use std::time::UNIX_EPOCH;
        let expected = UNIX_EPOCH + std::time::Duration::new(1, 123_000_000);
        assert_eq!(
            capture_time("1970:01:01 08:00:01", Some("+08:00"), Some("123")),
            Some(expected)
        );
        assert_eq!(
            capture_time("1970:01:01 00:00:01", Some("+00:00"), None),
            Some(UNIX_EPOCH + std::time::Duration::from_secs(1))
        );
        assert!(capture_time("2025:02:30 00:00:00", Some("+00:00"), None).is_none());
        assert!(capture_time("2025:01:01 00:00:00", Some("bad"), None).is_none());
        assert!(capture_time("2025:01:01 00:00:00", Some("+00:00"), Some("bad")).is_none());
    }

    #[test]
    fn conservative_sequence_detection() {
        for (names, expected) in [
            (["页1.png", "页02.jpg", "页10.png"], true),
            (["页1.png", "页01.png", "页2.png"], false),
            (["a1.png", "b2.png", "c3.png"], false),
            (["ch1p1.png", "ch1p2.png", "ch1p3.png"], false),
            (["a.png", "b.png", "c.png"], false),
        ] {
            let pictures: Vec<_> = names
                .iter()
                .map(|name| Picture {
                    path: std::path::PathBuf::from(name),
                    extension: "png",
                    media_type: "image/png",
                    width: 1,
                    height: 1,
                    convert_png: false,
                    timestamp: None,
                })
                .collect();
            assert_eq!(numbered_sequence(&pictures), expected, "{names:?}");
        }
    }
}
