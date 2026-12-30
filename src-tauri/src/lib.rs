mod chrome;
mod ai;
mod apps;
mod appmodel;
#[doc(hidden)]
pub mod bench;
mod builds;
mod buildkit;
pub mod cli;
mod cloudnet;
mod security;
mod commands;
mod craft;
mod crash;
mod dashboard;
mod devcontainers;
pub mod distros;
mod dockerapi;
mod dockertools;
mod domains;
mod endpoints;
mod energy;
pub mod engine;
mod explorers;
mod extensions;
mod features;
mod flatpak;
mod gateway;
mod http;
mod hub;
mod insights;
mod kube;
mod layers;
mod links;
#[cfg(test)]
mod live;
mod locks;
mod logalerts;
mod logquery;
mod machines;
pub mod mcp;
mod models;
mod netdiag;
mod notes;
mod migrate;
mod org;
mod otel;
mod overview;
mod mounts;
mod home;
mod host;
mod persist;
pub mod pins;
mod places;
mod podman;
mod policy;
mod portability;
mod preflight;
mod programs;
mod sbom;
mod pty;
mod sandbox;
mod savepoints;
mod saver;
mod sparse;
mod stacks;
mod state;
mod storage;
mod streams;
mod subnets;
mod telemetry;
mod templates;
mod terminal;
mod testsessions;
mod timeline;
mod tray;
mod updates;
mod usb;
mod watch;
mod wsldoctor;

use std::time::Duration;

use tauri::{AppHandle, Manager, RunEvent};
use tauri_plugin_window_state::{StateFlags, WindowExt};

/// How long exit waits for cancelled engine processes to be stopped.
const EXIT_GRACE: Duration = Duration::from_secs(3);

/// What the main window keeps between runs. Visibility stays with the tray and `--minimized`, and
/// the window always draws its own title bar.
pub(crate) const WINDOW_STATE: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION).union(StateFlags::MAXIMIZED).union(StateFlags::FULLSCREEN);

/// Stops everything Quayside started, so no engine command or shell outlives it.
fn shut_down(app: &AppHandle) {
    if let Some(terminals) = app.try_state::<terminal::Terminals>() {
        terminals.kill_all();
    }
    watch::stop_all(app, "Quayside closed");
    if let Some(forwards) = app.try_state::<kube::Forwards>() {
        forwards.stop_all();
    }
    if let Some(ai) = app.try_state::<ai::Ai>() {
        ai.force_stop();
    }
    // Held removals go on to the engine before its endpoint closes.
    testsessions::shut_down();
    dockerapi::shut_down(app);
    domains::shut_down();
    engine::remote::commands::shut_down();
    kube::cluster::shut_down();
    if let Some(state) = app.try_state::<state::AppState>() {
        state.cancel_all();
    }
    logalerts::shut_down();
    // Before the recorder stops: each server's flight record says it was stopped.
    gateway::commands::shut_down(app);
    sandbox::recorder::shut_down();
    sandbox::microvm::shut_down();
    streams::wait_idle(EXIT_GRACE);
}

/// The main window from tauri.conf.json, made here instead of by Tauri (`"create": false`) so the
/// release smoke test can ask for a debugging port: some WebView2 installs ignore
/// `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` once an app passes arguments of its own.
fn main_window(app: &tauri::App) -> tauri::Result<()> {
    let Some(config) = app.config().app.windows.first().cloned() else { return Ok(()) };
    let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?
        // A reload or a crashed page never closes its terminals, so end them as the new page starts.
        .on_page_load(|window, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started
                && let Some(terminals) = window.try_state::<terminal::Terminals>()
            {
                terminals.kill_all();
            }
        });
    #[cfg(windows)]
    let builder = match std::env::var("QUAYSIDE_REMOTE_DEBUGGING_PORT").ok().and_then(|p| p.parse::<u16>().ok()) {
        // Wry's own defaults, plus the port.
        Some(port) => builder.additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required --remote-debugging-port={port}"
        )),
        None => builder,
    };
    // Hidden until it's back where it was last time, so it doesn't open centered and then jump.
    let window = builder.visible(false).build()?;
    let _ = window.restore_state(WINDOW_STATE);
    if !tray::launched_minimized(telemetry::Caller::default()) {
        window.show()?;
    }
    Ok(())
}

/// What the OpenTelemetry exporter samples every 15 seconds while metrics are on (quietly: these
/// engine commands stay out of the call log): the active engine's containers, images and volumes,
/// whether it answered, and what's connected to Quayside. A change in whether the engine answers
/// is also a log record.
async fn sample_for_metrics(handle: AppHandle) {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0 unknown, 1 answering, 2 not answering: so only a change is logged.
    static LAST: AtomicU8 = AtomicU8::new(0);
    otel::observe_activity(otel::Activity {
        docker_api_connections: dockerapi::activity(&handle).0,
        docker_api_requests: dockerapi::activity(&handle).1,
        mcp_agents: handle.try_state::<mcp::Mcp>().map_or(0, |m| m.agent_count() as u64),
    });
    let Some(state) = handle.try_state::<state::AppState>() else { return };
    let Some(active) = state.active() else { return };
    // A resting engine isn't sampled: asking it anything would wake it.
    if saver::resting(active.kind) {
        return;
    }
    let Ok(backend) = state.backend_for(active.kind) else { return };
    let name = active.kind.display_name();
    match backend.containers().await {
        Ok(containers) => {
            let running = containers.iter().any(|c| c.state == engine::model::ContainerState::Running);
            let stats = if running { backend.stats().await.unwrap_or_default() } else { Vec::new() };
            otel::observe(active.kind, &containers, stats);
            let images = backend.images().await.unwrap_or_default();
            let volumes = backend.volumes().await.map(|v| v.len()).unwrap_or_default();
            otel::observe_engine(active.kind, Some((&images, volumes)));
            if LAST.swap(1, Ordering::Relaxed) == 2 {
                telemetry::event(telemetry::Level::Info, "engine.answering", format!("{name} is answering again."), &[("quayside.engine", name.into())]);
            }
        }
        Err(e) => {
            otel::observe_engine(active.kind, None);
            if LAST.swap(2, Ordering::Relaxed) != 2 {
                telemetry::event(telemetry::Level::Error, "engine.unreachable", format!("{name} stopped answering: {e}"), &[("quayside.engine", name.into())]);
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    crash::install();
    // Every program Quayside starts, not only those through engine::cli, fails without a dialog.
    #[cfg(windows)]
    engine::cli::fail_without_asking();
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    // Debug builds get their own identity, so they never share the installed app's data,
    // WebView2 profile or single-instance lock.
    #[cfg(debug_assertions)]
    {
        context.config_mut().identifier = "dev.quayside.debug".into();
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([tray::MINIMIZED_FLAG]).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_window_state::Builder::new().with_state_flags(WINDOW_STATE).skip_initial_state("main").build())
        .setup(|app| {
            main_window(app)?;
            telemetry::init(app.path().app_log_dir()?);
            let data = home::init(&app.path().app_config_dir()?);
            // Managed settings before anything they set or lock is read, the network included.
            policy::init();
            // Before anything connects: every HTTP client follows the network settings.
            http::init(&data);
            // And registry reads try the mirrors in Settings > Registries first.
            engine::mirrors::init(&data);
            // And new containers get the proxy and certificates the switches in Settings > Network ask for.
            engine::proxy::containers::init(&data);
            otel::init(&data);
            features::init(&data);
            // After Labs: the change timeline records only while its flag is on.
            timeline::init(app.handle(), &data);
            // Alert rules too: they follow logs only while theirs is.
            logalerts::init(app.handle(), &data);
            // And energy estimates sample only while theirs is.
            energy::init(app.handle());
            // Organization reporting's schedule, and cosign ahead of a policy that needs signatures.
            org::init(app.handle(), &data);
            // Sandboxes' flight recorders follow the sandboxes that run.
            sandbox::recorder::init(app.handle());
            // Test sessions: Keep Containers and Stable Ports follow theirs.
            testsessions::init(app.handle(), &data);
            // Quayside extensions' dev folders are watched only while their Labs flag is on.
            extensions::quayside::init(app.handle(), &data);
            telemetry::event(
                telemetry::Level::Info,
                "quayside.started",
                format_args!("Quayside {} started", env!("CARGO_PKG_VERSION")),
                &[
                    ("service.version", env!("CARGO_PKG_VERSION").into()),
                    ("os.type", std::env::consts::OS.into()),
                    ("host.arch", std::env::consts::ARCH.into()),
                ],
            );
            let handle = app.handle().clone();
            otel::set_sampler(std::sync::Arc::new(move || Box::pin(sample_for_metrics(handle.clone()))));
            pins::init(&data);
            engine::remember_renames(&data);
            engine::docker::set_state_dir(data.clone());
            engine::apple::set_data_dir(data.clone());
            engine::windows::set_data_dir(data.clone());
            engine::remote::init(&data);
            places::init(data.clone(), app.path().app_cache_dir()?);
            engine::compose::init_profiles(&data);
            // So a compose file in a git worktree runs as a stack of its own (Labs: Parallel stacks).
            stacks::init(&data);
            // So Compose finds the passwords of stacks launched from Templates in the credential store.
            templates::init(&data);
            let settings = data.join("settings.json");
            app.manage(state::AppState::new(settings));
            // MCP servers added to the gateway: each starts when an agent first calls it.
            gateway::commands::setup(app.handle(), &data);
            app.manage(terminal::Terminals::default());
            app.manage(updates::Updates::default());
            app.manage(watch::Watches::default());
            app.manage(kube::Forwards::default());
            // After AppState: local domains read the active engine's containers while the flag is on.
            domains::init(app.handle(), &data);
            let ai = ai::Ai::new(data.clone());
            // After an update that moved the Copilot runtime on, the old one goes, off the startup path.
            let pruner = ai.clone();
            std::thread::spawn(move || pruner.prune_runtimes());
            app.manage(ai);
            mcp::setup(app.handle(), data.clone());
            dockerapi::setup(app.handle(), data.clone());
            // After Labs and the engine state: rests the engine in use while its flag is on.
            saver::setup(app.handle(), &data);
            // USB devices to keep attached, and the flag that keeps them so.
            usb::setup(app.handle(), &data);
            // Save points' records and limits, and the backup schedules, which wait until one is due.
            savepoints::init(data.clone(), app.handle().clone());
            // After every state the command line's methods read is managed.
            cli::server::setup(app.handle());
            kube::cluster::setup_at_start(data);
            tray::setup(app)?;
            links::setup(app);
            std::thread::spawn(commands::sweep_open_copies);
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::engines_bootstrap,
            commands::engines_detect,
            commands::engine_select,
            commands::engine_prepare,
            commands::engines_versions,
            commands::engine_install,
            engine::windows::setup::windows_engine_status,
            engine::windows::setup::windows_engine_setup,
            engine::windows::setup::windows_engine_remove,
            engine::windows::setup::windows_engine_service,
            engine::windows::setup::windows_images_os,
            engine::windows::setup::windows_host,
            engine::remote::commands::remote_engines,
            engine::remote::commands::remote_engines_check,
            engine::remote::commands::remote_ssh_hosts,
            engine::remote::commands::remote_ssh_keys,
            engine::remote::commands::remote_engine_test,
            engine::remote::commands::remote_engine_trust,
            engine::remote::commands::remote_engine_add,
            engine::remote::commands::remote_engine_remove,
            engine::remote::commands::remote_engine_select,
            overview::commands::overview_glance,
            overview::commands::overview_images,
            engine::remote::ports::commands::remote_ports,
            engine::remote::ports::commands::remote_port_forward,
            engine::remote::ports::commands::remote_port_unforward,
            engine::remote::ports::commands::remote_app_forward,
            migrate::move_plan,
            migrate::move_run,
            migrate::move_volume_sizes,
            storage::storage_overview,
            storage::storage_move,
            storage::data_disks,
            storage::data_disk_separate,
            storage::data_disk_raise,
            wsldoctor::wsl_breakdown,
            wsldoctor::wsl_plan,
            wsldoctor::wsl_compact,
            wsldoctor::wsl_sparse,
            wsldoctor::wsl_reclaim,
            wsldoctor::wsl_config,
            wsldoctor::wsl_config_preview,
            wsldoctor::wsl_config_save,
            wsldoctor::wsl_restart_plan,
            wsldoctor::wsl_restart,
            host::host_rename,
            host::host_restart,
            host::wsl_plugin_repair,
            host::gpu::gpu_host,
            host::gpu::gpu_engine,
            host::gpu::gpu_check,
            host::gpu::gpu_sample,
            host::gpu::containers_gpus,
            models::models_scan,
            models::models_test,
            models::models_pull,
            models::models_remove,
            commands::containers_list,
            commands::images_list,
            pins::image_pin,
            pins::image_unpin,
            commands::volumes_list,
            commands::volumes_used_by,
            commands::networks_list,
            commands::containers_stats,
            commands::object_inspect,
            commands::container_action,
            commands::container_run,
            commands::object_remove,
            commands::volume_create,
            subnets::network_create,
            commands::prune,
            commands::image_pull,
            commands::logs_follow,
            logquery::logs_query,
            logquery::logs_summary,
            logquery::logs_fields,
            logquery::logs_view_close,
            logquery::logs_view_clear,
            logquery::logs_query_check,
            logquery::log_queries_list,
            logquery::log_query_save,
            logquery::log_query_delete,
            logquery::log_query_restore,
            logalerts::log_alerts_list,
            logalerts::log_alert_save,
            logalerts::log_alert_remove,
            logalerts::log_alert_toggle,
            logalerts::log_alert_test,
            logalerts::log_alert_preview,
            commands::job_cancel,
            chrome::window_snap_layouts,
            chrome::window_color_scheme,
            commands::image_history,
            commands::disk_usage,
            commands::engine_resources,
            commands::engine_set_resources,
            commands::engine_restart,
            commands::engine_reset_preview,
            commands::engine_reset,
            commands::buildx_builders,
            buildkit::commands::bake_files,
            buildkit::commands::bake_read,
            buildkit::commands::bake_run,
            buildkit::commands::builder_plan,
            buildkit::commands::builder_create,
            buildkit::commands::builder_start,
            buildkit::commands::builder_stop,
            buildkit::commands::builder_use,
            buildkit::commands::builder_remove,
            buildkit::commands::buildkit_history,
            buildkit::commands::buildkit_history_inspect,
            buildkit::commands::buildkit_history_export,
            buildkit::commands::buildkit_history_import,
            buildkit::commands::buildkit_history_remove,
            hub::image_search,
            hub::image_tags,
            hub::repository_info,
            hub::ghcr_browse,
            hub::registry_catalog,
            layers::layers_cached,
            layers::layers_local,
            layers::layers_remote,
            layers::layers_fetch,
            layers::layer_tree,
            layers::layer_efficiency,
            layers::layers_compare,
            layers::layers_compare_file,
            layers::layers_diff_tool,
            layers::layers_diff_open,
            layers::layer_file_read,
            layers::layer_file_save,
            layers::layer_file_open,
            layers::oci::registry_manifest,
            layers::oci::registry_blob,
            layers::oci::registry_referrers,
            layers::oci::registry_tag_details,
            layers::updates::images_check_updates,
            layers::updates::image_updates,
            layers::updates::preview::image_update_preview,
            layers::updates::apply::image_update,
            layers::updates::apply::image_rollback,
            layers::updates::trust::image_verify,
            layers::updates::trust::image_signer_forget,
            layers::updates::trust::cosign_status,
            layers::updates::trust::cosign_install,
            layers::updates::trust::cosign_uninstall,

            layers::layer_file_history,
            telemetry::diagnostics_calls,
            telemetry::diagnostics_export,
            telemetry::diagnostics_clear_logs,
            telemetry::diagnostics_set_retention,
            telemetry::quayside_reset,
            tray::tray_set_close_to_tray,
            tray::tray_set_status,
            tray::launched_minimized,
            links::link_take,
            telemetry::diagnostics_health,
            telemetry::diagnostics_open_logs,
            otel::otel_status,
            otel::otel_save,
            otel::otel_headers_save,
            otel::otel_test,
            otel::diagnostics_ui_calls,
            otel::otel_open,
            dashboard::otel_dashboard_status,
            dashboard::otel_dashboard_start,
            dashboard::otel_dashboard_stop,
            commands::image_push,
            commands::image_build,
            commands::aspire_info,
            commands::aspire_publish,
            cloudnet::cloudnet_list,
            cloudnet::cloudnet_save,
            cloudnet::cloudnet_connect,
            cloudnet::cloudnet_disconnect,
            cloudnet::cloudnet_apply,
            cloudnet::cloudnet_delete,
            commands::export_save,
            updates::update_check,
            updates::update_download,
            updates::update_install,
            updates::update_source,
            flatpak::startup::flatpak_startup,
            flatpak::startup::flatpak_startup_set,
            commands::security_scanners,
            commands::security_install,
            commands::security_uninstall,
            commands::security_scan,
            commands::security_report,
            commands::security_reports,
            commands::sbom_tool,
            commands::sbom_install,
            commands::sbom_uninstall,
            commands::image_packages,
            commands::image_packages_compare,
            commands::image_packages_generate,
            commands::sbom_export,
            commands::apps_list,
            commands::app_open,
            commands::app_profiles_set,
            commands::app_load,
            commands::app_forget,
            commands::app_job,
            stacks::commands::stack_override,
            stacks::commands::stack_remove,
            notes::app_notes,
            notes::app_note_add,
            notes::app_note_delete,
            kube::kube_status,
            kube::kube_select,
            kube::kube_namespaces,
            kube::kube_apps,
            kube::actions::kube_job,
            kube::actions::kube_can_i,
            kube::actions::kube_logs_follow,
            kube::actions::kube_terminal_open,
            kube::actions::kube_forward_start,
            kube::actions::kube_forward_stop,
            kube::cluster::kube_cluster_status,
            kube::cluster::kube_cluster_plan,
            kube::cluster::kube_cluster_setup,
            kube::cluster::kube_cluster_upgrade,
            kube::cluster::kube_cluster_versions,
            kube::cluster::kube_cluster_newer,
            kube::cluster::kube_cluster_start,
            kube::cluster::kube_cluster_stop,
            kube::cluster::kube_cluster_reset,
            kube::cluster::kube_cluster_remove,
            kube::cluster::kube_cluster_set,
            kube::cluster::kube_cluster_recover,
            kube::cluster::kube_cluster_metrics,
            kube::cluster::kube_cluster_load_image,
            kube::cluster::kubectl_install,
            kube::metrics::kube_metrics,
            kube::helm::helm_status,
            kube::helm::helm_get,
            kube::helm::kube_helm_release,
            kube::helm::kube_helm_upgrade_preview,
            kube::helm::kube_helm_upgrade,
            kube::helm::kube_helm_rollback_preview,
            kube::helm::kube_helm_rollback,
            kube::helm::kube_helm_uninstall,
            kube::helm::kube_helm_install_preview,
            kube::helm::kube_helm_install,
            kube::helm::helm_chart,
            kube::helm::helm_check_values,
            kube::helm::helm_chart_versions,
            kube::helm::helm_charts_named,
            kube::helm::helm_repos,
            kube::helm::helm_repo_add,
            kube::helm::helm_repo_remove,
            kube::helm::helm_repo_update,
            kube::helm::helm_hub_search,
            kube::browse::kube_kinds,
            kube::browse::kube_objects,
            kube::browse::kube_object_yaml,
            kube::browse::kube_object_describe,
            kube::browse::kube_object_events,
            kube::browse::kube_object_preview,
            kube::browse::kube_object_replace,
            kube::browse::kube_object_delete,
            kube::browse::kube_helm_releases,
            kube::convert::commands::kube_convert_preview,
            kube::convert::commands::kube_convert_plan,
            kube::convert::commands::kube_convert_deploy,
            kube::convert::commands::kube_convert_save,
            extensions::extensions_list,
            extensions::extensions_catalog,
            extensions::listing::extension_listing,
            extensions::pulls::extensions_pull_counts,
            extensions::extension_prepare,
            extensions::extension_install,
            extensions::extension_discard,
            extensions::extension_remove,
            extensions::extension_restart,
            extensions::calls::extension_exec,
            extensions::calls::extension_exec_stream,
            extensions::calls::extension_list,
            extensions::calls::extension_service,
            extensions::calls::extension_ui,
            extensions::calls::extension_icon_url,
            extensions::calls::extension_window,
            extensions::quayside::qext_list,
            extensions::quayside::qext_prepare_folder,
            extensions::quayside::qext_prepare_image,
            extensions::quayside::qext_install,
            extensions::quayside::qext_discard,
            extensions::quayside::qext_remove,
            extensions::quayside::qext_set_enabled,
            extensions::quayside::qext_review,
            extensions::quayside::qext_accept,
            extensions::quayside::qext_reload,
            extensions::quayside::qext_frame,
            extensions::quayside::qext_icon,
            extensions::quayside::qext_call,
            commands::builds_list,
            commands::build_get,
            commands::build_log,
            commands::build_log_follow,
            commands::build_dockerfile,
            commands::build_resolve_drop,
            craft::craft_dockerfile_check,
            craft::craft_dockerfile_fix_preview,
            craft::craft_dockerfile_fix_apply,
            craft::craft_base_advice,
            craft::craft_image_readiness,
            craft::scaffold::craft_containerize_propose,
            craft::scaffold::craft_containerize_write,
            commands::build_delete,
            commands::builds_clear,
            commands::image_tag,
            commands::image_file_job,
            commands::registries_list,
            commands::registry_login,
            commands::registry_login_with_cli,
            commands::registry_login_github,
            commands::registry_logout,
            commands::container_update_restart,
            commands::container_recreate,
            commands::network_members,
            commands::network_connect,
            commands::network_disconnect,
            subnets::network_space,
            subnets::network_suggest_subnet,
            netdiag::netdiag_overview,
            netdiag::netdiag_trace,
            netdiag::doctor::netdiag_doctor,
            netdiag::doctor::netdiag_doctor_context,
            netdiag::doctor::netdiag_doctor_trust,
            endpoints::endpoints_list,
            endpoints::endpoints_probe,
            endpoints::host_port_owners,
            endpoints::excluded_port_ranges,
            preflight::app_preflight,
            portability::app_portability,
            portability::container_portability,
            portability::images::portability_image_platforms,
            portability::fix::portability_fix_preview,
            portability::fix::portability_fix_apply,
            portability::fix::portability_fix_undo,
            mounts::mounts_view,
            mounts::volume_size,
            commands::volume_files,
            commands::volume_copy_from,
            commands::volume_copy_to,
            commands::volume_file_delete,
            commands::volume_users,
            commands::volume_job,
            savepoints::commands::savepoints_list,
            savepoints::commands::savepoint_take,
            savepoints::commands::savepoint_take_app,
            savepoints::commands::savepoint_restore_plan,
            savepoints::commands::savepoint_restore,
            savepoints::commands::savepoint_delete,
            savepoints::commands::savepoint_settings,
            savepoints::commands::savepoint_settings_save,
            savepoints::commands::backup_run,
            savepoints::commands::backup_probe,
            savepoints::commands::backup_inspect,
            savepoints::commands::backup_import,
            savepoints::commands::backups_list,
            savepoints::commands::backup_schedules,
            savepoints::commands::backup_schedule_save,
            savepoints::commands::backup_schedule_remove,
            savepoints::commands::backup_schedule_run,
            savepoints::commands::backup_keys,
            savepoints::commands::backup_key_forget,
            commands::container_files,
            commands::container_copy_from,
            commands::container_copy_to,
            commands::container_file_delete,
            commands::file_read,
            commands::file_open_external,
            terminal::terminal_open,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_close,
            engine::debug::container_debug_options,
            engine::debug::container_debug_shell,
            explorers::explorers_list,
            explorers::explorer_install,
            explorers::explorer_uninstall,
            explorers::explorer_open,
            watch::watch_list,
            watch::watch_start,
            watch::watch_stop,
            watch::watch_proposal,
            watch::watch_apply,
            ai::ai_settings,
            ai::ai_settings_save,
            ai::ai_secret_save,
            ai::ai_secret_forget,
            ai::ai_runtime_install,
            ai::ai_runtime_remove,
            ai::ai_copilot_status,
            ai::ai_models,
            ai::ai_test,
            ai::ai_local_detect,
            ai::ai_assist_prepare,
            ai::ai_assist_run,
            ai::ai_assist_follow_up,
            ai::ai_agent_decide,
            ai::ai_agent_more_time,
            ai::ai_assist_end,
            ai::ai_fix_apply,
            ai::voice::ai_voice_status,
            ai::voice::ai_voice_model_install,
            ai::voice::ai_voice_model_remove,
            ai::voice::ai_voice_stream,
            ai::voice::ai_voice_feed,
            ai::voice::ai_voice_listen,
            insights::insights_detect,
            mcp::mcp_status,
            mcp::mcp_set_enabled,
            mcp::mcp_prompts,
            mcp::mcp_policies,
            mcp::mcp_set_policy,
            mcp::mcp_respond,
            mcp::mcp_more_time,
            gateway::commands::gateway_status,
            gateway::commands::gateway_server,
            gateway::commands::gateway_catalog,
            gateway::commands::gateway_preview,
            gateway::commands::gateway_add,
            gateway::commands::gateway_update,
            gateway::commands::gateway_set_tool,
            gateway::commands::gateway_start,
            gateway::commands::gateway_stop,
            gateway::commands::gateway_remove,
            gateway::commands::gateway_sign_in,
            gateway::commands::gateway_sign_out,
            gateway::commands::gateway_flight,
            sandbox::sandbox_isolation,
            sandbox::sandbox_check,
            sandbox::sandboxes_list,
            sandbox::sandbox_create,
            sandbox::sandbox_start,
            sandbox::sandbox_stop,
            sandbox::sandbox_remove,
            sandbox::sandbox_hand_off,
            sandbox::sandbox_revoke,
            sandbox::sandbox_install,
            sandbox::sandbox_presets,
            sandbox::sandbox_devcontainer_read,
            sandbox::sandbox_keys,
            sandbox::sandbox_key_set,
            sandbox::sandbox_key_delete,
            sandbox::sandbox_expose,
            sandbox::sandbox_unexpose,
            sandbox::sandbox_limits_set,
            sandbox::sandbox_snapshot_take,
            sandbox::sandbox_snapshot_restore,
            sandbox::sandbox_snapshot_delete,
            sandbox::sandbox_flight,
            sandbox::sandbox_flight_set_limit,
            sandbox::sandbox_flight_export,
            sandbox::sandbox_egress_requests,
            sandbox::sandbox_egress_answer,
            sandbox::sandbox_terminal_open,
            sandbox::microvm::microvm_setup,
            sandbox::microvm::microvm_install,
            sandbox::microvm::microvm_remove_runtime,
            sandbox::microvm::microvm_enable_hypervisor,
            templates::templates_catalog,
            templates::templates_newer_tags,
            templates::templates_plan,
            templates::templates_launch,
            templates::templates_launches,
            templates::templates_reveal,
            templates::templates_remove,
            mcp::agents::mcp_agent_setups,
            mcp::agents::mcp_add_to_agent,
            mcp::skill::mcp_skill_setups,
            mcp::skill::mcp_add_skill,
            mcp::undo::mcp_file_edits,
            mcp::undo::mcp_undo_file_edit,
            dockerapi::docker_api_status,
            dockerapi::docker_api_set,
            dockerapi::docker_context_set,
            distros::wsl_distros,
            distros::wsl_distro_plan,
            distros::wsl_distro_enable,
            distros::wsl_distro_disable,
            distros::wsl_distro_test,
            distros::wsl_distro_forget,
            dockertools::docker_tools_status,
            dockertools::docker_tools_install,
            dockertools::docker_tools_uninstall,
            dockertools::docker_tools_path,
            http::commands::network_status,
            http::commands::network_save,
            http::commands::network_sign_in,
            http::commands::network_sign_out,
            http::commands::network_test,
            http::commands::network_inspect,
            http::commands::network_cert_add,
            http::commands::network_cert_trust,
            http::commands::network_cert_remove,
            engine::proxy::commands::network_engine_status,
            engine::proxy::commands::network_engine_apply,
            engine::proxy::commands::network_containers_status,
            engine::proxy::commands::network_containers_save,
            engine::mirrors::commands::registry_mirrors_get,
            engine::mirrors::commands::registry_mirrors_save,
            engine::mirrors::commands::registry_mirrors_health,
            engine::mirrors::commands::registry_mirror_test,
            engine::mirrors::commands::registry_mirror_trust,
            engine::mirrors::commands::registry_mirrors_engine_status,
            engine::mirrors::commands::registry_mirrors_engine_apply,
            engine::ops::commands::container_rename,
            engine::ops::commands::container_duplicate_plan,
            engine::ops::commands::container_duplicate,
            engine::ops::commands::container_commit,
            engine::ops::commands::container_export,
            podman::commands::podman_pods,
            podman::commands::podman_pod,
            podman::commands::podman_pod_action,
            podman::commands::podman_pod_remove,
            podman::commands::podman_pod_plan,
            podman::commands::podman_pod_create,
            podman::commands::podman_kube_plan,
            podman::commands::podman_kube_play,
            podman::commands::podman_kube_generate,
            podman::commands::podman_kube_save,
            podman::commands::podman_kube_read,
            podman::commands::podman_secrets,
            podman::commands::podman_secret_create,
            podman::commands::podman_secret_remove,
            podman::commands::podman_quadlet_status,
            podman::commands::podman_quadlet_units,
            podman::commands::podman_quadlet_preview,
            podman::commands::podman_quadlet_install,
            podman::commands::podman_quadlet_action,
            podman::commands::podman_quadlet_remove,
            podman::commands::podman_checkpoint,
            podman::commands::podman_restore,
            endpoints::inside::endpoints_inside,
            domains::local_domains_status,
            domains::local_domains_trust,
            domains::local_domains_remove_authority,
            domains::local_domains_create_authority,
            domains::local_domains_check,
            domains::local_domains_hosts,
            features::features_list,
            features::features_set,
            saver::commands::resource_saver_status,
            saver::commands::resource_saver_set,
            saver::commands::resource_saver_touch,
            saver::commands::engine_rest,
            saver::commands::engine_wake,
            energy::energy_status,
            energy::energy_sample,
            machines::machines_list,
            machines::machine_images,
            machines::machine_create_plan,
            machines::machine_create,
            machines::machine_action,
            machines::machine_terminal_open,
            machines::machine_files,
            machines::machine_duplicate,
            machines::machine_delete,
            machines::machine_snapshots,
            machines::machine_snapshot_take,
            machines::machine_snapshot_restore,
            machines::machine_snapshot_remove,
            machines::machine_snapshot_keep,
            machines::machines_settings,
            machines::machines_settings_set,
            usb::commands::usb_devices,
            usb::commands::usb_engine,
            usb::commands::containers_devices,
            usb::commands::usb_share,
            usb::commands::usb_unshare,
            usb::commands::usb_attach,
            usb::commands::usb_detach,
            usb::commands::usb_auto_attach,
            usb::commands::usb_install,
            timeline::commands::timeline_list,
            timeline::commands::timeline_status,
            timeline::commands::timeline_clear,
            timeline::commands::timeline_logs,
            devcontainers::commands::devcontainers_list,
            devcontainers::commands::devcontainer_open_folder,
            devcontainers::commands::devcontainer_forget,
            devcontainers::commands::devcontainer_tools,
            devcontainers::commands::devcontainer_open_vscode,
            devcontainers::commands::devcontainer_config_text,
            devcontainers::commands::devcontainer_job,
            devcontainers::commands::devcontainer_terminal_open,
            testsessions::commands::tests_list,
            testsessions::commands::tests_session,
            testsessions::commands::tests_check,
            testsessions::commands::tests_release,
            testsessions::commands::tests_settings_set,
            testsessions::commands::tests_stable_port,
            testsessions::commands::tests_clear,
            testsessions::commands::tests_remove_leftovers,
            policy::policy_get,
            org::org_status,
            org::org_check_image,
            org::org_reports,
            org::org_report_send,
            org::org_report_preview,
            org::org_templates_export,
            org::bundle::bundle_plan,
            org::bundle::bundle_create,
            org::bundle::bundle_inspect,
            org::bundle::bundle_install,
            org::bundle::bundle_load_images,
            org::bundle::bundle_release_databases,
            cli::onpath::cli_path_status,
            cli::onpath::cli_path_set,
        ])
        .build(context)
        .expect("error while running Quayside")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                shut_down(app);
            }
        });
}

#[cfg(test)]
mod tests {
    /// Tauri merges a platform's config over tauri.conf.json as a JSON merge patch, which replaces
    /// arrays whole. A platform's `windows` has to keep `"create": false`, or Tauri makes `main`
    /// before `main_window` does and setup panics: "a webview with label `main` already exists".
    #[test]
    fn every_platform_leaves_the_main_window_to_setup() {
        for file in ["tauri.conf.json", "tauri.macos.conf.json", "tauri.linux.conf.json", "tauri.windows.conf.json"] {
            let Ok(text) = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)) else { continue };
            let config: serde_json::Value = serde_json::from_str(&text).unwrap();
            for window in config.pointer("/app/windows").and_then(|w| w.as_array()).into_iter().flatten() {
                assert_eq!(window.get("create"), Some(&serde_json::Value::Bool(false)), "{file}: {window}");
            }
        }
    }
}