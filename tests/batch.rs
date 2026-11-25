use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bookforge-batch-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config = root.join("home/.config/bookforge");
    fs::create_dir_all(&config).unwrap();
    // Write into the workspace rather than the test HOME's desktop.
    fs::write(config.join("config.toml"), "desktop = false\n").unwrap();
    root
}

fn bookforge(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bookforge"))
        .current_dir(root)
        .env("HOME", root.join("home"))
        .arg("--no-books")
        .args(args)
        .output()
        .unwrap()
}

fn book(directory: &Path) {
    fs::create_dir_all(directory).unwrap();
    image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
        .save(directory.join("1.png"))
        .unwrap();
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn converts_many_inputs_in_one_run() {
    let root = workspace();
    book(&root.join("a"));
    book(&root.join("b"));
    let mut zip = ZipWriter::new(fs::File::create(root.join("c.zip")).unwrap());
    zip.start_file("1.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(root.join("a/1.png")).unwrap())
        .unwrap();
    zip.finish().unwrap();

    let preview = bookforge(&root, &["a", "b", "c.zip", "--dry-run"]);
    assert!(preview.status.success(), "{}", text(&preview));
    assert!(text(&preview).contains("[3/3] c.zip"));
    assert!(!root.join("a.epub").exists());

    let result = bookforge(&root, &["a", "b", "c.zip"]);
    assert!(result.status.success(), "{}", text(&result));
    assert!(text(&result).contains("批量完成：成功 3，失败 0"));
    for name in ["a.epub", "b.epub", "c.epub"] {
        assert!(root.join(name).is_file(), "{name}");
    }

    // An existing output stops the whole batch before anything is written.
    fs::remove_file(root.join("b.epub")).unwrap();
    let result = bookforge(&root, &["b", "a"]);
    assert!(!result.status.success());
    assert!(text(&result).contains("未转换任何输入") && text(&result).contains("输出已存在"));
    assert!(!root.join("b.epub").exists());

    // Two inputs that would write the same file are rejected up front.
    book(&root.join("x/pages"));
    book(&root.join("y/pages"));
    let result = bookforge(&root, &["x/pages", "y/pages"]);
    assert!(!result.status.success());
    assert!(text(&result).contains("都会输出到"));
    assert!(!root.join("pages.epub").exists());

    // -o names one file, so it cannot apply to several books.
    let result = bookforge(&root, &["b", "x/pages", "-o", "one.epub"]);
    assert!(!result.status.success());
    assert!(text(&result).contains("多个输入时不能使用 -o"));

    // A failing book does not stop the others; the run still exits non-zero.
    fs::create_dir(root.join("empty")).unwrap();
    let result = bookforge(&root, &["empty", "b"]);
    assert!(!result.status.success());
    assert!(text(&result).contains("批量完成：成功 1，失败 1"));
    assert!(text(&result).contains("没有 JPEG、PNG 或 WebP 图片"));
    assert!(root.join("b.epub").is_file());
    fs::remove_dir_all(root).unwrap();
}
