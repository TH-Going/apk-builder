use crate::error::AppResult;
use crate::models::project::ProjectConfig;
use crate::models::recipe::ModuleRecipe;
use crate::models::settings::{DcloudSdkProfile, GlobalSettings};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// 渲染变量替换（支持 {{APPLICATION_ID}} 与各模块参数 {{KEY}}）
pub fn interpolate_vars(
    template: &str,
    project: &ProjectConfig,
    params: &std::collections::HashMap<String, String>,
) -> String {
    let mut out = template
        .replace("{{APPLICATION_ID}}", project.application_id.trim())
        .replace("{{APP_ID}}", project.app_id.trim())
        .replace("{{APP_NAME}}", project.app_name.trim());
    for (k, v) in params {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// 纯净重渲染 Android 工程的全部 Gradle 配置文件
pub fn render_gradle_files(
    workspace_dir: &Path,
    project: &ProjectConfig,
    settings: &GlobalSettings,
    sdk: &DcloudSdkProfile,
    active_recipes: &[(&ModuleRecipe, &std::collections::HashMap<String, String>)],
    uts_enabled: bool,
    use_custom_signing: bool,
) -> AppResult<()> {
    // 1. gradle.properties
    let gradle_props = r#"org.gradle.jvmargs=-Xmx4096m -Dfile.encoding=UTF-8
android.useAndroidX=true
android.enableJetifier=true
android.nonTransitiveRClass=false
"#;
    std::fs::write(workspace_dir.join("gradle.properties"), gradle_props)?;

    // 2. settings.gradle
    let settings_gradle = format!(
        "rootProject.name = \"{}\"\ninclude ':app'\n",
        project.app_name.replace('"', "")
    );
    std::fs::write(workspace_dir.join("settings.gradle"), settings_gradle)?;

    // 3. 根目录 build.gradle
    let mut extra_repos = BTreeSet::new();
    if uts_enabled {
        extra_repos.insert("https://jitpack.io".to_string());
    }
    for (r, _) in active_recipes {
        for repo in &r.gradle.repositories {
            if !repo.trim().is_empty() {
                extra_repos.insert(repo.trim().to_string());
            }
        }
    }

    let aliyun_block = if settings.network.use_aliyun_maven {
        r#"        maven { url 'https://maven.aliyun.com/repository/google' }
        maven { url 'https://maven.aliyun.com/repository/public' }
        maven { url 'https://maven.aliyun.com/repository/gradle-plugin' }
"#
    } else {
        ""
    };

    let extra_repos_block: String = extra_repos
        .iter()
        .map(|u| format!("        maven {{ url '{u}' }}\n"))
        .collect();

    let root_build_gradle = format!(
        r#"buildscript {{
    repositories {{
{aliyun_block}        google()
        mavenCentral()
    }}
    dependencies {{
        classpath 'com.android.tools.build:gradle:{agp}'
    }}
}}

allprojects {{
    repositories {{
{aliyun_block}        google()
        mavenCentral()
{extra_repos_block}    }}
}}
"#,
        agp = sdk.agp_version
    );
    std::fs::write(workspace_dir.join("build.gradle"), root_build_gradle)?;

    // 4. app/build.gradle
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

    let mut placeholders: BTreeMap<String, String> = BTreeMap::new();
    for (r, params) in active_recipes {
        for (k, v) in &r.gradle.manifest_placeholders {
            placeholders.insert(k.clone(), interpolate_vars(v, project, params));
        }
    }
    let placeholders_block = if placeholders.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = placeholders
            .iter()
            .map(|(k, v)| format!("            {k}: \"{}\"", v.replace('"', "\\\"")))
            .collect();
        format!("        manifestPlaceholders = [\n{}\n        ]\n", items.join(",\n"))
    };

    let legacy_packaging = if project.target_sdk >= 34 {
        r#"    packagingOptions {
        jniLibs {
            useLegacyPackaging true
        }
    }
"#
    } else {
        ""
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
            alias = project.signing.key_alias.replace('"', "\\\"")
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

    let mut extra_deps = BTreeSet::new();
    if uts_enabled {
        for dep in [
            "com.squareup.okhttp3:okhttp:3.12.12",
            "androidx.core:core-ktx:1.6.0",
            "org.jetbrains.kotlin:kotlin-stdlib:2.2.0",
            "org.jetbrains.kotlin:kotlin-reflect:2.2.0",
            "org.jetbrains.kotlinx:kotlinx-coroutines-core:1.8.1",
            "org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1",
            "com.github.getActivity:XXPermissions:18.63",
        ] {
            extra_deps.insert(dep.to_string());
        }
    }
    for (r, _) in active_recipes {
        for dep in &r.gradle.dependencies {
            if !dep.trim().is_empty() {
                extra_deps.insert(dep.trim().to_string());
            }
        }
    }

    let extra_deps_block: String = extra_deps
        .iter()
        .map(|d| format!("    implementation \"{d}\"\n"))
        .collect();

    let lint_block = if project.google_play_compliant {
        r#"    lint {
        checkReleaseBuilds true
        abortOnError false
    }
"#
    } else {
        r#"    lint {
        checkReleaseBuilds false
        abortOnError false
    }
"#
    };

    let app_build_gradle = format!(
        r#"apply plugin: 'com.android.application'

android {{
    namespace "{app_id}"
    compileSdk {compile_sdk}
    buildToolsVersion "{build_tools}"

    defaultConfig {{
        applicationId "{app_id}"
        minSdk {min_sdk}
        targetSdk {target_sdk}
        versionCode {ver_code}
        versionName "{ver_name}"
        multiDexEnabled true
        ndk {{
            abiFilters {abis}
        }}
{placeholders_block}    }}

    aaptOptions {{
        additionalParameters '--auto-add-overlay'
        ignoreAssetsPattern "!.svn:!.git:.*:!CVS:!thumbs.db:!picasa.ini:!*.scc:*~"
    }}

{lint_block}{legacy_packaging}{signing_block}    compileOptions {{
        sourceCompatibility JavaVersion.VERSION_1_8
        targetCompatibility JavaVersion.VERSION_1_8
    }}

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
    implementation fileTree(include: ['*.jar', '*.aar'], dir: 'libs')
    implementation 'androidx.appcompat:appcompat:1.1.0'
    implementation 'androidx.localbroadcastmanager:localbroadcastmanager:1.0.0'
    implementation 'androidx.core:core:1.6.0'
    implementation 'androidx.fragment:fragment:1.1.0'
    implementation 'androidx.recyclerview:recyclerview:1.1.0'
    implementation 'com.facebook.fresco:fresco:3.4.0'
    implementation 'com.facebook.fresco:middleware:3.4.0'
    implementation 'com.facebook.fresco:animated-gif:3.4.0'
    implementation 'com.facebook.fresco:webpsupport:3.4.0'
    implementation 'com.facebook.fresco:animated-webp:3.4.0'
    implementation 'com.github.bumptech.glide:glide:4.9.0'
    annotationProcessor 'com.github.bumptech.glide:compiler:4.9.0'
    implementation 'com.alibaba:fastjson:1.2.83'
    implementation 'androidx.webkit:webkit:1.5.0'
    implementation 'net.lingala.zip4j:zip4j:2.11.5'
{extra_deps_block}}}
"#,
        app_id = project.application_id.trim(),
        compile_sdk = project.compile_sdk,
        build_tools = sdk.default_build_tools,
        min_sdk = project.min_sdk,
        target_sdk = project.target_sdk,
        ver_code = project.version_code,
        ver_name = project.version_name.trim().replace('"', ""),
        minify = project.minify_enabled,
    );

    let app_dir = workspace_dir.join("app");
    crate::utils::paths::ensure_dir(&app_dir)?;
    std::fs::write(app_dir.join("build.gradle"), app_build_gradle)?;

    let proguard = app_dir.join("proguard-rules.pro");
    if !proguard.exists() {
        std::fs::write(proguard, "-dontwarn io.dcloud.**\n-keep class io.dcloud.** { *; }\n")?;
    }

    // 5. 若启用 Gradle 国内镜像，替换 gradle-wrapper.properties 的 distributionUrl
    let wrapper_props = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.properties");
    if wrapper_props.exists() {
        let dist_url = if settings.network.use_gradle_mirror {
            format!(
                "https\\://mirrors.cloud.tencent.com/gradle/gradle-{}-bin.zip",
                sdk.gradle_version
            )
        } else {
            format!(
                "https\\://services.gradle.org/distributions/gradle-{}-bin.zip",
                sdk.gradle_version
            )
        };
        let content = format!(
            "distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\ndistributionUrl={dist_url}\nzipStoreBase=GRADLE_USER_HOME\nzipStorePath=wrapper/dists\n"
        );
        std::fs::write(wrapper_props, content)?;
    }

    Ok(())
}
