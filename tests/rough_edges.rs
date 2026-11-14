use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn workspace(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bookforge-{name}-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("home")).unwrap();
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

fn page(path: &Path) {
    image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
        .save(path)
        .unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn cbz_is_read_as_zip() {
    let root = workspace("cbz");
    page(&root.join("1.png"));
    let mut zip = ZipWriter::new(fs::File::create(root.join("comic.cbz")).unwrap());
    zip.start_file("1.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(root.join("1.png")).unwrap())
        .unwrap();
    zip.finish().unwrap();

    let made = bookforge(&root, &["comic.cbz", "-o", "out.epub"]);
    assert!(made.status.success(), "{}", stderr(&made));
    assert!(root.join("out.epub").is_file());

    fs::write(root.join("comic.rar"), b"x").unwrap();
    let rejected = bookforge(&root, &["comic.rar", "--dry-run"]);
    assert!(!rejected.status.success());
    assert!(stderr(&rejected).contains("CBZ"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_input_names_the_path() {
    let root = workspace("missing");
    let result = bookforge(&root, &["./no-such-book", "--dry-run"]);
    assert!(!result.status.success());
    assert!(
        stderr(&result).contains("./no-such-book"),
        "{}",
        stderr(&result)
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn existing_output_is_refused_before_any_image_is_read() {
    let root = workspace("existing");
    fs::create_dir(root.join("book")).unwrap();
    fs::write(root.join("book/1.png"), b"corrupt").unwrap();
    fs::write(root.join("out.epub"), b"keep me").unwrap();

    let result = bookforge(&root, &["book", "-o", "out.epub"]);
    assert!(!result.status.success());
    let message = stderr(&result);
    assert!(
        message.contains("out.epub") && message.contains("已存在"),
        "{message}"
    );
    assert!(!message.contains("无法解码"), "{message}");
    assert_eq!(fs::read(root.join("out.epub")).unwrap(), b"keep me");

    let preview = bookforge(&root, &["book", "-o", "out.epub", "--dry-run"]);
    assert!(stderr(&preview).contains("无法解码"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn directory_named_like_a_subcommand_gets_a_hint() {
    let root = workspace("subcommand");
    fs::create_dir(root.join("open")).unwrap();
    page(&root.join("open/1.png"));

    let shadowed = bookforge(&root, &["open", "--dry-run"]);
    assert!(!shadowed.status.success());
    assert!(
        stderr(&shadowed).contains("./open"),
        "{}",
        stderr(&shadowed)
    );

    let explicit = bookforge(&root, &["./open", "--dry-run"]);
    assert!(explicit.status.success(), "{}", stderr(&explicit));
    assert!(!stderr(&explicit).contains("./open"));
    fs::remove_dir_all(root).unwrap();
}
