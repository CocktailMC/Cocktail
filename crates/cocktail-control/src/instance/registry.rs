use std::path::PathBuf;

use chrono::{Duration, Utc};
use serde_json::json;
use uuid::Uuid;

use crate::cluster;
use crate::db::TryConn;
use crate::proto::{AgentDown, ApplyInstance, InstanceManifest, manifest_from_instance};
use crate::state::AppState;
use crate::util;

use super::files;
use super::model::{
    BackupInfo, BulkActionRequest, BulkActionResult, BulkFailure, CloneInstanceRequest,
    CommandRequest, CreateInstanceRequest, CreateScheduleRequest, EulaRequest, FileContent,
    FileEntry, FleetSummary, GroupCount, Instance, InstanceEvent, InstanceSpec, InstanceStatus,
    InstanceView, LogLine, PlayerInfo, PluginInfo, PreflightReport, PropertyEntry, RestorePreview,
    RuntimeCount, RuntimeKind, Schedule, ScheduleKind, UpdateInstanceRequest, VersionCompare,
    is_local_node,
};

use super::process::{self, StopMode};
const MAX_SCHEDULE_SECS: u64 = 366 * 24 * 3600;

pub async fn list_instances(state: &AppState) -> Vec<InstanceView> {
    let guard = state.instances.read().await;
    let mut list: Vec<_> = guard.values().map(|i| i.public_view()).collect();
    list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    list
}

pub async fn get_instance(state: &AppState, id: &str) -> Option<InstanceView> {
    state
        .instances
        .read()
        .await
        .get(id)
        .map(|i| i.public_view())
}

pub async fn create_instance(
    state: &AppState,
    req: CreateInstanceRequest,
) -> anyhow::Result<InstanceView> {
    let _placement = state.placement_lock.lock().await;
    let node_id = req
        .node_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "local".into());
    if !cluster::node_exists(state, &node_id).await {
        anyhow::bail!("节点不存在：{node_id}");
    }
    ensure_port_free(state, req.port, &node_id, None).await?;

    let id = Uuid::new_v4().to_string();
    let workdir = req
        .workdir
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| files::default_instance_root(&id));
    ensure_exclusive_workdir(state, &workdir, None).await?;

    if is_local_node(&node_id) {
        files::ensure_seed_files(&workdir, req.port, req.eula_accepted).await?;
    }

    let docker_image = match req.runtime {
        RuntimeKind::Docker | RuntimeKind::Podman => Some(
            req.docker_image
                .unwrap_or_else(|| "eclipse-temurin:21-jre".into()),
        ),
        RuntimeKind::Process => req.docker_image,
    };

    let spec = InstanceSpec {
        name: req.name,
        workdir,
        command: req.command,
        args: req.args,
        memory_mib: req.memory_mib,
        core: req.core,
        port: req.port,
        auto_restart: req.auto_restart,
        eula_accepted: req.eula_accepted,
        webhook_url: req.webhook_url,
        runtime: req.runtime,
        docker_image,
        cpu_limit: req.cpu_limit,
        tags: req.tags,
        group: req.group,
        node_id,
        desired_running: false,
        backup_keep: req.backup_keep.unwrap_or(7).clamp(1, 90),
        backup_hour: req.backup_hour.filter(|h| *h <= 23),
        java_major: req.java_major.filter(|m| *m >= 8),
        mc_version: None,
    };

    let instance = Instance::with_id(id.clone(), spec);
    let view = instance.public_view();

    state.insert_instance(instance).await?;
    state.publish(InstanceEvent::StatusChanged {
        instance_id: id.clone(),
        status: InstanceStatus::Created,
        at: view.updated_at,
    });
    let _ = crate::netops::try_apply(state).await;
    util::audit(
        "instance.create",
        Some(&id),
        json!({ "name": view.spec.name }),
        "api",
    );

    Ok(view)
}

pub async fn update_instance(
    state: &crate::state::SharedState,
    id: &str,
    req: UpdateInstanceRequest,
) -> anyhow::Result<InstanceView> {
    run_instance_mutation(state, id, move |state, id| async move {
        update_instance_locked(&state, &id, req).await
    })
    .await
}

async fn update_instance_locked(
    state: &AppState,
    id: &str,
    req: UpdateInstanceRequest,
) -> anyhow::Result<InstanceView> {
    let _placement = state.placement_lock.lock().await;
    let current = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    ensure_exclusive_workdir(state, &current.spec.workdir, Some(id)).await?;
    let target_node = req
        .node_id
        .as_deref()
        .filter(|node| !node.is_empty())
        .unwrap_or_else(|| {
            if req.node_id.is_some() {
                "local"
            } else {
                &current.spec.node_id
            }
        });
    if !cluster::node_exists(state, target_node).await {
        anyhow::bail!("节点不存在：{target_node}");
    }
    let node_changed = target_node != current.spec.node_id
        && !(is_local_node(target_node) && is_local_node(&current.spec.node_id));
    if node_changed {
        anyhow::ensure!(
            !matches!(
                current.status,
                InstanceStatus::Running | InstanceStatus::Starting | InstanceStatus::Stopping
            ),
            "stop the instance before moving it to another node"
        );
    }
    if req.port.is_some() || node_changed {
        ensure_port_free(
            state,
            req.port.unwrap_or(current.spec.port),
            target_node,
            Some(id),
        )
        .await?;
    }

    let mut next = current.spec.clone();
    let next_port = req.port;
    let next_eula = req.eula_accepted;
    if let Some(name) = req.name {
        if name.trim().is_empty() {
            anyhow::bail!("name is required");
        }
        next.name = name;
    }
    if let Some(m) = req.memory_mib {
        next.memory_mib = m;
    }
    if let Some(p) = req.port {
        next.port = p;
    }
    if let Some(ar) = req.auto_restart {
        next.auto_restart = ar;
    }
    if let Some(cmd) = req.command {
        next.command = if cmd.is_empty() { None } else { Some(cmd) };
    }
    if let Some(args) = req.args {
        next.args = args;
    }
    if let Some(core) = req.core {
        next.core = core;
    }
    if let Some(eula) = req.eula_accepted {
        next.eula_accepted = eula;
    }
    if let Some(url) = req.webhook_url {
        next.webhook_url = if url.is_empty() { None } else { Some(url) };
    }
    if let Some(rt) = req.runtime {
        next.runtime = rt;
    }
    if let Some(img) = req.docker_image {
        next.docker_image = if img.is_empty() { None } else { Some(img) };
    }
    if let Some(cpu) = req.cpu_limit {
        next.cpu_limit = if cpu > 0.0 { Some(cpu) } else { None };
    }
    if let Some(tags) = req.tags {
        next.tags = tags;
    }
    if let Some(group) = req.group {
        next.group = if group.is_empty() { None } else { Some(group) };
    }
    if let Some(node_id) = req.node_id {
        next.node_id = if node_id.is_empty() {
            "local".into()
        } else {
            node_id
        };
    }
    if let Some(desired) = req.desired_running {
        next.desired_running = desired;
    }
    if let Some(k) = req.backup_keep {
        next.backup_keep = k.clamp(1, 90);
    }
    if let Some(h) = req.backup_hour {
        next.backup_hour = h.filter(|hour| *hour <= 23);
    }
    if let Some(m) = req.java_major {
        next.java_major = if m >= 8 { Some(m) } else { None };
    }

    // Prepare all file changes before writing any of them. A remote instance's
    // files belong to its agent; only local placement can change local files.
    let mut changes = Vec::new();
    if is_local_node(&next.node_id) {
        if let Some(port) = next_port {
            let path = files::resolve_in_workdir(&next.workdir, "server.properties").await?;
            let before = read_config_snapshot(&path)?;
            let text = std::str::from_utf8(before.as_deref().unwrap_or_default())?;
            let after =
                util::property_contents(text, "server-port", &port.to_string()).into_bytes();
            changes.push(ConfigFileChange {
                path,
                before,
                after,
            });
        }
        if let Some(accepted) = next_eula {
            let path = files::resolve_in_workdir(&next.workdir, "eula.txt").await?;
            anyhow::ensure!(
                !changes.iter().any(|change| change.path == path),
                "configuration files resolve to the same path"
            );
            let before = read_config_snapshot(&path)?;
            changes.push(ConfigFileChange {
                path,
                before,
                after: util::eula_contents(accepted).into_bytes(),
            });
        }
    }
    let _persist = state.persist_lock.lock().await;
    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    for (index, change) in changes.iter().enumerate() {
        if let Err(err) = atomic_config_write(&change.path, &change.after) {
            return Err(rollback_config_error(err, &changes[..index]));
        }
    }
    let old_spec = instance.spec.clone();
    let old_generation = instance.generation;
    let old_updated_at = instance.updated_at;
    instance.spec = next;
    instance.generation = instance.generation.saturating_add(1);
    instance.updated_at = Utc::now();
    let committed_at = instance.updated_at;
    let view = instance.public_view();
    drop(guard);
    if let Err(error) = state.persist_snapshot().await {
        {
            let mut guard = state.instances.write().await;
            if let Some(instance) = guard.get_mut(id) {
                instance.spec = old_spec;
                instance.generation = old_generation;
                if instance.updated_at == committed_at {
                    instance.updated_at = old_updated_at;
                }
            }
        }
        let error = rollback_config_error(error, &changes);
        if let Err(rollback) = state.persist_snapshot().await {
            return Err(error.context(format!("failed to persist restored instance: {rollback:#}")));
        }
        return Err(error.context("instance update rolled back"));
    }
    drop(_persist);
    let _ = crate::netops::try_apply(state).await;
    util::audit("instance.update", Some(id), json!({}), "api");
    Ok(view)
}

struct ConfigFileChange {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

fn read_config_snapshot(path: &std::path::Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(
                meta.is_file(),
                "configuration path is not a file: {}",
                path.display()
            );
            Ok(Some(std::fs::read(path)?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn atomic_config_write(path: &std::path::Path, contents: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("configuration directory missing"))?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(contents)?;
    staged.flush()?;
    if let Ok(meta) = std::fs::metadata(path) {
        staged.as_file().set_permissions(meta.permissions())?;
    }
    staged.persist(path)?;
    Ok(())
}

fn rollback_config_error(mut error: anyhow::Error, changes: &[ConfigFileChange]) -> anyhow::Error {
    for change in changes.iter().rev() {
        let result = match &change.before {
            Some(before) => atomic_config_write(&change.path, before),
            None => std::fs::remove_file(&change.path)
                .or_else(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
                .map_err(Into::into),
        };
        if let Err(rollback) = result {
            error = error.context(format!(
                "failed to restore {}: {rollback:#}",
                change.path.display()
            ));
        }
    }
    error
}

pub async fn accept_eula(
    state: &crate::state::SharedState,
    id: &str,
    req: EulaRequest,
) -> anyhow::Result<InstanceView> {
    update_instance(
        state,
        id,
        UpdateInstanceRequest {
            eula_accepted: Some(req.accepted),
            ..UpdateInstanceRequest::default()
        },
    )
    .await
}

pub async fn start_instance(state: &AppState, id: &str) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    start_instance_locked(state, id).await
}

/// Caller must hold the instance lifecycle lock.
pub(crate) async fn start_instance_locked(
    state: &AppState,
    id: &str,
) -> anyhow::Result<InstanceView> {
    start_instance_inner(state, id, false).await
}

async fn start_instance_inner(
    state: &AppState,
    id: &str,
    automatic: bool,
) -> anyhow::Result<InstanceView> {
    crate::jobs::ensure_not_interrupted()?;
    let current = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if is_local_node(&current.spec.node_id) {
        ensure_exclusive_workdir(state, &current.spec.workdir, Some(id)).await?;
    }
    let (port, needs_eula, eula_ok, node_id, stopping, pid, container, engine) = {
        let guard = state.instances.read().await;
        let instance = guard
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
        if is_local_node(&instance.spec.node_id) {
            anyhow::ensure!(
                files::workdir_within_root(&instance.spec.workdir),
                "instance workdir escapes instances root"
            );
        }

        let needs_eula = instance.spec.command.is_some()
            || super::versions::core_needs_eula(&instance.spec.core);
        let eula_ok = instance.spec.eula_accepted || util::eula_is_accepted(&instance.spec.workdir);
        let container = instance.docker_container.clone().or_else(|| {
            instance
                .process
                .as_ref()
                .and_then(|h| h.container_name.clone())
        });
        let pid = instance
            .process
            .as_ref()
            .map(|h| h.child_id)
            .or(instance.last_pid);
        (
            instance.spec.port,
            needs_eula,
            eula_ok,
            instance.spec.node_id.clone(),
            instance.status == InstanceStatus::Stopping,
            pid,
            container,
            instance.spec.runtime,
        )
    };

    if stopping {
        anyhow::ensure!(is_local_node(&node_id), "remote instance is stopping");
        let alive = runtime_is_alive(pid, container.as_deref(), engine).await?;
        if alive {
            anyhow::bail!("instance is stopping");
        }
    }

    if needs_eula && !eula_ok {
        anyhow::bail!("EULA not accepted; call POST /eula with {{\"accepted\":true}}");
    }
    ensure_port_free(state, port, &node_id, Some(id)).await?;

    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;

    if !automatic
        && !matches!(
            instance.status,
            InstanceStatus::Running | InstanceStatus::Starting
        )
    {
        instance.restart_attempts = 0;
        instance.last_restart_at = None;
    }

    // A-05：远端节点必须先 send_down 成功，才提交内存状态与 desired；
    // 发送失败直接返回错误且不改状态（避免"控制面显示 Starting、节点没收到"的假状态）。
    if matches!(
        instance.status,
        InstanceStatus::Running | InstanceStatus::Starting
    ) {
        if !is_local_node(&node_id) {
            let mut spec = instance.spec.clone();
            spec.desired_running = true;
            let next_gen = instance.generation.saturating_add(1);
            let snap = ApplyInstance {
                id: instance.id.clone(),
                spec,
                generation: next_gen,
            };
            let instance_id = instance.id.clone();
            drop(guard);
            if let Err(e) = cluster::send_down(
                state,
                &node_id,
                AgentDown::Apply {
                    instance: snap,
                    seq: 0,
                },
            )
            .await
            {
                util::audit(
                    "instance.start_failed",
                    Some(&instance_id),
                    json!({ "node": node_id, "error": format!("{e:#}"), "phase": "send_down" }),
                    "api",
                );
                return Err(e);
            }
            let mut g = state.instances.write().await;
            if let Some(inst) = g.get_mut(&instance_id) {
                inst.spec.desired_running = true;
                inst.generation = next_gen;
                inst.updated_at = Utc::now();
            }
            let view = g
                .get(&instance_id)
                .map(|i| i.public_view())
                .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
            drop(g);
            state.persist().await?;
            return Ok(view);
        }
        instance.spec.desired_running = true;
        let view = instance.public_view();
        drop(guard);
        state.persist().await?;
        return Ok(view);
    }

    if !is_local_node(&node_id) {
        let mut spec = instance.spec.clone();
        spec.desired_running = true;
        let next_gen = instance.generation.saturating_add(1);
        let snap = ApplyInstance {
            id: instance.id.clone(),
            spec,
            generation: next_gen,
        };
        let instance_id = instance.id.clone();
        drop(guard);
        if let Err(e) = cluster::send_down(
            state,
            &node_id,
            AgentDown::Apply {
                instance: snap,
                seq: 0,
            },
        )
        .await
        {
            util::audit(
                "instance.start_failed",
                Some(&instance_id),
                json!({ "node": node_id, "error": format!("{e:#}"), "phase": "send_down" }),
                "api",
            );
            return Err(e);
        }
        let mut g = state.instances.write().await;
        if let Some(inst) = g.get_mut(&instance_id) {
            inst.spec.desired_running = true;
            inst.generation = next_gen;
            inst.status = InstanceStatus::Starting;
            inst.updated_at = Utc::now();
        }
        let view = g
            .get(&instance_id)
            .map(|i| i.public_view())
            .ok_or_else(|| anyhow::anyhow!("instance not found after remote start commit"))?;
        drop(g);
        state.persist().await?;
        util::audit(
            "instance.start",
            Some(&instance_id),
            json!({ "node": node_id }),
            "api",
        );
        return Ok(view);
    }

    let instance_id = instance.id.clone();

    let workdir = instance.spec.workdir.clone();
    let mut command = instance.spec.command.clone();
    let mut args = instance.spec.args.clone();
    let memory_mib = instance.spec.memory_mib;
    let port = instance.spec.port;
    let eula = instance.spec.eula_accepted;
    let runtime = instance.spec.runtime;
    let docker_image = instance
        .spec
        .docker_image
        .clone()
        .unwrap_or_else(|| "eclipse-temurin:21-jre".into());
    let cpu_limit = instance.spec.cpu_limit;
    let java_major = instance.spec.java_major;
    let mc_version = instance.spec.mc_version.clone();
    let events = state.events.clone();

    // 自动修复：用户可能手动把启动命令设成了 `java -jar server.jar`，
    // 但实际安装的是 NeoForge/Forge 26+（args 文件布局，workdir 无 server.jar）。
    // 此时尝试用 detect_modloader_startup 重新探测正确的启动命令，避免启动失败。
    let workdir_path = std::path::Path::new(&workdir);
    if command.as_deref() == Some("java")
        && args.iter().any(|a| a == "-jar" || a.contains("server.jar"))
        && !files::jar_exists(&workdir, "server.jar").await?
        && super::versions::has_modloader_startup(workdir_path)
    {
        if let Some((cmd, a)) = super::versions::detect_modloader_startup(workdir_path) {
            tracing::info!(
                instance_id,
                "auto-replacing java -jar server.jar with modloader args file"
            );
            command = Some(cmd.clone());
            args = a.clone();
            instance.spec.command = Some(cmd);
            instance.spec.args = a;
        }
    }

    if command.is_none() || (command.as_deref() == Some("java") && args.is_empty()) {
        if files::jar_exists(&workdir, "server.jar").await? {
            let (cmd, a) = util::java_jar_startup("server.jar");
            command = Some(cmd.clone());
            args = a.clone();
            instance.spec.command = Some(cmd);
            instance.spec.args = a;
            if instance.spec.core == "demo" {
                instance.spec.core = "custom".into();
            }
        } else if matches!(runtime, RuntimeKind::Docker | RuntimeKind::Podman)
            || (instance.spec.core != "demo" && super::versions::is_known_core(&instance.spec.core))
            || instance.spec.core == "custom"
            || instance.spec.core == "spigot"
        {
            anyhow::bail!(
                "未配置启动命令且找不到 server.jar：请先在「版本 / jar」导入压缩包、jar 或下载核心"
            );
        }
    }

    let seed_port = match runtime {
        RuntimeKind::Docker | RuntimeKind::Podman => 25565,
        RuntimeKind::Process => port,
    };
    files::ensure_seed_files(&workdir, seed_port, eula).await?;

    // 启动前准备全部成功后才进入 Starting，避免准备阶段失败残留 Starting。
    instance.spec.desired_running = true;
    instance.generation = instance.generation.saturating_add(1);
    let generation = instance.generation;
    instance.status = InstanceStatus::Starting;
    instance.updated_at = Utc::now();

    state.publish(InstanceEvent::StatusChanged {
        instance_id: instance_id.clone(),
        status: InstanceStatus::Starting,
        at: Utc::now(),
    });
    drop(guard);

    let docker_image = if matches!(runtime, RuntimeKind::Docker | RuntimeKind::Podman)
        && (docker_image.is_empty() || docker_image.starts_with("eclipse-temurin:"))
    {
        crate::java::docker_image_for(
            java_major
                .unwrap_or_else(|| crate::java::recommended_java_major(mc_version.as_deref())),
        )
    } else {
        docker_image
    };
    let command = if runtime == RuntimeKind::Process
        && command.as_deref().is_some_and(util::is_java_command)
    {
        match crate::java::ensure_for_spec(&workdir, java_major, mc_version.as_deref()).await {
            Ok(bin) => crate::java::rewrite_java_command(command, &bin),
            Err(e) => {
                let mut g = state.instances.write().await;
                if let Some(inst) = g.get_mut(&instance_id)
                    && inst.generation == generation
                    && inst.spec.desired_running
                {
                    inst.status = InstanceStatus::Stopped;
                    inst.spec.desired_running = false;
                    inst.updated_at = Utc::now();
                }
                drop(g);
                let _ = state.persist().await;
                anyhow::bail!("无法准备 Java 运行时（Adoptium Temurin）：{e}");
            }
        }
    } else {
        command
    };

    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(&instance_id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    anyhow::ensure!(
        instance.generation == generation && instance.spec.desired_running,
        "instance changed while preparing startup"
    );
    crate::jobs::ensure_not_interrupted()?;

    let spawned = match runtime {
        RuntimeKind::Docker | RuntimeKind::Podman => {
            super::container::spawn_docker_instance(
                instance_id.clone(),
                workdir,
                command,
                args,
                memory_mib,
                port,
                cpu_limit,
                runtime,
                &docker_image,
                events,
            )
            .await
        }
        RuntimeKind::Process => {
            process::spawn_instance(
                instance_id.clone(),
                workdir,
                command,
                args,
                memory_mib,
                port,
                events,
            )
            .await
        }
    };
    // A-07：运行时 spawn 失败必须回滚，不能残留 Starting。
    let handle = match spawned {
        Ok(handle) => handle,
        Err(e) => {
            instance.status = InstanceStatus::Crashed;
            instance.spec.desired_running = false;
            instance.generation = instance.generation.saturating_add(1);
            instance.process = None;
            instance.updated_at = Utc::now();
            let at = instance.updated_at;
            drop(guard);
            // 直接落状态而不是 publish StatusChanged：后者会触发 auto_restart，
            // 在启动阶段失败时可能形成"启动失败→自动重启"的快速循环。
            state.publish(InstanceEvent::Log {
                instance_id: instance_id.clone(),
                line: LogLine {
                    ts: at,
                    stream: "system".into(),
                    line: format!("启动失败，已回滚为 Crashed：{e:#}"),
                },
            });
            let _ = state.persist().await;
            util::audit(
                "instance.start_failed",
                Some(&instance_id),
                json!({ "error": format!("{e:#}") }),
                "api",
            );
            return Err(e);
        }
    };
    instance.process = Some(handle);
    if let Some(proc) = instance.process.as_ref() {
        if proc.child_id > 0 {
            instance.last_pid = Some(proc.child_id);
            instance.last_start_time = proc.start_time;
        }
        instance.docker_container = proc.container_name.clone();
    }
    // 不要把 updated_at 推进到 spawn 返回之后：init 的 supervise 在子进程启动后
    // 立刻发出 StatusChanged(Running)（at = T_run），而 launch RPC 的返回/本函数
    // 拿到 handle 都在 T_run 之后；若此处把 updated_at 写成 T2 > T_run，这条唯一的
    // Running 事件会被 status_event_applies 判为过期而丢弃，实例卡在 Starting
    // （QA ACC-INST-02 复现）。保持 updated_at 为进入 Starting 的时间即可让
    // Running 事件正常生效；失败回滚路径仍会推进 updated_at 以屏蔽迟到的 Starting。
    let view = instance.public_view();
    drop(guard);
    state.persist().await?;
    util::audit("instance.start", Some(&instance_id), json!({}), "api");
    Ok(view)
}

pub async fn reattach_running(state: &std::sync::Arc<AppState>) {
    let ids: Vec<String> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| is_local_node(&i.spec.node_id))
            .map(|i| i.id.clone())
            .collect()
    };

    for id in ids {
        let Ok(_lifecycle) = state.instance_lifecycle_lock(&id).try_lock_owned() else {
            continue;
        };
        let (runtime, workdir, mut last_pid, mut start, mut container, port) = {
            let guard = state.instances.read().await;
            let Some(inst) = guard.get(&id) else { continue };
            if !is_local_node(&inst.spec.node_id) {
                continue;
            }
            (
                inst.spec.runtime,
                inst.spec.workdir.clone(),
                inst.last_pid,
                inst.last_start_time,
                inst.docker_container.clone(),
                inst.spec.port,
            )
        };
        // 已有活句柄：正常情况保持现状；但若进程/容器确认存活而状态仍停在
        // Starting（初始 Running 事件可能因 relay 丢失/乱序未生效），这里直接
        // 收敛为 Running，避免实例永远卡在"启动中"。
        let managed_alive = {
            let guard = state.instances.read().await;
            match guard.get(&id).and_then(|i| i.process.as_ref()) {
                Some(handle) => handle.available().await,
                None => false,
            }
        };
        if managed_alive {
            let mut guard = state.instances.write().await;
            if let Some(inst) = guard.get_mut(&id) {
                if inst.status == InstanceStatus::Starting {
                    inst.status = InstanceStatus::Running;
                    inst.updated_at = Utc::now();
                }
            }
            continue;
        }
        // A launch response can be lost after init has successfully created a child.
        // Recover its existing identity before considering any new launch.
        let owned = match process::lookup(&id).await {
            Ok(owned) => owned,
            Err(e) => {
                tracing::warn!(%id, error = %e, "runtime lookup unavailable; retaining instance state");
                continue;
            }
        };
        if let Some(info) = &owned {
            last_pid = Some(info.child_id);
            start = info.start_time;
            container = info.container_name.clone();
        }
        let alive = match runtime_is_alive(last_pid, container.as_deref(), runtime).await {
            Ok(alive) => alive,
            Err(e) => {
                tracing::warn!(%id, error = %e, "reattach postponed until init is available");
                continue;
            }
        };
        let adopted = match runtime {
            RuntimeKind::Docker | RuntimeKind::Podman => {
                if let Some(name) = container.clone() {
                    // The runtime identifies a live container by engine and name.
                    // Docker Desktop and rootless engines may not expose a host PID.
                    if alive {
                        match process::adopt_running(
                            id.clone(),
                            0,
                            None,
                            workdir,
                            state.events.clone(),
                            Some((name, runtime)),
                            true,
                            port,
                        )
                        .await
                        {
                            Ok(handle) => Some(handle),
                            Err(e) => {
                                tracing::warn!(error = %e, %id, "failed to adopt docker instance");
                                None
                            }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            RuntimeKind::Process => {
                if let Some(pid) = last_pid.filter(|p| *p > 0 || owned.is_some()) {
                    if owned.is_some()
                        || process::process_matches(pid, start, &workdir)
                            .await
                            .unwrap_or(false)
                    {
                        match process::adopt_running(
                            id.clone(),
                            pid,
                            start,
                            workdir,
                            state.events.clone(),
                            None,
                            true,
                            port,
                        )
                        .await
                        {
                            Ok(handle) => Some(handle),
                            Err(e) => {
                                tracing::warn!(error = %e, %id, "failed to adopt process");
                                None
                            }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };

        let mut guard = state.instances.write().await;
        if let Some(inst) = guard.get_mut(&id) {
            if let Some(handle) = adopted {
                tracing::info!(
                    instance_id = %id,
                    pid = handle.child_id,
                    "reattached running instance"
                );
                inst.last_pid = Some(handle.child_id).filter(|p| *p > 0);
                inst.last_start_time = handle.start_time;
                inst.docker_container = handle.container_name.clone();
                inst.process = Some(handle);
                inst.status = InstanceStatus::Running;
                inst.updated_at = Utc::now();
            } else if alive || owned.is_some() {
                tracing::warn!(%id, "live instance could not be adopted; retaining identity");
            } else if matches!(
                inst.status,
                InstanceStatus::Running | InstanceStatus::Starting | InstanceStatus::Stopping
            ) {
                inst.status = InstanceStatus::Stopped;
                inst.process = None;
                inst.last_pid = None;
                inst.last_start_time = None;
                inst.docker_container = None;
                inst.updated_at = Utc::now();
            }
        }
    }
    let _ = state.persist().await;
}

pub async fn stop_instance(state: &AppState, id: &str) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    stop_instance_locked(state, id).await
}

/// Caller must hold the instance lifecycle lock.
pub(crate) async fn stop_instance_locked(
    state: &AppState,
    id: &str,
) -> anyhow::Result<InstanceView> {
    stop_inner(state, id, false).await
}

async fn stop_inner(
    state: &AppState,
    id: &str,
    wait_for_exit: bool,
) -> anyhow::Result<InstanceView> {
    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;

    let node_id = instance.spec.node_id.clone();

    // A-05：远端节点先 send_down 成功再改内存状态；发送失败保持原状态（Running）。
    if !is_local_node(&node_id) {
        let snap_id = id.to_string();
        drop(guard);
        // Serialize with incoming status and reconnect until the intent is committed.
        let node = state
            .lifecycle_lock(&format!("agent:{node_id}"))
            .lock_owned()
            .await;
        let confirmation = cluster::request_stop(state, &node_id, &snap_id)
            .await
            .inspect_err(|e| {
                util::audit(
                    "instance.stop_failed",
                    Some(&snap_id),
                    json!({ "node": node_id, "error": format!("{e:#}") }),
                    "api",
                );
            })?;
        let mut g = state.instances.write().await;
        if let Some(inst) = g.get_mut(&snap_id) {
            inst.spec.desired_running = false;
            inst.generation = inst.generation.saturating_add(1);
            inst.status = InstanceStatus::Stopping;
            inst.updated_at = Utc::now();
        }
        let view = g
            .get(&snap_id)
            .map(|i| i.public_view())
            .ok_or_else(|| anyhow::anyhow!("instance not found after remote stop commit"))?;
        drop(g);
        state.persist().await?;
        util::audit(
            "instance.stop",
            Some(&snap_id),
            json!({ "node": node_id }),
            "api",
        );
        drop(node);
        if wait_for_exit {
            tokio::time::timeout(std::time::Duration::from_secs(60), confirmation)
                .await
                .map_err(|_| {
                    anyhow::anyhow!("remote stop timed out; retry after verifying the agent")
                })?
                .map_err(|_| {
                    anyhow::anyhow!("remote stop unconfirmed; check agent version and retry")
                })?;
            let stopped = get_instance(state, id)
                .await
                .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
            anyhow::ensure!(
                stopped.status == InstanceStatus::Stopped
                    && !stopped.desired_running
                    && stopped.generation == view.generation
                    && stopped.node_id == node_id,
                "remote instance changed during stop"
            );
            return Ok(stopped);
        }
        return Ok(view);
    }

    instance.spec.desired_running = false;
    instance.generation = instance.generation.saturating_add(1);

    if matches!(
        instance.status,
        InstanceStatus::Stopped | InstanceStatus::Created | InstanceStatus::Crashed
    ) {
        instance.status = InstanceStatus::Stopped;
        instance.updated_at = Utc::now();
        let view = instance.public_view();
        drop(guard);
        state.persist().await?;
        return Ok(view);
    }

    instance.status = InstanceStatus::Stopping;
    instance.updated_at = Utc::now();
    state.publish(InstanceEvent::StatusChanged {
        instance_id: id.to_string(),
        status: InstanceStatus::Stopping,
        at: Utc::now(),
    });

    if let Some(handle) = instance.process.take() {
        drop(guard);
        if let Err(e) = handle.stop(StopMode::Graceful).await {
            // An IPC failure is not evidence that the process stopped. Keep its identity.
            let mut guard = state.instances.write().await;
            if let Some(inst) = guard.get_mut(id) {
                inst.process = Some(handle);
            }
            drop(guard);
            let _ = state.persist().await;
            return Err(e);
        }
        let mut guard = state.instances.write().await;
        if let Some(inst) = guard.get_mut(id) {
            if !inst.spec.desired_running {
                inst.status = InstanceStatus::Stopped;
                inst.process = None;
                inst.last_pid = None;
                inst.last_start_time = None;
                inst.docker_container = None;
                inst.updated_at = Utc::now();
                state.publish(InstanceEvent::StatusChanged {
                    instance_id: id.to_string(),
                    status: InstanceStatus::Stopped,
                    at: inst.updated_at,
                });
            }
            let view = inst.public_view();
            drop(guard);
            state.persist().await?;
            util::audit(
                "instance.stop",
                Some(id),
                json!({ "mode": "graceful" }),
                "api",
            );
            return Ok(view);
        }
        anyhow::bail!("instance not found after stop");
    }

    let last_pid = instance.last_pid;
    let container = instance.docker_container.clone();
    let runtime = instance.spec.runtime;
    drop(guard);
    if process::lookup(id).await?.is_some()
        || runtime_is_alive(last_pid, container.as_deref(), runtime).await?
    {
        anyhow::bail!(
            "instance is still running; runtime handle must be reattached before stopping"
        );
    }
    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    instance.status = InstanceStatus::Stopped;
    instance.process = None;
    instance.last_pid = None;
    instance.last_start_time = None;
    instance.docker_container = None;
    instance.updated_at = Utc::now();
    state.publish(InstanceEvent::StatusChanged {
        instance_id: id.to_string(),
        status: InstanceStatus::Stopped,
        at: instance.updated_at,
    });
    let view = instance.public_view();
    drop(guard);
    state.persist().await?;
    Ok(view)
}

pub async fn restart_instance(state: &AppState, id: &str) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    restart_instance_locked(state, id).await
}

/// Keep the same lock through both halves of a restart.
pub(crate) async fn restart_instance_locked(
    state: &AppState,
    id: &str,
) -> anyhow::Result<InstanceView> {
    let stopped = stop_inner(state, id, true).await?;
    if is_local_node(&stopped.node_id) {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    start_instance_locked(state, id).await
}

pub async fn delete_instance(state: &AppState, id: &str) -> anyhow::Result<()> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    stop_inner(state, id, true).await?;
    let _placement = state.placement_lock.lock().await;
    state.remove_instance_and_schedules(id).await?;
    util::audit("instance.delete", Some(id), json!({}), "api");
    Ok(())
}

pub async fn send_command(state: &AppState, id: &str, req: CommandRequest) -> anyhow::Result<()> {
    let cmd = req.command.trim().to_string();
    if cmd.is_empty() {
        anyhow::bail!("command is empty");
    }
    let (running, node_id, has_handle) = {
        let guard = state.instances.read().await;
        let instance = guard
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
        (
            instance.status == InstanceStatus::Running,
            instance.spec.node_id.clone(),
            instance.process.is_some(),
        )
    };
    if !running {
        anyhow::bail!("instance is not running");
    }
    if !is_local_node(&node_id) {
        cluster::send_down(
            state,
            &node_id,
            AgentDown::Command {
                instance_id: id.to_string(),
                command: cmd.clone(),
                seq: 0,
            },
        )
        .await?;
        util::audit(
            "instance.command",
            Some(id),
            json!({ "command": cmd }),
            "api",
        );
        return Ok(());
    }
    let _ = has_handle;
    let guard = state.instances.read().await;
    let instance = guard
        .get(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if instance.status != InstanceStatus::Running {
        anyhow::bail!("instance is not running");
    }
    let handle = instance
        .process
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("process handle missing"))?;
    handle.send_command(cmd.clone()).await?;
    util::audit(
        "instance.command",
        Some(id),
        json!({ "command": cmd }),
        "api",
    );
    Ok(())
}

pub async fn reconcile_local(state: &std::sync::Arc<AppState>) {
    reattach_running(state).await;

    // A-07：本机 Starting 超时回收，避免运行时启动失败后残留 Starting。
    recover_stale_starting(state).await;

    // P2：以 units 表的 `service:*` 为 reconcile 的枚举源与期望状态源。
    // 实例只提供运行时观测；unit 缺失的实例回退到自身 desired_running，
    // 保证迁移期不会停止对账。
    let services = crate::units::local_services(state);
    let observed: std::collections::HashMap<String, (InstanceStatus, bool)> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| is_local_node(&i.spec.node_id))
            .map(|i| (i.id.clone(), (i.status, i.spec.desired_running)))
            .collect()
    };

    let mut seen = std::collections::HashSet::new();
    for service in services {
        if observed.contains_key(&service.instance_id) {
            seen.insert(service.instance_id.clone());
            reconcile_one(state, &service.instance_id).await;
        }
    }
    for (id, _) in observed {
        if !seen.contains(&id) {
            reconcile_one(state, &id).await;
        }
    }

    // A-05：远端节点离线时回收卡在 Starting/Stopping 的实例状态（只处理节点离线，避免误杀）。
    recover_remote_offline(state).await;

    // P3a：通用 Unit（process Driver）的 reattach 与期望状态对齐。
    crate::unit_driver::reconcile(state).await;

    // B-07：启动时收敛失败的 Unknown Job 在实例/Unit 状态变得可观测后补收敛。
    crate::jobs::converge_unknown(state).await;
}

const MAX_INSTANCE_RESTARTS: u32 = 5;
const RESTART_WINDOW: Duration = Duration::minutes(10);

// Both the event handler and reconciliation must pass this gate under the lifecycle lock.
fn restart_delay(attempts: u32) -> Duration {
    Duration::seconds(2 << attempts.min(MAX_INSTANCE_RESTARTS - 1))
}

fn reserve_restart(inst: &mut Instance, now: chrono::DateTime<Utc>) -> bool {
    if !inst.spec.desired_running
        || !matches!(
            inst.status,
            InstanceStatus::Crashed | InstanceStatus::Stopped | InstanceStatus::Created
        )
        || (inst.status == InstanceStatus::Crashed && !inst.spec.auto_restart)
    {
        return false;
    }
    if inst.restart_attempts >= MAX_INSTANCE_RESTARTS {
        return false;
    }
    let delay = restart_delay(inst.restart_attempts);
    if inst.last_restart_at.is_some_and(|last| now - last < delay)
        || (inst.status == InstanceStatus::Crashed && now - inst.updated_at < delay)
    {
        return false;
    }
    inst.restart_attempts += 1;
    inst.last_restart_at = Some(now);
    true
}

async fn try_restart_locked(state: &AppState, id: &str) -> anyhow::Result<()> {
    let mut guard = state.instances.write().await;
    let Some(inst) = guard.get_mut(id) else {
        return Ok(());
    };
    if !reserve_restart(inst, Utc::now()) {
        return Ok(());
    }
    drop(guard);
    state.persist().await?;
    start_instance_inner(state, id, true).await.map(|_| ())
}

async fn reconcile_one(state: &std::sync::Arc<AppState>, id: &str) {
    let Ok(_lifecycle) = state.instance_lifecycle_lock(id).try_lock_owned() else {
        return;
    };
    let Some(view) = get_instance(state, id).await else {
        return;
    };
    if !is_local_node(&view.spec.node_id) {
        return;
    }
    let status = view.status;
    let desired = state
        .db
        .try_conn()
        .ok()
        .and_then(|conn| {
            crate::units::get(&conn, &format!("service:{id}"))
                .ok()
                .flatten()
        })
        .map(|unit| unit.desired == "active")
        .unwrap_or(view.desired_running);
    if desired
        && matches!(
            status,
            InstanceStatus::Created | InstanceStatus::Stopped | InstanceStatus::Crashed
        )
    {
        if let Err(e) = try_restart_locked(state, id).await {
            tracing::warn!(error = %e, %id, "reconcile start failed");
        }
    } else if !desired && matches!(status, InstanceStatus::Running | InstanceStatus::Starting) {
        if let Err(e) = stop_instance_locked(state, id).await {
            tracing::warn!(error = %e, %id, "reconcile stop failed");
        }
    } else if status == InstanceStatus::Stopping {
        recover_stuck_stopping_locked(state, id).await;
    }
}

pub async fn recover_stale_statuses(state: &std::sync::Arc<AppState>) {
    let ids: Vec<String> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| is_local_node(&i.spec.node_id))
            .filter(|i| i.status == InstanceStatus::Stopping)
            .map(|i| i.id.clone())
            .collect()
    };
    for id in ids {
        if let Ok(_lifecycle) = state.instance_lifecycle_lock(&id).try_lock_owned() {
            recover_stuck_stopping_locked(state, &id).await;
        }
    }
    // A-07 / A-05：把本机 Starting 超时与远端离线实例一并纳入回收范围。
    recover_stale_starting(state).await;
    recover_remote_offline(state).await;
}

/// A-07：本机 Starting 超过 180s 且运行时观测不到进程 → 回滚，禁止残留 Starting。
async fn recover_stale_starting(state: &AppState) {
    const STARTING_TIMEOUT_SECS: i64 = 180;
    let now = Utc::now();
    let ids: Vec<String> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| is_local_node(&i.spec.node_id))
            .filter(|i| i.status == InstanceStatus::Starting)
            .filter(|i| (now - i.updated_at).num_seconds() >= STARTING_TIMEOUT_SECS)
            .map(|i| i.id.clone())
            .collect()
    };
    for id in ids {
        let Ok(_lifecycle) = state.instance_lifecycle_lock(&id).try_lock_owned() else {
            continue;
        };
        let (pid, container, desired, engine) = {
            let guard = state.instances.read().await;
            let Some(inst) = guard.get(&id) else { continue };
            if inst.status != InstanceStatus::Starting
                || !is_local_node(&inst.spec.node_id)
                || (Utc::now() - inst.updated_at).num_seconds() < STARTING_TIMEOUT_SECS
            {
                continue;
            }
            (
                inst.process.as_ref().map(|h| h.child_id).or(inst.last_pid),
                inst.docker_container.clone(),
                inst.spec.desired_running,
                inst.spec.runtime,
            )
        };
        match runtime_is_alive(pid, container.as_deref(), engine).await {
            Ok(false) => {}
            Ok(true) => continue,
            Err(e) => {
                tracing::warn!(%id, error = %e, "cannot observe runtime for stale Starting");
                continue;
            }
        }
        let mut guard = state.instances.write().await;
        let Some(inst) = guard.get_mut(&id) else {
            continue;
        };
        if inst.status != InstanceStatus::Starting {
            continue;
        }
        let at = Utc::now();
        let status = if desired {
            InstanceStatus::Crashed
        } else {
            InstanceStatus::Stopped
        };
        tracing::warn!(instance_id = %id, ?status, "starting timed out; rolling back stale status");
        inst.status = status;
        inst.process = None;
        inst.last_pid = None;
        inst.last_start_time = None;
        inst.docker_container = None;
        inst.updated_at = at;
        drop(guard);
        state.publish(InstanceEvent::Log {
            instance_id: id.clone(),
            line: LogLine {
                ts: at,
                stream: "system".into(),
                line: format!(
                    "启动超时（{}s）且进程不存在，状态已回收为 {status:?}",
                    STARTING_TIMEOUT_SECS
                ),
            },
        });
        state.publish(InstanceEvent::StatusChanged {
            instance_id: id.clone(),
            status,
            at,
        });
        util::audit(
            "instance.start_timeout",
            Some(&id),
            json!({ "status": format!("{status:?}") }),
            "reconcile",
        );
        let _ = state.persist().await;
    }
}

/// A-05：远端节点离线时，回收卡在 Starting/Stopping 超过 120s 的实例状态。
async fn recover_remote_offline(state: &AppState) {
    const REMOTE_TRANSIENT_TIMEOUT_SECS: i64 = 120;
    let now = Utc::now();
    let snapshot: Vec<(String, String, InstanceStatus, bool)> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| !is_local_node(&i.spec.node_id))
            .filter(|i| {
                matches!(
                    i.status,
                    InstanceStatus::Starting | InstanceStatus::Stopping
                )
            })
            .filter(|i| (now - i.updated_at).num_seconds() >= REMOTE_TRANSIENT_TIMEOUT_SECS)
            .map(|i| {
                (
                    i.id.clone(),
                    i.spec.node_id.clone(),
                    i.status,
                    i.spec.desired_running,
                )
            })
            .collect()
    };
    if snapshot.is_empty() {
        return;
    }
    let offline: std::collections::HashSet<String> = {
        let agents = state.agents.lock().await;
        snapshot
            .iter()
            .filter(|(_, node, _, _)| !agents.contains_key(node))
            .map(|(_, node, _, _)| node.clone())
            .collect()
    };
    if offline.is_empty() {
        return;
    }
    for (id, node_id, from_status, desired) in snapshot {
        if !offline.contains(&node_id) {
            continue;
        }
        let mut guard = state.instances.write().await;
        let Some(inst) = guard.get_mut(&id) else {
            continue;
        };
        if inst.status != from_status || inst.spec.node_id != node_id {
            continue;
        }
        let at = Utc::now();
        let status = if desired {
            InstanceStatus::Crashed
        } else {
            InstanceStatus::Stopped
        };
        tracing::warn!(
            instance_id = %id,
            %node_id,
            "remote node offline with transient status; recovering state"
        );
        inst.status = status;
        inst.process = None;
        inst.last_pid = None;
        inst.last_start_time = None;
        inst.docker_container = None;
        inst.updated_at = at;
        drop(guard);
        state.publish(InstanceEvent::Log {
            instance_id: id.clone(),
            line: LogLine {
                ts: at,
                stream: "system".into(),
                line: format!(
                    "节点 {node_id} 离线且状态 {from_status:?} 超过 {}s，已回收为 {status:?}",
                    REMOTE_TRANSIENT_TIMEOUT_SECS
                ),
            },
        });
        state.publish(InstanceEvent::StatusChanged {
            instance_id: id.clone(),
            status,
            at,
        });
        util::audit(
            "instance.remote_offline_recover",
            Some(&id),
            json!({ "node": node_id, "from": format!("{from_status:?}"), "to": format!("{status:?}") }),
            "reconcile",
        );
        let _ = state.persist().await;
    }
}

async fn runtime_is_alive(
    pid: Option<u32>,
    container: Option<&str>,
    engine: RuntimeKind,
) -> anyhow::Result<bool> {
    if let Some(name) = container.filter(|s| !s.is_empty()) {
        return process::docker_container_running(name, engine).await;
    }
    match pid.filter(|p| *p > 0) {
        Some(pid) => process::pid_is_alive(pid).await,
        None => Ok(false),
    }
}

async fn recover_stuck_stopping_locked(state: &AppState, id: &str) {
    let (pid, container, engine) = {
        let guard = state.instances.read().await;
        let Some(inst) = guard.get(id) else { return };
        if inst.status != InstanceStatus::Stopping {
            return;
        }
        let container = inst
            .docker_container
            .clone()
            .or_else(|| inst.process.as_ref().and_then(|h| h.container_name.clone()));
        let pid = inst.process.as_ref().map(|h| h.child_id).or(inst.last_pid);
        (pid, container, inst.spec.runtime)
    };
    match runtime_is_alive(pid, container.as_deref(), engine).await {
        Ok(false) => {}
        Ok(true) => return,
        Err(e) => {
            tracing::warn!(%id, error = %e, "cannot confirm stopped instance while init is unavailable");
            return;
        }
    }
    let mut guard = state.instances.write().await;
    let Some(inst) = guard.get_mut(id) else {
        return;
    };
    if inst.status != InstanceStatus::Stopping || inst.spec.desired_running {
        return;
    }
    tracing::info!(instance_id = %id, "clearing stuck stopping status; process is gone");
    inst.status = InstanceStatus::Stopped;
    inst.process = None;
    inst.last_pid = None;
    inst.last_start_time = None;
    inst.docker_container = None;
    inst.updated_at = Utc::now();
    let at = inst.updated_at;
    drop(guard);
    state.publish(InstanceEvent::StatusChanged {
        instance_id: id.to_string(),
        status: InstanceStatus::Stopped,
        at,
    });
    let _ = state.persist().await;
}

pub async fn spec_yaml(state: &AppState, id: &str) -> anyhow::Result<String> {
    let guard = state.instances.read().await;
    let inst = guard
        .get(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    serde_yaml::to_string(&manifest_from_instance(inst)).map_err(|e| anyhow::anyhow!("yaml: {e}"))
}

pub async fn apply_spec_body(
    state: &AppState,
    id: &str,
    body: &str,
) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let placement = state.placement_lock.lock().await;
    let mut manifest = parse_manifest(id, body)?;
    if manifest.id.is_empty() {
        manifest.id = id.to_string();
    }
    if manifest.id != id {
        anyhow::bail!("manifest id 与 URL 不一致");
    }
    if manifest.spec.node_id.is_empty() {
        manifest.spec.node_id = "local".into();
    }
    if !cluster::node_exists(state, &manifest.spec.node_id).await {
        anyhow::bail!("节点不存在：{}", manifest.spec.node_id);
    }
    ensure_port_free(state, manifest.spec.port, &manifest.spec.node_id, Some(id)).await?;
    ensure_exclusive_workdir(state, &manifest.spec.workdir, Some(id)).await?;

    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let moving = instance.spec.workdir != manifest.spec.workdir
        || (instance.spec.node_id != manifest.spec.node_id
            && !(is_local_node(&instance.spec.node_id) && is_local_node(&manifest.spec.node_id)));
    anyhow::ensure!(
        !moving
            || !matches!(
                instance.status,
                InstanceStatus::Running | InstanceStatus::Starting | InstanceStatus::Stopping
            ),
        "stop the instance before changing its node or workdir"
    );
    instance.spec = manifest.spec;
    instance.generation = instance.generation.saturating_add(1);
    instance.updated_at = Utc::now();
    let desired = instance.spec.desired_running;
    let node_id = instance.spec.node_id.clone();
    let snap = ApplyInstance::from(&*instance);
    let view = instance.public_view();
    drop(guard);
    state.persist().await?;
    drop(placement);
    util::audit(
        "instance.apply",
        Some(id),
        json!({ "generation": view.generation }),
        "api",
    );

    if is_local_node(&node_id) {
        if desired {
            start_instance_locked(state, id).await?;
        } else {
            stop_instance_locked(state, id).await?;
        }
    } else {
        cluster::send_down(
            state,
            &node_id,
            AgentDown::Apply {
                instance: snap,
                seq: 0,
            },
        )
        .await?;
    }
    get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))
}

fn parse_manifest(id: &str, body: &str) -> anyhow::Result<InstanceManifest> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        if let Ok(m) = serde_json::from_str::<InstanceManifest>(trimmed) {
            return Ok(m);
        }
        let spec: InstanceSpec = serde_json::from_str(trimmed)?;
        return Ok(InstanceManifest {
            api_version: "cocktail.mc/v1".into(),
            kind: "Instance".into(),
            id: id.into(),
            spec,
        });
    }
    if let Ok(m) = serde_yaml::from_str::<InstanceManifest>(trimmed) {
        return Ok(m);
    }
    let spec: InstanceSpec = serde_yaml::from_str(trimmed)?;
    Ok(InstanceManifest {
        api_version: "cocktail.mc/v1".into(),
        kind: "Instance".into(),
        id: id.into(),
        spec,
    })
}

pub async fn list_files(state: &AppState, id: &str, path: &str) -> anyhow::Result<Vec<FileEntry>> {
    let workdir = workdir_of(state, id).await?;
    files::list_files(&workdir, path).await
}

pub async fn read_file(state: &AppState, id: &str, path: &str) -> anyhow::Result<FileContent> {
    let workdir = workdir_of(state, id).await?;
    files::read_file(&workdir, path).await
}

pub async fn read_bytes(
    state: &AppState,
    id: &str,
    path: &str,
) -> anyhow::Result<(String, Vec<u8>)> {
    let workdir = workdir_of(state, id).await?;
    files::read_bytes(&workdir, path).await
}

pub async fn write_file(
    state: &AppState,
    id: &str,
    path: &str,
    content: &str,
) -> anyhow::Result<FileContent> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let workdir = workdir_of(state, id).await?;
    let out = files::write_file(&workdir, path, content).await?;
    util::audit("file.write", Some(id), json!({ "path": path }), "api");
    Ok(out)
}

pub async fn write_bytes(
    state: &AppState,
    id: &str,
    path: &str,
    bytes: &[u8],
) -> anyhow::Result<FileEntry> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let workdir = workdir_of(state, id).await?;
    let out = files::write_bytes(&workdir, path, bytes).await?;
    util::audit(
        "file.upload",
        Some(id),
        json!({ "path": path, "size": bytes.len() }),
        "api",
    );
    Ok(out)
}

pub async fn delete_file(state: &AppState, id: &str, path: &str) -> anyhow::Result<()> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let workdir = workdir_of(state, id).await?;
    files::delete_path(&workdir, path).await?;
    util::audit("file.delete", Some(id), json!({ "path": path }), "api");
    Ok(())
}

pub async fn mkdir(state: &AppState, id: &str, path: &str) -> anyhow::Result<FileEntry> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let workdir = workdir_of(state, id).await?;
    let out = files::mkdir(&workdir, path).await?;
    util::audit("file.mkdir", Some(id), json!({ "path": path }), "api");
    Ok(out)
}

pub async fn install_local_jar(
    state: &crate::state::SharedState,
    id: &str,
    jar_path: &str,
    bytes: Vec<u8>,
    core: Option<String>,
    accept_eula: bool,
) -> anyhow::Result<InstanceView> {
    let jar_path = jar_path.to_string();
    run_instance_mutation(state, id, move |state, id| async move {
        install_local_jar_locked(&state, &id, &jar_path, &bytes, core, accept_eula).await
    })
    .await
}

pub(crate) async fn install_local_jar_locked(
    state: &AppState,
    id: &str,
    jar_path: &str,
    bytes: &[u8],
    core: Option<String>,
    accept_eula: bool,
) -> anyhow::Result<InstanceView> {
    let view = stopped_local_instance(state, id).await?;

    let jar_rel = {
        let p = jar_path.trim().trim_start_matches(['/', '\\']);
        if p.is_empty() {
            "server.jar".to_string()
        } else if p.to_ascii_lowercase().ends_with(".jar") {
            p.replace('\\', "/")
        } else {
            format!("{}/server.jar", p.trim_end_matches('/'))
        }
    };
    if bytes.is_empty() {
        anyhow::bail!("jar file is empty");
    }

    files::write_bytes_stopped(id, &view.spec.workdir, &jar_rel, bytes).await?;
    let (command, args) = util::java_jar_startup(&jar_rel);

    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    instance.spec.command = Some(command);
    instance.spec.args = args;
    instance.spec.core = core
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| "custom".into());
    if accept_eula {
        instance.spec.eula_accepted = true;
        util::write_eula(&instance.spec.workdir, true)?;
    }
    instance.updated_at = Utc::now();
    let out = instance.public_view();
    drop(guard);
    state.persist().await?;
    util::audit(
        "jar.install",
        Some(id),
        json!({ "path": jar_rel, "size": bytes.len() }),
        "api",
    );
    Ok(out)
}

pub async fn set_startup_jar(
    state: &AppState,
    id: &str,
    jar_path: &str,
) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let view = stopped_local_instance(state, id).await?;
    let jar_rel = jar_path
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if jar_rel.is_empty() || !jar_rel.to_ascii_lowercase().ends_with(".jar") {
        anyhow::bail!("jar_path must end with .jar");
    }
    if !files::jar_exists(&view.spec.workdir, &jar_rel).await? {
        anyhow::bail!("jar not found: {jar_rel}");
    }
    let (command, args) = util::java_jar_startup(&jar_rel);
    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    instance.spec.command = Some(command);
    instance.spec.args = args;
    if instance.spec.core == "demo" {
        instance.spec.core = "custom".into();
    }
    instance.updated_at = Utc::now();
    let out = instance.public_view();
    drop(guard);
    state.persist().await?;
    util::audit(
        "jar.set_startup",
        Some(id),
        json!({ "path": jar_rel }),
        "api",
    );
    Ok(out)
}

pub async fn create_backup(state: &AppState, id: &str) -> anyhow::Result<BackupInfo> {
    let workdir = workdir_of(state, id).await?;
    let bak = files::create_backup(id, &workdir).await?;
    let keep = get_instance(state, id)
        .await
        .map(|v| v.spec.backup_keep.max(1))
        .unwrap_or(7);
    let _ = files::prune_backups(id, keep).await;
    util::audit("backup.create", Some(id), json!({ "id": bak.id }), "api");
    Ok(bak)
}

pub async fn list_backups(state: &AppState, id: &str) -> anyhow::Result<Vec<BackupInfo>> {
    if get_instance(state, id).await.is_none() {
        anyhow::bail!("instance not found");
    }
    files::list_backups(id).await
}

/// 备份 ID 必须是 `data/backups/<instance_id>/` 下的单层文件名。
///
/// axum 的 `Path` 提取器会对路径参数做 percent-decode：`%2E%2E%2F` 在这里会变成
/// `../`。如果不校验，`DELETE /instances/{id}/backups/..` 会把 `data/backups`
/// 整个删掉，`../x` 还能删/读 `data` 下的任意相对路径文件。控制面先拒绝，
/// cocktail-init 的 `backup_path` 也会再校验一次（纵深防御）。
fn validate_backup_id(backup_id: &str) -> anyhow::Result<()> {
    let single = std::path::Path::new(backup_id)
        .file_name()
        .and_then(|name| name.to_str());
    if backup_id.is_empty() || single != Some(backup_id) || backup_id.contains("..") {
        anyhow::bail!("非法备份名");
    }
    Ok(())
}

pub async fn delete_backup(state: &AppState, id: &str, backup_id: &str) -> anyhow::Result<()> {
    validate_backup_id(backup_id)?;
    if get_instance(state, id).await.is_none() {
        anyhow::bail!("instance not found");
    }
    files::delete_backup(id, backup_id).await?;
    util::audit("backup.delete", Some(id), json!({ "id": backup_id }), "api");
    Ok(())
}

pub async fn restore_backup(
    state: &crate::state::SharedState,
    id: &str,
    backup_id: &str,
) -> anyhow::Result<()> {
    validate_backup_id(backup_id)?;
    let lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let state = std::sync::Arc::clone(state);
    let id = id.to_string();
    let backup_id = backup_id.to_string();
    let actor = crate::util::current_actor("api");
    // Once restoration starts, retain the lock even if the HTTP client disconnects.
    tokio::spawn(crate::util::with_actor(actor, async move {
        let _lifecycle = lifecycle;
        restore_backup_locked(&state, &id, &backup_id).await
    }))
    .await?
}

async fn restore_backup_locked(state: &AppState, id: &str, backup_id: &str) -> anyhow::Result<()> {
    let view = stopped_local_instance(state, id).await?;

    // A-03：恢复前自动快照（不裁剪保留数），失败则取消恢复，避免不可逆覆盖。
    // 工作目录不存在时没有可覆盖内容，跳过快照直接恢复。
    let workdir_exists = std::path::Path::new(&view.spec.workdir).try_exists()?;
    let pre_restore = if workdir_exists {
        match files::create_backup(id, &view.spec.workdir).await {
            Ok(bak) => {
                state.publish(InstanceEvent::Log {
                    instance_id: id.to_string(),
                    line: LogLine {
                        ts: Utc::now(),
                        stream: "system".into(),
                        line: format!("恢复前自动备份：{}", bak.id),
                    },
                });
                Some(bak.id)
            }
            Err(e) => {
                util::audit(
                    "backup.restore_aborted",
                    Some(id),
                    json!({ "id": backup_id, "error": format!("{e:#}") }),
                    "api",
                );
                return Err(anyhow::anyhow!("无法创建恢复前快照，已取消恢复：{e:#}"));
            }
        }
    } else {
        tracing::warn!(%id, "restore: workdir missing, skipping pre-restore snapshot");
        None
    };

    files::restore_backup(id, backup_id, &view.spec.workdir).await?;
    util::audit(
        "backup.restore",
        Some(id),
        json!({ "id": backup_id, "pre_restore": pre_restore }),
        "api",
    );
    Ok(())
}

pub async fn get_properties(state: &AppState, id: &str) -> anyhow::Result<Vec<PropertyEntry>> {
    let workdir = workdir_of(state, id).await?;
    let path = files::resolve_in_workdir(&workdir, "server.properties").await?;
    Ok(util::read_properties(&path)?
        .into_iter()
        .map(|(key, value)| PropertyEntry { key, value })
        .collect())
}

pub async fn set_properties(
    state: &AppState,
    id: &str,
    entries: &[PropertyEntry],
) -> anyhow::Result<Vec<PropertyEntry>> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let _placement = state.placement_lock.lock().await;
    let workdir = workdir_of(state, id).await?;
    let path = files::resolve_in_workdir(&workdir, "server.properties").await?;
    // A-06：修改 server-port 必须与实例端口账本走同一校验，否则会绕过端口唯一约束。
    let mut ports = entries.iter().filter(|e| e.key == "server-port");
    let new_port = ports
        .next()
        .map(|entry| entry.value.trim().parse::<u16>())
        .transpose()?;
    anyhow::ensure!(
        ports.next().is_none() && new_port != Some(0),
        "invalid or duplicate server-port"
    );
    anyhow::ensure!(
        entries.iter().all(|entry| !entry.key.is_empty()
            && entry
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            && !entry.value.contains(['\r', '\n'])),
        "invalid property key or value"
    );
    let current = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if let Some(p) = new_port {
        ensure_port_free(state, p, &current.spec.node_id, Some(id)).await?;
    }
    let mut pairs: Vec<(String, String)> = entries
        .iter()
        .map(|e| (e.key.clone(), e.value.clone()))
        .collect();
    // Removing the property would silently use Minecraft's default port.
    if new_port.is_none() {
        pairs.push(("server-port".into(), current.spec.port.to_string()));
    }
    util::write_properties(&path, &pairs)?;
    if let Some(p) = new_port {
        let mut guard = state.instances.write().await;
        if let Some(inst) = guard.get_mut(id) {
            inst.spec.port = p;
            inst.updated_at = Utc::now();
        }
        drop(guard);
        state.persist().await?;
    }
    get_properties(state, id).await
}

pub async fn list_plugins(state: &AppState, id: &str) -> anyhow::Result<Vec<PluginInfo>> {
    let workdir = workdir_of(state, id).await?;
    let mut out = Vec::new();
    for folder in ["plugins", "mods"] {
        let dir = PathBuf::from(&workdir).join(folder);
        std::fs::create_dir_all(&dir)?;
        for ent in std::fs::read_dir(dir)? {
            let ent = ent?;
            let name = ent.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".jar") && !name.ends_with(".jar.disabled") {
                continue;
            }
            let enabled = name.ends_with(".jar") && !name.ends_with(".jar.disabled");
            out.push(PluginInfo {
                name: name.clone(),
                path: format!("{folder}/{name}"),
                size: ent.metadata()?.len(),
                enabled,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub async fn set_plugin_enabled(
    state: &AppState,
    id: &str,
    name: &str,
    enabled: bool,
) -> anyhow::Result<PluginInfo> {
    let workdir = workdir_of(state, id).await?;
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();

    let mut current = None;
    let mut folder = "plugins";
    for f in ["plugins", "mods"] {
        let candidate = PathBuf::from(&workdir).join(f).join(&base);
        if candidate.exists() {
            current = Some(candidate);
            folder = f;
            break;
        }
    }
    let current = current.ok_or_else(|| anyhow::anyhow!("plugin not found"))?;
    let root = PathBuf::from(&workdir).join(folder);

    let dest = if enabled {
        let n = base.trim_end_matches(".disabled").to_string();
        root.join(n)
    } else if base.ends_with(".disabled") {
        current.clone()
    } else {
        root.join(format!("{base}.disabled"))
    };

    if current != dest {
        std::fs::rename(&current, &dest)?;
    }
    let meta = std::fs::metadata(&dest)?;
    let final_name = dest.file_name().unwrap().to_string_lossy().into_owned();
    Ok(PluginInfo {
        name: final_name.clone(),
        path: format!("{folder}/{final_name}"),
        size: meta.len(),
        enabled: !final_name.ends_with(".disabled"),
    })
}

pub async fn install_modrinth(
    state: &AppState,
    id: &str,
    req: super::modrinth::InstallModrinthRequest,
) -> anyhow::Result<super::modrinth::InstallResult> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;

    let version = super::modrinth::pick_version(&req).await?;
    if version.primary_url.is_empty() {
        anyhow::bail!("no download URL");
    }
    let project_type = req.project_type.as_deref().unwrap_or("");
    let target =
        super::modrinth::infer_target(project_type, &version.loaders, req.target.as_deref());
    let filename = version.primary_filename.clone();
    let safe_name = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("modrinth.jar")
        .to_string();
    if !safe_name.to_ascii_lowercase().ends_with(".jar")
        && !safe_name.to_ascii_lowercase().ends_with(".zip")
    {
        anyhow::bail!("unsupported file type from Modrinth: {safe_name}");
    }

    let bytes = super::modrinth::download_bytes(&version.primary_url, &safe_name).await?;
    let rel = format!("{target}/{safe_name}");
    files::write_bytes(&view.spec.workdir, &rel, &bytes).await?;
    util::audit(
        "modrinth.install",
        Some(id),
        json!({
            "project_id": req.project_id,
            "version_id": version.id,
            "path": rel,
            "size": bytes.len(),
        }),
        "api",
    );
    Ok(super::modrinth::InstallResult {
        path: rel,
        filename: safe_name,
        size: bytes.len() as u64,
        project_id: req.project_id,
        version_id: version.id,
        version_number: version.version_number,
        target,
    })
}

pub async fn install_hangar(
    state: &AppState,
    id: &str,
    req: super::hangar::InstallRequest,
) -> anyhow::Result<super::hangar::InstallResult> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let version = super::hangar::pick_version(&req).await?;
    let safe_name = version
        .filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("hangar.jar")
        .to_string();
    let bytes = super::hangar::download_bytes(&version.download_url, &safe_name).await?;
    let rel = format!("plugins/{safe_name}");
    files::write_bytes(&view.spec.workdir, &rel, &bytes).await?;
    util::audit(
        "hangar.install",
        Some(id),
        json!({
            "slug": req.slug,
            "version": version.name,
            "path": rel,
            "size": bytes.len(),
        }),
        "api",
    );
    Ok(super::hangar::InstallResult {
        path: rel,
        filename: safe_name,
        size: bytes.len() as u64,
        slug: req.slug,
        version: version.name,
        platform: version.platform,
    })
}

pub async fn install_spiget(
    state: &AppState,
    id: &str,
    req: super::spiget::InstallRequest,
) -> anyhow::Result<super::spiget::InstallResult> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let (bytes, filename, version_id, version_name) =
        super::spiget::download_resource(&req).await?;
    let safe_name = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("spiget.jar")
        .to_string();
    let rel = format!("plugins/{safe_name}");
    files::write_bytes(&view.spec.workdir, &rel, &bytes).await?;
    util::audit(
        "spiget.install",
        Some(id),
        json!({
            "resource_id": req.resource_id,
            "version_id": version_id,
            "path": rel,
            "size": bytes.len(),
        }),
        "api",
    );
    Ok(super::spiget::InstallResult {
        path: rel,
        filename: safe_name,
        size: bytes.len() as u64,
        resource_id: req.resource_id,
        version_id,
        version_name,
    })
}

pub async fn list_schedules(state: &AppState) -> Vec<Schedule> {
    state.schedules.read().await.clone()
}

pub async fn create_schedule(
    state: &AppState,
    req: CreateScheduleRequest,
) -> anyhow::Result<Schedule> {
    let _lifecycle = state
        .instance_lifecycle_lock(&req.instance_id)
        .lock_owned()
        .await;
    if get_instance(state, &req.instance_id).await.is_none() {
        anyhow::bail!("instance not found");
    }
    if req.every_secs < 30 {
        anyhow::bail!("every_secs must be >= 30");
    }
    if req.every_secs > MAX_SCHEDULE_SECS {
        anyhow::bail!("every_secs must be <= {MAX_SCHEDULE_SECS}");
    }
    if matches!(req.kind, ScheduleKind::Command)
        && req
            .command
            .as_deref()
            .is_none_or(|cmd| cmd.trim().is_empty())
    {
        anyhow::bail!("command is required for a command schedule");
    }
    let schedule = Schedule {
        id: Uuid::new_v4().to_string(),
        instance_id: req.instance_id,
        kind: req.kind,
        every_secs: req.every_secs,
        command: req.command,
        enabled: req.enabled,
        consecutive_failures: 0,
        next_run_at: Utc::now()
            .checked_add_signed(Duration::seconds(req.every_secs as i64))
            .ok_or_else(|| anyhow::anyhow!("schedule time out of range"))?,
    };
    state
        .update_schedules(|next| {
            next.push(schedule.clone());
            Ok(schedule)
        })
        .await
}

pub async fn delete_schedule(state: &AppState, id: &str) -> anyhow::Result<()> {
    state
        .update_schedules(|next| {
            let before = next.len();
            next.retain(|s| s.id != id);
            anyhow::ensure!(next.len() != before, "schedule not found");
            Ok(())
        })
        .await
}

/// 判断一条 `StatusChanged` 事件是否仍应作用到实例上。
///
/// 事件与直接写状态可能交错：spawn 失败回滚等路径是直接改 `status`/`updated_at`
/// 而不发 `StatusChanged`（避免触发 auto_restart）。若实例在本事件时间之后已被
/// 更新，这条事件就是过期的——例如回滚成 `Crashed` 后又被迟到的 `Starting`
/// 事件覆盖（`can_apply_over` 允许 Crashed → Starting），实例会卡在 Starting。
fn status_event_applies(
    inst: &Instance,
    at: chrono::DateTime<Utc>,
    status: InstanceStatus,
) -> bool {
    at >= inst.updated_at && status.can_apply_over(inst.status)
}

pub async fn apply_event(state: &std::sync::Arc<AppState>, event: &InstanceEvent) {
    match event {
        InstanceEvent::StatusChanged {
            instance_id,
            status,
            at,
        } => {
            let mut restart = None;
            let mut exhausted = false;
            let mut webhook: Option<(Option<String>, String, String)> = None;
            {
                let mut guard = state.instances.write().await;
                if let Some(inst) = guard.get_mut(instance_id) {
                    if !status_event_applies(inst, *at, *status) {
                        return;
                    }
                    if matches!(status, InstanceStatus::Crashed | InstanceStatus::Stopped)
                        && inst.status == InstanceStatus::Running
                        && inst
                            .last_restart_at
                            .is_some_and(|last| *at - last >= RESTART_WINDOW)
                    {
                        inst.restart_attempts = 0;
                        inst.last_restart_at = None;
                    }
                    inst.status = *status;
                    inst.updated_at = *at;
                    if matches!(status, InstanceStatus::Crashed | InstanceStatus::Stopped)
                        && inst.spec.desired_running
                    {
                        exhausted = inst.restart_attempts >= MAX_INSTANCE_RESTARTS;
                        if exhausted
                            || (*status == InstanceStatus::Crashed && !inst.spec.auto_restart)
                        {
                            inst.spec.desired_running = false;
                        } else if *status == InstanceStatus::Crashed {
                            restart = Some((inst.generation, restart_delay(inst.restart_attempts)));
                        }
                    }
                    if matches!(*status, InstanceStatus::Stopped | InstanceStatus::Crashed) {
                        inst.process = None;
                        inst.last_pid = None;
                        inst.last_start_time = None;
                        if *status != InstanceStatus::Stopping {
                            inst.docker_container = None;
                        }
                    }
                    if *status == InstanceStatus::Crashed {
                        webhook = Some((
                            inst.spec.webhook_url.clone(),
                            inst.id.clone(),
                            inst.spec.name.clone(),
                        ));
                    }
                }
            }
            let _ = state.persist().await;
            if let Some((inst_url, id, name)) = webhook {
                let url = match inst_url {
                    Some(u) if !u.is_empty() => Some(u),
                    _ => state.effective_webhook().await,
                };
                if let Some(url) = url {
                    let sid = id.clone();
                    let sname = name.clone();
                    tokio::spawn(async move {
                        util::notify_webhook(&url, &sid, "crashed", &sname).await;
                    });
                }
                let state = std::sync::Arc::clone(state);
                let sid = id.clone();
                let sname = name.clone();
                tokio::spawn(async move {
                    crate::ops::notify_event(
                        &state,
                        "崩溃",
                        &format!("{sname} ({sid}) 进程异常退出"),
                    )
                    .await;
                    crate::automations::on_crash(&state, &sid, &sname).await;
                });
            }
            if exhausted {
                util::audit(
                    "instance.restart_limit",
                    Some(instance_id),
                    json!({"limit":MAX_INSTANCE_RESTARTS}),
                    "controller",
                );
                state.publish(InstanceEvent::Log {
                    instance_id: instance_id.clone(),
                    line: LogLine {
                        ts: Utc::now(),
                        stream: "system".into(),
                        line: format!(
                            "已达到自动重启上限（{MAX_INSTANCE_RESTARTS} 次），请检查日志后手动启动"
                        ),
                    },
                });
            }
            if let Some((generation, delay)) = restart {
                let id = instance_id.clone();
                let state = std::sync::Arc::clone(state);
                tokio::spawn(async move {
                    tokio::time::sleep(delay.to_std().unwrap_or_default()).await;
                    let _lifecycle = state.instance_lifecycle_lock(&id).lock_owned().await;
                    let Some(view) = get_instance(&state, &id).await else {
                        return;
                    };
                    if view.generation != generation
                        || !view.desired_running
                        || !view.spec.auto_restart
                        || view.status != InstanceStatus::Crashed
                    {
                        return;
                    }
                    if let Err(e) = try_restart_locked(&state, &id).await {
                        tracing::warn!(error = %e, %id, "auto-restart failed");
                    }
                });
            }
        }
        InstanceEvent::Metric {
            instance_id,
            sample,
        } => {
            let mut guard = state.instances.write().await;
            let Some(inst) = guard.get_mut(instance_id) else {
                return;
            };
            // Agent sample clocks must not move the lifecycle timestamp in either direction.
            if inst
                .last_metrics
                .as_ref()
                .is_some_and(|last| last.ts >= sample.ts)
            {
                return;
            }
            inst.last_metrics = Some(sample.clone());
            drop(guard);
            let mut hist = state.metric_history.write().await;
            let buf = hist
                .entry(instance_id.clone())
                .or_insert_with(std::collections::VecDeque::new);
            buf.push_back(sample.clone());
            while buf.len() > crate::state::METRIC_BUFFER {
                buf.pop_front();
            }
        }
        InstanceEvent::Log { instance_id, line } => {
            util::append_instance_log(instance_id, &line.stream, &line.line);
            super::players::ingest_line(state, instance_id, &line.line).await;
            if let Some(names) = super::players::parse_online_players(&line.line) {
                let mut guard = state.instances.write().await;
                if let Some(inst) = guard.get_mut(instance_id) {
                    inst.last_players = names;
                }
            }
        }
        InstanceEvent::DownloadProgress { .. } => {}
    }
}

pub async fn install_core(
    state: &crate::state::SharedState,
    id: &str,
    req: super::versions::InstallRequest,
) -> anyhow::Result<InstanceView> {
    run_instance_mutation(state, id, move |state, id| async move {
        install_core_locked(&state, &id, req).await
    })
    .await
}

async fn install_core_locked(
    state: &AppState,
    id: &str,
    req: super::versions::InstallRequest,
) -> anyhow::Result<InstanceView> {
    let view = stopped_local_instance(state, id).await?;

    let (command, args) = super::versions::download_and_install(
        id,
        &view.spec.workdir,
        &req.core,
        &req.version,
        req.loader.as_deref(),
    )
    .await?;

    let mut guard = state.instances.write().await;
    let instance = guard
        .get_mut(id)
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    instance.spec.command = Some(command);
    instance.spec.args = args;
    instance.spec.core = req.core.clone();
    instance.spec.mc_version = Some(req.version.clone());
    instance.updated_at = Utc::now();
    let out = instance.public_view();
    drop(guard);
    state.persist().await?;
    util::audit(
        "core.install",
        Some(id),
        json!({ "core": req.core, "version": req.version, "loader": req.loader }),
        "api",
    );
    Ok(out)
}

pub async fn list_players(state: &AppState, id: &str) -> anyhow::Result<Vec<PlayerInfo>> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    Ok(super::players::list_enriched(state, id, &view.last_players).await)
}

pub async fn probe_players(state: &AppState, id: &str) -> anyhow::Result<Vec<PlayerInfo>> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if view.status == InstanceStatus::Running
        && view.last_metrics.as_ref().and_then(|m| m.tps).is_some()
    {
        let _ = send_command(
            state,
            id,
            CommandRequest {
                command: "list".into(),
            },
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    list_players(state, id).await
}

/// A-11：玩家名（Minecraft 规则）统一校验，拒绝空白、控制字符与命令分隔符。
pub fn validate_player_name(name: &str) -> anyhow::Result<()> {
    let ok = (1..=16).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
        anyhow::bail!("非法玩家名：只允许 1-16 位字母、数字或下划线");
    }
    Ok(())
}

/// 玩家操作理由会拼进控制台命令，去掉换行/控制字符并限制长度，避免命令注入。
fn sanitize_player_reason(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let limited: String = trimmed.chars().take(200).collect();
    if limited.is_empty() {
        "Kicked by Cocktail Manager".into()
    } else {
        limited
    }
}

pub async fn player_action(
    state: &AppState,
    id: &str,
    name: &str,
    action: &str,
    reason: Option<String>,
) -> anyhow::Result<()> {
    validate_player_name(name)?;
    let cmd = match action {
        "kick" => {
            let r = reason
                .map(|r| sanitize_player_reason(&r))
                .unwrap_or_else(|| "Kicked by Cocktail Manager".into());
            format!("kick {name} {r}")
        }
        "ban" => {
            let r = reason
                .map(|r| sanitize_player_reason(&r))
                .unwrap_or_else(|| "Banned by Cocktail Manager".into());
            format!("ban {name} {r}")
        }
        "pardon" => format!("pardon {name}"),
        "op" => format!("op {name}"),
        "deop" => format!("deop {name}"),
        "whitelist" => format!("whitelist add {name}"),
        "unwhitelist" => format!("whitelist remove {name}"),
        other => anyhow::bail!("unknown action: {other}"),
    };
    send_command(
        state,
        id,
        CommandRequest {
            command: cmd.clone(),
        },
    )
    .await?;
    util::audit(
        "player.action",
        Some(id),
        json!({ "player": name, "action": action, "command": cmd }),
        "api",
    );
    Ok(())
}

pub async fn list_worlds(
    state: &AppState,
    id: &str,
) -> anyhow::Result<Vec<super::worlds::WorldInfo>> {
    let workdir = workdir_of(state, id).await?;
    super::worlds::list_worlds(&workdir)
}

pub async fn reset_world(state: &AppState, id: &str, world: &str) -> anyhow::Result<()> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let view = stopped_local_instance(state, id).await?;
    super::worlds::reset_world(&view.spec.workdir, world)?;
    util::audit("world.reset", Some(id), json!({ "world": world }), "api");
    Ok(())
}

pub async fn export_world(state: &AppState, id: &str, world: &str) -> anyhow::Result<BackupInfo> {
    let workdir = workdir_of(state, id).await?;
    let bak = super::worlds::export_world(&workdir, world, &exports_dir(id)).await?;
    util::audit(
        "world.export",
        Some(id),
        json!({ "world": world, "file": bak.id }),
        "api",
    );
    Ok(bak)
}

pub async fn import_world(
    state: &crate::state::SharedState,
    id: &str,
    world: &str,
    bytes: Vec<u8>,
) -> anyhow::Result<()> {
    let world = world.to_string();
    run_instance_mutation(state, id, move |state, id| async move {
        let view = stopped_local_instance(&state, &id).await?;
        super::worlds::import_world(&view.spec.workdir, &world, &bytes).await?;
        util::audit("world.import", Some(&id), json!({ "world": world }), "api");
        Ok(())
    })
    .await
}

async fn workdir_of(state: &AppState, id: &str) -> anyhow::Result<String> {
    let inst = state
        .instances
        .read()
        .await
        .get(id)
        .map(|i| (i.spec.workdir.clone(), i.spec.node_id.clone()))
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if !is_local_node(&inst.1) {
        anyhow::bail!("远程节点上的文件/备份请在该节点本机处理；控制面当前仅代理本机工作目录");
    }
    ensure_exclusive_workdir(state, &inst.0, Some(id)).await?;
    Ok(inst.0)
}

/// Call with the instance lifecycle lock held. Fail closed when runtime state is unknown.
pub(crate) async fn stopped_local_instance(
    state: &AppState,
    id: &str,
) -> anyhow::Result<InstanceView> {
    let (view, pid, container) = {
        let guard = state.instances.read().await;
        let inst = guard
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
        (
            inst.public_view(),
            inst.process.as_ref().map(|h| h.child_id).or(inst.last_pid),
            inst.docker_container.clone(),
        )
    };
    anyhow::ensure!(
        is_local_node(&view.spec.node_id) && files::workdir_within_root(&view.spec.workdir),
        "local instance workdir required"
    );
    ensure_exclusive_workdir(state, &view.spec.workdir, Some(id)).await?;
    anyhow::ensure!(
        !matches!(
            view.status,
            InstanceStatus::Running | InstanceStatus::Starting | InstanceStatus::Stopping
        ),
        "stop the instance before modifying its files"
    );
    anyhow::ensure!(
        !runtime_is_alive(pid, container.as_deref(), view.spec.runtime).await?
            && process::lookup(id).await?.is_none(),
        "instance is still managed by runtime; stop the instance first"
    );
    Ok(view)
}

/// A disconnected API caller must not release a lifecycle lock while an
/// installation or world mutation is still finishing in the runtime.
pub(crate) async fn run_instance_mutation<T, F, Fut>(
    state: &crate::state::SharedState,
    id: &str,
    op: F,
) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce(crate::state::SharedState, String) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
{
    let lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let state = std::sync::Arc::clone(state);
    let id = id.to_string();
    let actor = crate::util::current_actor("api");
    tokio::spawn(crate::util::with_actor(actor, async move {
        let _lifecycle = lifecycle;
        op(state, id).await
    }))
    .await?
}

async fn ensure_port_free(
    state: &AppState,
    port: u16,
    node_id: &str,
    except_id: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(port != 0, "port must be between 1 and 65535");
    // A-06：本地节点额外做一次真实 bind 探测，发现被非本产品进程占用的情况。
    // - 实例自身正在运行：端口必然被自己占用，跳过探测；
    // - 实例自身已停止但保留该端口（重启场景）：探测只告警不阻断，
    //   避免 Windows 上 TIME_WAIT 造成重启误判；
    // - 其他情况：探测失败视为端口冲突。
    if is_local_node(node_id) && port > 0 {
        let owned = if let Some(id) = except_id {
            let guard = state.instances.read().await;
            guard.get(id).is_some_and(|inst| {
                inst.spec.port == port
                    && (inst.spec.node_id == node_id
                        || (is_local_node(&inst.spec.node_id) && is_local_node(node_id)))
            })
        } else {
            false
        };
        let own_running = if owned {
            let guard = state.instances.read().await;
            except_id.is_some_and(|id| {
                guard.get(id).is_some_and(|inst| {
                    matches!(
                        inst.status,
                        InstanceStatus::Running | InstanceStatus::Starting
                    )
                })
            })
        } else {
            false
        };
        if !own_running {
            let probe_port = port;
            let in_use = tokio::task::spawn_blocking(move || port_in_use(probe_port))
                .await
                .unwrap_or(false);
            if in_use {
                if owned {
                    tracing::warn!(
                        port,
                        "port still in use by this instance while (re)starting; allowing"
                    );
                } else {
                    anyhow::bail!("port {port} is already in use on this host");
                }
            }
        }
    }

    let guard = state.instances.read().await;
    for inst in guard.values() {
        if Some(inst.id.as_str()) == except_id {
            continue;
        }
        let same_node = inst.spec.node_id == node_id
            || (is_local_node(&inst.spec.node_id) && is_local_node(node_id));
        if !same_node {
            continue;
        }
        if inst.spec.port == port
            && matches!(
                inst.status,
                InstanceStatus::Running | InstanceStatus::Starting
            )
        {
            anyhow::bail!(
                "port {port} already in use by instance '{}'",
                inst.spec.name
            );
        }
        // 端口账本：任何状态下同节点端口都必须唯一（更新时也不例外）。
        if inst.spec.port == port {
            anyhow::bail!(
                "port {port} already assigned to instance '{}'",
                inst.spec.name
            );
        }
    }
    Ok(())
}

async fn ensure_exclusive_workdir(
    state: &AppState,
    workdir: &str,
    except_id: Option<&str>,
) -> anyhow::Result<()> {
    if !files::workdir_within_root(workdir) {
        anyhow::bail!(
            "文件根必须位于实例目录下：{}",
            files::instances_root().to_string_lossy()
        );
    }
    let guard = state.instances.read().await;
    for inst in guard.values() {
        if except_id.is_some_and(|id| inst.id == id) {
            continue;
        }
        if files::workdirs_conflict(workdir, &inst.spec.workdir) {
            anyhow::bail!(
                "文件根 '{}' 已被实例 '{}' 占用，每个杯子必须独占目录",
                workdir,
                inst.spec.name
            );
        }
    }
    Ok(())
}

/// 连续失败达到该次数后停止计划任务并发出面板事件。
const MAX_SCHEDULE_FAILURES: u32 = 5;
/// 单次失败后的短重试间隔（秒）。
const SCHEDULE_RETRY_SECS: i64 = 60;

#[allow(dead_code)]
pub async fn run_due_schedules(state: &std::sync::Arc<AppState>) {
    let Ok(_tick) = state.scheduler_tick.try_lock() else {
        return;
    };
    let now = Utc::now();
    let due: Vec<Schedule> = {
        let guard = state.schedules.read().await;
        guard
            .iter()
            .filter(|s| s.enabled && s.next_run_at <= now)
            .cloned()
            .collect()
    };
    for sched in due {
        // Reserve this occurrence durably before dispatch. If the controller
        // exits before completion we skip this occurrence instead of replaying a command.
        let interval = Duration::seconds(sched.every_secs.clamp(30, MAX_SCHEDULE_SECS) as i64);
        let reserved = Utc::now() + interval;
        if let Err(error) = state
            .update_schedules(|next| {
                let entry = next
                    .iter_mut()
                    .find(|s| s.id == sched.id && s.enabled && s.next_run_at == sched.next_run_at)
                    .ok_or_else(|| anyhow::anyhow!("schedule changed before dispatch"))?;
                entry.next_run_at = reserved;
                Ok(())
            })
            .await
        {
            tracing::warn!(%error, schedule_id = %sched.id, "skipped schedule");
            continue;
        }
        let outcome: anyhow::Result<()> = match sched.kind {
            ScheduleKind::Backup => {
                match crate::jobs::create_backup(
                    state,
                    &sched.instance_id,
                    &format!("schedule:{}", sched.id),
                    None,
                )
                .await
                {
                    Ok(_) => {
                        let keep = get_instance(state, &sched.instance_id)
                            .await
                            .map(|v| v.spec.backup_keep.max(1))
                            .unwrap_or(7);
                        if let Err(e) = files::prune_backups(&sched.instance_id, keep).await {
                            tracing::warn!(schedule_id = %sched.id, error = %e, "schedule backup prune failed");
                        }
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            ScheduleKind::Restart => crate::jobs::restart_instance(
                state,
                &sched.instance_id,
                &format!("schedule:{}", sched.id),
                None,
            )
            .await
            .map(|_| ()),
            ScheduleKind::Command => match &sched.command {
                Some(cmd) => {
                    send_command(
                        state,
                        &sched.instance_id,
                        CommandRequest {
                            command: cmd.clone(),
                        },
                    )
                    .await
                }
                None => Err(anyhow::anyhow!("命令计划任务缺少 command")),
            },
        };

        let now = Utc::now();
        let failures = if outcome.is_err() {
            sched.consecutive_failures.saturating_add(1)
        } else {
            0
        };
        let disable = failures >= MAX_SCHEDULE_FAILURES;
        let next_run_at = now
            + if failures > 0 && !disable {
                Duration::seconds(SCHEDULE_RETRY_SECS)
            } else {
                interval
            };
        if let Err(error) = state
            .update_schedules(|next| {
                let entry = next
                    .iter_mut()
                    .find(|s| s.id == sched.id && s.next_run_at == reserved)
                    .ok_or_else(|| anyhow::anyhow!("schedule removed during execution"))?;
                entry.next_run_at = next_run_at;
                entry.consecutive_failures = failures;
                entry.enabled = !disable;
                Ok(())
            })
            .await
        {
            tracing::error!(%error, schedule_id = %sched.id, "cannot record schedule outcome");
            continue;
        }

        if let Err(e) = &outcome {
            util::audit(
                "schedule.run_failed",
                Some(&sched.instance_id),
                json!({
                    "schedule_id": sched.id,
                    "kind": format!("{:?}", sched.kind),
                    "failures": failures,
                    "error": format!("{e:#}"),
                    "retry_at": next_run_at.to_rfc3339(),
                }),
                "scheduler",
            );
            state.publish(InstanceEvent::Log {
                instance_id: sched.instance_id.clone(),
                line: LogLine {
                    ts: now,
                    stream: "system".into(),
                    line: format!(
                        "计划任务 {} 执行失败（连续 {} 次）：{e:#}",
                        sched.id, failures
                    ),
                },
            });
        }

        if disable {
            util::audit(
                "schedule.disabled",
                Some(&sched.instance_id),
                json!({ "schedule_id": sched.id, "failures": failures, "reason": "consecutive failures" }),
                "scheduler",
            );
            crate::automations::emit(
                state,
                "error",
                Some(&sched.instance_id),
                "计划任务已停止",
                &format!(
                    "计划任务 {}（{:?}）连续 {} 次失败，已自动停用；修复失败原因后请删除并重新创建该计划任务。",
                    sched.id, sched.kind, failures
                ),
            )
            .await;
        }
    }
}

pub async fn docker_engine_status() -> super::container::DockerStatus {
    super::container::docker_status().await
}

pub async fn docker_list_images() -> anyhow::Result<Vec<super::container::DockerImage>> {
    super::container::list_images().await
}

pub async fn docker_pull_image(image: &str) -> anyhow::Result<()> {
    super::container::pull_image(image).await
}

pub async fn player_history(state: &AppState, id: &str) -> anyhow::Result<Vec<PlayerInfo>> {
    let _ = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    Ok(super::players::history(state, id).await)
}

pub async fn fleet_summary(state: &AppState) -> FleetSummary {
    let list = list_instances(state).await;
    let mut running = 0;
    let mut stopped = 0;
    let mut starting = 0;
    let mut crashed = 0;
    let mut groups: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut runtimes: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();

    for inst in &list {
        match inst.status {
            InstanceStatus::Running => running += 1,
            InstanceStatus::Starting | InstanceStatus::Stopping => starting += 1,
            InstanceStatus::Crashed => crashed += 1,
            InstanceStatus::Created | InstanceStatus::Stopped => stopped += 1,
        }
        let g = inst.spec.group.clone().unwrap_or_else(|| "default".into());
        *groups.entry(g).or_default() += 1;
        let rt = match inst.spec.runtime {
            RuntimeKind::Docker => "docker",
            RuntimeKind::Podman => "podman",
            RuntimeKind::Process => "process",
        };
        *runtimes.entry(rt.into()).or_default() += 1;
    }

    FleetSummary {
        total: list.len(),
        running,
        stopped,
        starting,
        crashed,
        by_group: groups
            .into_iter()
            .map(|(group, count)| GroupCount { group, count })
            .collect(),
        by_runtime: runtimes
            .into_iter()
            .map(|(runtime, count)| RuntimeCount { runtime, count })
            .collect(),
        docker: super::container::docker_status().await,
    }
}

pub async fn clone_instance(
    state: &AppState,
    id: &str,
    req: CloneInstanceRequest,
) -> anyhow::Result<InstanceView> {
    let _lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
    let _placement = state.placement_lock.lock().await;
    let src = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let src_workdir = src.spec.workdir.clone();
    anyhow::ensure!(
        files::workdir_within_root(&src_workdir),
        "source workdir escapes instances root"
    );
    let new_id = Uuid::new_v4().to_string();
    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{} 副本", src.spec.name));
    let node_id = req
        .node_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| src.spec.node_id.clone());
    if !cluster::node_exists(state, &node_id).await {
        anyhow::bail!("节点不存在：{node_id}");
    }
    let port = match req.port {
        Some(p) => p,
        None => next_free_port(state, &node_id, src.spec.port).await?,
    };
    ensure_port_free(state, port, &node_id, None).await?;
    let workdir = req
        .workdir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| files::default_instance_root(&new_id));
    ensure_exclusive_workdir(state, &workdir, None).await?;

    let copy_data = req.copy_data.unwrap_or(true);
    let skip_logs = req.skip_logs.unwrap_or(true);
    files::copy_instance_tree(&src_workdir, &workdir, copy_data, skip_logs).await?;

    if is_local_node(&node_id) {
        files::ensure_seed_files(&workdir, port, src.spec.eula_accepted).await?;
        files::sync_port(&workdir, port).await?;
    }

    let mut spec = src.spec.clone();
    spec.name = name;
    spec.workdir = workdir;
    spec.port = port;
    spec.node_id = node_id;
    spec.desired_running = false;
    let instance = Instance::with_id(new_id.clone(), spec);
    let view = instance.public_view();
    state.insert_instance(instance).await?;
    state.publish(InstanceEvent::StatusChanged {
        instance_id: new_id.clone(),
        status: InstanceStatus::Created,
        at: view.updated_at,
    });
    let _ = crate::netops::try_apply(state).await;
    util::audit(
        "instance.clone",
        Some(&new_id),
        json!({ "from": id, "port": port, "copy_data": copy_data }),
        "api",
    );
    Ok(view)
}

fn clone_port_candidates(from: u16) -> impl Iterator<Item = u16> {
    const MIN_PORT: u16 = 25566;
    let start = from.wrapping_add(1).max(MIN_PORT);
    (start..=u16::MAX).chain(MIN_PORT..start).take(2000)
}

async fn next_free_port(state: &AppState, node_id: &str, from: u16) -> anyhow::Result<u16> {
    let guard = state.instances.read().await;
    let used: Vec<u16> = guard
        .values()
        .filter(|i| {
            i.spec.node_id == node_id || (is_local_node(&i.spec.node_id) && is_local_node(node_id))
        })
        .map(|i| i.spec.port)
        .collect();
    drop(guard);
    for candidate in clone_port_candidates(from) {
        if !used.contains(&candidate) && !port_in_use(candidate) {
            return Ok(candidate);
        }
    }
    anyhow::bail!("找不到可用端口，请手动指定")
}

pub fn port_in_use(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_err()
}

pub fn free_disk_bytes(path: &str) -> Option<u64> {
    let target = std::path::Path::new(path);
    let probe = if target.exists() {
        target.to_path_buf()
    } else {
        target
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."))
    };
    let out = std::process::Command::new("df")
        .arg("-Pk")
        .arg(&probe)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let avail_kb: u64 = cols.get(3)?.parse().ok()?;
    Some(avail_kb.saturating_mul(1024))
}

fn dir_size_bytes(path: &str) -> u64 {
    fn walk(dir: &std::path::Path, total: &mut u64, depth: u32) {
        if depth > 24 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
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
    let mut total = 0u64;
    walk(std::path::Path::new(path), &mut total, 0);
    total
}

pub async fn preflight_start(state: &AppState, id: &str) -> anyhow::Result<Vec<String>> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let mut warnings = Vec::new();
    if view.spec.runtime == RuntimeKind::Process && !is_local_node(&view.spec.node_id) {
        warnings.push("远程节点实例的资源预检在 agent 侧执行".to_string());
        return Ok(warnings);
    }
    if view.spec.runtime == RuntimeKind::Process && port_in_use(view.spec.port) {
        let ours = {
            let guard = state.instances.read().await;
            guard
                .values()
                .filter(|i| i.spec.port == view.spec.port && i.id != view.id)
                .count()
        };
        if ours == 0 {
            warnings.push(format!(
                "端口 {} 已被本机其他进程占用，启动可能失败",
                view.spec.port
            ));
        }
    }
    let need = view.spec.memory_mib as u64 * 1024 * 1024;
    let workdir = view.spec.workdir.clone();
    let (free, used) =
        tokio::task::spawn_blocking(move || (free_disk_bytes(&workdir), dir_size_bytes(&workdir)))
            .await
            .unwrap_or((None, 0));
    if let Some(free) = free {
        if free < need {
            warnings.push(format!(
                "磁盘可用 {} MiB，低于实例内存上限 {} MiB，备份可能失败",
                free / (1024 * 1024),
                view.spec.memory_mib
            ));
        } else if free < need * 2 {
            warnings.push(format!(
                "磁盘可用 {} MiB 偏紧（当前工作目录已占 {} MiB）",
                free / (1024 * 1024),
                used / (1024 * 1024)
            ));
        }
    }
    if !view.spec.eula_accepted && view.spec.core != "demo" {
        warnings.push("EULA 尚未接受".to_string());
    }
    if view.spec.command.is_none() && !files::jar_exists(&view.spec.workdir, "server.jar").await? {
        warnings.push("未配置启动命令且找不到 server.jar".to_string());
    }
    Ok(warnings)
}

pub async fn detect_mc_version(state: &AppState, id: &str) -> anyhow::Result<Option<String>> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if !is_local_node(&view.spec.node_id) {
        return Ok(None);
    }
    let found = files::guess_mc_version(&view.spec.workdir).await?;
    if let Some(v) = found.as_deref() {
        let mut guard = state.instances.write().await;
        if let Some(inst) = guard.get_mut(id) {
            if inst.spec.mc_version.as_deref() != Some(v) {
                inst.spec.mc_version = Some(v.to_string());
                inst.updated_at = Utc::now();
            }
        }
        drop(guard);
        state.persist().await?;
    }
    Ok(found)
}

pub async fn preflight_report(state: &AppState, id: &str) -> anyhow::Result<PreflightReport> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let warnings = preflight_start(state, id).await?;
    let workdir = view.spec.workdir.clone();
    let (free, used) =
        tokio::task::spawn_blocking(move || (free_disk_bytes(&workdir), dir_size_bytes(&workdir)))
            .await
            .unwrap_or((None, 0));
    let port_busy = view.spec.runtime == RuntimeKind::Process && port_in_use(view.spec.port);
    Ok(PreflightReport {
        instance_id: view.id,
        warnings,
        free_bytes: free,
        used_bytes: used,
        port_busy,
    })
}

pub async fn backup_preview(
    state: &AppState,
    id: &str,
    backup_id: &str,
) -> anyhow::Result<RestorePreview> {
    validate_backup_id(backup_id)?;
    let workdir = workdir_of(state, id).await?;
    let meta = files::backup_meta(id, backup_id).await?;
    let path = files::backup_path(id, backup_id).await?;
    let scan = files::inspect_backup_zip(&path).await?;
    let mut warnings = Vec::new();
    if !scan.has_server_properties {
        warnings.push("备份内没有 server.properties，恢复后端口与配置可能被重置".to_string());
    }
    if !scan.has_level_dat {
        warnings.push("备份内没有 level.dat，可能不是完整的世界存档".to_string());
    }
    if scan.plugin_count == 0 {
        warnings.push("备份内没有插件，恢复后功能可能缺失".to_string());
    }
    let current = files::total_dir_bytes(&workdir).await?;
    if current > scan.size_bytes.saturating_mul(4).max(64 * 1024 * 1024) {
        warnings.push(format!(
            "当前目录 {} MiB 明显大于备份 {} MiB，恢复会丢弃新增内容",
            current / (1024 * 1024),
            scan.size_bytes / (1024 * 1024)
        ));
    }
    Ok(RestorePreview {
        backup_id: backup_id.to_string(),
        size_bytes: meta.size_bytes,
        created_at: meta.created_at.to_rfc3339(),
        entries: scan.entries,
        world_size_bytes: scan.world_bytes,
        plugin_count: scan.plugin_count,
        has_server_properties: scan.has_server_properties,
        has_level_dat: scan.has_level_dat,
        warnings,
    })
}

pub async fn version_compare(state: &AppState, id: &str) -> anyhow::Result<VersionCompare> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    let current = view.spec.mc_version.clone();
    let core = view.spec.core.clone();
    if core == "custom" || core == "demo" {
        return Ok(VersionCompare {
            current,
            latest: None,
            behind: false,
            note: "自定义核心不参与版本比对".into(),
        });
    }
    let versions = super::versions::list_versions(&core)
        .await
        .unwrap_or_default();
    let latest = versions
        .iter()
        .find(|v| v.latest)
        .map(|v| v.id.clone())
        .or_else(|| versions.first().map(|v| v.id.clone()));
    let behind = match (current.as_deref(), latest.as_deref()) {
        (Some(c), Some(l)) => c != l,
        (None, Some(_)) => true,
        _ => false,
    };
    let note = match (current.as_deref(), latest.as_deref()) {
        (Some(c), Some(l)) if c == l => format!("已是最新（{c}）"),
        (Some(c), Some(l)) => format!("本机 {c}，仓库最新 {l}"),
        (None, Some(l)) => format!("未记录版本，仓库最新 {l}"),
        _ => "无法获取远端版本列表（检查代理/网络）".into(),
    };
    Ok(VersionCompare {
        current,
        latest,
        behind,
        note,
    })
}

pub async fn world_download(
    state: &AppState,
    id: &str,
    world: &str,
) -> anyhow::Result<(String, std::path::PathBuf)> {
    let view = get_instance(state, id)
        .await
        .ok_or_else(|| anyhow::anyhow!("instance not found"))?;
    if !is_local_node(&view.spec.node_id) {
        anyhow::bail!("远程节点的世界导出请在该节点本机执行");
    }
    anyhow::ensure!(
        files::workdir_within_root(&view.spec.workdir),
        "instance workdir escapes instances root"
    );
    super::worlds::validate_world_target(&view.spec.workdir, world, true)?;
    let safe = world
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    // A-02：世界导出写入独立的 `data/exports`，不落入 `data/backups`，
    // 以免临时导出文件出现在备份列表 / 被保留策略误删。
    let dir = exports_dir(id);
    tokio::fs::create_dir_all(&dir).await?;
    cleanup_exports(&dir).await;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    // 同一秒并发下载同一世界会写同一个文件并互相删除；随机后缀保证文件名唯一。
    let suffix = Uuid::new_v4().simple().to_string();
    let filename = format!("{safe}-{stamp}-{}.zip", &suffix[..8]);
    let dest = dir.join(&filename);
    let workdir = view.spec.workdir.clone();
    let rel = world.to_string();
    files::pack_subdir_zip(&workdir, &rel, &dest).await?;
    util::audit(
        "world.download",
        Some(id),
        json!({ "world": world, "file": filename }),
        "api",
    );
    Ok((filename, dest))
}

/// 世界导出/临时下载文件目录（与备份目录隔离）。
pub fn exports_dir(instance_id: &str) -> std::path::PathBuf {
    cocktail_shared::paths::data_dir()
        .join("exports")
        .join(instance_id)
}

/// 清理超过 1 天的历史导出文件，避免磁盘无限增长（best-effort）。
/// 与 `worlds::export_world` 共用同一实现，保证下载与导出两条路径的保留策略一致。
async fn cleanup_exports(dir: &std::path::Path) {
    super::worlds::prune_old_exports(dir, super::worlds::EXPORT_TTL);
}

pub async fn world_upload(
    state: &crate::state::SharedState,
    id: &str,
    world: &str,
    bytes: Vec<u8>,
) -> anyhow::Result<u32> {
    let world = world.to_string();
    run_instance_mutation(state, id, move |state, id| async move {
        world_upload_locked(&state, &id, &world, &bytes).await
    })
    .await
}

async fn world_upload_locked(
    state: &AppState,
    id: &str,
    world: &str,
    bytes: &[u8],
) -> anyhow::Result<u32> {
    let view = stopped_local_instance(state, id).await?;
    super::worlds::validate_world_target(&view.spec.workdir, world, false)?;
    let workdir = view.spec.workdir.clone();
    let rel = world.to_string();
    let count = files::extract_zip_into(id, &workdir, &rel, bytes).await?;
    util::audit(
        "world.upload",
        Some(id),
        json!({ "world": world, "files": count }),
        "api",
    );
    Ok(count)
}

pub async fn rescan_version(state: &AppState, id: &str) -> anyhow::Result<Option<String>> {
    let found = detect_mc_version(state, id).await?;
    if let Some(v) = found.as_deref() {
        let view = get_instance(state, id).await;
        if let Some(view) = view {
            if is_local_node(&view.spec.node_id) {
                let _ = files::write_mc_version_marker(&view.spec.workdir, v).await;
            }
        }
    }
    Ok(found)
}

pub async fn bulk_action(state: &AppState, req: BulkActionRequest) -> BulkActionResult {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    for id in req.ids {
        let result = match req.action.as_str() {
            "start" => start_instance(state, &id).await.map(|_| ()),
            "stop" => stop_instance(state, &id).await.map(|_| ()),
            "restart" => restart_instance(state, &id).await.map(|_| ()),
            "delete" => delete_instance(state, &id).await,
            other => Err(anyhow::anyhow!("unknown bulk action: {other}")),
        };
        match result {
            Ok(()) => ok.push(id),
            Err(e) => failed.push(BulkFailure {
                id,
                error: e.to_string(),
            }),
        }
    }
    util::audit(
        "fleet.bulk",
        None,
        json!({ "action": req.action, "ok": ok.len(), "failed": failed.len() }),
        "api",
    );
    BulkActionResult { ok, failed }
}

#[cfg(test)]
mod tests {
    use super::{
        backup_preview, delete_backup, ensure_port_free, restore_backup, status_event_applies,
    };
    use crate::instance::{Instance, InstanceSpec, InstanceStatus, RuntimeKind};
    use crate::state::test_state;
    use chrono::Utc;

    fn spec(name: &str, port: u16, node_id: &str) -> InstanceSpec {
        InstanceSpec {
            name: name.into(),
            workdir: format!("data/instances/{name}"),
            command: None,
            args: Vec::new(),
            memory_mib: 1024,
            core: "vanilla".into(),
            port,
            auto_restart: false,
            eula_accepted: false,
            webhook_url: None,
            runtime: RuntimeKind::Process,
            docker_image: None,
            cpu_limit: None,
            tags: Vec::new(),
            group: None,
            node_id: node_id.into(),
            desired_running: false,
            backup_keep: 7,
            backup_hour: None,
            java_major: None,
            mc_version: None,
        }
    }

    async fn insert(
        state: &crate::state::SharedState,
        id: &str,
        port: u16,
        status: InstanceStatus,
    ) {
        let mut inst = Instance::with_id(id.into(), spec(id, port, "local"));
        inst.status = status;
        state.instances.write().await.insert(id.into(), inst);
    }

    #[tokio::test]
    async fn spec_rejects_external_and_other_instance_workdirs() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "spec-first", 26654, InstanceStatus::Stopped).await;
        insert(&state, "spec-second", 26655, InstanceStatus::Stopped).await;
        let original = super::get_instance(&state, "spec-first").await.unwrap();
        for path in [
            tmp.path().to_string_lossy().into_owned(),
            "data/instances/spec-second".into(),
        ] {
            let mut spec = original.spec.clone();
            spec.workdir = path;
            assert!(
                super::apply_spec_body(
                    &state,
                    "spec-first",
                    &serde_json::to_string(&spec).unwrap()
                )
                .await
                .is_err()
            );
            assert_eq!(
                super::get_instance(&state, "spec-first")
                    .await
                    .unwrap()
                    .spec
                    .workdir,
                original.spec.workdir
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_creates_cannot_share_port_or_workdir() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let spawn = |name: &'static str| {
            let state = state.clone();
            let barrier = barrier.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                crate::api::handlers::testutil::request(&state, "POST", "/api/v1/instances", None,
                    Some(serde_json::json!({ "name":name, "port":26656, "workdir":"data/instances/p1-placement" }))).await.0
            })
        };
        let (first, second) = tokio::join!(spawn("Placement-A"), spawn("Placement-B"));
        let statuses = [first.unwrap(), second.unwrap()];
        assert_eq!(
            statuses
                .iter()
                .filter(|status| **status == axum::http::StatusCode::CREATED)
                .count(),
            1
        );
        assert_eq!(state.instances.read().await.len(), 1);
    }

    #[tokio::test]
    async fn node_change_checks_destination_port() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "moving", 26657, InstanceStatus::Stopped).await;
        {
            let conn = state.db.get().unwrap();
            crate::db::insert_agent_node(&conn, "agent-test", "agent-test", "hash").unwrap();
        }
        let mut destination = Instance::with_id(
            "destination".into(),
            spec("destination", 26657, "agent-test"),
        );
        destination.status = InstanceStatus::Stopped;
        state
            .instances
            .write()
            .await
            .insert(destination.id.clone(), destination);
        let err = super::update_instance(
            &state,
            "moving",
            crate::instance::UpdateInstanceRequest {
                node_id: Some("agent-test".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("already assigned"));
        assert_eq!(
            super::get_instance(&state, "moving")
                .await
                .unwrap()
                .spec
                .node_id,
            "local"
        );
    }

    #[tokio::test]
    async fn failed_update_keeps_existing_instance_and_files() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = format!("rollback-{}", uuid::Uuid::new_v4());
        insert(&state, &id, 26668, InstanceStatus::Stopped).await;
        let original = super::get_instance(&state, &id).await.unwrap();
        let workdir = std::path::PathBuf::from(&original.spec.workdir);
        std::fs::create_dir_all(workdir.join("eula.txt")).unwrap();
        let properties = workdir.join("server.properties");
        std::fs::write(&properties, b"server-port=26668\n# unchanged\n").unwrap();
        let original_properties = std::fs::read(&properties).unwrap();
        let request = || crate::instance::UpdateInstanceRequest {
            name: Some("renamed".into()),
            port: Some(26669),
            eula_accepted: Some(true),
            ..Default::default()
        };
        state.persist().await.unwrap();
        assert!(
            super::update_instance(&state, &id, request())
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&properties).unwrap(), original_properties);
        let unchanged = super::get_instance(&state, &id).await.unwrap();
        assert_eq!(unchanged.spec.name, original.spec.name);
        assert_eq!(unchanged.spec.port, original.spec.port);
        assert_eq!(unchanged.generation, original.generation);

        std::fs::remove_dir(workdir.join("eula.txt")).unwrap();
        {
            let conn = state.db.get().unwrap();
            conn.execute_batch("CREATE TRIGGER reject_updates BEFORE INSERT ON instances BEGIN SELECT RAISE(ABORT, 'test write failure'); END;").unwrap();
        }
        assert!(
            super::update_instance(&state, &id, request())
                .await
                .is_err()
        );
        let unchanged = super::get_instance(&state, &id).await.unwrap();
        assert_eq!(unchanged.spec.name, original.spec.name);
        assert_eq!(unchanged.spec.port, original.spec.port);
        assert_eq!(unchanged.generation, original.generation);
        assert!(!unchanged.spec.eula_accepted);
        assert_eq!(std::fs::read(&properties).unwrap(), original_properties);
        assert!(!workdir.join("eula.txt").exists());
        {
            let conn = state.db.get().unwrap();
            let persisted = crate::db::load_instances(&conn).unwrap();
            assert_eq!(persisted[0].spec.name, original.spec.name);
            conn.execute_batch("DROP TRIGGER reject_updates;").unwrap();
        }
        let updated = super::update_instance(&state, &id, request())
            .await
            .unwrap();
        assert_eq!(updated.spec.name, "renamed");
        assert_eq!(updated.spec.port, 26669);
        assert!(updated.spec.eula_accepted);
        assert!(
            std::fs::read_to_string(&properties)
                .unwrap()
                .contains("server-port=26669")
        );
        assert!(
            std::fs::read_to_string(workdir.join("eula.txt"))
                .unwrap()
                .contains("eula=true")
        );
    }

    #[tokio::test]
    async fn configured_data_root_is_shared_by_control_and_runtime() {
        const CHILD: &str = "COCKTAIL_DATA_ROOT_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("custom root");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .current_dir(tmp.path())
                .env(CHILD, "1")
                .env("COCKTAIL_DATA_DIR", &root)
                .env("TEMP", tmp.path())
                .env("TMP", tmp.path())
                .env_remove("COCKTAIL_MASTER_KEY")
                .env_remove("COCKTAIL_PLUGIN_TOKEN")
                .args(["--exact", "instance::registry::tests::configured_data_root_is_shared_by_control_and_runtime", "--nocapture"])
                .output().unwrap();
            assert!(
                output.status.success() && root.join("cocktail.db").is_file(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = cocktail_shared::paths::data_dir();
        let state = std::sync::Arc::new(crate::state::AppState::new());
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let request =
            serde_json::from_value(serde_json::json!({"name": "custom-root", "port": port}))
                .unwrap();
        let instance = super::create_instance(&state, request).await.unwrap();
        let workdir = std::path::Path::new(&instance.spec.workdir);
        assert!(workdir.starts_with(root.join("instances")));
        assert!(workdir.join("server.properties").is_file());
        super::files::write_bytes(&instance.spec.workdir, "custom.bin", b"transfer contents")
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(workdir.join("custom.bin")).unwrap(),
            b"transfer contents"
        );
        let backup = super::create_backup(&state, &instance.id).await.unwrap();
        assert!(
            root.join("backups")
                .join(&instance.id)
                .join(backup.id)
                .is_file()
        );
        let info = crate::init_call("runtime.info", serde_json::Value::Null)
            .await
            .unwrap();
        assert_eq!(
            std::path::Path::new(info["data_root"].as_str().unwrap()),
            cocktail_shared::paths::absolute_data_dir()
        );
        crate::init_call("secrets.get_master_key", serde_json::Value::Null)
            .await
            .unwrap();
        crate::util::append_instance_log(&instance.id, "test", "message");
        for file in [
            "cocktail.db",
            "state.json",
            "master.key",
            ".plugin-token",
            "audit.jsonl",
        ] {
            assert!(root.join(file).is_file(), "missing {file}");
        }
        assert!(
            root.join("logs")
                .join(format!("{}.log", instance.id))
                .is_file()
        );
        assert!(root.join("tmp/rpc-files").is_dir());
        assert!(!std::path::Path::new("data").exists());
    }

    #[test]
    fn restart_budget_is_shared_and_survives_reload() {
        let mut inst = Instance::with_id("budget".into(), spec("budget", 26665, "local"));
        inst.status = InstanceStatus::Crashed;
        inst.spec.desired_running = true;
        let mut at = inst.updated_at;
        assert!(!super::reserve_restart(
            &mut inst,
            at + chrono::Duration::seconds(60)
        ));
        inst.spec.auto_restart = true;
        for secs in [2, 4, 8, 16, 32] {
            at += chrono::Duration::seconds(secs);
            assert!(!super::reserve_restart(
                &mut inst,
                at - chrono::Duration::seconds(1)
            ));
            assert!(super::reserve_restart(&mut inst, at));
            inst = serde_json::from_value(serde_json::to_value(inst.persist_snapshot()).unwrap())
                .unwrap();
            assert!(!super::reserve_restart(&mut inst, at));
        }
        assert!(!super::reserve_restart(
            &mut inst,
            at + chrono::Duration::minutes(1)
        ));
    }

    #[tokio::test]
    async fn failed_schedule_changes_never_become_visible() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "job", 26660, InstanceStatus::Stopped).await;
        std::fs::create_dir(tmp.path().join("state.json")).unwrap();
        let create = || super::CreateScheduleRequest {
            instance_id: "job".into(),
            kind: super::ScheduleKind::Command,
            every_secs: 60,
            command: Some("list".into()),
            enabled: true,
        };
        let saved = super::create_schedule(&state, create()).await.unwrap();
        state.db.get().unwrap().execute_batch("CREATE TRIGGER reject_schedules BEFORE INSERT ON control_state BEGIN SELECT RAISE(ABORT, 'schedule write failed'); END;").unwrap();
        assert!(super::create_schedule(&state, create()).await.is_err());
        assert!(super::delete_schedule(&state, &saved.id).await.is_err());
        assert!(state.remove_instance_and_schedules("job").await.is_err());
        assert!(state.instances.read().await.contains_key("job"));
        assert_eq!(super::list_schedules(&state).await.len(), 1);
        let conn = state.db.get().unwrap();
        assert_eq!(
            crate::db::load_schedules(&conn).unwrap().unwrap()[0].id,
            saved.id
        );
        conn.execute_batch("DROP TRIGGER reject_schedules").unwrap();
        drop(conn);
        state
            .update_schedules(|entries| {
                entries[0].next_run_at = Utc::now() - chrono::Duration::seconds(1);
                entries[0].consecutive_failures = 4;
                Ok(())
            })
            .await
            .unwrap();
        super::run_due_schedules(&state).await;
        let saved = crate::db::load_schedules(&state.db.get().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(saved[0].consecutive_failures, 5);
        assert!(!saved[0].enabled);
        state.remove_instance_and_schedules("job").await.unwrap();
        assert!(super::list_schedules(&state).await.is_empty());
        assert!(
            crate::db::load_schedules(&state.db.get().unwrap())
                .unwrap()
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn metrics_do_not_reorder_status_changes() {
        use crate::instance::InstanceEvent;
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        for (id, start, sample, expected) in [("late", 3, 1, Some(42)), ("early", 1, 3, None)] {
            let at = Utc::now();
            let mut inst = Instance::with_id(id.into(), spec(id, 26724, "local"));
            inst.status = InstanceStatus::Running;
            inst.last_pid = Some(42);
            inst.updated_at = at + chrono::Duration::seconds(start);
            state.instances.write().await.insert(id.into(), inst);
            for offset in [sample, sample - 1, sample] {
                super::apply_event(&state,&InstanceEvent::Metric{
                    instance_id:id.into(), sample:serde_json::from_value(serde_json::json!({
                        "ts":at+chrono::Duration::seconds(offset),"cpu_pct":0,"memory_mib":0,"players":0
                    })).unwrap()
                }).await;
            }
            assert_eq!(state.recent_metrics(id).await.len(), 1);
            super::apply_event(
                &state,
                &InstanceEvent::StatusChanged {
                    instance_id: id.into(),
                    status: InstanceStatus::Stopped,
                    at: at + chrono::Duration::seconds(2),
                },
            )
            .await;
            assert_eq!(super::get_instance(&state, id).await.unwrap().pid, expected);
        }
    }

    #[tokio::test]
    async fn failed_create_and_clone_do_not_publish_or_reserve_ports() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let create =
            || serde_json::from_value(serde_json::json!({"name":"Rollback","port":26725})).unwrap();
        let clone = || serde_json::from_value(serde_json::json!({"port":26726})).unwrap();
        let sql = |s| state.db.get().unwrap().execute_batch(s).unwrap();
        let mut events = state.events.subscribe();
        sql(
            "CREATE TRIGGER reject BEFORE INSERT ON instances BEGIN SELECT RAISE(ABORT,'reject'); END;",
        );
        assert!(super::create_instance(&state, create()).await.is_err());
        assert!(events.try_recv().is_err());
        assert!(state.instances.read().await.is_empty());
        sql("DROP TRIGGER reject");
        let source = super::create_instance(&state, create()).await.unwrap();
        let mut events = state.events.subscribe();
        sql(
            "CREATE TRIGGER reject BEFORE INSERT ON units BEGIN SELECT RAISE(ABORT,'reject'); END;",
        );
        assert!(
            super::clone_instance(&state, &source.id, clone())
                .await
                .is_err()
        );
        assert!(events.try_recv().is_err());
        assert_eq!(state.instances.read().await.len(), 1);
        sql("DROP TRIGGER reject");
        state.persist().await.unwrap();
        assert_eq!(
            crate::db::load_instances(&state.db.get().unwrap())
                .unwrap()
                .len(),
            1
        );
        super::clone_instance(&state, &source.id, clone())
            .await
            .unwrap();
        assert_eq!(
            crate::db::load_instances(&state.db.get().unwrap())
                .unwrap()
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn persistence_rolls_back_instance_snapshot_when_units_fail() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "before", 26658, InstanceStatus::Stopped).await;
        state.persist().await.unwrap();
        {
            let conn = state.db.get().unwrap();
            conn.execute_batch("CREATE TRIGGER reject_units BEFORE INSERT ON units BEGIN SELECT RAISE(ABORT, 'unit write failed'); END;").unwrap();
        }
        insert(&state, "after", 26659, InstanceStatus::Stopped).await;
        assert!(state.persist().await.is_err());
        let conn = state.db.get().unwrap();
        let saved = crate::db::load_instances(&conn).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "before");
    }

    #[tokio::test]
    async fn disconnected_mutation_keeps_lifecycle_lock_until_finished() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (finish, finish_rx) = tokio::sync::oneshot::channel();
        let task_state = state.clone();
        let caller = tokio::spawn(async move {
            super::run_instance_mutation(&task_state, "mutating", |_, _| async move {
                entered.send(()).unwrap();
                finish_rx.await.unwrap();
                Ok(())
            })
            .await
        });
        entered_rx.await.unwrap();
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(
            state
                .instance_lifecycle_lock("mutating")
                .try_lock_owned()
                .is_err()
        );
        assert!(
            state
                .instance_lifecycle_lock("other")
                .try_lock_owned()
                .is_ok()
        );
        finish.send(()).unwrap();
        let _guard = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            state.instance_lifecycle_lock("mutating").lock_owned(),
        )
        .await
        .unwrap();
    }

    #[test]
    fn clone_port_candidates_wrap_after_65535() {
        let ports: Vec<_> = super::clone_port_candidates(65534).collect();
        assert_eq!(ports.len(), 2000);
        assert_eq!(&ports[..3], &[65535, 25566, 25567]);
        assert_eq!(super::clone_port_candidates(65535).next(), Some(25566));
        assert_eq!(super::clone_port_candidates(80).next(), Some(25566));
    }

    #[tokio::test]
    async fn port_free_when_no_instances() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        ensure_port_free(&state, 25565, "local", None)
            .await
            .expect("port should be free");
    }

    #[tokio::test]
    async fn port_conflicts_with_assigned_instance() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "a", 25565, InstanceStatus::Stopped).await;
        let err = ensure_port_free(&state, 25565, "local", None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already assigned"), "{err}");
    }

    #[tokio::test]
    async fn port_conflicts_with_running_instance() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "a", 25565, InstanceStatus::Running).await;
        let err = ensure_port_free(&state, 25565, "local", None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already in use"), "{err}");
    }

    #[tokio::test]
    async fn own_port_is_exempt_when_updating() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "a", 25565, InstanceStatus::Running).await;
        // the instance itself keeps its port during an update
        ensure_port_free(&state, 25565, "local", Some("a"))
            .await
            .expect("self port is exempt");
    }

    #[tokio::test]
    async fn same_port_on_other_node_is_allowed() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let mut inst = Instance::with_id("a".into(), spec("a", 25565, "agent-1"));
        inst.status = InstanceStatus::Running;
        state.instances.write().await.insert("a".into(), inst);
        ensure_port_free(&state, 25565, "local", None)
            .await
            .expect("different node, port is free");
    }

    #[tokio::test]
    async fn restore_and_lifecycle_operations_share_instance_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = "restore-lifecycle-lock";
        insert(&state, id, 26640, InstanceStatus::Running).await;
        let lifecycle = state.instance_lifecycle_lock(id).lock_owned().await;
        let restore = restore_backup(&state, id, "existing.zip");
        let start = super::start_instance(&state, id);
        let stop = super::stop_instance(&state, id);
        tokio::pin!(restore, start, stop);
        let wait = std::time::Duration::from_millis(25);
        assert!(tokio::time::timeout(wait, &mut restore).await.is_err());
        assert!(tokio::time::timeout(wait, &mut start).await.is_err());
        assert!(tokio::time::timeout(wait, &mut stop).await.is_err());
        assert!(
            state
                .instance_lifecycle_lock("other")
                .try_lock_owned()
                .is_ok()
        );
        drop(lifecycle);

        // The first waiting operation must still see Running and reject the restore.
        assert!(
            restore
                .await
                .unwrap_err()
                .to_string()
                .contains("stop the instance")
        );
        assert!(start.await.is_err());
        assert_eq!(stop.await.unwrap().status, InstanceStatus::Stopped);
    }

    /// 安全回归：备份 ID 来自 URL 路径参数，axum 会 percent-decode（`%2E%2E%2F`
    /// → `../`）。删除/恢复/预览都必须先拒绝 `..`、`.`、空串与含分隔符的名字，
    /// 不能借 `data/backups/<id>/..` 删掉整个备份目录或越界读文件。
    #[tokio::test]
    async fn backup_operations_reject_path_traversal_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        insert(&state, "a", 25565, InstanceStatus::Stopped).await;
        for bad in [
            "",
            ".",
            "..",
            "../victim/keep.zip",
            "..\\victim\\keep.zip",
            "sub/nested.zip",
        ] {
            let err = delete_backup(&state, "a", bad).await.unwrap_err();
            assert!(
                err.to_string().contains("非法备份名"),
                "delete_backup({bad:?}) => {err}"
            );
            let err = restore_backup(&state, "a", bad).await.unwrap_err();
            assert!(
                err.to_string().contains("非法备份名"),
                "restore_backup({bad:?}) => {err}"
            );
            let err = backup_preview(&state, "a", bad).await.unwrap_err();
            assert!(
                err.to_string().contains("非法备份名"),
                "backup_preview({bad:?}) => {err}"
            );
        }
    }

    /// 状态事件乱序回归：spawn 失败回滚直接写入 Crashed/Stopped 之后，回滚前
    /// 发出的 Starting 事件若迟到，不得覆盖回滚结果（否则实例重新卡在 Starting）。
    #[test]
    fn stale_status_event_does_not_override_newer_direct_rollback() {
        let mut inst = Instance::with_id("a".into(), spec("a", 25565, "local"));
        let rolled_back_at = Utc::now();
        inst.status = InstanceStatus::Crashed;
        inst.updated_at = rolled_back_at;

        // 回滚之前发布的 Starting 事件（事件时间早于 updated_at）必须被丢弃。
        assert!(!status_event_applies(
            &inst,
            rolled_back_at - chrono::Duration::seconds(2),
            InstanceStatus::Starting
        ));
        // 回滚之后发布的事件（如恢复流程的 Stopped）仍正常生效。
        assert!(status_event_applies(
            &inst,
            rolled_back_at + chrono::Duration::seconds(1),
            InstanceStatus::Stopped
        ));
        // 时间不早于 updated_at 时仍遵守原有状态机约束（Running 不可被 Starting 覆盖）。
        let mut running = Instance::with_id("b".into(), spec("b", 25566, "local"));
        running.status = InstanceStatus::Running;
        let now = Utc::now();
        running.updated_at = now;
        assert!(!status_event_applies(
            &running,
            now,
            InstanceStatus::Starting
        ));

        // 正常启动：进入 Starting 之后 init 发出的 Running（at 晚于 updated_at）
        // 必须生效——start_instance 不得在 spawn 返回后把 updated_at 推到事件之后。
        let mut starting = Instance::with_id("c".into(), spec("c", 25567, "local"));
        starting.status = InstanceStatus::Starting;
        let entered_starting = Utc::now();
        starting.updated_at = entered_starting;
        assert!(status_event_applies(
            &starting,
            entered_starting + chrono::Duration::milliseconds(20),
            InstanceStatus::Running
        ));
    }
}
