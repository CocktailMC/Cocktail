//! Every executable pins the release key at compile time. Verify the whole
//! installation before opening data, accepting requests or launching children.
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use ring::{digest, signature};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const PUBLIC_KEY: Option<&str> = option_env!("COCKTAIL_SIGNING_PUBLIC_KEY");
const ROLES: [&str; 4] = [
    "cocktail-control",
    "cocktail-init",
    "cocktail-runtime",
    "cocktail-agent",
];
const MAX_MANIFEST: u64 = 4 * 1024 * 1024;
static BUNDLE: OnceLock<Bundle> = OnceLock::new();

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    files: BTreeMap<String, String>,
}

pub struct Bundle {
    manifest_id: String,
    root: PathBuf,
    web: PathBuf,
    files: BTreeMap<String, String>,
    // Serve/load exactly the bytes checked, even if a deployment is replaced.
    assets: BTreeMap<String, Bytes>,
}

fn native(role: &str) -> String {
    format!("{role}{}", std::env::consts::EXE_SUFFIX)
}

fn metadata(path: &Path) -> Result<fs::Metadata> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("检查组件 {}", path.display()))?;
    ensure!(!meta.is_symlink(), "拒绝符号链接 {}", path.display());
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "拒绝重解析点 {}",
            path.display()
        );
    }
    Ok(meta)
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let meta = metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "组件类型或大小错误 {}",
        path.display()
    );
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == meta.len(),
        "组件读取异常 {}",
        path.display()
    );
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn check_binary(path: &Path, expected: &str) -> Result<()> {
    let meta = metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() > 0,
        "组件无效 {}",
        path.display()
    );
    let mut file = File::open(path)?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut block = [0; 64 * 1024];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    ensure!(
        hex(hash.finish().as_ref()) == expected,
        "组件摘要不匹配 {}",
        path.display()
    );
    Ok(())
}

fn check_host(root: &Path, key: &[u8]) -> Result<()> {
    let path = root.join(native("cocktail-host"));
    if !exists(&path)? {
        // Only the Go installer creates a managed host and records its hash.
        let marker = root.join(".cocktail-install.json");
        if exists(&marker)? {
            let record: serde_json::Value = serde_json::from_slice(&bounded(&marker, 8 << 20)?)?;
            ensure!(record.get("files").is_none(), "缺少服务宿主");
        }
        return Ok(());
    }
    let bytes = bounded(&path, 128 << 20)?;
    ensure!(bytes.len() > 64, "服务宿主签名缺失");
    let (program, sig) = bytes.split_at(bytes.len() - 64);
    let hash = digest::digest(&digest::SHA256, program);
    let message = format!("cocktail-installer-v1:{}", hex(hash.as_ref()));
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(message.as_bytes(), sig)
        .map_err(|_| anyhow::anyhow!("服务宿主签名无效"))
}

fn collect(dir: &Path, prefix: &str, paths: &mut BTreeMap<String, PathBuf>) -> Result<()> {
    ensure!(metadata(dir)?.is_dir(), "组件目录无效 {}", dir.display());
    ensure!(
        prefix.len() < 1024 && prefix.split('/').count() <= 48,
        "组件目录过深"
    );
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("非 UTF-8 文件名"))?;
        ensure!(
            !name.contains(['\\', ':']) && !name.chars().any(char::is_control),
            "非法文件名"
        );
        let path = entry.path();
        let key = format!("{prefix}/{name}");
        let meta = metadata(&path)?;
        if meta.is_dir() {
            collect(&path, &key, paths)?;
        } else {
            ensure!(
                meta.is_file() && paths.insert(key, path).is_none(),
                "组件无效或重复"
            );
        }
    }
    Ok(())
}

fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn check_override(name: &str, expected: &Path) -> Result<()> {
    if let Some(value) = std::env::var_os(name).filter(|v| !v.is_empty()) {
        ensure!(
            fs::canonicalize(value).with_context(|| name.to_string())?
                == fs::canonicalize(expected)?,
            "{name} 指向签名包以外的位置"
        );
    }
    Ok(())
}

impl Bundle {
    fn verify(root: &Path, key: &[u8]) -> Result<Self> {
        let raw = bounded(&root.join("cocktail.manifest.json"), MAX_MANIFEST)?;
        let sig = bounded(&root.join("cocktail.manifest.sig"), 64)?;
        signature::UnparsedPublicKey::new(&signature::ED25519, key)
            .verify(&raw, &sig)
            .map_err(|_| anyhow::anyhow!("Ed25519 发布签名无效"))?;
        let manifest: Manifest = serde_json::from_slice(&raw)?;
        ensure!(manifest.format == "cocktail-bundle-v1", "签名清单版本错误");
        check_host(root, key)?;
        let manifest_id = hex(digest::digest(&digest::SHA256, &raw).as_ref());
        let mut required = BTreeSet::new();
        for role in ROLES {
            let name = native(role);
            let digest = manifest
                .files
                .get(&name)
                .with_context(|| format!("未签名组件 {name}"))?;
            check_binary(&root.join(&name), digest)?;
            required.insert(name);
        }
        let mut web = root.join("web");
        if !exists(&web)? && root.file_name().is_some_and(|n| n == "bin") {
            web = root
                .parent()
                .context("缺少安装根目录")?
                .join("share/cocktail/web");
        }
        let mut paths = BTreeMap::new();
        collect(&web, "web", &mut paths)?;
        ensure!(
            paths.contains_key("web/index.html"),
            "缺少管理端 web/index.html"
        );
        let plugins = root.join("plugins");
        if exists(&plugins)? {
            collect(&plugins, "plugins", &mut paths)?;
            for dir in fs::read_dir(&plugins)? {
                let dir = dir?;
                let name = dir.file_name();
                let prefix = format!("plugins/{}/", name.to_string_lossy());
                ensure!(
                    paths.contains_key(&(prefix.clone() + "plugin.json"))
                        && paths.contains_key(&(prefix.clone() + "plugin.wasm")),
                    "插件不完整 {prefix}"
                );
            }
        }
        let mut assets = BTreeMap::new();
        let mut remaining = 512 * 1024 * 1024;
        for (name, path) in paths {
            let expected = manifest
                .files
                .get(&name)
                .with_context(|| format!("未签名文件 {name}"))?;
            let bytes = bounded(&path, remaining)?;
            remaining -= bytes.len() as u64;
            ensure!(
                hex(digest::digest(&digest::SHA256, &bytes).as_ref()) == *expected,
                "组件摘要不匹配 {name}"
            );
            required.insert(name.clone());
            assets.insert(name, Bytes::from(bytes));
        }
        for name in manifest.files.keys() {
            ensure!(required.contains(name), "缺少签名组件 {name}");
        }
        ensure!(!assets["web/index.html"].is_empty(), "管理端入口为空");
        Ok(Self {
            manifest_id,
            root: root.to_owned(),
            web,
            files: manifest.files,
            assets,
        })
    }

    pub fn manifest_id(&self) -> &str {
        &self.manifest_id
    }

    pub fn program(&self, role: &str) -> Result<PathBuf> {
        ensure!(ROLES.contains(&role), "未知组件 {role}");
        let name = native(role);
        let path = self.root.join(&name);
        check_binary(&path, &self.files[&name])?;
        Ok(path)
    }

    pub fn web(&self, path: &str) -> Option<Bytes> {
        self.assets.get(&format!("web/{path}")).cloned()
    }

    pub fn plugins(&self) -> impl Iterator<Item = (PathBuf, Bytes, Bytes)> + '_ {
        self.assets.iter().filter_map(|(path, json)| {
            let dir = path
                .strip_prefix("plugins/")?
                .strip_suffix("/plugin.json")?;
            if dir.contains('/') {
                return None;
            }
            Some((
                self.root.join("plugins").join(dir),
                json.clone(),
                self.assets[&format!("plugins/{dir}/plugin.wasm")].clone(),
            ))
        })
    }

    pub fn check_paths(&self) -> Result<()> {
        if let Some((bytes, name)) = crate::sevenz::EMBEDDED {
            let cache = crate::paths::data_dir().join("runtime/7z").join(name);
            ensure!(
                !exists(&cache)? || crate::sevenz::matches_embedded(&cache, bytes),
                "7z 组件与签名内容不一致 {}",
                cache.display()
            );
        }
        check_override("COCKTAIL_WEB_ROOT", &self.web)?;
        check_override("COCKTAIL_PLUGIN_DIR", &self.root.join("plugins"))?;
        check_override(
            "COCKTAIL_INIT_PATH",
            &self.root.join(native("cocktail-init")),
        )?;
        check_override(
            "COCKTAIL_RUNTIME_PATH",
            &self.root.join(native("cocktail-runtime")),
        )?;
        // The legacy extensions directory may still contain mutable per-plugin
        // data. Never accept executable plugins there.
        let old = crate::paths::data_dir().join("extensions");
        if exists(&old)? {
            ensure!(metadata(&old)?.is_dir(), "扩展目录异常");
            for item in fs::read_dir(&old)? {
                let dir = item?.path();
                ensure!(
                    !dir.ends_with("plugin.json") && dir.extension().is_none_or(|e| e != "wasm"),
                    "发现未签名扩展 {}",
                    dir.display()
                );
                if metadata(&dir)?.is_dir() {
                    for file in fs::read_dir(&dir)? {
                        let path = file?.path();
                        ensure!(
                            !path.ends_with("plugin.json")
                                && path.extension().is_none_or(|e| e != "wasm"),
                            "发现未签名扩展 {}",
                            path.display()
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

pub fn bundle() -> Result<&'static Bundle> {
    BUNDLE.get().context("尚未验证组件签名")
}

fn startup(role: &str) -> Result<Bundle> {
    let encoded = PUBLIC_KEY.context("构建时未固定 COCKTAIL_SIGNING_PUBLIC_KEY")?;
    ensure!(encoded.len() == 64 && encoded.is_ascii(), "构建公钥无效");
    let mut key = [0; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&encoded[index * 2..index * 2 + 2], 16)?;
    }
    let exe = std::env::current_exe()?;
    ensure!(
        exe.file_name() == Some(std::ffi::OsStr::new(&native(role))),
        "组件名称与身份不一致"
    );
    let bundle = Bundle::verify(exe.parent().context("组件目录无效")?, &key)?;
    bundle.check_paths()?;
    Ok(bundle)
}

pub fn enforce(role: &str) {
    match startup(role) {
        Ok(verified) => {
            if std::env::args_os().nth(1).as_deref()
                == Some(std::ffi::OsStr::new("--verify-components"))
            {
                println!("Cocktail: verified {} signed files", verified.files.len());
                std::process::exit(0);
            }
            if BUNDLE.set(verified).is_err() {
                std::process::exit(78);
            }
        }
        Err(e) => {
            eprintln!("Cocktail: 组件验签失败，拒绝启动 {role}: {e:#}");
            std::process::exit(78);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn only_the_complete_signed_set_can_run() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        fs::create_dir(root.join("web"))?;
        fs::create_dir_all(root.join("plugins/one"))?;
        let mut files = BTreeMap::new();
        for name in ROLES.map(native).into_iter().chain([
            "web/index.html".into(),
            "plugins/one/plugin.json".into(),
            "plugins/one/plugin.wasm".into(),
        ]) {
            fs::write(root.join(&name), &name)?;
            files.insert(
                name.clone(),
                hex(digest::digest(&digest::SHA256, name.as_bytes()).as_ref()),
            );
        }
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap();
        let key = pair.public_key().as_ref();
        let raw =
            serde_json::to_vec(&serde_json::json!({"format":"cocktail-bundle-v1","files":files}))?;
        fs::write(root.join("cocktail.manifest.json"), &raw)?;
        let sig = root.join("cocktail.manifest.sig");
        fs::write(&sig, pair.sign(&raw))?;
        let bundle = Bundle::verify(root, key)?;
        assert!(Bundle::verify(root, &[0; 32]).is_err());
        for name in files.keys() {
            fs::remove_file(root.join(name))?;
            assert!(Bundle::verify(root, key).is_err());
            fs::write(root.join(name), b"modified")?;
            assert!(Bundle::verify(root, key).is_err());
            if name == &native("cocktail-init") {
                assert!(bundle.program("cocktail-init").is_err());
            }
            fs::write(root.join(name), name)?;
        }
        fs::write(root.join("web/extra.js"), b"extra")?;
        assert!(Bundle::verify(root, key).is_err());
        fs::remove_file(root.join("web/extra.js"))?;
        Bundle::verify(root, key)?;
        fs::write(&sig, [0u8; 64])?;
        assert!(Bundle::verify(root, key).is_err());
        Ok(())
    }
}
