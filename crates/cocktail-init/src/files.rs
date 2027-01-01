//! 实例工作区文件操作：阶段 2 起 cocktail-init 接管用户空间文件读写。
//!
//! control 端通过 IPC `files.*` 调用本模块。所有函数保持同步（与
//! `sevenz::extract` 一致直接在 RPC handler 中调用），重操作后续可改
//! `tokio::task::spawn_blocking`，当前 init 单线程串行处理即可。
//!
//! 安全要点：`resolve_in_workdir` 做了 zip-slip / 路径穿越防护，所有
//! 用户提供的相对路径都经它校验后再落盘。`backup_path`/`restore_backup`
//! 对备份名做 file_name 规范化，拒绝 `..` 等逃逸片段。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use cocktail_shared::model::{BackupInfo, BackupScan, FileContent, FileEntry};

const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
const MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

pub fn resolve_in_workdir(workdir: &str, relative: &str) -> anyhow::Result<PathBuf> {
    let root = fs::canonicalize(workdir).unwrap_or_else(|_| PathBuf::from(workdir));
    if !root.exists() {
        fs::create_dir_all(&root)?;
    }
    let root = fs::canonicalize(&root)?;

    let rel = Path::new(relative.trim_start_matches(['/', '\\']));
    for c in rel.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => anyhow::bail!("invalid path"),
        }
    }

    let candidate = if relative.is_empty() || relative == "." {
        root.clone()
    } else {
        root.join(rel)
    };

    // Resolve the nearest existing ancestor before creating any missing path.
    // symlink_metadata also detects dangling links, which must not be followed by a write.
    let mut ancestor = candidate.as_path();
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing.push(
                    ancestor
                        .file_name()
                        .ok_or_else(|| anyhow::anyhow!("invalid path"))?
                        .to_os_string(),
                );
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("invalid path"))?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let mut resolved = fs::canonicalize(ancestor)?;
    anyhow::ensure!(resolved.starts_with(&root), "path escapes workdir");
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}
/// 在 workdir 内原子写入文件：先经 resolve_in_workdir 校验目标，再写临时文件并 rename 替换，
/// 避免通过预先放置的符号链接写到 workdir 之外。
pub(crate) fn write_workdir_bytes(
    workdir: &str,
    relative: &str,
    bytes: &[u8],
) -> anyhow::Result<PathBuf> {
    let path = resolve_in_workdir(workdir, relative)?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid path"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| anyhow::anyhow!("invalid path"))?;
    let tmp = parent.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    fs::write(&tmp, bytes)?;
    if let Err(error) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(path)
}
pub fn list_files(workdir: &str, relative: &str) -> anyhow::Result<Vec<FileEntry>> {
    let dir = resolve_in_workdir(workdir, relative)?;
    if !dir.is_dir() {
        anyhow::bail!("not a directory");
    }
    let root = fs::canonicalize(workdir)?;
    let mut entries = Vec::new();
    for ent in fs::read_dir(&dir)? {
        let ent = ent?;
        let meta = ent.metadata()?;
        let full = ent.path();
        let rel = full
            .strip_prefix(&root)
            .unwrap_or(&full)
            .to_string_lossy()
            .replace('\\', "/");
        entries.push(FileEntry {
            name: ent.file_name().to_string_lossy().into_owned(),
            path: rel,
            is_dir: meta.is_dir(),
            size: if meta.is_file() { meta.len() } else { 0 },
        });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
    Ok(entries)
}

pub fn read_file(workdir: &str, relative: &str) -> anyhow::Result<FileContent> {
    let path = resolve_in_workdir(workdir, relative)?;
    if !path.is_file() {
        anyhow::bail!("not a file");
    }
    let meta = fs::metadata(&path)?;
    if meta.len() > MAX_TEXT_BYTES {
        anyhow::bail!("file too large for text edit (>2MiB); use download");
    }
    let content = fs::read_to_string(&path)?;
    Ok(FileContent {
        path: rel_path(workdir, &path)?,
        content,
    })
}

pub fn read_bytes(workdir: &str, relative: &str) -> anyhow::Result<(String, Vec<u8>)> {
    let path = resolve_in_workdir(workdir, relative)?;
    if !path.is_file() {
        anyhow::bail!("not a file");
    }
    let meta = fs::metadata(&path)?;
    if meta.len() > MAX_UPLOAD_BYTES {
        anyhow::bail!("file too large");
    }
    Ok((rel_path(workdir, &path)?, fs::read(&path)?))
}

fn validated_transfer(transfer: &Path) -> anyhow::Result<PathBuf> {
    let root = fs::canonicalize(
        cocktail_shared::paths::data_dir()
            .join("tmp")
            .join("rpc-files"),
    )?;
    let meta = fs::symlink_metadata(transfer)?;
    anyhow::ensure!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "invalid transfer file"
    );
    let path = fs::canonicalize(transfer)?;
    anyhow::ensure!(
        path.parent() == Some(root.as_path())
            && path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("transfer-")),
        "invalid transfer location"
    );
    Ok(path)
}

fn copy_limited_file(source: &Path, destination: &Path) -> anyhow::Result<u64> {
    let input = File::open(source)?;
    anyhow::ensure!(
        input.metadata()?.len() <= MAX_UPLOAD_BYTES,
        "file too large (>512MiB)"
    );
    let mut output = File::create(destination)?;
    let copied = std::io::copy(&mut input.take(MAX_UPLOAD_BYTES + 1), &mut output)?;
    anyhow::ensure!(copied <= MAX_UPLOAD_BYTES, "file too large (>512MiB)");
    Ok(copied)
}

pub(crate) fn read_to_transfer(
    workdir: &str,
    relative: &str,
    transfer: &Path,
) -> anyhow::Result<String> {
    let source = resolve_in_workdir(workdir, relative)?;
    anyhow::ensure!(source.is_file(), "not a file");
    let transfer = validated_transfer(transfer)?;
    copy_limited_file(&source, &transfer)?;
    rel_path(workdir, &source)
}

pub(crate) fn write_from_transfer(
    workdir: &str,
    relative: &str,
    transfer: &Path,
) -> anyhow::Result<FileEntry> {
    let source = validated_transfer(transfer)?;
    let path = resolve_in_workdir(workdir, relative)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let staging = path.with_file_name(format!(".cocktail-transfer-{}", uuid::Uuid::new_v4()));
    let size = match copy_limited_file(&source, &staging).and_then(|size| {
        fs::rename(&staging, &path)?;
        Ok(size)
    }) {
        Ok(size) => size,
        Err(error) => {
            let _ = fs::remove_file(&staging);
            return Err(error);
        }
    };
    Ok(FileEntry {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: rel_path(workdir, &path)?,
        is_dir: false,
        size,
    })
}

pub fn write_file(workdir: &str, relative: &str, content: &str) -> anyhow::Result<FileContent> {
    if content.len() as u64 > MAX_TEXT_BYTES {
        anyhow::bail!("content too large (>2MiB)");
    }
    let path = resolve_in_workdir(workdir, relative)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, content)?;
    read_file(workdir, relative)
}

pub fn write_bytes(workdir: &str, relative: &str, bytes: &[u8]) -> anyhow::Result<FileEntry> {
    if bytes.len() as u64 > MAX_UPLOAD_BYTES {
        anyhow::bail!("upload too large (>512MiB)");
    }
    let path = resolve_in_workdir(workdir, relative)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, bytes)?;
    let meta = fs::metadata(&path)?;
    Ok(FileEntry {
        name: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: rel_path(workdir, &path)?,
        is_dir: false,
        size: meta.len(),
    })
}

pub fn delete_path(workdir: &str, relative: &str) -> anyhow::Result<()> {
    if relative.is_empty() || relative == "." {
        anyhow::bail!("cannot delete workdir root");
    }
    let path = resolve_in_workdir(workdir, relative)?;
    anyhow::ensure!(
        path != fs::canonicalize(workdir)?,
        "cannot delete workdir root"
    );
    if path.is_dir() {
        fs::remove_dir_all(path)?;
    } else if path.is_file() {
        fs::remove_file(path)?;
    } else {
        anyhow::bail!("path not found");
    }
    Ok(())
}

pub fn mkdir(workdir: &str, relative: &str) -> anyhow::Result<FileEntry> {
    let rel = relative.trim().trim_matches(['/', '\\']);
    if rel.is_empty() {
        anyhow::bail!("directory name is required");
    }
    let path = resolve_in_workdir(workdir, rel)?;
    fs::create_dir_all(&path)?;
    Ok(FileEntry {
        name: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: rel_path(workdir, &path)?,
        is_dir: true,
        size: 0,
    })
}

pub fn jar_exists(workdir: &str, relative: &str) -> bool {
    resolve_in_workdir(workdir, relative)
        .map(|p| p.is_file())
        .unwrap_or(false)
}

pub fn default_instance_root(id: &str) -> String {
    cocktail_shared::paths::data_dir()
        .join("instances")
        .join(id)
        .to_string_lossy()
        .replace('\\', "/")
}

fn comparable_workdir(s: &str) -> PathBuf {
    let p = Path::new(s.trim());
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    };
    lexical_normalize(&abs)
}

fn lexical_normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    #[cfg(windows)]
    {
        PathBuf::from(out.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        out
    }
}

pub fn workdirs_conflict(a: &str, b: &str) -> bool {
    let a = comparable_workdir(a);
    let b = comparable_workdir(b);
    a == b || a.starts_with(&b) || b.starts_with(&a)
}

pub fn ensure_seed_files(workdir: &str, port: u16, eula_accepted: bool) -> anyhow::Result<()> {
    fs::create_dir_all(workdir)?;
    fs::create_dir_all(Path::new(workdir).join("plugins"))?;
    fs::create_dir_all(Path::new(workdir).join("mods"))?;
    fs::create_dir_all(Path::new(workdir).join("cache"))?;
    fs::create_dir_all(Path::new(workdir).join("libraries"))?;
    fs::create_dir_all(Path::new(workdir).join("logs"))?;
    fs::create_dir_all(Path::new(workdir).join("runtime"))?;
    fs::create_dir_all(Path::new(workdir).join(".cocktail").join("tmp"))?;
    fs::create_dir_all(Path::new(workdir).join(".cocktail").join("appdata"))?;
    let props = resolve_in_workdir(workdir, "server.properties")?;
    if !props.exists() {
        write_workdir_bytes(
            workdir,
            "server.properties",
            format!(
                "\
# Cocktail Manager seed
motd=A Cocktail Minecraft Server
server-port={port}
max-players=20
gamemode=survival
difficulty=easy
online-mode=true
white-list=false
"
            )
            .as_bytes(),
        )?;
    } else {
        set_property_file(
            workdir,
            "server.properties",
            "server-port",
            &port.to_string(),
        )?;
    }
    let eula = resolve_in_workdir(workdir, "eula.txt")?;
    if !eula.exists() || eula_accepted {
        write_eula(workdir, eula_accepted)?;
    }
    Ok(())
}
pub fn sync_port(workdir: &str, port: u16) -> anyhow::Result<()> {
    set_property_file(
        workdir,
        "server.properties",
        "server-port",
        &port.to_string(),
    )
}
pub fn create_backup(instance_id: &str, workdir: &str) -> anyhow::Result<BackupInfo> {
    // A-09：ID 只到秒时，同秒内的两次备份会写同一个文件互相覆盖——例如手动备份
    // 与计划任务撞在同一秒，或"恢复"自动创建的恢复前快照恰好与被恢复备份同秒
    // （那会先覆盖掉用户选中的备份，再把它"恢复"成当前状态，永久丢失该恢复点）。
    // 这里用毫秒时间戳 + 随机后缀，保证每次备份都是独立文件。
    let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("{stamp}-{}.zip", &suffix[..8]);
    let dir = cocktail_shared::paths::data_dir()
        .join("backups")
        .join(instance_id);
    fs::create_dir_all(&dir)?;
    let dest = dir.join(&name);
    zip_dir(Path::new(workdir), &dest)?;
    let size = fs::metadata(&dest)?.len();
    let created_at = file_created_at(&dest).unwrap_or_else(Utc::now);
    Ok(BackupInfo {
        id: name,
        created_at,
        path: dest.to_string_lossy().replace('\\', "/"),
        size_bytes: size,
    })
}

pub fn prune_backups(instance_id: &str, keep: u32) -> anyhow::Result<usize> {
    let mut list = list_backups(instance_id)?;
    if keep == 0 || list.len() <= keep as usize {
        return Ok(0);
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let mut n = 0;
    for bak in list.into_iter().skip(keep as usize) {
        delete_backup(instance_id, &bak.id)?;
        n += 1;
    }
    Ok(n)
}

pub fn backup_path(instance_id: &str, backup_id: &str) -> anyhow::Result<PathBuf> {
    let safe = Path::new(backup_id)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| anyhow::anyhow!("非法备份名"))?;
    if safe != backup_id || safe.contains("..") {
        anyhow::bail!("非法备份名");
    }
    let path = cocktail_shared::paths::data_dir()
        .join("backups")
        .join(instance_id)
        .join(&safe);
    if !path.exists() {
        anyhow::bail!("backup not found");
    }
    Ok(path)
}

pub fn backup_meta(instance_id: &str, backup_id: &str) -> anyhow::Result<BackupInfo> {
    let path = backup_path(instance_id, backup_id)?;
    let meta = fs::metadata(&path)?;
    let size = if meta.is_dir() {
        dir_size(&path).unwrap_or(0)
    } else {
        meta.len()
    };
    Ok(BackupInfo {
        id: backup_id.to_string(),
        created_at: file_created_at(&path).unwrap_or_else(Utc::now),
        path: path.to_string_lossy().replace('\\', "/"),
        size_bytes: size,
    })
}

pub fn inspect_backup_zip(path: &Path) -> anyhow::Result<BackupScan> {
    if path.is_dir() {
        let mut scan = BackupScan {
            entries: 0,
            size_bytes: dir_size(path).unwrap_or(0),
            world_bytes: 0,
            plugin_count: 0,
            has_server_properties: path.join("server.properties").is_file(),
            has_level_dat: path.join("world").join("level.dat").is_file(),
            ..Default::default()
        };
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_symlink() {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                scan.entries += 1;
                let rel = p
                    .strip_prefix(path)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if rel.starts_with("world/") {
                    scan.world_bytes += p.metadata().map(|m| m.len()).unwrap_or(0);
                }
                if rel.starts_with("plugins/") && rel.ends_with(".jar") {
                    scan.plugin_count += 1;
                }
            }
        }
        return Ok(scan);
    }
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)?;
    let mut scan = BackupScan {
        entries: 0,
        size_bytes: fs::metadata(path)?.len(),
        world_bytes: 0,
        plugin_count: 0,
        has_server_properties: false,
        has_level_dat: false,
    };
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else {
            continue;
        };
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry.name()?;
        scan.entries += 1;
        if name == "server.properties" {
            scan.has_server_properties = true;
        }
        if name == "world/level.dat" {
            scan.has_level_dat = true;
        }
        if name.starts_with("world/") {
            scan.world_bytes += entry.size();
        }
        if name.starts_with("plugins/") && name.ends_with(".jar") {
            scan.plugin_count += 1;
        }
    }
    Ok(scan)
}

pub fn list_backups(instance_id: &str) -> anyhow::Result<Vec<BackupInfo>> {
    let root = cocktail_shared::paths::data_dir()
        .join("backups")
        .join(instance_id);
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for ent in fs::read_dir(&root)? {
        let ent = ent?;
        let path = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        let meta = ent.metadata()?;
        let (is_backup, size) = if meta.is_file() && name.ends_with(".zip") {
            (true, meta.len())
        } else if meta.is_dir() {
            (true, dir_size(&path).unwrap_or(0))
        } else {
            (false, 0)
        };
        if !is_backup {
            continue;
        }
        out.push(BackupInfo {
            id: name,
            created_at: file_created_at(&path).unwrap_or_else(Utc::now),
            path: path.to_string_lossy().replace('\\', "/"),
            size_bytes: size,
        });
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(out)
}

pub fn delete_backup(instance_id: &str, backup_id: &str) -> anyhow::Result<()> {
    // 安全：必须复用 backup_path 的校验（单层文件名、拒绝 `..`/分隔符）。
    // 直接 join 时 `backup_id = ".."` 会解析到 data/backups 并删掉所有实例的备份，
    // `../x` 还能删除 data 下的任意相对路径文件。
    let path = backup_path(instance_id, backup_id)?;
    if path.is_dir() {
        fs::remove_dir_all(&path)?;
    } else {
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn restore_backup(instance_id: &str, backup_id: &str, workdir: &str) -> anyhow::Result<()> {
    use cocktail_shared::logfmt::{Badge, human_duration};
    use cocktail_shared::logging::{self, LiveLine};

    // 安全：同 delete_backup，禁止 `..`/路径分隔符穿越到备份目录之外
    // （否则可把 data/backups 甚至任意目录当"备份"复制/解压进 workdir）。
    let src = backup_path(instance_id, backup_id)?;
    let started = Instant::now();
    let live = LiveLine::begin(
        "cocktail-files",
        "backup.restoring",
        vec![("instance".to_string(), instance_id.to_string())],
    );
    let result = (|| -> anyhow::Result<()> {
        let work = Path::new(workdir);
        let parent = work
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        fs::create_dir_all(&parent)?;
        let safe_instance: String = instance_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string();
        let staging = parent.join(format!(".cocktail-restore-{safe_instance}-{stamp}"));

        // 1) 先完整解压/复制到 workdir 同级临时目录；此阶段失败不影响原 workdir。
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir_all(&staging)?;
        let staged = (|| -> anyhow::Result<()> {
            if src.is_dir() {
                copy_dir_recursive(&src, &staging)?;
            } else {
                unzip_to(&src, &staging)?;
            }
            Ok(())
        })();
        if let Err(e) = staged {
            let _ = fs::remove_dir_all(&staging);
            return Err(anyhow::anyhow!("备份解压失败，原目录未改动：{e:#}"));
        }

        // 2) 旧 workdir 改名为 pre-restore 快照，然后原子地把临时目录改名为 workdir。
        //    任一步失败都回滚，保证原目录仍在。
        let file_name = work
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| anyhow::anyhow!("非法工作目录：{workdir}"))?;
        let old = parent.join(format!(".{file_name}-pre-restore-{stamp}"));
        let had_old = work.exists();
        if had_old {
            if let Err(e) = fs::rename(work, &old) {
                let _ = fs::remove_dir_all(&staging);
                return Err(anyhow::anyhow!("无法移走旧目录，恢复已取消：{e}"));
            }
        }
        if let Err(e) = fs::rename(&staging, work) {
            if had_old {
                let _ = fs::rename(&old, work);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(anyhow::anyhow!("恢复失败，旧目录已保留：{e}"));
        }
        if had_old {
            if let Err(e) = fs::remove_dir_all(&old) {
                logging::emit(
                    Badge::Warn,
                    "cocktail-files",
                    "backup.restore_cleanup_failed",
                    vec![
                        ("instance".to_string(), instance_id.to_string()),
                        ("error".to_string(), format!("{e:#}")),
                        ("path".to_string(), old.to_string_lossy().to_string()),
                    ],
                );
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            // 复用下方带深度上限 + 符号链接保护的 count_files（返回 Result，统计失败按 0 记）
            let files = count_files(Path::new(workdir)).unwrap_or(0);
            let dur = started.elapsed();
            live.done(
                "backup.restored",
                vec![
                    ("instance".to_string(), instance_id.to_string()),
                    ("files".to_string(), files.to_string()),
                    ("duration".to_string(), human_duration(dur)),
                ],
            );
            if dur >= Duration::from_secs(1) {
                logging::emit(
                    Badge::Warn,
                    "cocktail-files",
                    "backup.restore_slow",
                    vec![
                        ("instance".to_string(), instance_id.to_string()),
                        ("duration".to_string(), human_duration(dur)),
                    ],
                );
            }
            Ok(())
        }
        Err(e) => {
            live.fail("backup.restore_failed", &format!("{e:#}"));
            Err(e)
        }
    }
}

pub fn unzip_archive(zip_path: &Path, dest: &Path) -> anyhow::Result<()> {
    unzip_to(zip_path, dest)
}

fn zip_dir(src: &Path, dest: &Path) -> anyhow::Result<()> {
    let file = File::create(dest)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    add_dir_to_zip(&mut zip, src, src, opts)?;
    zip.finish()?;
    Ok(())
}

fn add_dir_to_zip(
    zip: &mut ZipWriter<File>,
    root: &Path,
    current: &Path,
    opts: SimpleFileOptions,
) -> anyhow::Result<()> {
    for ent in fs::read_dir(current)? {
        let ent = ent?;
        let file_type = ent.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = ent.path();
        let name = path
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        if skip_backup_rel(&name) {
            continue;
        }
        if file_type.is_dir() {
            if !name.is_empty() {
                zip.add_directory(format!("{name}/"), opts)?;
            }
            add_dir_to_zip(zip, root, &path, opts)?;
        } else if file_type.is_file() {
            zip.start_file(name, opts)?;
            let mut f = File::open(&path)?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            zip.write_all(&buf)?;
        }
    }
    Ok(())
}

fn unzip_to(zip_path: &Path, dest: &Path) -> anyhow::Result<()> {
    unzip_to_inner(zip_path, dest, None)
}

pub fn unzip_archive_with_progress(
    zip_path: &Path,
    dest: &Path,
    progress: &crate::progress::Progress,
) -> anyhow::Result<()> {
    unzip_to_inner(zip_path, dest, Some(progress))
}

fn unzip_to_inner(
    zip_path: &Path,
    dest: &Path,
    progress: Option<&crate::progress::Progress>,
) -> anyhow::Result<()> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(dest)?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let outpath = match file.enclosed_name() {
            Some(p) => dest.join(p),
            None => continue,
        };
        if file.is_symlink() {
            continue;
        }
        if file.is_dir() {
            fs::create_dir_all(&outpath)?;
        } else {
            if let Some(parent) = outpath.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut outfile = File::create(&outpath)?;
            if let Some(progress) = progress {
                let mut reader = crate::progress::ProgressReader {
                    inner: &mut file,
                    progress,
                };
                std::io::copy(&mut reader, &mut outfile)?;
            } else {
                std::io::copy(&mut file, &mut outfile)?;
            }
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dst)?;
    for ent in fs::read_dir(src)? {
        let ent = ent?;
        let from = ent.path();
        if from.is_symlink() {
            continue;
        }
        let to = dst.join(ent.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn dir_size(path: &Path) -> anyhow::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(0);
    }
    if meta.is_file() {
        return Ok(meta.len());
    }
    let mut total = 0u64;
    for ent in fs::read_dir(path)? {
        let ent = ent?;
        let file_type = ent.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            total += dir_size(&ent.path())?;
        } else if file_type.is_file() {
            total += ent.metadata()?.len();
        }
    }
    Ok(total)
}

fn file_created_at(path: &Path) -> Option<DateTime<Utc>> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok().or_else(|| meta.created().ok())?;
    let duration = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    DateTime::from_timestamp(duration.as_secs() as i64, duration.subsec_nanos())
}

fn rel_path(workdir: &str, path: &Path) -> anyhow::Result<String> {
    let root = fs::canonicalize(workdir)?;
    Ok(path
        .strip_prefix(&root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/"))
}

fn skip_backup_rel(name: &str) -> bool {
    let n = name.trim_end_matches('/');
    matches!(n, "runtime" | ".cocktail/tmp" | ".cocktail/appdata")
        || n.starts_with("runtime/")
        || n.starts_with(".cocktail/tmp/")
        || n.starts_with(".cocktail/appdata/")
}

pub fn copy_instance_tree(
    src: &str,
    dst: &str,
    copy_data: bool,
    skip_logs: bool,
) -> anyhow::Result<u32> {
    let src_root = Path::new(src);
    if !src_root.is_dir() {
        anyhow::bail!("源目录不存在：{src}");
    }
    fs::create_dir_all(dst)?;
    let mut copied = 0u32;
    copy_walk(
        src_root,
        Path::new(dst),
        src_root,
        copy_data,
        skip_logs,
        &mut copied,
        0,
    )?;
    Ok(copied)
}

fn copy_skip(name: &str, copy_data: bool, skip_logs: bool) -> bool {
    let n = name.trim_end_matches('/');
    if matches!(n, ".cocktail/tmp" | ".cocktail/appdata") {
        return true;
    }
    if n.starts_with(".cocktail/tmp/") || n.starts_with(".cocktail/appdata/") {
        return true;
    }
    if skip_logs && (n == "logs" || n.starts_with("logs/")) {
        return true;
    }
    if skip_logs && (n == "crash-reports" || n.starts_with("crash-reports/")) {
        return true;
    }
    if !copy_data {
        if n == "world" || n.starts_with("world/") {
            return true;
        }
        if n.starts_with("world_") {
            return true;
        }
    }
    false
}

fn copy_walk(
    current: &Path,
    dst_root: &Path,
    src_root: &Path,
    copy_data: bool,
    skip_logs: bool,
    copied: &mut u32,
    depth: u32,
) -> anyhow::Result<()> {
    if depth > 32 {
        return Ok(());
    }
    for ent in fs::read_dir(current)? {
        let ent = ent?;
        let path = ent.path();
        if path.is_symlink() {
            continue;
        }
        let rel = path
            .strip_prefix(src_root)?
            .to_string_lossy()
            .replace('\\', "/");
        if copy_skip(&rel, copy_data, skip_logs) {
            continue;
        }
        let target = dst_root.join(path.strip_prefix(src_root)?);
        if path.is_dir() {
            fs::create_dir_all(&target)?;
            copy_walk(
                &path,
                dst_root,
                src_root,
                copy_data,
                skip_logs,
                copied,
                depth + 1,
            )?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&path, &target)?;
            *copied += 1;
        }
    }
    Ok(())
}

pub fn pack_subdir_zip(workdir: &str, relative: &str, dest: &Path) -> anyhow::Result<u64> {
    let root = resolve_in_workdir(workdir, relative)?;
    if !root.is_dir() {
        anyhow::bail!("目录不存在：{relative}");
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    zip_dir(&root, dest)?;
    Ok(fs::metadata(dest)?.len())
}

pub fn extract_zip_into(workdir: &str, relative: &str, bytes: &[u8]) -> anyhow::Result<u32> {
    let dest = resolve_in_workdir(workdir, relative)?;
    fs::create_dir_all(&dest)?;
    let tmp_root = resolve_in_workdir(workdir, ".cocktail/tmp")?;
    let staging = tmp_root.join(format!("world-{}", uuid::Uuid::new_v4()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let tmp_zip = tmp_root.join(format!("world-{}.zip", uuid::Uuid::new_v4()));
    fs::write(&tmp_zip, bytes)?;
    let result = (|| -> anyhow::Result<u32> {
        unzip_archive(&tmp_zip, &staging)?;
        let inner = single_child_dir(&staging)?;
        let files = count_files(&inner)?;
        merge_into(&inner, &dest)?;
        Ok(files)
    })();
    let _ = fs::remove_file(&tmp_zip);
    let _ = fs::remove_dir_all(&staging);
    result
}

pub(crate) fn extract_zip_from_transfer(
    workdir: &str,
    relative: &str,
    transfer: &Path,
) -> anyhow::Result<u32> {
    let transfer = validated_transfer(transfer)?;
    anyhow::ensure!(
        fs::metadata(&transfer)?.len() <= MAX_UPLOAD_BYTES,
        "file too large (>512MiB)"
    );
    extract_zip_into(workdir, relative, &fs::read(transfer)?)
}

fn single_child_dir(root: &Path) -> anyhow::Result<PathBuf> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for ent in fs::read_dir(root)? {
        let path = ent?.path();
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if name == "__MACOSX" || name.starts_with("._") || name == ".DS_Store" {
            continue;
        }
        if path.is_dir() {
            dirs.push(path);
        } else {
            files.push(path);
        }
    }
    if dirs.len() == 1 && files.is_empty() {
        let inner = &dirs[0];
        let has_level = inner.join("level.dat").is_file()
            || inner.join("region").is_dir()
            || inner.join("DIM1").is_dir();
        if has_level {
            return Ok(inner.clone());
        }
    }
    Ok(root.to_path_buf())
}

fn count_files(root: &Path) -> anyhow::Result<u32> {
    let mut n = 0u32;
    fn walk(dir: &Path, n: &mut u32, depth: u32) {
        if depth > 32 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_symlink() {
                continue;
            }
            if p.is_dir() {
                walk(&p, n, depth + 1);
            } else {
                *n += 1;
            }
        }
    }
    walk(root, &mut n, 0);
    Ok(n)
}

fn merge_into(src: &Path, dst: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dst)?;
    let canonical = fs::canonicalize(dst)?;
    merge_into_checked(src, dst, &canonical)
}

fn merge_into_checked(src: &Path, dst: &Path, root: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dst)?;
    for ent in fs::read_dir(src)? {
        let ent = ent?;
        let from = ent.path();
        if from.is_symlink() {
            continue;
        }
        let to = dst.join(ent.file_name());
        if let Ok(meta) = fs::symlink_metadata(&to) {
            anyhow::ensure!(
                !meta.file_type().is_symlink(),
                "destination contains a symbolic link"
            );
            anyhow::ensure!(
                fs::canonicalize(&to)?.starts_with(root),
                "destination escapes world directory"
            );
        }
        if from.is_dir() {
            merge_into_checked(&from, &to, root)?;
        } else {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub fn guess_mc_version(workdir: &str) -> Option<String> {
    if let Some(v) = guess_version_from_properties(workdir) {
        return Some(v);
    }
    if let Some(v) = guess_version_from_jars(workdir) {
        return Some(v);
    }
    guess_version_from_logs(workdir)
}

fn guess_version_from_properties(workdir: &str) -> Option<String> {
    let path = Path::new(workdir).join("server.properties");
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        let line = line.trim();
        if line.starts_with("version=") || line.starts_with("level-name=") {
            continue;
        }
        if let Some(v) = line.strip_prefix("cocktail-mc-version=") {
            let v = v.trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn guess_version_from_jars(workdir: &str) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    let mut roots = vec![PathBuf::from(workdir)];
    roots.push(Path::new(workdir).join("versions"));
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.to_ascii_lowercase().ends_with(".jar") {
                names.push(name);
            }
        }
    }
    for name in names {
        if let Some(v) = extract_semver(&name) {
            return Some(v);
        }
    }
    None
}

fn extract_semver(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !(lower.contains("paper")
        || lower.contains("purpur")
        || lower.contains("folia")
        || lower.contains("leaves")
        || lower.contains("server")
        || lower.contains("vanilla")
        || lower.contains("fabric")
        || lower.contains("forge")
        || lower.contains("quilt"))
    {
        return None;
    }
    let bytes: Vec<char> = name.chars().collect();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut dots = 0;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') {
                if bytes[i] == '.' {
                    dots += 1;
                }
                i += 1;
            }
            let candidate: String = bytes[start..i].iter().collect();
            let candidate = candidate.trim_matches('.').to_string();
            if dots >= 1 && candidate.len() >= 3 && candidate.len() <= 12 {
                return Some(candidate);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn guess_version_from_logs(workdir: &str) -> Option<String> {
    let path = Path::new(workdir).join("logs").join("latest.log");
    let meta = fs::metadata(&path).ok()?;
    if meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(&path).ok()?;
    for line in raw.lines().take(200) {
        if let Some(idx) = line.find("Starting minecraft server version") {
            let tail = &line[idx + "Starting minecraft server version".len()..];
            let v = tail.trim().trim_end_matches(['.', ',', '!']).trim();
            if !v.is_empty() && v.len() <= 24 {
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn write_mc_version_marker(workdir: &str, version: &str) -> anyhow::Result<()> {
    let path = resolve_in_workdir(workdir, "server.properties")?;
    let mut lines: Vec<String> = fs::read_to_string(&path)
        .map(|s| s.lines().map(|l| l.to_string()).collect())
        .unwrap_or_default();
    lines.retain(|l| !l.trim_start().starts_with("cocktail-mc-version="));
    lines.push(format!("cocktail-mc-version={version}"));
    let mut out = lines.join(
        "
",
    );
    out.push('\n');
    write_workdir_bytes(workdir, "server.properties", out.as_bytes())?;
    Ok(())
}

pub fn total_dir_bytes(path: &str) -> u64 {
    let mut total = 0u64;
    fn walk(dir: &Path, total: &mut u64, depth: u32) {
        if depth > 32 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_symlink() {
                continue;
            }
            if p.is_dir() {
                walk(&p, total, depth + 1);
            } else if let Ok(meta) = p.metadata() {
                *total += meta.len();
            }
        }
    }
    walk(Path::new(path), &mut total, 0);
    total
}

/// 内联自 control 端 `util::set_property_file`：写入/更新 .properties 文件中的某个键。
fn set_property_file(workdir: &str, relative: &str, key: &str, value: &str) -> anyhow::Result<()> {
    let path = resolve_in_workdir(workdir, relative)?;
    let mut lines: Vec<String> = if path.exists() {
        fs::read_to_string(&path)?
            .lines()
            .map(|l| l.to_string())
            .collect()
    } else {
        Vec::new()
    };

    let mut found = false;
    for line in &mut lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, _)) = trimmed.split_once('=') {
            if k.trim() == key {
                *line = format!("{key}={value}");
                found = true;
                break;
            }
        }
    }
    if !found {
        lines.push(format!("{key}={value}"));
    }
    write_workdir_bytes(workdir, relative, (lines.join("\n") + "\n").as_bytes())?;
    Ok(())
}
/// 内联自 control 端 `util::write_eula`：写入 eula.txt。
fn write_eula(workdir: &str, accepted: bool) -> anyhow::Result<()> {
    let val = if accepted { "true" } else { "false" };
    let body = format!(
        "# By changing the setting below to TRUE you are indicating your agreement to Mojang EULA.\n\
         # https://aka.ms/MinecraftEULA\n\
         eula={val}\n"
    );
    write_workdir_bytes(workdir, "eula.txt", body.as_bytes())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_aliases_never_delete_instance_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("instance");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("keep.txt"), b"keep").unwrap();
        let root_str = root.to_str().unwrap();
        for alias in ["", ".", "/", "\\", "./", "//.", "/./"] {
            assert!(
                delete_path(root_str, alias).is_err(),
                "root alias {alias:?}"
            );
            assert_eq!(fs::read(root.join("keep.txt")).unwrap(), b"keep");
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_links_and_missing_children_cannot_escape_workdir() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("instance");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(outside.join("missing.txt"), root.join("dangling")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
        assert!(write_file(root.to_str().unwrap(), "dangling", "bad").is_err());
        assert!(write_file(root.to_str().unwrap(), "escape/new/child.txt", "bad").is_err());
        assert!(!outside.join("missing.txt").exists());
        assert!(!outside.join("new").exists());
    }

    /// 备份/恢复函数用相对路径 `data/backups` 与 `data/exports`，测试需要临时
    /// 切换 cwd。Drop 时恢复 cwd 再释放锁（panic 也能还原），避免污染其他用例。
    struct CwdGuard {
        prev: PathBuf,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.prev);
        }
    }

    fn enter_temp() -> (tempfile::TempDir, CwdGuard) {
        let lock = crate::CWD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prev = std::env::current_dir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_current_dir(tmp.path()).unwrap();
        (tmp, CwdGuard { prev, _lock: lock })
    }

    #[test]
    fn default_root_is_per_id() {
        assert_eq!(
            default_instance_root("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
            "data/instances/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        );
    }

    #[test]
    fn workdir_overlap_is_component_aware() {
        // Resolve both relative paths against the same cwd while other tests change it.
        let _guard = crate::CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(workdirs_conflict("data/instances/a", "data/instances/a"));
        assert!(workdirs_conflict(
            "data/instances/a",
            "data/instances/a/world"
        ));
        assert!(!workdirs_conflict("data/instances/a", "data/instances/ab"));
    }

    #[test]
    fn backup_skips_jre_and_tmp() {
        assert!(skip_backup_rel("runtime"));
        assert!(skip_backup_rel("runtime/jre/bin/java.exe"));
        assert!(skip_backup_rel(".cocktail/tmp/x"));
        assert!(!skip_backup_rel("world/level.dat"));
        assert!(!skip_backup_rel("plugins/foo.jar"));
    }

    /// A-09 回归：同秒内连续两次备份（手动 + 计划任务 / 恢复前快照）不得互相覆盖。
    #[test]
    fn backup_ids_are_unique_within_the_same_second() {
        let (tmp, _cwd) = enter_temp();
        let work = tmp.path().join("work");
        fs::create_dir_all(work.join("world")).unwrap();
        fs::write(work.join("world").join("level.dat"), "level").unwrap();

        let first = create_backup("inst", work.to_str().unwrap()).unwrap();
        let second = create_backup("inst", work.to_str().unwrap()).unwrap();

        assert_ne!(first.id, second.id);
        assert_ne!(first.path, second.path);
        let dir = PathBuf::from("data").join("backups").join("inst");
        assert!(dir.join(&first.id).is_file());
        assert!(dir.join(&second.id).is_file());
        assert_eq!(list_backups("inst").unwrap().len(), 2);
    }

    /// 安全回归：backup_id 是 URL 路径参数（axum 会 percent-decode，`%2E%2E%2F`
    /// 可变成 `../`），delete/restore 必须拒绝 `..` 与路径分隔符，不能删/读备份
    /// 目录之外的数据。
    #[test]
    fn backup_ids_cannot_escape_backup_dir() {
        let (tmp, _cwd) = enter_temp();
        fs::create_dir_all("data/backups/attacker").unwrap();
        fs::create_dir_all("data/backups/victim").unwrap();
        fs::write("data/backups/victim/keep.zip", b"keep").unwrap();
        fs::write("data/state.json", b"{}").unwrap();
        let work = tmp.path().join("work");
        fs::create_dir_all(&work).unwrap();

        for bad in [
            "..",
            ".",
            "../victim/keep.zip",
            "..\\victim\\keep.zip",
            "../../state.json",
            "sub/nested.zip",
            "",
        ] {
            let del = delete_backup("attacker", bad);
            assert!(del.is_err(), "delete_backup must reject {bad:?}");
            let restore = restore_backup("attacker", bad, work.to_str().unwrap());
            assert!(restore.is_err(), "restore_backup must reject {bad:?}");
        }
        // 备份目录之外的文件与其它实例的备份必须原样保留。
        assert_eq!(fs::read("data/backups/victim/keep.zip").unwrap(), b"keep");
        assert_eq!(fs::read("data/state.json").unwrap(), b"{}");
        assert!(
            work.read_dir().unwrap().next().is_none(),
            "workdir 不应被写入"
        );

        // 正常备份名仍然可以删除。
        delete_backup("victim", "keep.zip").unwrap();
        assert!(!Path::new("data/backups/victim/keep.zip").exists());
    }

    /// A-02/A-03 回归：恢复先完整解压再替换；损坏备份失败时原 workdir 必须原样保留；
    /// 成功恢复后不残留 staging / pre-restore 临时目录。
    #[test]
    fn restore_keeps_workdir_on_corrupt_backup_and_cleans_up_on_success() {
        let (tmp, _cwd) = enter_temp();
        let work = tmp.path().join("world-instance");
        fs::create_dir_all(work.join("world")).unwrap();
        fs::write(work.join("world").join("level.dat"), "old-level").unwrap();
        fs::write(work.join("server.properties"), "server-port=25565\n").unwrap();
        let bak = create_backup("inst", work.to_str().unwrap()).unwrap();

        // 生成备份后继续修改工作目录（模拟恢复前的新数据）。
        fs::write(work.join("world").join("level.dat"), "changed-level").unwrap();
        fs::write(work.join("extra.txt"), "new-file").unwrap();

        // 损坏的备份（如磁盘写满/截断）：恢复失败，旧目录保持不变。
        let corrupt = PathBuf::from("data")
            .join("backups")
            .join("inst")
            .join("corrupt.zip");
        fs::write(&corrupt, b"not a zip archive").unwrap();
        let err = restore_backup("inst", "corrupt.zip", work.to_str().unwrap()).unwrap_err();
        assert!(format!("{err:#}").contains("备份解压失败"), "{err:#}");
        assert_eq!(
            fs::read_to_string(work.join("world").join("level.dat")).unwrap(),
            "changed-level"
        );
        assert_eq!(
            fs::read_to_string(work.join("extra.txt")).unwrap(),
            "new-file"
        );

        // 正常恢复：内容回到备份时刻。
        restore_backup("inst", &bak.id, work.to_str().unwrap()).unwrap();
        assert_eq!(
            fs::read_to_string(work.join("world").join("level.dat")).unwrap(),
            "old-level"
        );
        assert!(!work.join("extra.txt").exists());
        let leftovers: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| {
                n.starts_with(".cocktail-restore-") || n.starts_with(".world-instance-pre-restore-")
            })
            .collect();
        assert!(leftovers.is_empty(), "leftover temp dirs: {leftovers:?}");
    }
    #[cfg(unix)]
    #[test]
    fn backup_skips_symlinks_outside_workdir() {
        let (tmp, _cwd) = enter_temp();
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, b"host-secret").unwrap();
        let work = tmp.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("keep.txt"), b"keep").unwrap();
        std::os::unix::fs::symlink(&outside, work.join("leak.txt")).unwrap();
        let outside_dir = tmp.path().join("outside-dir");
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("secret.txt"), b"host-secret").unwrap();
        std::os::unix::fs::symlink(&outside_dir, work.join("leakdir")).unwrap();
        let bak = create_backup("inst", work.to_str().unwrap()).unwrap();
        let zip_path = PathBuf::from("data")
            .join("backups")
            .join("inst")
            .join(&bak.id);
        let mut archive = ZipArchive::new(File::open(zip_path).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .filter_map(|i| {
                archive
                    .by_index(i)
                    .ok()
                    .map(|file| file.name().unwrap_or_default().to_string())
            })
            .collect();
        assert!(names.contains(&"keep.txt".to_string()));
        assert!(
            !names
                .iter()
                .any(|name| name == "leak.txt" || name.starts_with("leakdir/"))
        );
    }
    #[cfg(unix)]
    #[test]
    fn seed_files_refuse_symlinked_config_outside_workdir() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.conf");
        fs::write(&outside, b"host-only\n").unwrap();
        let work = tmp.path().join("work");
        fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&outside, work.join("server.properties")).unwrap();
        assert!(ensure_seed_files(work.to_str().unwrap(), 25565, true).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"host-only\n");

        let work2 = tmp.path().join("work2");
        fs::create_dir_all(&work2).unwrap();
        let outside_eula = tmp.path().join("outside-eula.txt");
        fs::write(&outside_eula, b"keep").unwrap();
        std::os::unix::fs::symlink(&outside_eula, work2.join("eula.txt")).unwrap();
        assert!(ensure_seed_files(work2.to_str().unwrap(), 25565, true).is_err());
        assert_eq!(fs::read(&outside_eula).unwrap(), b"keep");
    }
}
