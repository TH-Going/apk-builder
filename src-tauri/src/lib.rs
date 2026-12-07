pub mod commands;
pub mod core;
pub mod error;
pub mod mcp;
pub mod models;
pub mod services;
pub mod state;
pub mod utils;

use state::AppState;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};

static APP_EXIT_CLEANED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn cleanup_on_app_exit(app: &AppHandle) {
    if APP_EXIT_CLEANED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(st) = app.try_state::<AppState>() {
        st.cleanup_background_processes_sync();
        mcp::server::stop_mcp_server(&st);
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn setup_system_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "退出 apk-builder", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &sep, &quit_item])?;

    let mut tray_builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("apk-builder — DCloud 离线打包台")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_show" => show_main_window(app),
            "tray_quit" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
                cleanup_on_app_exit(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }

    tray_builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 全局 panic 捕获，写入本地崩溃日志方便排障
    std::panic::set_hook(Box::new(|info| {
        let log_dir = utils::paths::bootstrap_config_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        let msg = format!(
            "[{}] PANIC: {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            info
        );
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_dir.join("crash.log"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, msg.as_bytes()));
    }));

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    // 点击右上角关闭按钮时最小化到系统托盘，保持后台打包与 MCP 服务持续运行
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            let resource_dir = app
                .path()
                .resource_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            let app_state = AppState::new(app.handle().clone(), resource_dir);

            // 若全局设置开启了本地 MCP 服务，应用启动时自动拉起 127.0.0.1 MCP Server
            let settings = app_state.get_settings();
            if settings.mcp.enabled {
                let st = app_state.clone();
                let port = settings.mcp.port;
                tauri::async_runtime::spawn(async move {
                    let _ = mcp::server::start_mcp_server(st, port).await;
                });
            }

            // 若当前以管理员权限运行，后台静默将数据目录加入 Windows Defender 排除列表
            let st_def = app_state.clone();
            let data_root_def = settings.data_root_path();
            tauri::async_runtime::spawn(async move {
                let excluded = tokio::task::spawn_blocking(move || {
                    core::defender::try_auto_exclude_if_elevated(&data_root_def)
                        .is_some_and(|s| s.excluded)
                })
                .await
                .unwrap_or(false);
                if excluded {
                    st_def.emit_state_synced("env", None);
                }
            });

            app.manage(app_state);
            setup_system_tray(app)?;

            // 默认由前端首帧调用 app_window_ready 展示主窗口以消除冷启动白屏；
            // 同时安排 1200ms 兜底显示，防止异常情况下窗口一直不可见。
            let app_fallback = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                if let Some(win) = app_fallback.get_webview_window("main") {
                    if !win.is_visible().unwrap_or(true) {
                        let _ = win.show();
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // env & settings
            commands::env::env_get_settings,
            commands::env::env_save_settings,
            commands::env::env_check_status,
            commands::env::env_install_mise_tools,
            commands::env::env_bootstrap_android_sdk,
            commands::env::env_install_uni_compiler,
            commands::env::env_install_android_components,
            commands::env::env_inspect_dcloud_sdk,
            commands::env::env_register_dcloud_sdk,
            commands::env::env_remove_dcloud_sdk,
            commands::env::env_add_defender_exclusion,
            // projects
            commands::project::project_list,
            commands::project::project_get,
            commands::project::project_scan_directory,
            commands::project::project_save,
            commands::project::project_duplicate,
            commands::project::project_delete,
            commands::project::project_inspect_resource,
            commands::project::project_clean_workspace,
            commands::project::project_read_manifest,
            commands::project::project_write_manifest,
            commands::project::project_relocate_directory,
            // recipes & native plugins
            commands::recipe::recipe_list,
            commands::recipe::recipe_upsert,
            commands::recipe::recipe_delete,
            commands::recipe::recipe_reload,
            commands::recipe::plugin_inspect_aar,
            // signing
            commands::signing::signing_generate_keystore,
            commands::signing::signing_inspect_keystore,
            commands::signing::signing_save_secret,
            commands::signing::signing_has_secret,
            // build & artifact
            commands::build::build_preflight_check,
            commands::build::build_start,
            commands::build::build_cancel,
            commands::build::build_get_status,
            commands::build::build_list_snapshots,
            commands::build::build_read_logs,
            commands::build::build_get_history,
            commands::build::build_delete_history,
            commands::build::artifact_reveal_in_explorer,
            // mcp
            commands::mcp::mcp_get_status,
            commands::mcp::mcp_toggle_service,
            commands::mcp::mcp_get_ai_setup_prompt,
            commands::mcp::mcp_list_catalog,
            // app & updater
            commands::updater::app_get_meta,
            commands::updater::app_window_ready,
            commands::updater::updater_check,
            commands::updater::updater_install,
        ])
        .build(tauri::generate_context!())
        .expect("error while building apk-builder")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                cleanup_on_app_exit(app_handle);
            }
        });
}

#[cfg(test)]
mod tests {
    use crate::mcp::tools::catalog_meta;
    use crate::utils::paths::{parse_jsonc_str, sanitize_filename};
    use crate::utils::redact::redact_line;

    #[test]
    fn mcp_catalog_has_32_non_sensitive_tools() {
        let tools = catalog_meta();
        assert_eq!(tools.len(), 32);
        // 确保绝不包含敏感密码写入/私钥生成接口
        assert!(!tools.iter().any(|t| t.name == "signing_save_secret"));
        assert!(!tools.iter().any(|t| t.name == "signing_generate_keystore"));
        assert!(!tools.iter().any(|t| t.name == "mcp_toggle_service"));
    }

    #[test]
    fn jsonc_parser_handles_hbuilderx_comments_and_urls() {
        let sample = r#"{
            // 行注释
            "appid": "__UNI__TEST123",
            /* 块注释 */
            "url": "https://nativesupport.dcloud.net.cn/AppDocs/download/android.html"
        }"#;
        let parsed = parse_jsonc_str(sample).expect("parse jsonc");
        assert_eq!(parsed["appid"], "__UNI__TEST123");
        assert_eq!(
            parsed["url"],
            "https://nativesupport.dcloud.net.cn/AppDocs/download/android.html"
        );
    }

    #[test]
    fn redaction_and_filename_sanitize_work() {
        let masked = redact_line(
            "keytool -storepass MySecret999 -keypass TopSecret12",
            &["MySecret999".to_string()],
        );
        assert!(!masked.contains("MySecret999"));
        assert!(!masked.contains("TopSecret12"));
        assert_eq!(sanitize_filename("App:v1/2*3?.apk"), "App_v1_2_3_.apk");
    }

    #[test]
    fn embedded_skill_is_single_apk_builder() {
        let skill = include_str!("../resources/skill/SKILL.md");
        assert!(skill.contains("name: apk-builder"));
    }

    #[test]
    fn incremental_sync_and_write_if_changed_work() {
        use crate::utils::paths::{
            recommended_gradle_xmx_mb, sync_dir_incremental, sync_files_map_incremental,
            write_if_changed,
        };
        use std::collections::BTreeMap;

        let base = std::env::temp_dir().join(format!("apk-builder-test-{}", uuid::Uuid::new_v4().simple()));
        let src = base.join("src");
        let dst = base.join("dst");
        std::fs::create_dir_all(&src).unwrap();

        let cfg = base.join("gradle.properties");
        assert!(write_if_changed(&cfg, "k=v\n").unwrap());
        assert!(!write_if_changed(&cfg, "k=v\n").unwrap());
        assert!(write_if_changed(&cfg, "k=v2\n").unwrap());

        std::fs::write(src.join("a.txt"), "hello").unwrap();
        std::fs::write(src.join("b.txt"), "world").unwrap();
        let st1 = sync_dir_incremental(&src, &dst, &[], false).unwrap();
        assert_eq!(st1.updated, 2);
        assert_eq!(st1.skipped, 0);

        let st2 = sync_dir_incremental(&src, &dst, &[], false).unwrap();
        assert_eq!(st2.updated, 0);
        assert_eq!(st2.skipped, 2);

        std::fs::remove_file(src.join("b.txt")).unwrap();
        let st3 = sync_dir_incremental(&src, &dst, &[], false).unwrap();
        assert_eq!(st3.skipped, 1);
        assert_eq!(st3.removed, 1);
        assert!(!dst.join("b.txt").exists());

        let libs_dst = base.join("libs");
        let mut desired = BTreeMap::new();
        desired.insert("a.aar".to_string(), src.join("a.txt"));
        let l1 = sync_files_map_incremental(&desired, &libs_dst, true).unwrap();
        assert_eq!(l1.updated, 1);
        let l2 = sync_files_map_incremental(&desired, &libs_dst, true).unwrap();
        assert_eq!(l2.updated, 0);
        assert_eq!(l2.skipped, 1);

        let xmx = recommended_gradle_xmx_mb();
        assert!((1536..=4096).contains(&xmx));

        let _ = std::fs::remove_dir_all(&base);
    }
}

