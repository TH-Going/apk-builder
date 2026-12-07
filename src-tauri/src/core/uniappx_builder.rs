use crate::core::dcloud_sdk::{locate_sdk_libs_dir, locate_sdk_plugins_dir};
use crate::core::resource_loader::read_manifest_android;
use crate::core::uni_compiler;
use crate::error::{AppError, AppResult};
use crate::models::project::{ProjectConfig, ResourceSource};
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use crate::utils::paths::{
    compute_source_tree_fingerprint, copy_dir_recursive, ensure_dir, parse_jsonc_str,
    render_optimized_gradle_properties, sync_dir_incremental, sync_files_map_incremental,
    sync_gradle_wrapper_properties, write_if_changed,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use walkdir::WalkDir;

/// 蒸汽模式（Vapor）官方 25 个核心基础 AAR 前缀
const VAPOR_BASE_AARS: &[&str] = &[
    "app-common-release",
    "app-runtime-release",
    "breakpad-build-release",
    "uts-runtime-release",
    "ext-component-release",
    "uni-dialogpage-release",
    "uni-event-release",
    "uni-crash-release",
    "uni-getelementbyid-release",
    "uni-pulldownrefresh-release",
    "uni-storage-release",
    "uni-exit-release",
    "uni-theme-release",
    "uni-getappbaseinfo-release",
    "uni-getdeviceinfo-release",
    "uni-getsysteminfo-release",
    "uni-getaccessibilityinfo-release",
    "uni-getappauthorizesetting-release",
    "uni-getsystemsetting-release",
    "uni-openappauthorizesetting-release",
    "uni-prompt-release",
    "uni-rpx2px-release",
    "uni-secure-network-release",
    "uni-uasm-release",
    "uni-convert2absfullpath-release",
];

/// VDOM 模式官方 20 个核心基础 AAR 前缀
const VDOM_BASE_AARS: &[&str] = &[
    "uts-runtime-release",
    "android-gif-drawable",
    "app-common-release",
    "app-runtime-release",
    "breakpad-build-release",
    "dcloud-layout-release",
    "framework-release",
    "uni-exit-release",
    "uni-getaccessibilityinfo-release",
    "uni-getappauthorizesetting-release",
    "uni-getappbaseinfo-release",
    "uni-getsystemsetting-release",
    "uni-openappauthorizesetting-release",
    "uni-prompt-release",
    "uni-storage-release",
    "uni-getdeviceinfo-release",
    "uni-getsysteminfo-release",
    "uni-rpx2px-release",
    "uni-theme-release",
    "uni-convert2absfullpath-release",
];

struct BuiltinModuleSpec {
    name: &'static str,
    aars: &'static [&'static str],
    deps: &'static [&'static str],
    easycom_classes: &'static [&'static str],
    hook_classes: &'static [&'static str],
}

/// 官方 uni-app x 内置模块 -> 本地 AAR + Maven 依赖 + UTSEasyCom / Hook 映射表
const BUILTIN_MODULES: &[BuiltinModuleSpec] = &[
    BuiltinModuleSpec {
        name: "uni-createRequestPermissionListener",
        aars: &["uni-createRequestPermissionListener-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-createWebviewContext",
        aars: &["uni-createWebviewContext-release.aar"],
        deps: &["androidx.webkit:webkit:1.6.0"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-fileSystemManager",
        aars: &["uni-fileSystemManager-release.aar"],
        deps: &["org.brotli:dec:0.1.2"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-getNetworkType",
        aars: &["uni-getNetworkType-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-installApk",
        aars: &["uni-installApk-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-network",
        aars: &["uni-network-release.aar"],
        deps: &["com.squareup.okhttp3:okhttp:3.12.12"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-websocket",
        aars: &["uni-websocket-release.aar"],
        deps: &["com.squareup.okhttp3:okhttp:3.12.12"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-cloud-client",
        aars: &["uni-cloud-client-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-media",
        aars: &["uni-media-release.aar", "nativeobj-preview-release.aar"],
        deps: &[
            "com.github.bumptech.glide:glide:4.9.0",
            "androidx.recyclerview:recyclerview:1.3.2",
            "androidx.appcompat:appcompat:1.6.1",
            "androidx.activity:activity-ktx:1.9.2",
        ],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-privacy",
        aars: &["uni-privacy-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-getProvider",
        aars: &["uni-getProvider-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-shareWithSystem",
        aars: &["uni-shareWithSystem-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &["uts.sdk.modules.uniShareWithSystem.ShareWithSystemHook"],
    },
    BuiltinModuleSpec {
        name: "uni-createInnerAudioContext",
        aars: &["uni-createInnerAudioContext-release.aar"],
        deps: &["com.google.android.exoplayer:exoplayer-core:2.18.0"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-getBackgroundAudioManager",
        aars: &["uni-getBackgroundAudioManager-release.aar"],
        deps: &["com.google.android.exoplayer:exoplayer-core:2.18.0"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-chooseLocation",
        aars: &["uni-chooseLocation-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniChooseLocation.UniChooseLocationExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-actionSheet",
        aars: &["uni-actionSheet-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniActionSheet.UniActionSheetExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-previewImage",
        aars: &["uni-previewImage-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniPreviewImage.UniPreviewImageExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-chooseMedia",
        aars: &["uni-chooseMedia-release.aar"],
        deps: &[
            "androidx.appcompat:appcompat:1.6.1",
            "androidx.activity:activity-ktx:1.9.2",
        ],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-arrayBufferToBase64",
        aars: &["uni-arrayBufferToBase64-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-base64ToArrayBuffer",
        aars: &["uni-base64ToArrayBuffer-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-sse",
        aars: &["uni-sse-release.aar"],
        deps: &["com.squareup.okhttp3:okhttp-sse:3.12.12"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-modal",
        aars: &["uni-modal-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniModal.UniModalExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-camera",
        aars: &["uni-camera-release.aar"],
        deps: &[
            "androidx.camera:camera-core:1.4.1",
            "androidx.camera:camera-camera2:1.4.1",
            "androidx.camera:camera-lifecycle:1.4.1",
            "androidx.camera:camera-view:1.4.1",
        ],
        easycom_classes: &["uts.sdk.modules.DCloudUniCamera.UniCameraExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-recorder",
        aars: &["uni-recorder-release.aar", "audio-mp3aac-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-makePhoneCall",
        aars: &["uni-makePhoneCall-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-clipboard",
        aars: &["uni-clipboard-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-keyboard",
        aars: &["uni-keyboard-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-openDocument",
        aars: &["uni-openDocument-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &["uts.sdk.modules.DCloudUniOpenDocument.UniOpenDocumentHookProxy"],
    },
    BuiltinModuleSpec {
        name: "uni-barcode-scanning",
        aars: &["uni-barcode-scanning-release.aar"],
        deps: &[
            "androidx.camera:camera-core:1.4.1",
            "com.google.mlkit:barcode-scanning:17.2.0",
            "com.github.albfernandez:juniversalchardet:2.0.4",
        ],
        easycom_classes: &[],
        hook_classes: &["uts.sdk.modules.DCloudUniBarcodeScanning.AppHookProxy"],
    },
    BuiltinModuleSpec {
        name: "uni-match-media",
        aars: &["uni-match-media-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniMatchMedia.UniMatchMediaElementRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-scanCode",
        aars: &["uni-scanCode-release.aar"],
        deps: &["androidx.camera:camera-core:1.4.1"],
        easycom_classes: &["uts.sdk.modules.DCloudUniScanCode.UniScanCodeExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-rich-text",
        aars: &["richtext-release.aar", "uni-rich-text-release.aar"],
        deps: &[],
        easycom_classes: &[
            "uts.sdk.modules.DCloudUniRichText.UniRichTextElementRegister",
            "uts.sdk.modules.DCloudUniRichText.UniRichTextExtApiComponentsRegister",
        ],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-loading",
        aars: &["uni-loading-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniLoading.UniLoadingExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-showLoading",
        aars: &["uni-showLoading-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniShowLoading.UniShowLoadingExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-web-view",
        aars: &["uni-web-view-release.aar"],
        deps: &["androidx.webkit:webkit:1.6.0"],
        easycom_classes: &["uts.sdk.modules.DCloudUniWebView.UniWebViewExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-video",
        aars: &["uni-video-release.aar", "ijkplayer.aar", "videoplayer.aar"],
        deps: &[
            "androidx.media3:media3-exoplayer:1.8.0",
            "androidx.media3:media3-exoplayer-hls:1.8.0",
            "com.github.bumptech.glide:glide:4.9.0",
        ],
        easycom_classes: &["uts.sdk.modules.DCloudUniVideo.UniVideoExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-canvas",
        aars: &["uni-canvas-release.aar", "uni-canvas-component-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniCanvas.UniCanvasExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-picker",
        aars: &["uni-picker-release.aar"],
        deps: &[],
        easycom_classes: &[
            "uts.sdk.modules.DCloudUniPicker.UniPickerExtApiComponentsRegister",
            "uts.sdk.modules.DCloudUniPicker.UniPickerExtApiPagesRegister",
        ],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-editor",
        aars: &["uni-editor-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniEditor.UniEditorExtApiComponentsRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-openLocation",
        aars: &["uni-openLocation-release.aar"],
        deps: &[],
        easycom_classes: &["uts.sdk.modules.DCloudUniOpenLocation.UniOpenLocationExtApiPagesRegister"],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-requestSystemPermission",
        aars: &["uni-requestSystemPermission-release.aar"],
        deps: &["com.github.getActivity:XXPermissions:18.63"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-payment",
        aars: &["uni-payment-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-oauth",
        aars: &["uni-oauth-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-share",
        aars: &["uni-share-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-push",
        aars: &["uni-push-release.aar"],
        deps: &["com.getui:gtc-dcloud:3.2.16.7", "com.getui:gtsdk:3.3.15.0"],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-bluetooth",
        aars: &["uni-bluetooth-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-form",
        aars: &["uni-form-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-install-wgt",
        aars: &["uni-install-wgt-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
    BuiltinModuleSpec {
        name: "uni-zstd-decompress",
        aars: &["uni-zstd-decompress-release.aar"],
        deps: &[],
        easycom_classes: &[],
        hook_classes: &[],
    },
];

#[derive(Debug, Clone)]
pub struct PreparedUniAppXResources {
    pub www_dir: PathBuf,
    pub kt_src_dir: Option<PathBuf>,
    pub uni_modules_dir: Option<PathBuf>,
    pub modules: Vec<String>,
    pub uts_modules: Vec<String>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn sanitize_gradle_module_name(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        s = "uts_plugin".to_string();
    }
    format!("uts-{s}")
}

fn extract_modules_from_manifest(manifest_path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(manifest_path) else {
        return Vec::new();
    };
    let Ok(v) = parse_jsonc_str(&raw) else {
        return Vec::new();
    };
    let mut mods = BTreeSet::new();
    for ptr in [
        "/app-android/distribute/modules",
        "/app/distribute/modules",
        "/app-plus/modules",
    ] {
        if let Some(obj) = v.pointer(ptr).and_then(|x| x.as_object()) {
            for k in obj.keys() {
                mods.insert(k.clone());
            }
        }
    }
    mods.into_iter().collect()
}

fn find_exported_uniappx_bundle(base: &Path, app_id: &str) -> Option<(PathBuf, Option<PathBuf>, Option<PathBuf>)> {
    // 兼容：unpackage/resources/app-android/<appid>/www 或 <base>/<appid>/www 或 <base>/www
    let candidates = [
        base.join("app-android"),
        base.to_path_buf(),
        base.join("unpackage").join("resources").join("app-android"),
        base.join("unpackage").join("resources"),
    ];
    for root in candidates {
        if !root.exists() {
            continue;
        }
        let www_cand = if root.join(app_id).join("www").join("manifest.json").exists() {
            Some(root.join(app_id).join("www"))
        } else if root.join("www").join("manifest.json").exists() {
            Some(root.join("www"))
        } else {
            None
        };
        if let Some(www) = www_cand {
            let kt_src = [
                root.join("uniappx").join("app-android").join("src"),
                root.join("src"),
            ]
            .into_iter()
            .find(|p| p.exists() && p.is_dir());
            let uni_mods = [root.join("uni_modules"), www.join("uni_modules")]
                .into_iter()
                .find(|p| p.exists() && p.is_dir());
            return Some((www, kt_src, uni_mods));
        }
    }
    None
}

/// 扫描 VDOM Kotlin 源码中引用的 `io.dcloud.uniapp.extapi.<api>`，自动补齐 manifest.json 未显式列出的内置模块
fn detect_modules_from_kotlin_sources(kt_dir: &Path) -> Vec<String> {
    const API_TO_MODULE: &[(&str, &str)] = &[
        ("showModal", "uni-modal"),
        ("showActionSheet", "uni-actionSheet"),
        ("showLoading", "uni-showLoading"),
        ("hideLoading", "uni-showLoading"),
        ("connectSocket", "uni-websocket"),
        ("sendSocketMessage", "uni-websocket"),
        ("closeSocket", "uni-websocket"),
        ("createCanvasContextAsync", "uni-canvas"),
        ("previewImage", "uni-previewImage"),
        ("chooseImage", "uni-media"),
        ("chooseVideo", "uni-media"),
        ("chooseFile", "uni-media"),
        ("getImageInfo", "uni-media"),
        ("getVideoInfo", "uni-media"),
        ("chooseMedia", "uni-chooseMedia"),
        ("scanCode", "uni-scanCode"),
        ("openDocument", "uni-openDocument"),
        ("installApk", "uni-installApk"),
        ("getFileSystemManager", "uni-fileSystemManager"),
        ("request", "uni-network"),
        ("uploadFile", "uni-network"),
        ("downloadFile", "uni-network"),
        ("makePhoneCall", "uni-makePhoneCall"),
        ("setClipboardData", "uni-clipboard"),
        ("getClipboardData", "uni-clipboard"),
        ("hideKeyboard", "uni-keyboard"),
        ("onKeyboardHeightChange", "uni-keyboard"),
        ("getNetworkType", "uni-getNetworkType"),
        ("onNetworkStatusChange", "uni-getNetworkType"),
        ("vibrateShort", "uni-vibrate"),
        ("vibrateLong", "uni-vibrate"),
        ("chooseLocation", "uni-chooseLocation"),
        ("openLocation", "uni-openLocation"),
        ("createInnerAudioContext", "uni-createInnerAudioContext"),
        ("getRecorderManager", "uni-recorder"),
        ("getBackgroundAudioManager", "uni-getBackgroundAudioManager"),
        ("createWebviewContext", "uni-createWebviewContext"),
        ("createRequestPermissionListener", "uni-createRequestPermissionListener"),
        ("requestSystemPermission", "uni-requestSystemPermission"),
        ("shareWithSystem", "uni-shareWithSystem"),
        ("arrayBufferToBase64", "uni-arrayBufferToBase64"),
        ("base64ToArrayBuffer", "uni-base64ToArrayBuffer"),
        ("createVideoContext", "uni-video"),
    ];

    let mut detected = BTreeSet::new();
    for entry in WalkDir::new(kt_dir).max_depth(8).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        if !entry.file_name().to_string_lossy().ends_with(".kt") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        for line in content.lines().take(200) {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("import io.dcloud.uniapp.extapi.") {
                let api_name = rest.split_whitespace().next().unwrap_or("").trim();
                for (api, module) in API_TO_MODULE {
                    if api_name == *api {
                        detected.insert((*module).to_string());
                    }
                }
            } else if !trimmed.is_empty()
                && !trimmed.starts_with("import ")
                && !trimmed.starts_with("package ")
                && !trimmed.starts_with("@file:")
                && !trimmed.starts_with("//")
            {
                break;
            }
        }
    }
    detected.into_iter().collect()
}

/// 准备 uni-app x 的离线打包资源（assets/apps/<appid>/www、VDOM Kotlin 源码、UTS 插件目录）
pub async fn prepare_uniappx_resources<F>(
    project: &ProjectConfig,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
    workspace_dir: &Path,
    runtime_envs: &HashMap<String, String>,
    cancel_token: Option<&CancellationToken>,
    child_pid_slot: Option<&Arc<Mutex<Option<u32>>>>,
    mut on_log: F,
) -> AppResult<PreparedUniAppXResources>
where
    F: FnMut(&str, String) + Send,
{
    let is_vapor = sdk.sdk_kind == "uniappx_vapor";
    let dst_apps_dir = workspace_dir
        .join("app")
        .join("src")
        .join("main")
        .join("assets")
        .join("apps");
    ensure_dir(&dst_apps_dir)?;
    if let Ok(entries) = std::fs::read_dir(&dst_apps_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name != project.app_id {
                let p = entry.path();
                if p.is_dir() {
                    let _ = std::fs::remove_dir_all(&p);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
    let dst_www = dst_apps_dir.join(&project.app_id).join("www");
    ensure_dir(&dst_www)?;

    let mut kt_src_dir: Option<PathBuf> = None;
    let uni_modules_dir: Option<PathBuf>;

    match &project.resource_source {
        ResourceSource::ExportedDir { path } => {
            let p = PathBuf::from(path);
            let Some((www, kt, mods)) = find_exported_uniappx_bundle(&p, &project.app_id) else {
                return Err(AppError::not_found(format!(
                    "在 {} 中未找到 uni-app x 导出的 App 资源（缺少 www/manifest.json）",
                    p.display()
                )));
            };
            sync_dir_incremental(&www, &dst_www, &[".git", "node_modules", ".uniappx"], false)?;
            kt_src_dir = kt;
            uni_modules_dir = mods;
            on_log(
                "info",
                format!("  已差量加载 uni-app x 导出资源目录: {}", www.display()),
            );
        }
        ResourceSource::HBuilderXProject { project_dir, .. }
        | ResourceSource::CliViteProject { project_dir, .. } => {
            let pdir = PathBuf::from(project_dir);
            if !pdir.exists() {
                return Err(AppError::not_found(format!(
                    "uni-app x 项目目录不存在: {project_dir}"
                )));
            }

            // 1. 优先检查是否存在已导出的本地打包资源 unpackage/resources/app-android
            if let Some((www, kt, mods)) = find_exported_uniappx_bundle(&pdir, &project.app_id) {
                on_log(
                    "info",
                    format!(
                        "  检测到已导出的 uni-app x 本地打包资源: {}",
                        www.display()
                    ),
                );
                sync_dir_incremental(&www, &dst_www, &[".git", "node_modules", ".uniappx"], false)?;
                kt_src_dir = kt;
                uni_modules_dir = mods;
            } else if let Some(compiler) =
                uni_compiler::resolve_uniappx_compiler(settings, Some(runtime_envs))
            {
                let stage_dir = workspace_dir.join(".uniappx-stage");
                let fp_file = workspace_dir.join(".frontend-stage-fp");
                let fp_key = format!(
                    "uniappx|vapor={is_vapor}|compiler={}",
                    compiler.compiler_dir.display()
                );
                let current_fp = compute_source_tree_fingerprint(&pdir, &fp_key);
                let prev_fp = std::fs::read_to_string(&fp_file).unwrap_or_default();
                let stage_valid = stage_dir.join("manifest.json").exists()
                    || stage_dir.join("app-service.js").exists()
                    || stage_dir.join(".uniappx").exists();

                if prev_fp.trim() == current_fp && stage_valid {
                    on_log(
                        "info",
                        "  源码树未变化，命中前端无头编译缓存，跳过重复编译（改任意源码文件即自动重新编译）"
                            .to_string(),
                    );
                } else {
                    uni_compiler::compile_uniappx_headless(
                        &compiler,
                        &pdir,
                        &stage_dir,
                        is_vapor,
                        runtime_envs,
                        cancel_token,
                        child_pid_slot,
                        &mut on_log,
                    )
                    .await?;
                    let _ = std::fs::write(&fp_file, &current_fp);
                }

                // 差量拷贝前端产物到 assets/apps/<appid>/www（过滤 .uniappx 源码目录避免冗余打进 APK）
                sync_dir_incremental(
                    &stage_dir,
                    &dst_www,
                    &[".git", "node_modules", ".uniappx"],
                    false,
                )?;

                // VDOM 模式：优先定位本次编译生成的 .uniappx/android/src
                if !is_vapor {
                    let kt_candidates = [
                        stage_dir.join(".uniappx").join("android").join("src"),
                        stage_dir.join("uniappx").join("app-android").join("src"),
                        stage_dir.join("src"),
                        pdir.join("unpackage").join("cache").join(".app-android").join("src"),
                    ];
                    kt_src_dir = kt_candidates.into_iter().find(|p| p.exists() && p.is_dir());
                }

                // 定位 uni_modules 中的 UTS 插件源码
                let mods_candidates = [stage_dir.join("uni_modules"), pdir.join("uni_modules")];
                uni_modules_dir = mods_candidates.into_iter().find(|p| p.exists() && p.is_dir());
            } else {
                return Err(AppError::coded(
                    "UNIAPPX_COMPILER_NOT_FOUND",
                    "未检测到 uni-app x 无头编译器，且项目尚未导出本地打包资源",
                    Some("请安装 HBuilderX（或在「环境与 SDK」安装无头编译器），或在 HBuilderX 中执行「发行 -> 原生App-本地打包 -> 生成本地打包App资源」。".to_string()),
                    None,
                ));
            }
        }
    }

    // 收集 manifest.json 声明的内置模块 + 自动扫描 Kotlin 源码引用的 extapi 模块
    let mut mod_set: BTreeSet<String> = extract_modules_from_manifest(&dst_www.join("manifest.json"))
        .into_iter()
        .collect();
    if mod_set.is_empty() {
        if let ResourceSource::HBuilderXProject { project_dir, .. }
        | ResourceSource::CliViteProject { project_dir, .. } = &project.resource_source
        {
            for rel in ["src/manifest.json", "manifest.json"] {
                let p = Path::new(project_dir).join(rel);
                if p.exists() {
                    for m in extract_modules_from_manifest(&p) {
                        mod_set.insert(m);
                    }
                    if !mod_set.is_empty() {
                        break;
                    }
                }
            }
        }
    }
    if let Some(ref kt_dir) = kt_src_dir {
        for m in detect_modules_from_kotlin_sources(kt_dir) {
            mod_set.insert(m);
        }
    }
    let modules: Vec<String> = mod_set.into_iter().collect();

    // 探测 uni_modules 中包含 app-android 的 UTS 插件
    let mut uts_modules = Vec::new();
    if let Some(ref mdir) = uni_modules_dir {
        if let Ok(entries) = std::fs::read_dir(mdir) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    let name = e.file_name().to_string_lossy().to_string();
                    let has_android = e.path().join("utssdk").join("app-android").exists()
                        || e.path().join("app-android").exists()
                        || e.path().join("src").exists();
                    if has_android {
                        uts_modules.push(name);
                    }
                }
            }
        }
    }
    uts_modules.sort();

    on_log(
        "info",
        format!(
            "  uni-app x 资源就绪（模式: {} · 内置模块 {} 个 · UTS 插件 {} 个{}）",
            if is_vapor { "Vapor 蒸汽模式" } else { "VDOM 模式" },
            modules.len(),
            uts_modules.len(),
            if kt_src_dir.is_some() {
                " · 已发现 Kotlin 源码"
            } else {
                ""
            }
        ),
    );

    Ok(PreparedUniAppXResources {
        www_dir: dst_www,
        kt_src_dir,
        uni_modules_dir,
        modules,
        uts_modules,
    })
}

/// 查找可用于补齐 Gradle Wrapper 的源目录（必须包含 gradlew.bat 与 gradle/wrapper/gradle-wrapper.jar）
fn find_gradle_wrapper_source(sdk_root: &Path, settings: &GlobalSettings) -> Option<PathBuf> {
    let has_complete_wrapper = |dir: &Path| -> bool {
        dir.join("gradlew.bat").exists()
            && dir
                .join("gradle")
                .join("wrapper")
                .join("gradle-wrapper.jar")
                .exists()
    };

    let check_dir = |root: &Path| -> Option<PathBuf> {
        for cand in [
            root.to_path_buf(),
            root.join("HBuilder-Integrate-AS"),
            root.join("HBuilder-HelloUniApp"),
            root.join("UniPlugin-Hello-AS"),
            root.join("uniappx-demo"),
            root.join("Demo"),
        ] {
            if has_complete_wrapper(&cand) {
                return Some(cand);
            }
        }
        for entry in WalkDir::new(root).max_depth(4).into_iter().flatten() {
            if entry.file_type().is_file()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("gradle-wrapper.jar")
            {
                if let Some(root_cand) = entry
                    .path()
                    .parent()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.parent())
                {
                    if has_complete_wrapper(root_cand) {
                        return Some(root_cand.to_path_buf());
                    }
                }
            }
        }
        None
    };

    if let Some(found) = check_dir(sdk_root) {
        return Some(found);
    }
    for other in &settings.dcloud_sdks {
        if let Some(found) = check_dir(Path::new(&other.sdk_root)) {
            return Some(found);
        }
    }
    None
}

/// 快速预初始化 uni-app x 工作区 Gradle Wrapper 与 `gradle.properties`，
/// 供 Stage 1 前端无头编译期间并发预热匹配配置的 Gradle Daemon
pub fn preinit_gradle_wrapper_and_props(
    workspace_dir: &Path,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
) -> AppResult<bool> {
    ensure_dir(workspace_dir)?;
    let sdk_root = PathBuf::from(&sdk.sdk_root);
    let wrapper_jar_ok = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.jar")
        .exists();
    if !workspace_dir.join("gradlew.bat").exists() || !wrapper_jar_ok {
        if let Some(wrapper_root) = find_gradle_wrapper_source(&sdk_root, settings) {
            for f in ["gradlew", "gradlew.bat"] {
                if wrapper_root.join(f).exists() {
                    let _ = std::fs::copy(wrapper_root.join(f), workspace_dir.join(f));
                }
            }
            let _ = copy_dir_recursive(
                &wrapper_root.join("gradle").join("wrapper"),
                &workspace_dir.join("gradle").join("wrapper"),
                &[],
            );
        }
    }
    if !workspace_dir.join("gradlew.bat").exists()
        || !workspace_dir
            .join("gradle")
            .join("wrapper")
            .join("gradle-wrapper.jar")
            .exists()
    {
        return Ok(false);
    }

    sync_gradle_wrapper_properties(
        workspace_dir,
        &sdk.gradle_version,
        settings.network.use_gradle_mirror,
    )?;
    let is_vapor = sdk.sdk_kind == "uniappx_vapor";
    let gradle_props = render_optimized_gradle_properties(!is_vapor, true);
    write_if_changed(&workspace_dir.join("gradle.properties"), gradle_props)?;
    Ok(true)
}

/// 快速判断本次构建是否真正需要执行耗时数秒的无头前端编译（命中源码缓存时跳过 Daemon 预热）
pub fn will_run_headless_frontend_build(
    project: &ProjectConfig,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
    workspace_dir: &Path,
    runtime_envs: &HashMap<String, String>,
) -> bool {
    let is_vapor = sdk.sdk_kind == "uniappx_vapor";
    let pdir = match &project.resource_source {
        ResourceSource::ExportedDir { .. } => return false,
        ResourceSource::HBuilderXProject { project_dir, .. }
        | ResourceSource::CliViteProject { project_dir, .. } => PathBuf::from(project_dir),
    };
    if !pdir.exists() || find_exported_uniappx_bundle(&pdir, &project.app_id).is_some() {
        return false;
    }
    let Some(compiler) = uni_compiler::resolve_uniappx_compiler(settings, Some(runtime_envs)) else {
        return false;
    };
    let stage_dir = workspace_dir.join(".uniappx-stage");
    let fp_file = workspace_dir.join(".frontend-stage-fp");
    let fp_key = format!(
        "uniappx|vapor={is_vapor}|compiler={}",
        compiler.compiler_dir.display()
    );
    let current_fp = compute_source_tree_fingerprint(&pdir, &fp_key);
    let prev_fp = std::fs::read_to_string(&fp_file).unwrap_or_default();
    let stage_valid = stage_dir.join("manifest.json").exists()
        || stage_dir.join("app-service.js").exists()
        || stage_dir.join(".uniappx").exists();
    !(prev_fp.trim() == current_fp && stage_valid)
}

/// 同步与渲染 uni-app x 专用 Android Gradle 工程（支持 Vapor 与 VDOM 两种模式）
pub fn sync_and_render_uniappx_workspace<F>(
    workspace_dir: &Path,
    project: &ProjectConfig,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
    prepared: &PreparedUniAppXResources,
    use_custom_signing: bool,
    mut on_log: F,
) -> AppResult<()>
where
    F: FnMut(&str, String),
{
    ensure_dir(workspace_dir)?;
    let is_vapor = sdk.sdk_kind == "uniappx_vapor";
    let sdk_root = PathBuf::from(&sdk.sdk_root);

    let sdk_libs_dir = locate_sdk_libs_dir(&sdk_root).ok_or_else(|| {
        AppError::not_found(format!(
            "uni-app x 原生 SDK libs 目录不存在: {}",
            sdk_root.display()
        ))
    })?;
    let sdk_plugins_dir = locate_sdk_plugins_dir(&sdk_root).ok_or_else(|| {
        AppError::not_found(format!(
            "uni-app x 原生 SDK plugins 目录不存在（缺少 uts-kotlin-gradle-plugin-*.jar）: {}",
            sdk_root.display()
        ))
    })?;

    // 1. 补齐 Gradle Wrapper（必须同时校验 gradlew.bat 与 gradle-wrapper.jar）
    let wrapper_jar_ok = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.jar")
        .exists();
    if !workspace_dir.join("gradlew.bat").exists() || !wrapper_jar_ok {
        if let Some(wrapper_root) = find_gradle_wrapper_source(&sdk_root, settings) {
            for f in ["gradlew", "gradlew.bat"] {
                if wrapper_root.join(f).exists() {
                    let _ = std::fs::copy(wrapper_root.join(f), workspace_dir.join(f));
                }
            }
            copy_dir_recursive(
                &wrapper_root.join("gradle").join("wrapper"),
                &workspace_dir.join("gradle").join("wrapper"),
                &[],
            )?;
            on_log(
                "info",
                format!(
                    "  已初始化完整 Gradle Wrapper（含 gradle-wrapper.jar，来源: {}）",
                    wrapper_root.display()
                ),
            );
        } else {
            return Err(AppError::coded(
                "GRADLE_WRAPPER_MISSING",
                "未找到包含 gradle-wrapper.jar 的 Gradle Wrapper 模板",
                Some("请确保 uni-app x 原生 SDK 目录完整，或同时保留任意一个含 gradle-wrapper.jar 的 DCloud SDK。".to_string()),
                None,
            ));
        }
    }

    // 2. 差量硬链接同步 SDK plugins/*.jar -> <workspace>/plugins/
    let ws_plugins_dir = workspace_dir.join("plugins");
    let mut desired_plugins: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in std::fs::read_dir(&sdk_plugins_dir)?.flatten() {
        let p = entry.path();
        if p.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".jar") {
                desired_plugins.insert(name, p);
            }
        }
    }
    let plugin_stats = sync_files_map_incremental(&desired_plugins, &ws_plugins_dir, true)?;
    let plugin_jars: Vec<String> = desired_plugins.keys().cloned().collect();
    on_log(
        "info",
        format!(
            "  差量同步 uni-app x Gradle 插件（{} 个：更新 {} / 命中缓存 {}）",
            plugin_jars.len(),
            plugin_stats.updated,
            plugin_stats.skipped
        ),
    );

    // 3. 收集期望的 app/libs（基础库 + 内置模块 AAR + 自研 AAR + UTS 插件本地 libs），最后一次性差量硬链接同步
    let app_libs = workspace_dir.join("app").join("libs");
    let sdk_lib_files: Vec<(String, PathBuf)> = std::fs::read_dir(&sdk_libs_dir)?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .collect();

    let mut desired_app_libs: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut select_aar_by_prefix = |prefix: &str| -> bool {
        let lower_p = prefix.to_lowercase();
        for (fname, fpath) in &sdk_lib_files {
            if fname.to_lowercase().starts_with(&lower_p) && !desired_app_libs.contains_key(fname) {
                desired_app_libs.insert(fname.clone(), fpath.clone());
                return true;
            }
        }
        false
    };

    let uses_v8_icu = prepared.modules.iter().any(|m| m.eq_ignore_ascii_case("v8-icu"));
    let base_list = if is_vapor {
        VAPOR_BASE_AARS
    } else {
        VDOM_BASE_AARS
    };
    for prefix in base_list {
        if *prefix == "app-runtime-release" && uses_v8_icu {
            if !select_aar_by_prefix("app-runtime-withicu-release") {
                select_aar_by_prefix(prefix);
            }
        } else {
            select_aar_by_prefix(prefix);
        }
    }

    // 收集内置模块 AAR、Maven 依赖与 UTSEasyCom / Hook 注册项
    let mut module_deps: BTreeSet<String> = BTreeSet::new();
    let mut easycom_classes: BTreeSet<String> = BTreeSet::new();
    let mut hook_classes: BTreeSet<String> = BTreeSet::new();

    for mod_name in &prepared.modules {
        if let Some(spec) = BUILTIN_MODULES
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(mod_name))
        {
            for aar in spec.aars {
                select_aar_by_prefix(aar.trim_end_matches(".aar"));
            }
            for dep in spec.deps {
                module_deps.insert(dep.to_string());
            }
            for cls in spec.easycom_classes {
                easycom_classes.insert(cls.to_string());
            }
            for hk in spec.hook_classes {
                hook_classes.insert(hk.to_string());
            }
        } else {
            // 未在静态表中的内置模块，按官方命名规则 `<module>-release.aar` 自动匹配
            let auto_prefix = format!("{mod_name}-release");
            select_aar_by_prefix(&auto_prefix);
        }
    }

    // 自研本地 AAR
    for plugin in &project.native_plugins {
        let p = Path::new(&plugin.aar_path);
        if p.exists() {
            if let Some(fname) = p.file_name().map(|s| s.to_string_lossy().to_string()) {
                desired_app_libs.insert(fname, p.to_path_buf());
            }
        }
    }

    // 4. VDOM 模式差量同步 Kotlin 源码到 app/src/main/java（保留未改动文件 mtime，护航 Kotlin 增量编译）
    let app_main_dir = workspace_dir.join("app").join("src").join("main");
    let app_java_dir = app_main_dir.join("java");
    if !is_vapor {
        if let Some(ref kt_src) = prepared.kt_src_dir {
            let kt_stats =
                sync_dir_incremental(kt_src, &app_java_dir, &[".git", "node_modules"], false)?;
            on_log(
                "info",
                format!(
                    "  已差量同步 VDOM Kotlin 源码（更新 {} / 命中缓存 {} / 清理 {}）",
                    kt_stats.updated, kt_stats.skipped, kt_stats.removed
                ),
            );
        } else {
            ensure_dir(&app_java_dir)?;
            on_log(
                "warn",
                "  未检测到 VDOM Kotlin 源码目录，若页面白屏请在 HBuilderX 导出完整本地打包资源或切换蒸汽模式 SDK".to_string(),
            );
        }
    } else if app_java_dir.exists() {
        let _ = std::fs::remove_dir_all(&app_java_dir);
    }

    // 5. 装配 UTS 插件子模块（全部差量同步 + write_if_changed，不破坏子模块 Kotlin 增量编译缓存）
    let mut uts_submodules: Vec<String> = Vec::new();
    let mut extra_uts_repos: BTreeSet<String> = BTreeSet::new();
    if let Some(ref mods_dir) = prepared.uni_modules_dir {
        for plugin_name in &prepared.uts_modules {
            let p_root = mods_dir.join(plugin_name);
            let android_dir = if p_root.join("utssdk").join("app-android").exists() {
                p_root.join("utssdk").join("app-android")
            } else if p_root.join("app-android").exists() {
                p_root.join("app-android")
            } else {
                p_root.clone()
            };

            let has_kt = WalkDir::new(&android_dir)
                .max_depth(6)
                .into_iter()
                .flatten()
                .any(|e| {
                    e.file_type().is_file()
                        && (e.file_name().to_string_lossy().ends_with(".kt")
                            || e.file_name().to_string_lossy().ends_with(".java"))
                });
            if !has_kt {
                continue;
            }

            let mod_dir_name = sanitize_gradle_module_name(plugin_name);
            let mod_dir = workspace_dir.join(&mod_dir_name);
            let mod_main = mod_dir.join("src").join("main");
            ensure_dir(&mod_main.join("java"))?;

            let src_from = if android_dir.join("src").exists() {
                android_dir.join("src")
            } else {
                android_dir.clone()
            };
            sync_dir_incremental(
                &src_from,
                &mod_main.join("java"),
                &["libs", "res", "assets", "config.json", "AndroidManifest.xml"],
                false,
            )?;

            if android_dir.join("libs").exists() {
                let mod_libs = mod_dir.join("libs");
                sync_dir_incremental(&android_dir.join("libs"), &mod_libs, &[], true)?;
                if let Ok(entries) = std::fs::read_dir(android_dir.join("libs")) {
                    for e in entries.flatten() {
                        if e.path().is_file() {
                            desired_app_libs.insert(
                                e.file_name().to_string_lossy().to_string(),
                                e.path(),
                            );
                        }
                    }
                }
            }
            if android_dir.join("assets").exists() {
                sync_dir_incremental(
                    &android_dir.join("assets"),
                    &mod_main.join("assets"),
                    &[],
                    false,
                )?;
            }
            if android_dir.join("res").exists() {
                sync_dir_incremental(
                    &android_dir.join("res"),
                    &mod_main.join("res"),
                    &[],
                    false,
                )?;
            }
            if android_dir.join("AndroidManifest.xml").exists() {
                if let Ok(bytes) = std::fs::read(android_dir.join("AndroidManifest.xml")) {
                    let _ = write_if_changed(&mod_main.join("AndroidManifest.xml"), bytes);
                }
            } else {
                write_if_changed(
                    &mod_main.join("AndroidManifest.xml"),
                    "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" />\n",
                )?;
            }

            // 解析 config.json 中的 dependencies / hooksClass
            let mut plugin_deps: Vec<String> = Vec::new();
            let cfg_file = android_dir.join("config.json");
            if cfg_file.exists() {
                if let Ok(raw) = std::fs::read_to_string(&cfg_file) {
                    if let Ok(v) = parse_jsonc_str(&raw) {
                        if let Some(arr) = v.get("dependencies").and_then(|x| x.as_array()) {
                            for d in arr {
                                if let Some(s) = d.as_str() {
                                    plugin_deps.push(s.to_string());
                                    module_deps.insert(s.to_string());
                                }
                            }
                        }
                        if let Some(arr) = v.pointer("/dependencies-pods").and_then(|x| x.as_array()) {
                            let _ = arr;
                        }
                        if let Some(arr) = v.pointer("/project/repositories").and_then(|x| x.as_array()) {
                            for r in arr {
                                if let Some(s) = r.as_str() {
                                    extra_uts_repos.insert(s.to_string());
                                }
                            }
                        }
                        if let Some(hk) = v.get("hooksClass").and_then(|x| x.as_str()) {
                            if !hk.trim().is_empty() {
                                hook_classes.insert(hk.trim().to_string());
                            }
                        }
                    }
                }
            }

            let plugin_ns = format!(
                "uts.sdk.modules.{}",
                plugin_name
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect::<String>()
            );
            let vapor_auto_reg = if is_vapor {
                "    id 'io.dcloud.uts.auto-register'\n"
            } else {
                ""
            };
            let java_compat = if is_vapor { "VERSION_17" } else { "VERSION_1_8" };
            let plugin_deps_block: String = plugin_deps
                .iter()
                .map(|d| format!("    implementation \"{d}\"\n"))
                .collect();

            let mod_kotlin_plugin = if is_vapor {
                ""
            } else {
                "    id 'org.jetbrains.kotlin.android'\n"
            };
            let mod_kotlin_options = if is_vapor {
                String::new()
            } else {
                "    kotlinOptions {\n        jvmTarget = \"1.8\"\n    }\n".to_string()
            };

            let mod_gradle = format!(
                r#"plugins {{
    id 'com.android.library'
{mod_kotlin_plugin}    id 'io.dcloud.uts.kotlin'
{vapor_auto_reg}}}

android {{
    namespace "{plugin_ns}"
    compileSdk {compile_sdk}

    defaultConfig {{
        minSdk {min_sdk}
    }}

    compileOptions {{
        sourceCompatibility JavaVersion.{java_compat}
        targetCompatibility JavaVersion.{java_compat}
    }}
{mod_kotlin_options}}}

dependencies {{
    compileOnly fileTree(include: ['*.aar'], dir: '../app/libs')
    compileOnly fileTree(include: ['*.aar'], dir: './libs')
    compileOnly "com.alibaba:fastjson:1.2.83"
    compileOnly "androidx.core:core-ktx:1.10.1"
    compileOnly "org.jetbrains.kotlinx:kotlinx-coroutines-core:1.7.3"
    compileOnly "org.jetbrains.kotlinx:kotlinx-coroutines-android:1.7.3"
{plugin_deps_block}}}
"#,
                compile_sdk = project.compile_sdk,
                min_sdk = if is_vapor {
                    project.min_sdk.max(23)
                } else {
                    project.min_sdk
                },
            );
            write_if_changed(&mod_dir.join("build.gradle"), mod_gradle)?;
            uts_submodules.push(mod_dir_name);
        }
    }

    // 统一一次性差量硬链接同步 app/libs（含基础 AAR + 内置模块 AAR + 自研 AAR + UTS 插件 libs）
    let libs_stats = sync_files_map_incremental(&desired_app_libs, &app_libs, true)?;
    on_log(
        "info",
        format!(
            "  差量装配 uni-app x app/libs（共 {} 个库，聚合 {} 项依赖：更新 {} / 命中缓存 {} / 清理 {}）",
            desired_app_libs.len(),
            module_deps.len(),
            libs_stats.updated,
            libs_stats.skipped,
            libs_stats.removed
        ),
    );

    // 6. 差量渲染 gradle.properties / settings.gradle / 根目录 build.gradle / app/build.gradle
    // Vapor 蒸汽模式（AGP 9）无旧 Support 依赖关闭 Jetifier；
    // VDOM 模式依赖 glide:4.9.0（会传递引入 com.android.support:support-compat:27.1.1），需开启 Jetifier 并配合 ignorelist 加速
    let gradle_props = render_optimized_gradle_properties(!is_vapor, true);
    write_if_changed(&workspace_dir.join("gradle.properties"), gradle_props)?;

    let aliyun_block = if settings.network.use_aliyun_maven {
        r#"        maven { url = uri("https://maven.aliyun.com/repository/google") }
        maven { url = uri("https://maven.aliyun.com/repository/public") }
        maven { url = uri("https://maven.aliyun.com/repository/gradle-plugin") }
"#
    } else {
        ""
    };
    let extra_repos_block: String = extra_uts_repos
        .iter()
        .map(|u| format!("        maven {{ url = uri(\"{u}\") }}\n"))
        .collect();
    let include_uts: String = uts_submodules
        .iter()
        .map(|m| format!("include ':{m}'\n"))
        .collect();

    let settings_gradle = format!(
        r#"pluginManagement {{
    repositories {{
{aliyun_block}        google()
        mavenCentral()
        gradlePluginPortal()
    }}
}}
dependencyResolutionManagement {{
    repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS)
    repositories {{
{aliyun_block}        google()
        mavenCentral()
        maven {{ url = uri("https://jitpack.io") }}
{extra_repos_block}        flatDir {{
            dirs('./plugins', './app/libs')
        }}
    }}
}}
rootProject.name = "{app_name}"
include ':app'
{include_uts}"#,
        app_name = project.app_name.replace('"', ""),
    );
    write_if_changed(&workspace_dir.join("settings.gradle"), settings_gradle)?;

    let plugin_classpaths: String = plugin_jars
        .iter()
        .map(|j| format!("        classpath(files('plugins/{j}'))\n"))
        .collect();
    let ksp_plugins_block = if is_vapor {
        "plugins {\n    id 'com.google.devtools.ksp' version '2.3.11' apply false\n}\n"
    } else {
        ""
    };
    let root_build_gradle = format!(
        r#"buildscript {{
    repositories {{
{aliyun_block}        google()
        mavenCentral()
        gradlePluginPortal()
    }}
    dependencies {{
        classpath 'com.android.tools.build:gradle:{agp}'
        classpath 'org.jetbrains.kotlin:kotlin-gradle-plugin:2.2.0'
{plugin_classpaths}    }}
}}
{ksp_plugins_block}"#,
        agp = sdk.agp_version,
    );
    write_if_changed(&workspace_dir.join("build.gradle"), root_build_gradle)?;

    // app/build.gradle
    let abis = if project.abi_filters.is_empty() {
        "'armeabi-v7a', 'arm64-v8a'".to_string()
    } else {
        project
            .abi_filters
            .iter()
            .map(|a| format!("'{a}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let keystore_escaped = project.signing.keystore_path.replace('\\', "/");
    let has_keystore = !keystore_escaped.trim().is_empty();
    let signing_block = if has_keystore {
        format!(
            r#"    signingConfigs {{
        release {{
            storeFile file("{keystore_escaped}")
            storePassword System.getenv("ORG_GRADLE_PROJECT_SIGN_STORE_PASS") ?: ""
            keyAlias "{alias}"
            keyPassword System.getenv("ORG_GRADLE_PROJECT_SIGN_KEY_PASS") ?: ""
            v1SigningEnabled true
            v2SigningEnabled true
        }}
    }}
"#,
            alias = project.signing.key_alias.replace('"', "\\\""),
        )
    } else {
        String::new()
    };
    let signing_ref = if has_keystore {
        "            signingConfig signingConfigs.release\n"
    } else {
        ""
    };
    let debug_signing_ref = if has_keystore && use_custom_signing {
        "            signingConfig signingConfigs.release\n"
    } else {
        ""
    };

    // 聚合 UTSEasyCom 与 UTSHooksClassArray（Groovy 单引号内需双反斜杠 \\" 才能在 BuildConfig.java 生成 \"）
    let mut build_config_fields = String::new();
    if !easycom_classes.is_empty() {
        let items: Vec<String> = easycom_classes
            .iter()
            .map(|c| format!(r#"{{\\"class\\":\\"{c}\\",\\"method\\":\\"register\\"}}"#))
            .collect();
        build_config_fields.push_str(&format!(
            "        buildConfigField 'String', 'UTSEasyCom', '\"[{}]\"'\n",
            items.join(",")
        ));
    }
    if !hook_classes.is_empty() {
        let items: Vec<String> = hook_classes
            .iter()
            .map(|c| format!(r#"\\"{c}\\""#))
            .collect();
        build_config_fields.push_str(&format!(
            "        buildConfigField 'String', 'UTSHooksClassArray', '\"[{}]\"'\n",
            items.join(",")
        ));
    }

    let mut base_deps: BTreeSet<String> = BTreeSet::new();
    if is_vapor {
        for d in [
            "androidx.tracing:tracing-ktx:1.3.0",
            "androidx.core:core-ktx:1.10.1",
            "androidx.appcompat:appcompat:1.6.1",
            "androidx.activity:activity-ktx:1.13.0",
            "androidx.constraintlayout:constraintlayout:2.2.1",
            "androidx.exifinterface:exifinterface:1.3.6",
            "com.google.android.material:material:1.10.0",
            "org.jetbrains.kotlin:kotlin-reflect:2.2.0",
            "org.jetbrains.kotlinx:kotlinx-coroutines-core:1.7.3",
            "org.jetbrains.kotlinx:kotlinx-coroutines-android:1.7.3",
            "com.facebook.fresco:fresco:3.4.0",
            "com.facebook.fresco:animated-base:3.4.0",
            "com.facebook.fresco:animated-gif:3.4.0",
            "com.facebook.fresco:animated-webp:3.4.0",
            "com.facebook.fresco:webpsupport:3.4.0",
            "com.facebook.fresco:imagepipeline:3.4.0",
            "com.facebook.fresco:drawee:3.4.0",
            "com.facebook.fresco:middleware:3.4.0",
            "com.caverock:androidsvg:1.4",
            "com.alibaba:fastjson:1.2.83",
            "com.github.getActivity:XXPermissions:18.63",
            "androidx.profileinstaller:profileinstaller:1.4.1",
            "com.squareup.okhttp3:okhttp:3.12.12",
        ] {
            base_deps.insert(d.to_string());
        }
    } else {
        for d in [
            "androidx.core:core-ktx:1.10.1",
            "androidx.recyclerview:recyclerview:1.3.2",
            "androidx.appcompat:appcompat:1.6.1",
            "androidx.exifinterface:exifinterface:1.3.6",
            "androidx.localbroadcastmanager:localbroadcastmanager:1.0.0@aar",
            "androidx.constraintlayout:constraintlayout:2.1.4",
            "androidx.webkit:webkit:1.6.0",
            "com.google.android.material:material:1.4.0",
            "androidx.viewpager2:viewpager2:1.1.0-beta02",
            "com.alibaba:fastjson:1.2.83",
            "com.facebook.fresco:fresco:3.4.0",
            "com.facebook.fresco:middleware:3.4.0",
            "com.facebook.fresco:animated-gif:3.4.0",
            "com.facebook.fresco:webpsupport:3.4.0",
            "com.facebook.fresco:animated-webp:3.4.0",
            "com.caverock:androidsvg:1.4",
            "com.github.bumptech.glide:glide:4.9.0",
            "org.jetbrains.kotlinx:kotlinx-coroutines-core:1.7.3",
            "org.jetbrains.kotlinx:kotlinx-coroutines-android:1.7.3",
            "org.jetbrains.kotlin:kotlin-stdlib:2.2.0",
            "org.jetbrains.kotlin:kotlin-reflect:2.2.0",
            "org.jetbrains.kotlinx:kotlinx-serialization-json:1.4.1",
            "com.squareup.okhttp3:okhttp:3.12.12",
            "com.github.getActivity:XXPermissions:18.63",
            "net.lingala.zip4j:zip4j:2.11.5",
        ] {
            base_deps.insert(d.to_string());
        }
    }
    for d in module_deps {
        base_deps.insert(d);
    }

    let deps_block: String = base_deps
        .iter()
        .map(|d| format!("    implementation \"{d}\"\n"))
        .collect();
    let uts_proj_deps: String = uts_submodules
        .iter()
        .map(|m| format!("    implementation project(':{m}')\n"))
        .collect();

    let vapor_auto_reg = if is_vapor {
        "    id 'io.dcloud.uts.auto-register'\n"
    } else {
        ""
    };
    let app_kotlin_plugin = if is_vapor {
        ""
    } else {
        "    id 'org.jetbrains.kotlin.android'\n"
    };
    let java_compat = if is_vapor { "VERSION_17" } else { "VERSION_1_8" };
    let app_kotlin_options = if is_vapor {
        String::new()
    } else {
        "    kotlinOptions {\n        jvmTarget = \"1.8\"\n    }\n".to_string()
    };
    let android_resources_block = if is_vapor {
        r#"    androidResources {
        noCompress "uni-app-x-framework-vapor", "uni-app-x-framework-vapor-dev", "js"
        ignoreAssetsPattern '!.svn:!.git:.*:!CVS:!thumbs.db:!picasa.ini:!*.scc:*~'
    }

"#
    } else {
        ""
    };
    let packaging_block = if is_vapor {
        r#"    packagingOptions {
        pickFirst 'lib/*/libstlport_shared.so'
        pickFirst 'lib/*/libc++_shared.so'
        jniLibs {
            useLegacyPackaging false
        }
    }"#
    } else {
        r#"    packagingOptions {
        jniLibs {
            useLegacyPackaging true
        }
    }"#
    };
    let libs_dep_block = if is_vapor {
        let runtime_aar = if uses_v8_icu && app_libs.join("app-runtime-withicu-release.aar").exists() {
            "app-runtime-withicu-release.aar"
        } else {
            "app-runtime-release.aar"
        };
        format!(
            "    implementation files('./libs/{runtime_aar}')\n    implementation fileTree(dir: './libs', include: ['*.jar', '*.aar'], exclude: ['app-runtime-release.aar', 'app-runtime-withicu-release.aar'])\n"
        )
    } else {
        "    implementation fileTree(include: ['*.jar', '*.aar'], dir: './libs')\n".to_string()
    };
    let min_sdk_effective = if is_vapor {
        project.min_sdk.max(23)
    } else {
        project.min_sdk
    };

    let app_build_gradle = format!(
        r#"plugins {{
    id 'com.android.application'
{app_kotlin_plugin}    id 'io.dcloud.uts.kotlin'
{vapor_auto_reg}}}

android {{
    namespace "{app_id}"
    compileSdk {compile_sdk}
    buildToolsVersion "{build_tools}"

    defaultConfig {{
        applicationId "{app_id}"
        minSdk {min_sdk_effective}
        targetSdk {target_sdk}
        versionCode {ver_code}
        versionName "{ver_name}"
        multiDexEnabled true
        ndk {{
            abiFilters {abis}
        }}
{build_config_fields}    }}

    buildFeatures {{
        buildConfig true
    }}

{android_resources_block}    aaptOptions {{
        additionalParameters '--auto-add-overlay'
        ignoreAssetsPattern "!.svn:!.git:.*:!CVS:!thumbs.db:!picasa.ini:!*.scc:*~"
    }}

    lint {{
        checkReleaseBuilds false
        abortOnError false
    }}

{packaging_block}

{signing_block}    compileOptions {{
        sourceCompatibility JavaVersion.{java_compat}
        targetCompatibility JavaVersion.{java_compat}
    }}
{app_kotlin_options}
    buildTypes {{
        release {{
            minifyEnabled {minify}
{signing_ref}            proguardFiles getDefaultProguardFile('proguard-android-optimize.txt'), 'proguard-rules.pro'
        }}
        debug {{
{debug_signing_ref}            minifyEnabled false
        }}
    }}
}}

dependencies {{
{libs_dep_block}{uts_proj_deps}{deps_block}}}
"#,
        app_id = project.application_id.trim(),
        compile_sdk = project.compile_sdk,
        build_tools = sdk.default_build_tools,
        target_sdk = project.target_sdk,
        ver_code = project.version_code,
        ver_name = project.version_name.trim().replace('"', ""),
        minify = project.minify_enabled,
    );

    let app_dir = workspace_dir.join("app");
    ensure_dir(&app_dir)?;
    write_if_changed(&app_dir.join("build.gradle"), app_build_gradle)?;

    let proguard = app_dir.join("proguard-rules.pro");
    if !proguard.exists() {
        write_if_changed(
            &proguard,
            "-dontwarn io.dcloud.**\n-keep class io.dcloud.** { *; }\n-keep class uts.sdk.** { *; }\n",
        )?;
    }

    // 7. 渲染 gradle-wrapper.properties
    sync_gradle_wrapper_properties(
        workspace_dir,
        &sdk.gradle_version,
        settings.network.use_gradle_mirror,
    )?;

    // 8. 渲染 strings.xml & AndroidManifest.xml（uni-app x 官方规范）
    let values_dir = app_main_dir.join("res").join("values");
    ensure_dir(&values_dir)?;
    let strings_xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"app_name\">{}</string>\n</resources>\n",
        xml_escape(project.app_name.trim())
    );
    write_if_changed(&values_dir.join("strings.xml"), strings_xml)?;

    let mut perms: BTreeSet<String> = BTreeSet::new();
    perms.insert("android.permission.INTERNET".to_string());
    perms.insert("android.permission.ACCESS_NETWORK_STATE".to_string());
    perms.insert("android.permission.ACCESS_WIFI_STATE".to_string());
    if let Ok(m) = read_manifest_android(project) {
        for p in m.permissions {
            if !p.trim().is_empty() {
                perms.insert(p);
            }
        }
    }
    let perms_xml: String = perms
        .iter()
        .map(|p| format!("    <uses-permission android:name=\"{p}\" />\n"))
        .collect();

    let appkey_meta = if !project.dcloud_appkey.trim().is_empty() {
        format!(
            "        <meta-data\n            android:name=\"dcloud_appkey\"\n            android:value=\"{}\" />\n\n",
            xml_escape(project.dcloud_appkey.trim())
        )
    } else {
        String::new()
    };

    let activity_block = if is_vapor {
        r#"        <activity
            android:name="io.dcloud.uniappxv.UniAppActivity"
            android:configChanges="orientation|keyboardHidden|screenSize|mcc|mnc|fontScale|keyboard|smallestScreenSize|screenLayout|uiMode"
            android:exported="true"
            android:label="@string/app_name"
            android:theme="@style/Theme.AppCompat.DayNight.NoActionBar"
            android:windowSoftInputMode="adjustResize"
            tools:replace="android:label,android:exported,android:theme,android:configChanges,android:windowSoftInputMode">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>"#
    } else {
        r#"        <activity
            android:name="io.dcloud.uniapp.UniAppActivity"
            android:configChanges="orientation|keyboard|keyboardHidden|smallestScreenSize|screenLayout|screenSize|mcc|mnc|fontScale|navigation|uiMode"
            android:exported="true"
            android:label="@string/app_name"
            android:screenOrientation="portrait"
            android:theme="@style/UniAppX.Activity.DefaultTheme"
            android:windowSoftInputMode="adjustResize"
            tools:replace="android:label,android:exported,android:theme,android:configChanges,android:windowSoftInputMode,android:screenOrientation">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>"#
    };

    let application_class = if is_vapor {
        "io.dcloud.uniappxv.UniApplication"
    } else {
        "io.dcloud.uniapp.UniApplication"
    };
    let application_extra_attrs = if is_vapor {
        "        android:theme=\"@style/Theme.AppCompat.DayNight\"\n        android:extractNativeLibs=\"false\"\n        tools:replace=\"android:allowBackup,android:theme,android:icon,android:label\""
    } else {
        "        android:allowClearUserData=\"true\""
    };

    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools">

{perms_xml}
    <application
        android:name="{application_class}"
        android:allowBackup="true"
        android:icon="@drawable/icon"
        android:label="@string/app_name"
        android:largeHeap="true"
        android:supportsRtl="true"
        android:usesCleartextTraffic="true"
{application_extra_attrs}>

        <meta-data
            android:name="DCLOUD_UNI_APPID"
            android:value="{uni_appid}" />

        <meta-data
            android:name="DCLOUD_CHANNEL"
            android:value="default" />

{appkey_meta}{activity_block}

    </application>
</manifest>
"#,
        uni_appid = xml_escape(project.app_id.trim()),
    );
    write_if_changed(&app_main_dir.join("AndroidManifest.xml"), manifest_xml)?;

    on_log(
        "info",
        format!(
            "  已完成 uni-app x ({}) Gradle / AndroidManifest.xml 纯净重渲染（UTS 子模块 {} 个）",
            if is_vapor { "Vapor" } else { "VDOM" },
            uts_submodules.len()
        ),
    );
    Ok(())
}
