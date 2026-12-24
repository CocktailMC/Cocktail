use crate::auth;
use crate::db;
use crate::db::TryConn;
use crate::instance::{InstanceEvent, InstanceStatus, InstanceView};
use crate::proto::{AgentDown, AgentUp, ApplyInstance};
use crate::state::SharedState;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::response::IntoResponse;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct AgentWsQuery {
    pub token: String,
}

pub async fn agent_ws(
    ws: WebSocketUpgrade,
    Query(q): Query<AgentWsQuery>,
    State(state): State<SharedState>,
) -> impl IntoResponse {
    let token = q.token;
    let Ok(conn) = state.db.try_conn() else {
        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let node = match find_agent_node(&conn, &token) {
        Ok(Some(n)) => n,
        _ => {
            drop(conn);
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
    };
    drop(conn);
    let node_id = node.id;
    ws.on_upgrade(move |socket| run_session(state, node_id, socket))
        .into_response()
}

#[derive(Clone)]
struct NodeAuth {
    id: String,
}

pub(crate) struct AgentConnection {
    id: Uuid,
    sender: mpsc::UnboundedSender<AgentDown>,
    close: watch::Sender<bool>,
    seq: u64,
    stops: std::collections::HashMap<String, (u64, tokio::sync::oneshot::Sender<()>)>,
}

async fn register_connection(
    state: &SharedState,
    node_id: &str,
) -> (
    Uuid,
    mpsc::UnboundedReceiver<AgentDown>,
    watch::Receiver<bool>,
) {
    let _node = state
        .lifecycle_lock(&format!("agent:{node_id}"))
        .lock_owned()
        .await;
    let id = Uuid::new_v4();
    let (sender, receiver) = mpsc::unbounded_channel();
    let (close, closed) = watch::channel(false);
    let mut agents = state.agents.lock().await;
    if let Some(previous) = agents.insert(
        node_id.to_string(),
        AgentConnection {
            id,
            sender,
            close,
            seq: 0,
            stops: Default::default(),
        },
    ) {
        previous.close.send_replace(true);
    }
    (id, receiver, closed)
}

async fn remove_connection(state: &SharedState, node_id: &str, id: Uuid) {
    let mut agents = state.agents.lock().await;
    if agents
        .get(node_id)
        .is_some_and(|connection| connection.id == id)
    {
        agents.remove(node_id);
        tracing::info!(%node_id, "agent disconnected");
    }
}

async fn handle_current_up(state: &SharedState, node_id: &str, id: Uuid, up: AgentUp) {
    let _node = state
        .lifecycle_lock(&format!("agent:{node_id}"))
        .lock_owned()
        .await;
    let current = state
        .agents
        .lock()
        .await
        .get(node_id)
        .is_some_and(|connection| connection.id == id);
    if current {
        handle_up(state, node_id, up).await;
    }
}

fn find_agent_node(
    conn: &crate::db_backend::Connection,
    token: &str,
) -> anyhow::Result<Option<NodeAuth>> {
    for row in db::list_nodes(conn)? {
        if row.kind != "agent" {
            continue;
        }
        let Some(hash) = row.token_hash.as_deref() else {
            continue;
        };
        if auth::verify_password(token, hash) {
            return Ok(Some(NodeAuth { id: row.id }));
        }
    }
    Ok(None)
}

async fn run_session(state: SharedState, node_id: String, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    // The node may have been deleted during the WebSocket upgrade.
    let (connection_id, mut rx, mut closed) = {
        let _placement = state.placement_lock.lock().await;
        if !node_exists(&state, &node_id).await {
            return;
        }
        register_connection(&state, &node_id).await
    };
    tracing::info!(%node_id, "agent connected");

    let snapshot: Vec<ApplyInstance> = {
        let guard = state.instances.read().await;
        guard
            .values()
            .filter(|i| i.spec.node_id == node_id)
            .map(ApplyInstance::from)
            .collect()
    };
    let welcome = AgentDown::Welcome {
        node_id: node_id.clone(),
        instances: snapshot,
        protocol_version: crate::proto::PROTOCOL_VERSION,
    };

    if sink
        .send(Message::Text(
            serde_json::to_string(&welcome).unwrap_or_default().into(),
        ))
        .await
        .is_err()
    {
        remove_connection(&state, &node_id, connection_id).await;
        return;
    }

    loop {
        tokio::select! {
            biased;
            _ = closed.changed() => break,
            down = rx.recv() => {
                let Some(down) = down else { break };
                let Ok(text) = serde_json::to_string(&down) else { continue };
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(up) = serde_json::from_str::<AgentUp>(text.as_str()) {
                            handle_current_up(&state, &node_id, connection_id, up).await;
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = sink.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    remove_connection(&state, &node_id, connection_id).await;
}

async fn handle_up(state: &SharedState, node_id: &str, up: AgentUp) {
    match up {
        AgentUp::Hello {
            hostname,
            os,
            arch,
            protocol_version,
        } => {
            if let Ok(conn) = state.db.try_conn() {
                let _ = db::set_node_protocol(&conn, node_id, protocol_version as i64);
            }
            state
                .node_live
                .write()
                .await
                .entry(node_id.to_string())
                .or_default()
                .protocol_version = protocol_version;
            if let Ok(conn) = state.db.try_conn() {
                let _ = db::touch_node(&conn, node_id, Some(&hostname), Some(&os), Some(&arch));
            }
        }
        AgentUp::Heartbeat {
            cpu_pct,
            memory_mib,
            rx_bps,
            tx_bps,
            nic_stats,
            tcp_states,
        } => {
            if let Ok(conn) = state.db.try_conn() {
                let _ = db::touch_node(&conn, node_id, None, None, None);
            }
            let mut live = state.node_live.write().await;
            let entry = live.entry(node_id.to_string()).or_default();
            entry.cpu_pct = cpu_pct;
            entry.memory_mib = memory_mib;
            entry.rx_bps = rx_bps;
            entry.tx_bps = tx_bps;
            entry.nics = nic_stats;
            entry.tcp_estab = tcp_states.estab;
            entry.tcp_syn_recv = tcp_states.syn_recv;
            entry.tcp_time_wait = tcp_states.time_wait;
        }
        AgentUp::Status {
            instance_id,
            status,
            pid,
            stop_seq,
        } => {
            let confirmation = if let Some(seq) = stop_seq {
                let mut agents = state.agents.lock().await;
                let Some(agent) = agents.get_mut(node_id) else {
                    return;
                };
                if status != crate::instance::InstanceStatus::Stopped
                    || pid.is_some()
                    || !agent
                        .stops
                        .get(&instance_id)
                        .is_some_and(|(pending, _)| *pending == seq)
                {
                    return;
                }
                agent.stops.remove(&instance_id)
            } else {
                None
            };
            let at = Utc::now();
            if let Err(error) = state
                .update_remote(&instance_id, node_id, |inst| {
                    inst.status = status;
                    inst.last_pid = pid;
                    inst.updated_at = at;
                })
                .await
            {
                tracing::warn!(%error, %instance_id, "agent status was not committed");
                return;
            }
            state.publish(InstanceEvent::StatusChanged {
                instance_id,
                status,
                at,
            });
            if let Some((_, done)) = confirmation {
                let _ = done.send(());
            }
        }
        AgentUp::Log { instance_id, line } => {
            let ok = state
                .instances
                .read()
                .await
                .get(&instance_id)
                .is_some_and(|i| i.spec.node_id == node_id);
            if ok {
                state.publish(InstanceEvent::Log { instance_id, line });
            }
        }
        AgentUp::Metric {
            instance_id,
            sample,
        } => {
            let ok = state
                .instances
                .read()
                .await
                .get(&instance_id)
                .is_some_and(|i| i.spec.node_id == node_id);
            if ok {
                state.publish(InstanceEvent::Metric {
                    instance_id,
                    sample,
                });
            }
        }
        AgentUp::Ack { seq } => {
            // New agents send confirmation before ACK. ACK alone also covers failed stops.
            if let Some(agent) = state.agents.lock().await.get_mut(node_id) {
                agent.stops.retain(|_, (pending, _)| *pending != seq);
            }
            if let Ok(conn) = state.db.try_conn() {
                let _ = db::set_node_seq(&conn, node_id, seq as i64);
            }
            if let Some(entry) = state.node_live.write().await.get_mut(node_id) {
                entry.last_ack_seq = seq;
            }
        }
    }
}

pub async fn send_down(
    state: &crate::state::AppState,
    node_id: &str,
    msg: AgentDown,
) -> anyhow::Result<()> {
    let mut agents = state.agents.lock().await;
    let agent = agents
        .get_mut(node_id)
        .ok_or_else(|| anyhow::anyhow!("节点 {node_id} 离线：请在该机器上运行 cocktail-agent"))?;
    agent.seq += 1;
    agent
        .sender
        .send(msg.with_seq(agent.seq))
        .map_err(|_| anyhow::anyhow!("节点通道已关闭"))
}

pub(crate) enum RemoteIntent {
    Start { automatic: bool },
    Stop(tokio::sync::oneshot::Sender<()>),
}

pub(crate) async fn dispatch_intent(
    state: &crate::state::AppState,
    node_id: &str,
    id: &str,
    intent: RemoteIntent,
) -> anyhow::Result<InstanceView> {
    let _node = state
        .lifecycle_lock(&format!("agent:{node_id}"))
        .lock_owned()
        .await;
    let mut agents = state.agents.lock().await;
    let agent = agents
        .get_mut(node_id)
        .ok_or_else(|| anyhow::anyhow!("节点 {node_id} 离线：请在该机器上运行 cocktail-agent"))?;
    anyhow::ensure!(!agent.sender.is_closed(), "节点通道已关闭");
    let view = state
        .update_remote(id, node_id, |inst| {
            inst.generation = inst.generation.saturating_add(1);
            inst.updated_at = Utc::now();
            inst.spec.desired_running = matches!(intent, RemoteIntent::Start { .. });
            match intent {
                RemoteIntent::Start { automatic } => {
                    if !matches!(
                        inst.status,
                        InstanceStatus::Running | InstanceStatus::Starting
                    ) {
                        if !automatic {
                            inst.restart_attempts = 0;
                            inst.last_restart_at = None;
                        }
                        inst.status = InstanceStatus::Starting;
                    }
                }
                RemoteIntent::Stop(_) => inst.status = InstanceStatus::Stopping,
            }
        })
        .await?;
    // No yield after commit. If the receiver vanished, reconnect reconciles
    // the committed intent via Welcome. Never claim delivery or roll it back.
    agent.seq += 1;
    let seq = agent.seq;
    agent.stops.remove(id);
    let msg = match &intent {
        RemoteIntent::Start { .. } => AgentDown::Apply {
            instance: ApplyInstance {
                id: id.into(),
                spec: view.spec.clone(),
                generation: view.generation,
            },
            seq,
        },
        RemoteIntent::Stop(_) => AgentDown::Stop {
            instance_id: id.into(),
            seq,
        },
    };
    agent
        .sender
        .send(msg)
        .map_err(|_| anyhow::anyhow!("节点通道已关闭，启停意图已保存，请重连后核实状态"))?;
    if let RemoteIntent::Stop(done) = intent {
        agent.stops.insert(id.into(), (seq, done));
    }
    Ok(view)
}

pub async fn list_views(state: &crate::state::AppState) -> anyhow::Result<Vec<db::NodeView>> {
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    let mut nodes = db::list_nodes(&conn)?;
    drop(conn);
    let agents = state.agents.lock().await;
    let live = state.node_live.read().await;
    let inst_counts = {
        let g = state.instances.read().await;
        let mut m = std::collections::HashMap::<String, usize>::new();
        for i in g.values() {
            *m.entry(i.spec.node_id.clone()).or_insert(0) += 1;
        }
        m
    };
    let mut out = Vec::new();
    for n in nodes.drain(..) {
        let online = n.kind == "local" || agents.contains_key(&n.id);
        let mut v = n.into_view(online);
        if let Some(s) = live.get(&v.id) {
            v.cpu_pct = s.cpu_pct;
            v.memory_mib = s.memory_mib;
            v.rx_bps = s.rx_bps;
            v.tx_bps = s.tx_bps;
            v.nics = s.nics.clone();
            v.tcp_estab = s.tcp_estab;
            v.tcp_syn_recv = s.tcp_syn_recv;
            v.tcp_time_wait = s.tcp_time_wait;
            if s.protocol_version > 0 {
                v.protocol_version = s.protocol_version as i64;
            }
            v.last_seq = s.last_ack_seq as i64;
        }
        v.instance_count = inst_counts.get(&v.id).copied().unwrap_or(0);
        out.push(v);
    }
    Ok(out)
}

pub async fn create_node(
    state: &crate::state::AppState,
    name: &str,
) -> anyhow::Result<(db::NodeView, String)> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("节点名称不能为空");
    }
    let token = format!("cn_{}", uuid::Uuid::new_v4());
    let hash = auth::hash_password(&token)?;
    let id = uuid::Uuid::new_v4().to_string();
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    db::insert_agent_node(&conn, &id, name, &hash)?;
    let row = db::get_node(&conn, &id)?.ok_or_else(|| anyhow::anyhow!("node insert failed"))?;
    drop(conn);
    crate::util::audit(
        "node.create",
        None,
        serde_json::json!({ "id": id, "name": name }),
        "api",
    );
    Ok((row.into_view(false), token))
}

pub async fn delete_node(state: &crate::state::AppState, id: &str) -> anyhow::Result<()> {
    let _placement = state.placement_lock.lock().await;
    if crate::instance::is_local_node(id) {
        anyhow::bail!("不能删除本机节点");
    }
    let used = {
        let guard = state.instances.read().await;
        guard.values().any(|i| i.spec.node_id == id)
    };
    if used {
        anyhow::bail!("该节点上仍有实例，请先迁移或删除");
    }
    let _node = state
        .lifecycle_lock(&format!("agent:{id}"))
        .lock_owned()
        .await;
    let mut agents = state.agents.lock().await;
    let mut live = state.node_live.write().await;
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    db::delete_node(&conn, id)?;
    drop(conn);
    if let Some(agent) = agents.remove(id) {
        agent.close.send_replace(true);
    }
    live.remove(id);
    drop(live);
    drop(agents);
    crate::util::audit("node.delete", None, serde_json::json!({ "id": id }), "api");
    Ok(())
}

pub async fn node_exists(state: &crate::state::AppState, id: &str) -> bool {
    if crate::instance::is_local_node(id) {
        return true;
    }
    let Ok(conn) = state.db.try_conn() else {
        return false;
    };
    db::get_node(&conn, id).ok().flatten().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn remote_dispatch_and_confirmation_follow_commit() {
        use crate::instance;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("remote.db");
        let state = crate::state::test_state(&path).await;
        state.spawn_event_applier();
        let mut events = state.events.subscribe();
        let spec = serde_json::from_value(serde_json::json!({
            "name":"demo","workdir":"remote","node_id":"agent",
            "desired_running":true,"port":26727,"eula_accepted":true
        }))
        .unwrap();
        let mut inst = instance::Instance::with_id("sample".into(), spec);
        inst.status = InstanceStatus::Running;
        inst.last_pid = Some(1234);
        let generation = inst.generation;
        state.insert_instance(inst).await.unwrap();
        let stop = || instance::stop_instance(&state, "sample");
        assert!(stop().await.is_err());
        let (_, closed, _) = register_connection(&state, "agent").await;
        drop(closed);
        assert!(stop().await.is_err());
        let (session, mut rx, _) = register_connection(&state, "agent").await;
        let conn = state.db.get().unwrap();
        let reject = || {
            conn.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON instances BEGIN SELECT RAISE(ABORT,'refused'); END;").unwrap()
        };
        reject();
        assert!(stop().await.is_err());
        assert!(instance::start_instance(&state, "sample").await.is_err());
        assert!(rx.is_empty());
        let current = instance::get_instance(&state, "sample").await.unwrap();
        assert_eq!(
            (
                current.status,
                current.generation,
                current.desired_running,
                current.pid
            ),
            (InstanceStatus::Running, generation, true, Some(1234))
        );
        conn.execute_batch("DROP TRIGGER fail").unwrap();
        let (result, ()) = tokio::join!(instance::delete_instance(&state, "sample"), async {
            let seq = rx.recv().await.unwrap().seq();
            reject();
            handle_current_up(
                &state,
                "agent",
                session,
                AgentUp::Status {
                    instance_id: "sample".into(),
                    status: InstanceStatus::Stopped,
                    pid: None,
                    stop_seq: Some(seq),
                },
            )
            .await;
        });
        assert!(result.is_err());
        tokio::task::yield_now().await;
        assert!(events.try_recv().is_err());
        let persisted = db::load_instances(&db::pool_at(&path).unwrap().get().unwrap()).unwrap();
        let current = state.instances.read().await;
        for inst in [&current["sample"], &persisted[0]] {
            assert_eq!(inst.status, InstanceStatus::Stopping);
            assert_eq!(inst.last_pid, Some(1234));
            assert!(!inst.spec.desired_running);
            assert_eq!(inst.generation, generation + 1);
        }
    }

    #[tokio::test]
    async fn delete_requires_exit_for_current_session_and_stop() {
        use crate::instance::{self, InstanceStatus};
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::state::test_state(&tmp.path().join("remote.db")).await;
        let node = "test-agent";
        let id = "remote-test";
        let spec=serde_json::from_value(serde_json::json!({"name":"demo","workdir":"remote","node_id":node,"desired_running":true,"port":26727})).unwrap();
        let mut inst = instance::Instance::with_id(id.into(), spec);
        inst.status = InstanceStatus::Running;
        state.insert_instance(inst).await.unwrap();
        instance::create_schedule(
            &state,
            instance::CreateScheduleRequest {
                instance_id: id.into(),
                kind: instance::ScheduleKind::Command,
                every_secs: 60,
                command: Some("list".into()),
                enabled: true,
            },
        )
        .await
        .unwrap();
        let delete = || {
            let state = state.clone();
            tokio::spawn(async move { instance::delete_instance(&state, id).await })
        };
        let reply = |seq| AgentUp::Status {
            instance_id: id.into(),
            status: InstanceStatus::Stopped,
            pid: None,
            stop_seq: seq,
        };
        let (old, rx, _) = register_connection(&state, node).await;
        let first = delete();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while rx.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!first.is_finished());
        assert_eq!(state.instances.read().await[id].spec.port, 26727);
        let (current, mut rx, _) = register_connection(&state, node).await;
        assert!(first.await.unwrap().is_err());
        let second = delete();
        let seq = rx.recv().await.unwrap().seq();
        handle_current_up(&state, node, old, reply(Some(seq))).await;
        handle_current_up(&state, node, current, reply(None)).await;
        handle_current_up(&state, node, current, AgentUp::Ack { seq }).await;
        assert!(second.await.unwrap().is_err());
        assert_eq!(instance::list_schedules(&state).await.len(), 1);
        let third = delete();
        let latest = rx.recv().await.unwrap().seq();
        handle_current_up(&state, node, current, reply(Some(seq))).await;
        assert!(!third.is_finished());
        assert_eq!(
            state.instances.read().await[id].status,
            InstanceStatus::Stopping
        );
        handle_current_up(&state, node, current, reply(Some(latest))).await;
        third.await.unwrap().unwrap();
        assert!(!state.instances.read().await.contains_key(id));
        assert!(instance::list_schedules(&state).await.is_empty());
    }

    #[tokio::test]
    async fn replaced_connection_cannot_remove_new_session_or_update_node() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::state::test_state(&tmp.path().join("cluster.db")).await;
        let node_id = "reconnect-test";
        let (old_id, mut old_recv, old_close) = register_connection(&state, node_id).await;
        let (new_id, mut new_recv, new_close) = register_connection(&state, node_id).await;
        assert!(*old_close.borrow());
        assert!(!*new_close.borrow());
        remove_connection(&state, node_id, old_id).await;
        handle_current_up(
            &state,
            node_id,
            new_id,
            AgentUp::Hello {
                hostname: "new".into(),
                os: "test".into(),
                arch: "test".into(),
                protocol_version: 2,
            },
        )
        .await;
        handle_current_up(&state, node_id, new_id, AgentUp::Ack { seq: 9 }).await;
        handle_current_up(&state, node_id, old_id, AgentUp::Ack { seq: 1 }).await;
        assert_eq!(state.node_live.read().await[node_id].last_ack_seq, 9);
        send_down(
            &state,
            node_id,
            AgentDown::Stop {
                instance_id: "test".into(),
                seq: 3,
            },
        )
        .await
        .unwrap();
        assert!(old_recv.recv().await.is_none());
        assert_eq!(new_recv.recv().await.unwrap().seq(), 1);
        remove_connection(&state, node_id, new_id).await;
        assert!(!state.agents.lock().await.contains_key(node_id));
    }
}
