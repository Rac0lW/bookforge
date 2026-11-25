use std::{
    fs,
    path::Path,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

fn bookforge(input: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bookforge"))
        .arg("--no-books")
        .arg(input)
        .arg("-o")
        .arg(input.with_extension("epub"))
        .arg("--dry-run")
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn structure_checks_catch_truncation_without_decoding() {
    let root = std::env::temp_dir().join(format!(
        "bookforge-validation-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let pixels = image::RgbImage::from_fn(64, 96, |x, y| image::Rgb([x as u8 * 4, y as u8, 7]));
    for (name, format) in [
        ("png", image::ImageFormat::Png),
        ("webp", image::ImageFormat::WebP),
        ("jpg", image::ImageFormat::Jpeg),
    ] {
        let input = root.join(name);
        fs::create_dir_all(&input).unwrap();
        let page = input.join(format!("1.{name}"));
        pixels.save_with_format(&page, format).unwrap();
        let fine = bookforge(&input, &["--verify"]);
        assert!(
            fine.status.success(),
            "{}",
            String::from_utf8_lossy(&fine.stderr)
        );
        // Bytes after the end of the image (phone trailers, thumbnails) are allowed.
        let mut bytes = fs::read(&page).unwrap();
        fs::write(&page, [bytes.as_slice(), b"trailer\xff\xd8junk"].concat()).unwrap();
        let trailer = bookforge(&input, &[]);
        assert!(
            trailer.status.success(),
            "{name} trailer: {}",
            String::from_utf8_lossy(&trailer.stderr)
        );
        bytes.truncate(bytes.len() * 2 / 3);
        fs::write(&page, &bytes).unwrap();
        let verified = bookforge(&input, &["--verify"]);
        assert!(!verified.status.success(), "{name} --verify");
        assert!(String::from_utf8_lossy(&verified.stderr).contains("图片无法解码"));
        let quick = bookforge(&input, &[]);
        assert!(!quick.status.success(), "{name} header check");
        assert!(String::from_utf8_lossy(&quick.stderr).contains("文件可能不完整"));
    }
    // Same length, corrupted pixel data: only a full decode notices (PNG CRC, WebP bitstream).
    for (name, format) in [
        ("png-pixels", image::ImageFormat::Png),
        ("webp-pixels", image::ImageFormat::WebP),
    ] {
        let input = root.join(name);
        fs::create_dir_all(&input).unwrap();
        let page = input.join("1.page");
        pixels.save_with_format(&page, format).unwrap();
        let mut bytes = fs::read(&page).unwrap();
        let middle = bytes.len() / 2;
        for byte in &mut bytes[middle..middle + 8] {
            *byte ^= 0x5a;
        }
        fs::write(&page, &bytes).unwrap();
        fs::rename(
            &page,
            input.join(format!("1.{}", &name[..name.find('-').unwrap()])),
        )
        .unwrap();
        assert!(bookforge(&input, &[]).status.success(), "{name} default");
        let verified = bookforge(&input, &["--verify"]);
        assert!(!verified.status.success(), "{name} --verify");
    }
    fs::remove_dir_all(root).unwrap();
}
