use crate::{
    Result,
    cli::{Args, ConfigAction, ConfigCommand},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub books: bool,
    // None retains the original desktop default.
    pub desktop: Option<bool>,
    pub output_dir: Option<PathBuf>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| format!("配置文件 {} 无效：{e}", path.display()).into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("读取配置文件 {} 失败：{e}", path.display()).into()),
        }
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "books" => self.books = value.parse().map_err(|_| "books 必须是 true 或 false")?,
            "desktop" => {
                let enabled = value.parse().map_err(|_| "desktop 必须是 true 或 false")?;
                self.desktop = Some(enabled);
                self.output_dir = None;
            }
            "output_dir" => {
                if value.is_empty() {
                    return Err("output_dir 不能为空".into());
                }
                self.output_dir = Some(PathBuf::from(value));
                self.desktop = Some(false);
            }
            _ => return Err("未知配置项；可用：books、desktop、output_dir".into()),
        }
        Ok(())
    }
}

pub fn config_path() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .ok_or("无法定位用户主目录")?
        .join(".config/bookforge/config.toml"))
}

pub fn config_command(path: &Path, command: ConfigCommand) -> Result<()> {
    match command {
        ConfigCommand::Open => {
            if !path.is_file() {
                return Err(format!(
                    "配置文件不存在：{}；请先运行 bookforge init",
                    path.display()
                )
                .into());
            }
            #[cfg(target_os = "macos")]
            let opener = "open";
            #[cfg(target_os = "windows")]
            let opener = "explorer";
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let opener = "xdg-open";
            let status = Command::new(opener).arg(path).status()?;
            if !status.success() {
                return Err(format!("无法用默认应用打开 {}（{status}）", path.display()).into());
            }
        }
        ConfigCommand::Init => {
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(format!(
                        "配置已存在：{}；未覆盖，请使用 config set 修改",
                        path.display()
                    )
                    .into());
                }
                Err(e) => return Err(e.into()),
            };
            if let Err(error) =
                file.write_all(b"# bookforge defaults\nbooks = false\ndesktop = true\n")
            {
                let _ = fs::remove_file(path);
                return Err(error.into());
            }
        }
        ConfigCommand::Config {
            action: ConfigAction::Set { key, value },
        } => {
            let mut config = Config::load(path)?;
            config.set(&key, &value)?;
            fs::create_dir_all(path.parent().unwrap())?;
            // Write to a sibling first so a failed write cannot truncate the existing config.
            let temp = path.with_extension(format!(
                "toml.{}.{}.tmp",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
            ));
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            let result = (|| -> Result<()> {
                file.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
                file.sync_all()?;
                fs::rename(&temp, path)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temp);
            }
            result?;
        }
    }
    println!("配置：{}", path.display());
    Ok(())
}

pub fn configured_output(title: &str, args: &Args, config: &Config) -> Result<PathBuf> {
    let desktop = if args.desktop
        || (args.output.is_none() && config.output_dir.is_none() && config.desktop.unwrap_or(true))
    {
        Some(dirs::desktop_dir().ok_or("无法定位系统桌面目录，请使用 --output 指定路径")?)
    } else {
        None
    };
    let output = if !args.desktop && args.output.is_none() {
        config
            .output_dir
            .as_ref()
            .map(|dir| -> Result<PathBuf> {
                let dir = if let Ok(suffix) = dir.strip_prefix("~") {
                    dirs::home_dir().ok_or("无法定位用户主目录")?.join(suffix)
                } else {
                    dir.clone()
                };
                Ok(dir.join(format!("{title}.epub")))
            })
            .transpose()?
    } else {
        None
    };
    output_path(
        title,
        args.output.as_deref().or(output.as_deref()),
        desktop.as_deref(),
    )
}

fn output_path(title: &str, output: Option<&Path>, desktop: Option<&Path>) -> Result<PathBuf> {
    let mut output = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("{title}.epub")));
    if output.file_name().is_none() || output.as_os_str().is_empty() {
        return Err("输出必须是文件名或文件路径".into());
    }
    if let Some(desktop) = desktop {
        if output.as_os_str() != output.file_name().unwrap() {
            return Err("--desktop 与 --output 同用时，--output 只能是文件名，不能包含目录".into());
        }
        output = desktop.join(output);
    }
    if output.extension().is_none() {
        output.set_extension("epub");
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn output_paths() {
        let desktop = Path::new("/test/Desktop");
        assert_eq!(
            output_path("书", None, Some(desktop)).unwrap(),
            desktop.join("书.epub")
        );
        assert_eq!(
            output_path("书", Some(Path::new("漫画")), Some(desktop)).unwrap(),
            desktop.join("漫画.epub")
        );
        assert_eq!(
            output_path("书", Some(Path::new("other/漫画.epub")), None).unwrap(),
            Path::new("other/漫画.epub")
        );
        for name in ["../书", "/tmp/书", "./书", "", ".", ".."] {
            assert!(output_path("书", Some(Path::new(name)), Some(desktop)).is_err());
        }
    }

    #[test]
    fn config_and_precedence() {
        let root = std::env::temp_dir().join(format!(
            "bookforge-config-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("bookforge/config.toml");
        assert!(Config::load(&path).unwrap().desktop.is_none());
        config_command(&path, ConfigCommand::Init).unwrap();
        assert!(config_command(&path, ConfigCommand::Init).is_err());
        config_command(
            &path,
            ConfigCommand::Config {
                action: ConfigAction::Set {
                    key: "output_dir".into(),
                    value: root.to_string_lossy().into(),
                },
            },
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.desktop, Some(false));
        let args = Args::try_parse_from(["bookforge", "images"]).unwrap();
        assert_eq!(
            configured_output("book", &args, &config).unwrap(),
            root.join("book.epub")
        );
        let args = Args::try_parse_from(["bookforge", "images", "-o", "other"]).unwrap();
        assert_eq!(
            configured_output("book", &args, &config).unwrap(),
            Path::new("other.epub")
        );
        config_command(
            &path,
            ConfigCommand::Config {
                action: ConfigAction::Set {
                    key: "books".into(),
                    value: "true".into(),
                },
            },
        )
        .unwrap();
        assert!(Config::load(&path).unwrap().books);
        let before = fs::read(&path).unwrap();
        assert!(
            config_command(
                &path,
                ConfigCommand::Config {
                    action: ConfigAction::Set {
                        key: "books".into(),
                        value: "maybe".into()
                    },
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::write(&path, "books = perhaps").unwrap();
        assert!(Config::load(&path).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
