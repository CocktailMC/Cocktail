use crate::api::handlers::{ErrorBody, bad_request, db_conn, map_result, not_found};
use crate::instance::{self, InstanceStatus, PlayerActionRequest, PlayerInfo};
use crate::state::SharedState;
use crate::util;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct PlayersQuery {
    #[serde(default)]
    pub probe: bool,
}

pub async fn list_players(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Query(q): Query<PlayersQuery>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    if q.probe {
        map_result(instance::probe_players(&state, &id).await)
    } else {
        map_result(instance::list_players(&state, &id).await)
    }
}

pub async fn player_action(
    State(state): State<SharedState>,
    Path((id, name, action)): Path<(String, String, String)>,
    body: Option<Json<PlayerActionRequest>>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let reason = body.and_then(|Json(b)| b.reason);
    match instance::player_action(&state, &id, &name, &action, reason).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e) if e.to_string().contains("not found") => Err(not_found(e.to_string())),
        Err(e) => Err(bad_request(e.to_string())),
    }
}

#[derive(Serialize)]
pub struct PlayerDetailResponse {
    pub info: PlayerInfo,
    pub rcon_capabilities: Vec<String>,
    pub whitelist: Vec<String>,
    pub ops: Vec<String>,
    pub banned_players: Vec<String>,
    pub banned_ips: Vec<String>,
}

pub async fn player_detail(
    State(state): State<SharedState>,
    Path((id, name)): Path<(String, String)>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let view = instance::get_instance(&state, &id)
        .await
        .ok_or_else(|| not_found("instance not found"))?;
    let workdir = view.spec.workdir.clone();
    let online = view.status == InstanceStatus::Running
        && view
            .last_players
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&name));
    let detail = tokio::task::spawn_blocking(move || -> anyhow::Result<PlayerDetailResponse> {
        let conn = db_conn(&state).map_err(|_| anyhow::anyhow!("database pool unavailable"))?;
        let rows = crate::db::list_players(&conn, &id)?;
        drop(conn);
        let row = rows.iter().find(|p| p.name.eq_ignore_ascii_case(&name));
        let info = instance::players::player_info(&id, &name, row, online);
        let whitelist = crate::instance::players::read_whitelist(&workdir);
        let ops = read_ops_list(&workdir);
        let banned_players = read_banned_players(&workdir);
        let banned_ips = read_banned_ips(&workdir);
        let mut caps = Vec::new();
        if crate::rcon::extract_rcon_config(&workdir).is_some() {
            caps.extend_from_slice(
                &[
                    "kick",
                    "ban",
                    "pardon",
                    "op",
                    "deop",
                    "gamemode",
                    "give",
                    "teleport",
                    "effect",
                    "kill",
                    "clear",
                    "whitelist",
                    "unwhitelist",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            );
        }
        Ok(PlayerDetailResponse {
            info,
            rcon_capabilities: caps,
            whitelist,
            ops,
            banned_players,
            banned_ips,
        })
    })
    .await
    .map_err(|e| bad_request(e.to_string()))?
    .map_err(|e| bad_request(e.to_string()))?;
    Ok(Json(detail))
}

fn read_ops_list(workdir: &str) -> Vec<String> {
    let path = std::path::Path::new(workdir).join("ops.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.get("name")
                        .and_then(|n| n.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn read_banned_players(workdir: &str) -> Vec<String> {
    let path = std::path::Path::new(workdir).join("banned-players.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.get("name")
                        .and_then(|n| n.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn read_banned_ips(workdir: &str) -> Vec<String> {
    let path = std::path::Path::new(workdir).join("banned-ips.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("ip").and_then(|n| n.as_str()).map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Deserialize)]
pub struct PlayerRconActionBody {
    pub command: String,
}

// Accept complete commands from the panel and the legacy prefix-only form.
fn player_command(command: &str, name: &str) -> Result<String, &'static str> {
    if command.chars().any(|c| c.is_control()) {
        return Err("command contains control characters");
    }
    let command = command.trim();
    let mut words = command.split_whitespace();
    let verb = words.next().unwrap_or("").to_ascii_lowercase();
    match verb.as_str() {
        "gamemode" | "whitelist" | "effect" => {
            words.next().ok_or("missing player command argument")?;
        }
        "kick" | "ban" | "ban-ip" | "pardon" | "op" | "deop" | "tp" | "teleport" | "give"
        | "kill" | "clear" | "tell" | "msg" => {}
        "say" => return Ok(format!("{command} {name}")),
        _ => return Err("unsupported player command"),
    }
    match words.next() {
        Some(target) if target.eq_ignore_ascii_case(name) => Ok(command.to_owned()),
        Some(_) => Err("player command target does not match player name"),
        None => Ok(format!("{command} {name}")),
    }
}

#[test]
fn player_commands_bind_the_target_once() {
    for command in [
        "give Alex minecraft:stone 1",
        "op Alex",
        "gamemode survival Alex",
        "tp Alex ~ ~ ~",
        "effect give Alex minecraft:speed 30 1",
        "kick Alex idle",
    ] {
        assert_eq!(player_command(command, "Alex").unwrap(), command);
    }
    assert_eq!(player_command("op", "Alex").unwrap(), "op Alex");
    assert_eq!(
        player_command("whitelist add", "Alex").unwrap(),
        "whitelist add Alex"
    );
    assert!(player_command("op Steve", "Alex").is_err());
    assert!(player_command("op Alex\nclear Alex", "Alex").is_err());
    assert!(player_command("stop", "Alex").is_err());
}

pub async fn player_rcon_action(
    State(state): State<SharedState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<PlayerRconActionBody>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let view = instance::get_instance(&state, &id)
        .await
        .ok_or_else(|| not_found("instance not found"))?;
    if view.status != InstanceStatus::Running {
        return Err(bad_request("instance not running"));
    }
    // 玩家名来自 URL path：先做白名单校验，避免 `%0A` 等注入把一行命令拆成多行。
    instance::validate_player_name(&name).map_err(|e| bad_request(e.to_string()))?;
    let cmd = player_command(&body.command, &name).map_err(bad_request)?;
    let workdir = view.spec.workdir.clone();
    let result = tokio::task::spawn_blocking(move || crate::rcon::try_rcon(&workdir, &cmd))
        .await
        .map_err(|e| bad_request(e.to_string()))?;
    util::audit(
        "player.rcon",
        Some(&id),
        serde_json::json!({ "player": name, "command": body.command }),
        "api",
    );
    match result.map_err(|e| bad_request(e.to_string()))? {
        Some(resp) => Ok(Json(serde_json::json!({ "ok": true, "response": resp }))),
        None => Err(bad_request("rcon not enabled for this instance")),
    }
}

pub async fn player_history(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    map_result(instance::player_history(&state, &id).await)
}
