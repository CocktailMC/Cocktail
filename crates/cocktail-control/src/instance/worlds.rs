use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::Serialize;

use super::files;
use super::model::BackupInfo;

#[derive(Debug, Serialize)]
pub struct WorldInfo {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

pub fn list_worlds(workdir: &str) -> anyhow::Result<Vec<WorldInfo>> {
    let root = PathBuf::from(workdir);
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for ent in fs::read_dir(&root)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = ent.file_name().into_string() else {
            continue;
        };

        if validate_world_name(&name).is_err() {
            continue;
        }
        let path = ent.path();
        if !plain_directory(&ent.metadata()?) || !has_world_data(&path) {
            continue;
        }
        out.push(WorldInfo {
            name: name.clone(),
            path: name,
            size_bytes: dir_size(&path).unwrap_or(0),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// 世界名必须是 workdir 下的**单个普通路径组件**。
///
/// 仅检查 `..`/`/`/`\` 不够：Windows 上 `C:foo` 是 drive-relative 路径，
/// `PathBuf::from(workdir).join("C:foo")` 会丢弃 workdir 直接变成 `C:foo`
/// （`C:` 同理），从而让 reset/import/export 逃出实例目录。这里额外拒绝 `:`
/// 以及 Windows 保留设备名，并用 `components()` 保证没有盘符/根/多段路径。
fn validate_world_name(world: &str) -> anyhow::Result<()> {
    if world.is_empty()
        || world == "."
        || world == ".."
        || world.contains('/')
        || world.contains('\\')
        || world.contains(':')
        || world.starts_with('.')
        || world.ends_with(['.', ' '])
        || matches!(
            world.to_ascii_lowercase().as_str(),
            "plugins"
                | "mods"
                | "libraries"
                | "versions"
                | "logs"
                | "cache"
                | "config"
                | "runtime"
                | "crash-reports"
                | "backups"
                | "exports"
        )
    {
        anyhow::bail!("invalid world name");
    }
    let mut comps = Path::new(world).components();
    let single_normal = matches!(
        (comps.next(), comps.next()),
        (Some(std::path::Component::Normal(part)), None) if part.to_str() == Some(world)
    );
    if !single_normal {
        anyhow::bail!("invalid world name");
    }
    #[cfg(windows)]
    {
        // Windows 保留设备名（CON/NUL/COM1…）不能作为普通目录名。
        let base = world
            .split('.')
            .next()
            .unwrap_or(world)
            .trim_end_matches(' ');
        let upper = base.to_ascii_uppercase();
        let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (upper.len() == 4
                && (upper.starts_with("COM") || upper.starts_with("LPT"))
                && upper.as_bytes()[3].is_ascii_digit());
        if reserved {
            anyhow::bail!("invalid world name");
        }
    }
    Ok(())
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn plain_directory(meta: &fs::Metadata) -> bool {
    meta.is_dir() && !is_link(meta)
}

fn has_world_data(path: &Path) -> bool {
    fs::symlink_metadata(path.join("level.dat")).is_ok_and(|m| m.is_file() && !is_link(&m))
        || ["region", "DIM-1", "DIM1"]
            .iter()
            .any(|dir| fs::symlink_metadata(path.join(dir)).is_ok_and(|m| plain_directory(&m)))
}

/// A world endpoint may only modify a world directory, never another instance folder.
pub(crate) fn validate_world_target(
    workdir: &str,
    world: &str,
    must_exist: bool,
) -> anyhow::Result<()> {
    validate_world_name(world)?;
    let path = PathBuf::from(workdir).join(world);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            anyhow::ensure!(
                plain_directory(&meta) && has_world_data(&path),
                "not a world directory"
            );
            let root = fs::canonicalize(workdir)?;
            let canonical = fs::canonicalize(&path)?;
            anyhow::ensure!(
                canonical.parent() == Some(root.as_path()),
                "world directory escapes workdir"
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must_exist => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => anyhow::bail!("world not found"),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

pub fn reset_world(workdir: &str, world: &str) -> anyhow::Result<()> {
    validate_world_target(workdir, world, true)?;
    let path = PathBuf::from(workdir).join(world);
    // A directory name or empty region folder alone is insufficient for deletion.
    anyhow::ensure!(
        fs::symlink_metadata(path.join("level.dat"))
            .is_ok_and(|m| m.is_file() && !is_link(&m) && m.len() > 0),
        "reset requires a non-empty, regular level.dat"
    );
    fs::remove_dir_all(&path)?;
    Ok(())
}

/// 导出世界到 `data/exports/<instance_id>/<world>-<stamp>-<rand>.zip`。
///
/// 与世界下载共用独立导出目录（不落 `data/backups`，不会出现在备份列表里、
/// 也不会被 `prune_backups` 误删）；24h 清理由 `prune_old_exports` 负责。
/// 返回的 `id` 即磁盘上的文件名，`path` 即该导出文件路径。
pub async fn export_world(
    workdir: &str,
    world: &str,
    exports_dir: &Path,
) -> anyhow::Result<BackupInfo> {
    validate_world_target(workdir, world, true)?;
    let src = PathBuf::from(workdir).join(world);
    if !src.is_dir() {
        anyhow::bail!("world not found");
    }
    fs::create_dir_all(exports_dir)?;
    prune_old_exports(exports_dir, EXPORT_TTL);

    let safe: String = world
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let filename = format!("{safe}-{stamp}-{}.zip", &suffix[..8]);
    let dest = exports_dir.join(&filename);
    files::pack_subdir_zip(workdir, world, &dest).await?;
    let size = fs::metadata(&dest)?.len();
    Ok(BackupInfo {
        id: filename,
        created_at: Utc::now(),
        path: dest.to_string_lossy().replace('\\', "/"),
        size_bytes: size,
    })
}

/// 导出的临时文件保留时长。
pub const EXPORT_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// 清理导出目录中超过 `ttl` 的历史文件（best-effort，只清文件，不递归）。
pub fn prune_old_exports(dir: &Path, ttl: std::time::Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(ttl)
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    for ent in entries.flatten() {
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if meta.is_file() && meta.modified().is_ok_and(|m| m < cutoff) {
            let _ = fs::remove_file(ent.path());
        }
    }
}

pub async fn import_world(workdir: &str, world: &str, zip_bytes: &[u8]) -> anyhow::Result<()> {
    validate_world_target(workdir, world, false)?;
    let work = PathBuf::from(workdir);
    let dest = work.join(world);
    let nonce = uuid::Uuid::new_v4();
    let tmp_root = files::resolve_in_workdir(workdir, ".cocktail/tmp").await?;
    fs::create_dir_all(&tmp_root)?;
    let tmp_zip = tmp_root.join(format!("import-{nonce}.zip"));
    let extract_to = tmp_root.join(format!("import-world-{nonce}"));
    let cleanup = |zip: &Path, dir: &Path| {
        let _ = fs::remove_file(zip);
        let _ = fs::remove_dir_all(dir);
    };
    let finish_err = |zip: &Path, dir: &Path, err: anyhow::Error| -> anyhow::Error {
        cleanup(zip, dir);
        err
    };

    // 1) 先完整解压到临时目录；此阶段失败不影响现有世界（旧实现先 remove_dir_all
    //    再解压，损坏的 zip 会直接丢掉原世界）。
    fs::write(&tmp_zip, zip_bytes)?;
    if let Err(e) = files::unzip_archive(&tmp_zip, &extract_to).await {
        return Err(finish_err(
            &tmp_zip,
            &extract_to,
            anyhow::anyhow!("导入包解压失败，原世界未改动：{e:#}"),
        ));
    }
    let entries: Vec<_> = match fs::read_dir(&extract_to) {
        Ok(iter) => iter.filter_map(|e| e.ok()).collect(),
        Err(e) => return Err(finish_err(&tmp_zip, &extract_to, e.into())),
    };
    // 常见 zip 包一层 world/：只取那一个子目录作为新世界内容。
    let staged = if entries.len() == 1 && entries[0].path().is_dir() {
        entries[0].path()
    } else {
        extract_to.clone()
    };
    if !has_world_data(&staged) {
        return Err(finish_err(
            &tmp_zip,
            &extract_to,
            anyhow::anyhow!("archive does not contain world data"),
        ));
    }

    // 2) 原子替换：旧世界先改名为 pre-import 快照；换入失败则回滚，旧世界仍在。
    let old = work.join(format!(".{world}-pre-import-{nonce}"));
    let had_old = dest.exists();
    if had_old {
        if let Err(e) = fs::rename(&dest, &old) {
            return Err(finish_err(
                &tmp_zip,
                &extract_to,
                anyhow::anyhow!("无法移走旧世界目录，导入已取消：{e}"),
            ));
        }
    }
    if let Err(e) = fs::rename(&staged, &dest) {
        if had_old {
            let _ = fs::rename(&old, &dest);
        }
        return Err(finish_err(
            &tmp_zip,
            &extract_to,
            anyhow::anyhow!("导入失败，旧世界已保留：{e}"),
        ));
    }
    cleanup(&tmp_zip, &extract_to);
    if had_old {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

fn dir_size(path: &Path) -> anyhow::Result<u64> {
    let mut total = 0u64;
    let mut pending = vec![path.to_owned()];
    while let Some(dir) = pending.pop() {
        for ent in fs::read_dir(dir)? {
            let ent = ent?;
            let meta = ent.metadata()?;
            if plain_directory(&meta) {
                pending.push(ent.path());
            } else if meta.is_file() && !is_link(&meta) {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_endpoints_reject_non_world_and_protected_directories() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["plugins", "config", "runtime", "ordinary-directory"] {
            let path = tmp.path().join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("keep.txt"), b"keep").unwrap();
            assert!(reset_world(tmp.path().to_str().unwrap(), name).is_err());
            assert!(validate_world_target(tmp.path().to_str().unwrap(), name, false).is_err());
            assert_eq!(fs::read(path.join("keep.txt")).unwrap(), b"keep");
        }
        assert!(
            validate_world_target(tmp.path().to_str().unwrap(), "new-custom-world", false).is_ok()
        );
    }
    #[test]
    fn reset_requires_real_world_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().to_str().unwrap();
        for name in ["world", "world_archive", "custom"] {
            let dir = tmp.path().join(name);
            fs::create_dir_all(dir.join("region")).unwrap();
            fs::write(dir.join("keep.txt"), "keep").unwrap();
            assert!(reset_world(work, name).is_err());
            fs::write(dir.join("level.dat"), "").unwrap();
            assert!(reset_world(work, name).is_err());
            assert!(dir.join("keep.txt").exists());
            fs::write(dir.join("level.dat"), "save").unwrap();
            reset_world(work, name).unwrap();
            assert!(!dir.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_world_markers_are_not_followed() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().to_str().unwrap();
        let dir = tmp.path().join("world");
        fs::create_dir(&dir).unwrap();
        fs::write(tmp.path().join("keep"), "keep").unwrap();
        symlink("../keep", dir.join("level.dat")).unwrap();
        symlink(".", dir.join("region")).unwrap();
        assert!(list_worlds(work).unwrap().is_empty());
        assert!(reset_world(work, "world").is_err());
        assert_eq!(dir_size(&dir).unwrap(), 0);
    }

    use std::io::Write;

    fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, body) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(body.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        out.into_inner()
    }

    /// 数据完整性回归：导入世界不得先删旧世界再解压。
    /// 损坏的 zip 失败后原世界必须原样保留；正常 zip 则整体替换且无临时目录残留。
    #[tokio::test]
    async fn import_world_keeps_old_world_on_bad_zip_and_replaces_atomically() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("instance");
        fs::create_dir_all(work.join("world")).unwrap();
        fs::write(work.join("world").join("level.dat"), "old-level").unwrap();
        fs::write(work.join("world").join("keep.txt"), "old-only").unwrap();
        let workdir = work.to_str().unwrap();

        // 损坏 zip：失败且旧世界不变。
        let err = import_world(workdir, "world", b"not a zip")
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("导入包解压失败"), "{err:#}");
        assert_eq!(
            fs::read_to_string(work.join("world").join("level.dat")).unwrap(),
            "old-level"
        );
        assert!(work.join("world").join("keep.txt").exists());

        // 正常 zip（常见包一层 world/）：整体替换，旧文件不残留。
        let zip = zip_of(&[
            ("world/level.dat", "new-level"),
            ("world/region/r.0.0.mca", "region"),
        ]);
        import_world(workdir, "world", &zip).await.unwrap();
        assert_eq!(
            fs::read_to_string(work.join("world").join("level.dat")).unwrap(),
            "new-level"
        );
        assert!(work.join("world").join("region").join("r.0.0.mca").exists());
        assert!(!work.join("world").join("keep.txt").exists());

        // 无外层目录的 zip 也支持。
        let zip = zip_of(&[("level.dat", "root-level")]);
        import_world(workdir, "world", &zip).await.unwrap();
        assert_eq!(
            fs::read_to_string(work.join("world").join("level.dat")).unwrap(),
            "root-level"
        );

        // pre-import / staging / 临时 zip 均无残留。
        let leftovers: Vec<String> = fs::read_dir(&work)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("pre-import") || n.starts_with(".import-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let tmp_leftovers: Vec<String> = fs::read_dir(work.join(".cocktail").join("tmp"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(tmp_leftovers.is_empty(), "{tmp_leftovers:?}");
    }

    /// 导出回归：POST /worlds/{world}/export 必须落到独立 data/exports 目录
    /// （不再写 data/backups），返回的 id 与磁盘文件名一致，24h 清理生效。
    #[tokio::test]
    async fn export_world_writes_exports_dir_with_matching_id_and_prunes_old() {
        use std::time::{Duration, SystemTime};

        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("instance");
        fs::create_dir_all(work.join("world").join("region")).unwrap();
        fs::write(work.join("world").join("level.dat"), "level").unwrap();
        fs::write(work.join("world").join("region").join("r.0.0.mca"), "r").unwrap();
        let exports = tmp.path().join("exports");
        fs::create_dir_all(&exports).unwrap();

        // 预置一个超过 24h 的旧导出文件；本次导出应把它清理掉。
        let old = exports.join("world-old.zip");
        fs::write(&old, b"old").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(25 * 3600);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        let bak = export_world(work.to_str().unwrap(), "world", &exports)
            .await
            .unwrap();

        // 返回的 id 即磁盘上的文件名，path 指向导出目录下的同一文件。
        assert_eq!(
            Path::new(&bak.path).file_name().and_then(|n| n.to_str()),
            Some(bak.id.as_str())
        );
        assert_eq!(Path::new(&bak.path).parent(), Some(exports.as_path()));
        assert!(exports.join(&bak.id).is_file());
        assert!(bak.size_bytes > 0);
        assert!(!old.exists(), "stale export should be pruned");

        // zip 内容是世界内容本身（无外层 world/ 目录），与下载路径一致。
        let mut archive =
            zip::ZipArchive::new(fs::File::open(exports.join(&bak.id)).unwrap()).unwrap();
        assert!(archive.by_name("level.dat").is_ok());
        assert!(archive.by_name("region/r.0.0.mca").is_ok());

        // 不应再往 data/backups 下写任何东西。
        assert!(!work.parent().unwrap().join("data").join("backups").exists());
    }

    /// 安全回归：世界名必须是单个普通组件；Windows drive-relative（`C:foo`/`C:`）
    /// 与路径穿越名在 reset/import/export 三个入口都必须被拒绝，不能逃出 workdir。
    #[tokio::test]
    async fn world_names_reject_escape_attempts() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("instance");
        fs::create_dir_all(work.join("world")).unwrap();
        fs::write(work.join("world").join("level.dat"), "keep").unwrap();
        let exports = tmp.path().join("exports");

        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:foo",
            "C:",
            "c:\\evil",
            "/abs",
            "../escape",
            "world/sub",
        ] {
            assert!(
                validate_world_name(bad).is_err(),
                "validate must reject {bad:?}"
            );
            assert!(
                reset_world(work.to_str().unwrap(), bad).is_err(),
                "reset must reject {bad:?}"
            );
            assert!(
                export_world(work.to_str().unwrap(), bad, &exports)
                    .await
                    .is_err(),
                "export must reject {bad:?}"
            );
            assert!(
                import_world(work.to_str().unwrap(), bad, b"zip")
                    .await
                    .is_err(),
                "import must reject {bad:?}"
            );
        }
        // 合法世界名仍然可用；受保护的世界目录与导出目录未被误伤。
        assert!(validate_world_name("world").is_ok());
        assert!(validate_world_name("world_nether").is_ok());
        assert!(validate_world_name("my world").is_ok());
        assert!(work.join("world").join("level.dat").exists());
        assert!(!exports.exists());
    }
}
