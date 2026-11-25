use crate::sort::Sort;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "将图片目录、ZIP 压缩包或链接转换为固定版式 EPUB")]
pub struct Args {
    /// 图片目录、ZIP 压缩包、HTTP(S) 图片链接或 JM 序号；可一次传入多个，逐本转换
    #[arg(value_name = "INPUT")]
    pub inputs: Vec<PathBuf>,
    /// 从 macOS 剪贴板读取输入（目录、ZIP、链接或 JM 序号）；每行一个，可多行批量
    #[arg(short, long, conflicts_with = "inputs")]
    pub paste: bool,
    #[command(subcommand)]
    pub command: Option<ConfigCommand>,
    /// 输出文件名或路径；与 --desktop 同用时只能是文件名
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// 强制输出到系统桌面目录（默认位置可通过配置修改）
    #[arg(short = 'D', long)]
    pub desktop: bool,
    /// 输出成功后询问 y/n，确认后删除原 ZIP 或整个输入目录
    #[arg(short, long)]
    pub delete: bool,
    /// 完整解码每页像素以检查损坏（较慢）；默认只检查文件头和容器结构
    #[arg(long)]
    pub verify: bool,
    /// 生成后在 macOS 中尝试用 Books 打开 EPUB 并导入书库
    #[arg(long, conflicts_with = "no_books")]
    pub books: bool,
    /// 本次不打开 Books（覆盖配置文件）
    #[arg(long)]
    pub no_books: bool,
    /// auto 优先统一序号，否则尝试时间；name 为自然排序；time 优先 EXIF 拍摄时间
    #[arg(long, value_enum, default_value = "auto")]
    pub sort: Sort,
    /// 从右向左翻页（日漫）；覆盖标题自动判断
    #[arg(long, conflicts_with = "l2r")]
    pub r2l: bool,
    /// 从左向右翻页；覆盖标题自动判断
    #[arg(long)]
    pub l2r: bool,
    /// 显示顺序、封面和输出路径，不写文件
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// 创建默认配置文件（不会覆盖已有文件）
    Init,
    /// 使用系统默认应用打开配置文件
    Open,
    /// 修改配置
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// 设置 books、desktop 或 output_dir
    Set { key: String, value: String },
}

/// Subcommands win over a same-named local path, so say how to reach the path instead.
pub fn hint_shadowed_paths() {
    for name in ["init", "open", "config"] {
        if std::env::args().skip(1).any(|arg| arg == name) && std::path::Path::new(name).exists() {
            eprintln!("提示：{name} 是子命令；要转换当前目录下同名的 {name}，请写成 ./{name}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definition() {
        use clap::CommandFactory;
        Args::command().debug_assert();
    }

    #[test]
    fn options() {
        let args = Args::try_parse_from([
            "bookforge",
            "--sort=time",
            "-D",
            "images",
            "--dry-run",
            "-o",
            "书",
        ])
        .unwrap();
        assert!(args.desktop && args.dry_run);
        assert!(
            Args::try_parse_from(["bookforge", "images", "--books", "--dry-run"])
                .unwrap()
                .books
        );
        assert_eq!(args.sort, Sort::Time);
        assert!(Args::try_parse_from(["bookforge", "images", "--sort", "guess"]).is_err());
        assert!(Args::try_parse_from(["bookforge", "-p"]).unwrap().paste);
        assert!(Args::try_parse_from(["bookforge", "images", "--paste"]).is_err());
        let batch = Args::try_parse_from(["bookforge", "a", "b.zip", "--verify"]).unwrap();
        assert_eq!(batch.inputs, [PathBuf::from("a"), PathBuf::from("b.zip")]);
        assert!(batch.verify && batch.command.is_none());
        // After an input, a subcommand name is just another input.
        let shadowed = Args::try_parse_from(["bookforge", "a", "init"]).unwrap();
        assert!(shadowed.command.is_none() && shadowed.inputs.len() == 2);
        assert!(
            Args::try_parse_from(["bookforge", "init"])
                .unwrap()
                .command
                .is_some()
        );
        assert!(Args::try_parse_from(["bookforge", "images", "-o"]).is_err());
        assert!(
            Args::try_parse_from(["bookforge", "images", "--no-books"])
                .unwrap()
                .no_books
        );
    }
}
