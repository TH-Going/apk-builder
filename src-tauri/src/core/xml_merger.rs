use crate::core::gradle_renderer::interpolate_vars;
use crate::error::AppResult;
use crate::models::project::ProjectConfig;
use crate::models::recipe::ModuleRecipe;
use crate::utils::paths::{ensure_dir, write_if_changed};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "\\'")
}

/// 纯净差量重渲染 strings.xml / AndroidManifest.xml / dcloud_control.xml 并基于 SDK 基线合并 dcloud_properties.xml
pub fn render_xml_configs(
    app_main_dir: &Path,
    project: &ProjectConfig,
    active_recipes: &[(&ModuleRecipe, &HashMap<String, String>)],
    sdk_properties_template: Option<&Path>,
) -> AppResult<()> {
    // 1. res/values/strings.xml
    let values_dir = app_main_dir.join("res").join("values");
    ensure_dir(&values_dir)?;
    let strings_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string name="app_name">{}</string>
</resources>
"#,
        xml_escape(&project.app_name)
    );
    write_if_changed(&values_dir.join("strings.xml"), strings_xml)?;

    // 2. AndroidManifest.xml（基于纯净标准基线 + 去重权限 + 去重 queries + 配方节点）
    let mut permissions: BTreeSet<String> = [
        "android.permission.INTERNET",
        "android.permission.ACCESS_NETWORK_STATE",
        "android.permission.ACCESS_WIFI_STATE",
    ]
    .into_iter()
    .map(|s| s.to_string())
    .collect();

    let mut queries_pkgs: BTreeSet<String> = BTreeSet::new();
    let mut app_snippets: Vec<String> = Vec::new();

    for (recipe, params) in active_recipes {
        for p in &recipe.manifest.permissions {
            permissions.insert(p.clone());
        }
        for q in &recipe.manifest.queries_packages {
            queries_pkgs.insert(q.clone());
        }
        for snippet in &recipe.manifest.application_snippets {
            app_snippets.push(interpolate_vars(snippet, project, params));
        }
    }

    let perms_xml: String = permissions
        .iter()
        .map(|p| format!("    <uses-permission android:name=\"{p}\" />\n"))
        .collect();

    let queries_xml = if queries_pkgs.is_empty() {
        String::new()
    } else {
        let items: String = queries_pkgs
            .iter()
            .map(|q| format!("        <package android:name=\"{q}\" />\n"))
            .collect();
        format!("    <queries>\n{items}    </queries>\n\n")
    };

    let snippets_xml: String = app_snippets
        .iter()
        .map(|s| format!("        {s}\n"))
        .collect();

    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:tools="http://schemas.android.com/tools">

{perms_xml}
{queries_xml}    <application
        android:allowBackup="true"
        android:allowClearUserData="true"
        android:icon="@drawable/icon"
        android:label="@string/app_name"
        android:largeHeap="true"
        android:supportsRtl="true"
        android:usesCleartextTraffic="true">

        <meta-data
            android:name="dcloud_appkey"
            android:value="{appkey}" />

        <meta-data
            android:name="DCLOUD_DARK_MODE"
            android:value="{dark_mode}" />

        <activity
            android:name="io.dcloud.PandoraEntry"
            android:configChanges="orientation|keyboardHidden|keyboard|navigation"
            android:exported="true"
            android:hardwareAccelerated="true"
            android:label="@string/app_name"
            android:launchMode="singleTask"
            android:screenOrientation="user"
            android:theme="@style/TranslucentTheme"
            android:windowSoftInputMode="adjustResize">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>

        <activity
            android:name="io.dcloud.PandoraEntryActivity"
            android:configChanges="orientation|keyboardHidden|screenSize|mcc|mnc|fontScale|keyboard|smallestScreenSize|screenLayout|uiMode"
            android:exported="false"
            android:hardwareAccelerated="true"
            android:launchMode="singleTask"
            android:permission="com.miui.securitycenter.permission.AppPermissionsEditor"
            android:screenOrientation="user"
            android:theme="@style/DCloudTheme"
            android:windowSoftInputMode="adjustResize" />

        <provider
            android:name="io.dcloud.common.util.DCloud_FileProvider"
            android:authorities="{pkg}.dc.fileprovider"
            android:exported="false"
            android:grantUriPermissions="true">
            <meta-data
                android:name="android.support.FILE_PROVIDER_PATHS"
                android:resource="@xml/dcloud_file_provider" />
        </provider>

{snippets_xml}    </application>
</manifest>
"#,
        appkey = xml_escape(project.dcloud_appkey.trim()),
        dark_mode = xml_escape(project.dark_mode.trim()),
        pkg = project.application_id.trim(),
    );
    write_if_changed(&app_main_dir.join("AndroidManifest.xml"), manifest_xml)?;

    // 3. assets/data/dcloud_control.xml
    let data_dir = app_main_dir.join("assets").join("data");
    ensure_dir(&data_dir)?;
    let debug_attrs = if project.build_type == "custom_base" {
        r#" debug="true" syncDebug="true""#
    } else {
        ""
    };
    let control_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<hbuilder{debug_attrs}>
    <apps>
        <app appid="{}" appver="{}" />
    </apps>
</hbuilder>
"#,
        xml_escape(project.app_id.trim()),
        xml_escape(project.version_name.trim())
    );
    write_if_changed(&data_dir.join("dcloud_control.xml"), control_xml)?;

    // 4. 基于纯净 SDK 模板在内存中合并 dcloud_properties.xml 后差量写盘（既防配方关闭残留，又保留 mtime）
    let props_path = data_dir.join("dcloud_properties.xml");
    let mut props_xml = if let Some(tpl) = sdk_properties_template.filter(|p| p.exists()) {
        std::fs::read_to_string(tpl)?
    } else if props_path.exists() {
        std::fs::read_to_string(&props_path)?
    } else {
        r#"<?xml version="1.0" encoding="utf-8"?>
<properties>
    <features>
    </features>
    <services>
    </services>
</properties>
"#
        .to_string()
    };

    for (recipe, _) in active_recipes {
        for f in &recipe.dcloud_properties.features {
            let needle = format!("name=\"{}\"", f.name);
            if !props_xml.contains(&needle) {
                let tag = format!(
                    "        <feature name=\"{}\" value=\"{}\" />\n    </features>",
                    f.name, f.value
                );
                props_xml = props_xml.replacen("</features>", &tag, 1);
            }
        }
        for s in &recipe.dcloud_properties.services {
            let needle = format!("name=\"{}\"", s.name);
            if !props_xml.contains(&needle) {
                let tag = format!(
                    "        <service name=\"{}\" value=\"{}\" />\n    </services>",
                    s.name, s.value
                );
                props_xml = props_xml.replacen("</services>", &tag, 1);
            }
        }
    }
    write_if_changed(&props_path, props_xml)?;

    Ok(())
}
