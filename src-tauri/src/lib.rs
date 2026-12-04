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
                if let Some(st) = app.try_state::<AppState>() {
                    mcp::server::stop_mcp_server(&st);
                }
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

            app.manage(app_state);
            setup_system_tray(app)?;
            show_main_window(app.handle());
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
            commands::build::build_read_logs,
            commands::build::build_get_history,
            commands::build::artifact_reveal_in_explorer,
            // mcp
            commands::mcp::mcp_get_status,
            commands::mcp::mcp_toggle_service,
            commands::mcp::mcp_get_ai_setup_prompt,
            commands::mcp::mcp_list_catalog,
            // app & updater
            commands::updater::app_get_meta,
            commands::updater::updater_check,
            commands::updater::updater_install,
        ])
        .run(tauri::generate_context!())
        .expect("error while running apk-builder");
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
}

