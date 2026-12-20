pub(crate) mod handlers;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{any, delete, get, post, put};

use crate::state::SharedState;

const UPLOAD_BODY_BYTES: usize = 2 * 1024 * 1024 * 1024;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/api/v1/health", get(handlers::health))
        .route(
            "/api/v1/system/units",
            get(handlers::list_units).post(handlers::create_unit),
        )
        .route(
            "/api/v1/system/unit-templates",
            get(handlers::list_unit_templates),
        )
        .route(
            "/api/v1/system/unit-drivers",
            get(handlers::list_unit_drivers),
        )
        .route(
            "/api/v1/system/units/{id}",
            get(handlers::get_unit)
                .put(handlers::update_unit)
                .delete(handlers::delete_unit),
        )
        .route(
            "/api/v1/system/units/{id}/actions",
            get(handlers::list_unit_actions),
        )
        .route("/api/v1/system/units/{id}/logs", get(handlers::unit_logs))
        .route(
            "/api/v1/system/units/{id}/actions/{action}",
            post(handlers::invoke_unit_action),
        )
        .route(
            "/api/v1/system/units/{id}/activate",
            post(handlers::activate_unit),
        )
        .route(
            "/api/v1/system/units/{id}/deactivate",
            post(handlers::deactivate_unit),
        )
        .route("/api/v1/system/jobs", get(handlers::list_jobs))
        .route("/api/v1/system/jobs/{id}", get(handlers::get_job))
        .route(
            "/api/v1/system/jobs/{id}/cancel",
            post(handlers::cancel_job),
        )
        .route("/api/v1/update/status", get(handlers::update_status))
        .route("/api/v1/update/assets", get(handlers::update_assets))
        .route("/api/v1/tutorials", get(handlers::list_tutorials))
        .route(
            "/api/v1/bans",
            get(handlers::list_bans).post(handlers::create_ban),
        )
        .route("/api/v1/bans/{id}", delete(handlers::lift_ban))
        .route(
            "/api/v1/tickets",
            get(handlers::list_tickets).post(handlers::create_ticket),
        )
        .route("/api/v1/tickets/{id}/claim", post(handlers::claim_ticket))
        .route(
            "/api/v1/tickets/{id}/approve",
            post(handlers::approve_ticket),
        )
        .route("/api/v1/tickets/{id}/reject", post(handlers::reject_ticket))
        .route("/api/v1/player-actions", get(handlers::list_actions))
        .route("/api/v1/leaderboard", get(handlers::leaderboard))
        .route("/api/v1/profiles/{name}", get(handlers::profile))
        .route("/api/v1/tutorials/mine", get(handlers::my_tutorials))
        .route(
            "/api/v1/tutorials/{id}/progress",
            post(handlers::report_progress),
        )
        .route(
            "/api/v1/setup",
            post(handlers::setup).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/v1/setup/database/test",
            post(handlers::test_database).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/v1/auth/login",
            post(handlers::login).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/api/v1/auth/logout", post(handlers::logout))
        .route("/api/v1/auth/me", get(handlers::me))
        .route(
            "/api/v1/auth/password",
            axum::routing::put(handlers::change_password),
        )
        .route(
            "/api/v1/settings",
            get(handlers::get_settings).put(handlers::update_settings),
        )
        .route("/api/v1/audit", get(handlers::list_audit))
        .route(
            "/api/v1/instances",
            get(handlers::list_instances).post(handlers::create_instance),
        )
        .route(
            "/api/v1/instances/{id}",
            get(handlers::get_instance)
                .put(handlers::update_instance)
                .delete(handlers::delete_instance),
        )
        .route(
            "/api/v1/instances/{id}/start",
            post(handlers::start_instance),
        )
        .route("/api/v1/instances/{id}/stop", post(handlers::stop_instance))
        .route(
            "/api/v1/instances/{id}/restart",
            post(handlers::restart_instance),
        )
        .route(
            "/api/v1/instances/{id}/command",
            post(handlers::send_command),
        )
        .route("/api/v1/instances/{id}/eula", post(handlers::accept_eula))
        .route("/api/v1/instances/{id}/logs", get(handlers::recent_logs))
        .route(
            "/api/v1/instances/{id}/metrics",
            get(handlers::metric_history),
        )
        .route("/api/v1/instances/{id}/files", get(handlers::list_files))
        .route(
            "/api/v1/instances/{id}/files/content",
            get(handlers::read_file).put(handlers::write_file),
        )
        .route(
            "/api/v1/instances/{id}/files/content",
            delete(handlers::delete_file),
        )
        .route(
            "/api/v1/instances/{id}/files/download",
            get(handlers::download_file),
        )
        .route(
            "/api/v1/instances/{id}/files/upload",
            post(handlers::upload_file)
                .layer(axum::extract::DefaultBodyLimit::max(UPLOAD_BODY_BYTES)),
        )
        .route("/api/v1/instances/{id}/files/mkdir", post(handlers::mkdir))
        .route(
            "/api/v1/instances/{id}/install-jar",
            post(handlers::install_jar),
        )
        .route(
            "/api/v1/instances/{id}/import-archive",
            post(handlers::import_archive),
        )
        .route(
            "/api/v1/instances/{id}/startup-jar",
            post(handlers::set_startup_jar),
        )
        .route(
            "/api/v1/instances/{id}/backups",
            get(handlers::list_backups).post(handlers::create_backup),
        )
        .route(
            "/api/v1/instances/{id}/backups/{backup_id}",
            delete(handlers::delete_backup),
        )
        .route(
            "/api/v1/instances/{id}/backups/{backup_id}/restore",
            post(handlers::restore_backup),
        )
        .route(
            "/api/v1/instances/{id}/properties",
            get(handlers::get_properties).put(handlers::set_properties),
        )
        .route(
            "/api/v1/instances/{id}/plugins",
            get(handlers::list_plugins),
        )
        .route(
            "/api/v1/instances/{id}/plugins/{name}/enable",
            post(handlers::enable_plugin),
        )
        .route(
            "/api/v1/instances/{id}/plugins/{name}/disable",
            post(handlers::disable_plugin),
        )
        .route(
            "/api/v1/cores/{core}/versions",
            get(handlers::list_core_versions),
        )
        .route(
            "/api/v1/cores/{core}/versions/{version}/loaders",
            get(handlers::list_core_loaders),
        )
        .route(
            "/api/v1/instances/{id}/install",
            post(handlers::install_core),
        )
        .route("/api/v1/modrinth/search", get(handlers::modrinth_search))
        .route(
            "/api/v1/modrinth/projects/{id}/versions",
            get(handlers::modrinth_versions),
        )
        .route(
            "/api/v1/instances/{id}/modrinth/install",
            post(handlers::modrinth_install),
        )
        .route("/api/v1/hangar/search", get(handlers::hangar_search))
        .route(
            "/api/v1/hangar/projects/{slug}/versions",
            get(handlers::hangar_versions),
        )
        .route(
            "/api/v1/instances/{id}/hangar/install",
            post(handlers::hangar_install),
        )
        .route("/api/v1/spiget/search", get(handlers::spiget_search))
        .route(
            "/api/v1/spiget/resources/{rid}/versions",
            get(handlers::spiget_versions),
        )
        .route(
            "/api/v1/spiget/resources/{rid}/icon",
            get(handlers::spiget_icon),
        )
        .route(
            "/api/v1/instances/{id}/spiget/install",
            post(handlers::spiget_install),
        )
        .route(
            "/api/v1/instances/{id}/players",
            get(handlers::list_players),
        )
        .route(
            "/api/v1/instances/{id}/players/history",
            get(handlers::player_history),
        )
        .route(
            "/api/v1/instances/{id}/players/{name}/{action}",
            post(handlers::player_action),
        )
        .route(
            "/api/v1/instances/{id}/players/{name}/detail",
            get(handlers::player_detail),
        )
        .route(
            "/api/v1/instances/{id}/players/{name}/rcon",
            post(handlers::player_rcon_action),
        )
        .route(
            "/api/v1/instances/{id}/rcon/exec",
            post(handlers::rcon_exec),
        )
        .route(
            "/api/v1/instances/{id}/rcon/status",
            get(handlers::rcon_status),
        )
        .route(
            "/api/v1/instances/{id}/rcon/setup",
            post(handlers::rcon_setup),
        )
        .route("/api/v1/auth/2fa/setup", post(handlers::totp_setup))
        .route("/api/v1/auth/2fa/verify", post(handlers::totp_verify))
        .route("/api/v1/auth/2fa/status", get(handlers::totp_status))
        .route("/api/v1/auth/2fa/disable", post(handlers::totp_disable))
        .route("/api/v1/instances/{id}/worlds", get(handlers::list_worlds))
        .route(
            "/api/v1/instances/{id}/worlds/{world}/reset",
            post(handlers::reset_world),
        )
        .route(
            "/api/v1/instances/{id}/worlds/{world}/export",
            post(handlers::export_world),
        )
        .route(
            "/api/v1/instances/{id}/worlds/{world}/import",
            post(handlers::import_world),
        )
        .route(
            "/api/v1/instances/{id}/worlds/{world}/download",
            get(handlers::world_download),
        )
        .route(
            "/api/v1/instances/{id}/worlds/{world}/upload",
            post(handlers::world_upload),
        )
        .route(
            "/api/v1/instances/{id}/clone",
            post(handlers::clone_instance),
        )
        .route("/api/v1/instances/{id}/preflight", get(handlers::preflight))
        .route(
            "/api/v1/instances/{id}/version-compare",
            get(handlers::version_compare),
        )
        .route(
            "/api/v1/instances/{id}/version-rescan",
            post(handlers::rescan_version),
        )
        .route(
            "/api/v1/instances/{id}/backups/{backup_id}/preview",
            get(handlers::backup_preview),
        )
        .route(
            "/api/v1/schedules",
            get(handlers::list_schedules).post(handlers::create_schedule),
        )
        .route("/api/v1/schedules/{id}", delete(handlers::delete_schedule))
        .route("/api/v1/fleet/summary", get(handlers::fleet_summary))
        .route("/api/v1/network", get(handlers::host_network))
        .route(
            "/api/v1/netops",
            get(handlers::list_netops).post(handlers::create_netops),
        )
        .route("/api/v1/netops/kick", post(handlers::kick_netops))
        .route("/api/v1/netops/resync", post(handlers::resync_netops))
        .route("/api/v1/netops/{id}", delete(handlers::delete_netops))
        .route("/api/v1/qqbot/test", post(handlers::qq_test))
        .route("/api/v1/events", get(handlers::list_panel_events))
        .route(
            "/api/v1/automations",
            get(handlers::list_automations).post(handlers::create_automation),
        )
        .route(
            "/api/v1/automations/{id}",
            delete(handlers::delete_automation),
        )
        .route(
            "/api/v1/users",
            get(handlers::list_users).post(handlers::create_user),
        )
        .route(
            "/api/v1/users/{id}",
            delete(handlers::delete_user).put(handlers::update_user),
        )
        .route("/api/v1/fleet/bulk", post(handlers::bulk_action))
        .route("/api/v1/docker/status", get(handlers::docker_status))
        .route("/api/v1/docker/images", get(handlers::docker_images))
        .route("/api/v1/docker/images/pull", post(handlers::docker_pull))
        .route("/api/v1/java", get(handlers::list_java))
        .route("/api/v1/java/install", post(handlers::install_java))
        .route("/api/v1/java/ensure", post(handlers::ensure_java))
        .route("/api/v1/java/{id}", delete(handlers::delete_java))
        .route("/api/v1/events/ws", get(handlers::events_ws))
        .route("/api/v1/instances/{id}/logs/ws", get(handlers::logs_ws))
        .route("/api/v1/agent/ws", get(crate::cluster::agent_ws))
        .route(
            "/api/v1/nodes",
            get(handlers::list_nodes).post(handlers::create_node),
        )
        .route("/api/v1/nodes/{id}", delete(handlers::delete_node))
        .route(
            "/api/v1/instances/{id}/spec",
            get(handlers::get_instance_spec).put(handlers::apply_instance_spec),
        )
        .route("/api/v1/extensions", get(handlers::list_extensions))
        .route(
            "/api/v1/extensions/reload",
            post(handlers::reload_extensions),
        )
        .route(
            "/api/v1/extensions/{id}",
            put(handlers::set_extension_enabled),
        )
        .route(
            "/api/v1/ext/{plugin_id}",
            any(handlers::proxy_extension_root),
        )
        .route(
            "/api/v1/ext/{plugin_id}/{*rest}",
            any(handlers::proxy_extension),
        )
}
