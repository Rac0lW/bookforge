use clap::Parser;
use cli::Args;
use config::{Config, config_command, config_path, configured_output};
use picture::pictures;
use progress::progress_end;
use sort::sort_pictures;
use source::Source;
use std::{
    collections::HashMap,
    error::Error,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

mod cli;
mod config;
mod epub;
mod jm;
mod picture;
mod progress;
mod sort;
mod source;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Drops the characters a downloaded title cannot carry into a file name.
fn file_name_safe(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect()
}

fn japanese_title(title: &str) -> bool {
    // Kanji alone cannot distinguish Japanese from Chinese; flags handle ambiguous titles.
    title
        .chars()
        .any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{ff66}'..='\u{ff9f}'))
}

fn run() -> Result<()> {
    let mut args = Args::try_parse().unwrap_or_else(|error| {
        cli::hint_shadowed_paths();
        error.exit()
    });
    if let Some(command) = args.command.take() {
        cli::hint_shadowed_paths();
        return config_command(&config_path()?, command);
    }
    let inputs = if args.paste {
        source::clipboard_inputs()?
    } else {
        std::mem::take(&mut args.inputs)
    };
    if inputs.is_empty() {
        return Err("请指定图片目录、ZIP 压缩包、链接或 JM 序号".into());
    }
    if inputs.len() > 1 && args.output.is_some() {
        return Err("多个输入时不能使用 -o；每本书按各自书名输出".into());
    }
    let config = Config::load(&config_path()?)?;
    let books = (args.books || config.books) && !args.no_books;
    if books && !cfg!(target_os = "macos") {
        return Err("--books 仅支持 macOS".into());
    }
    if let [input] = inputs.as_slice() {
        return convert(input, &args, &config, books);
    }
    preflight(&inputs, &args, &config)?;
    let mut failed = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        println!("\n[{}/{}] {}", i + 1, inputs.len(), input.display());
        if let Err(error) = convert(input, &args, &config, books) {
            eprintln!("错误：{error}");
            failed.push(format!("{}：{error}", input.display()));
        }
    }
    println!(
        "\n批量完成：成功 {}，失败 {}",
        inputs.len() - failed.len(),
        failed.len()
    );
    if failed.is_empty() {
        return Ok(());
    }
    for failure in &failed {
        eprintln!("  失败 {failure}");
    }
    Err(format!("{} 个输入转换失败", failed.len()).into())
}

/// Before converting anything, reject unreadable inputs, existing outputs and inputs that
/// would write the same file. JM titles are only known after download; create_new covers them.
fn preflight(inputs: &[PathBuf], args: &Args, config: &Config) -> Result<()> {
    let mut problems = Vec::new();
    let mut outputs: HashMap<PathBuf, &Path> = HashMap::new();
    for input in inputs {
        let source = match Source::resolve(input) {
            Ok(source) => source,
            Err(error) => {
                problems.push(error.to_string());
                continue;
            }
        };
        let Some(title) = source.title() else {
            continue;
        };
        let output = configured_output(&title, args, config)?;
        if !args.dry_run && output.exists() {
            problems.push(existing_output(&output));
        }
        if let Some(previous) = outputs.insert(output.clone(), input) {
            problems.push(format!(
                "{} 与 {} 都会输出到 {}；请改名后分开转换",
                previous.display(),
                input.display(),
                output.display()
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "批量检查未通过，未转换任何输入：\n  {}",
            problems.join("\n  ")
        )
        .into())
    }
}

fn convert(input: &Path, args: &Args, config: &Config, books: bool) -> Result<()> {
    let source = Source::resolve(input)?;
    // With -o the file name does not depend on the title, so it can be checked before a JM download too.
    let early_title = source
        .title()
        .or_else(|| args.output.is_some().then(String::new));
    if let Some(title) = &early_title
        && !args.dry_run
    {
        let output = configured_output(title, args, config)?;
        if output.exists() {
            return Err(existing_output(&output).into());
        }
    }
    let fetched = source.fetch(!args.dry_run)?;
    let title = source.title().or(fetched.title).ok_or("无法确定书名")?;
    let title = title.as_str();
    let root = fetched.root.as_path();
    let rtl = args.r2l || (!args.l2r && japanese_title(title));
    let output = configured_output(title, args, config)?;
    let validated = pictures(fetched.paths, args.verify, !args.dry_run);
    if !args.dry_run {
        progress_end();
    }
    let mut pictures = validated?;
    println!(
        "排序：{}",
        sort_pictures(&mut pictures, args.sort, root, source.is_archive())?
    );
    println!(
        "阅读方向：{}；竖屏单页",
        if rtl { "从右往左" } else { "从左往右" }
    );
    if args.dry_run {
        for (i, picture) in pictures.iter().enumerate() {
            let timestamp = picture
                .timestamp
                .map(|(t, exif)| {
                    format!(
                        " [{} {}]",
                        if exif { "EXIF" } else { "mtime" },
                        chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()
                    )
                })
                .unwrap_or_default();
            println!(
                "{}: {}{}{}",
                i + 1,
                source.describe(&picture.path, root)?,
                if i == 0 { " [封面]" } else { "" },
                timestamp
            );
        }
        println!("输出：{}", output.display());
        if books {
            println!("--books：生成后将尝试用 Books 打开");
        }
        if args.delete {
            println!("--delete：仅预览，保留原文件。");
        }
        println!("仅预览，未写入文件。");
        return Ok(());
    }
    println!(
        "{} 页，封面：{}",
        pictures.len(),
        pictures[0].path.strip_prefix(root)?.display()
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => existing_output(&output),
            _ => format!("无法创建输出 {}：{e}", output.display()),
        })?;
    let result = epub::package(&mut file, title, &pictures, rtl).and_then(|_| {
        file.sync_all()?;
        Ok(())
    });
    drop(file);
    progress_end();
    if let Err(error) = result {
        if let Err(cleanup) = fs::remove_file(&output) {
            eprintln!("无法删除不完整输出 {}: {cleanup}", output.display());
        }
        return Err(error);
    }
    println!("已生成：{}（{} 页）", output.display(), pictures.len());
    #[cfg(target_os = "macos")]
    if books {
        let status = std::process::Command::new("/usr/bin/open")
            .arg("-a")
            .arg("Books")
            .arg(output.canonicalize()?)
            .status()?;
        if !status.success() {
            return Err(format!(
                "Books 打开失败（{status}）；EPUB 已保留：{}",
                output.display()
            )
            .into());
        }
        println!("已交给 Books 打开，请在 Books 中确认导入。");
    }
    if args.delete {
        if source.is_remote() {
            println!("链接输入无本地原文件可删除；下载的临时文件会自动清理。");
        } else {
            confirm_delete(input, &output)?;
        }
    }
    Ok(())
}

fn existing_output(output: &Path) -> String {
    format!(
        "输出已存在：{}；不会覆盖，请用 -o 换一个名称或先移走它",
        output.display()
    )
}

fn confirm_delete(source: &Path, output: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if source.canonicalize()?.is_dir() && output.canonicalize()?.starts_with(source.canonicalize()?)
    {
        println!("已保留原目录：EPUB 输出位于原目录内，删除会同时移除成品。");
        return Ok(());
    }
    eprint!(
        "是否删除{} {}？[y/N] ",
        if metadata.is_dir() {
            "整个原目录及其全部内容"
        } else {
            "原文件"
        },
        source.display()
    );
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        println!("已保留：{}", source.display());
        return Ok(());
    }
    if metadata.is_dir() {
        fs::remove_dir_all(source)?;
    } else {
        fs::remove_file(source)?;
    }
    println!("已删除：{}", source.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("错误：{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_safe_drops_reserved_characters() {
        assert_eq!(file_name_safe("a/b\\c:d*e?f\"g<h>i|j\u{7}k"), "abcdefghijk");
        assert_eq!(file_name_safe("第1話 タイトル"), "第1話 タイトル");
    }

    #[test]
    fn kana_marks_japanese_titles() {
        assert!(japanese_title("まんが"));
        assert!(japanese_title("ｶﾀｶﾅ.zip"));
        assert!(!japanese_title("漫画"));
        assert!(!japanese_title("Comic"));
    }
}
