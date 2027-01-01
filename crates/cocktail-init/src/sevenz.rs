//! 7z 二进制内嵌与解压：阶段 2 起 cocktail-init 接管用户空间 7z 操作。
//!
//! control 端通过 IPC `sevenz.ensure_bin` / `sevenz.extract` 调用本模块。
//! 7z 二进制以 `include_bytes!` 内嵌进 init 可执行文件，运行时落到
//! `data/runtime/7z/`。只执行与已签名程序内嵌内容完全一致的文件。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

pub use cocktail_shared::sevenz::is_supported_name;

pub use cocktail_shared::sevenz::EMBEDDED;

/// `sevenz.ensure_bin` RPC 返回结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnsureBinResult {
    pub path: String,
    pub embedded: bool,
}

/// 安装或验证内嵌的 7z。
/// 多个测试/进程可能同时调用（control 与 init 测试并发、或多实例部署），
/// 直接覆写会与正在执行的 7z 抢占同一文件。这里用同目录 lock 文件串行化，
/// 并以临时文件 + rename 原子替换，等待方看到目标已就绪即复用。
pub fn ensure_bin() -> anyhow::Result<PathBuf> {
    if let Some((bytes, name)) = EMBEDDED {
        let dir = cocktail_shared::paths::data_dir()
            .join("runtime")
            .join("7z");
        fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let dest = dir.join(name);
        let valid = |p: &Path| cocktail_shared::sevenz::matches_embedded(p, bytes);
        if fs::symlink_metadata(&dest).is_ok() {
            anyhow::ensure!(valid(&dest), "7z 组件与签名程序不匹配");
            return Ok(dest);
        }

        let lock_path = dir.join(format!(".{name}.lock"));
        let mut guard = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(f) => Some(f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // 另一个进程正在写：最多等 5s，目标就绪后直接复用。
                for _ in 0..100 {
                    if valid(&dest) {
                        return Ok(dest);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                None
            }
            Err(e) => {
                return Err(anyhow::Error::from(e).context(format!("lock {}", lock_path.display())));
            }
        };

        if !valid(&dest) {
            let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
            {
                use std::io::Write;
                let mut output = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&tmp)?;
                output.write_all(bytes)?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&tmp)?.permissions();
                perms.set_mode(0o755);
                fs::set_permissions(&tmp, perms)?;
            }
            match fs::rename(&tmp, &dest) {
                Ok(()) => {}
                Err(e) => {
                    // 目标可能已被其它进程（或正在运行的 7z）占用；若已是正确内容则容忍。
                    let _ = fs::remove_file(&tmp);
                    if !valid(&dest) {
                        return Err(
                            anyhow::Error::from(e).context(format!("install {}", dest.display()))
                        );
                    }
                }
            }
        }

        if let Some(f) = guard.take() {
            drop(f);
            let _ = fs::remove_file(&lock_path);
        }
        anyhow::ensure!(valid(&dest), "7z 组件校验失败");
        return Ok(dest);
    }
    anyhow::bail!("当前平台缺少已签名的内嵌 7z")
}

/// 先用 `7z l -slt` 列出条目，检测是否包含符号链接/硬链接。
/// 7z 解压时会恢复链接并可能被后续条目写穿，因此含链接的压缩包直接拒绝。
fn archive_has_links(bin: &Path, archive: &Path) -> anyhow::Result<bool> {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("l").arg("-slt").arg(archive);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console_std(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| anyhow::anyhow!("无法启动内置 7z（{}）：{e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("unknown error");
        anyhow::bail!("7z 列表失败：{detail}");
    }
    Ok(list_output_has_links(&String::from_utf8_lossy(&out.stdout)))
}
fn list_output_has_links(text: &str) -> bool {
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if value.trim().is_empty() {
            continue;
        }
        let key = key.trim().to_ascii_lowercase();
        if key == "symbolic link" || key == "hard link" {
            return true;
        }
    }
    false
}
/// 用内置/系统 7z 解压 archive 到 dest（自动创建 dest 目录）。
pub fn extract(archive: &Path, dest: &Path) -> anyhow::Result<()> {
    let bin = ensure_bin()?;
    anyhow::ensure!(
        !archive_has_links(&bin, archive)?,
        "压缩包包含符号链接或硬链接，已拒绝"
    );
    fs::create_dir_all(dest).with_context(|| format!("create {}", dest.display()))?;
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("x")
        .arg(archive)
        .arg(format!("-o{}", dest.display()))
        .args(["-y", "-aoa", "-spe"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console_std(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| anyhow::anyhow!("无法启动内置 7z（{}）：{e}", bin.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("unknown error");
        anyhow::bail!("7z 解压失败：{detail}");
    }
    Ok(())
}

/// 隐藏 Windows 控制台窗口（避免 7z 子进程弹出黑窗）。
fn hide_console_std(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_link_entries_from_list_output() {
        assert!(list_output_has_links(
            "Path = link\nSymbolic Link = /etc/passwd\n"
        ));
        assert!(list_output_has_links("Path = hard\nHard Link = keep.txt\n"));
        assert!(!list_output_has_links(
            "Path = ok.txt\nSymbolic Link = \nHard Link = \nAttributes = A_\n"
        ));
    }
    #[test]
    fn bundled_7za_extracts_roundtrip() {
        // ensure_bin resolves data/runtime/7z relative to the test process cwd.
        let _guard = crate::CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let bin = match ensure_bin() {
            Ok(p) => p,
            Err(_) => {
                // 平台未内置 7z，跳过
                return;
            }
        };
        let root = std::env::temp_dir().join(format!("cocktail-init-7z-{}", uuid::Uuid::new_v4()));
        let src = root.join("src");
        let pack = root.join("pack.7z");
        let dest = root.join("out");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("server.jar"), b"fake-jar").unwrap();
        fs::write(src.join("eula.txt"), b"eula=true\n").unwrap();
        let mut cmd = std::process::Command::new(&bin);
        cmd.args(["a", "-t7z", "-y"])
            .arg(&pack)
            .arg(src.join("server.jar"))
            .arg(src.join("eula.txt"));
        hide_console_std(&mut cmd);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "7za a failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        extract(&pack, &dest).unwrap();
        let found =
            dest.join("server.jar").is_file() || dest.join("src").join("server.jar").is_file();
        assert!(
            found,
            "extracted tree: {:?}",
            fs::read_dir(&dest).map(|d| d
                .flat_map(|e| e.ok().map(|x| x.file_name()))
                .collect::<Vec<_>>())
        );
        let _ = fs::remove_dir_all(&root);
    }
}
