use crate::error::{AppError, AppResult};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// 获取默认的配置根目录（存储 settings.json 的轻量引导位置）
pub fn bootstrap_config_dir() -> PathBuf {
    if let Some(cfg) = dirs::config_dir() {
        return cfg.join("apk-builder");
    }
    PathBuf::from("D:\\apk-builder-data\\config")
}

/// 兼容旧品牌目录（AndroidBundle -> apk-builder 自动平滑迁移 settings.json）
pub fn settings_file_path() -> PathBuf {
    let target = bootstrap_config_dir().join("settings.json");
    if !target.exists() {
        if let Some(cfg) = dirs::config_dir() {
            let legacy = cfg.join("AndroidBundle").join("settings.json");
            if legacy.exists() {
                if let Some(parent) = target.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::copy(&legacy, &target);
            }
        }
    }
    target
}

fn is_dev_target_dir(dir: &Path) -> bool {
    let lower = dir.to_string_lossy().to_lowercase();
    lower.contains("\\target\\debug")
        || lower.contains("\\target\\release")
        || lower.contains("/target/debug")
        || lower.contains("/target/release")
}

fn try_prepare_writable_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".apk_builder_write_probe");
    if fs::write(&probe, b"ok").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

/// 默认数据根目录：优先使用应用安装目录根目录下的 `cache` 文件夹（如 D:\App\apk-builder\cache），
/// 若处于开发态或安装目录受权限限制不可写，则自动回落至用户数据目录。
pub fn default_data_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(install_dir) = exe.parent() {
            if !is_dev_target_dir(install_dir) {
                let install_cache = install_dir.join("cache");
                if try_prepare_writable_dir(&install_cache) {
                    return install_cache;
                }
            }
        }
    }

    let legacy_d = Path::new("D:\\AndroidBundlerData");
    if legacy_d.exists() {
        return legacy_d.to_path_buf();
    }
    if let Some(local) = dirs::data_local_dir() {
        let fallback = local.join("apk-builder").join("cache");
        let _ = fs::create_dir_all(&fallback);
        return fallback;
    }
    PathBuf::from("./cache")
}

pub fn ensure_dir(path: &Path) -> AppResult<()> {
    if !path.exists() {
        fs::create_dir_all(path)?;
    }
    Ok(())
}

pub fn read_json_file<T: DeserializeOwned>(path: &Path) -> AppResult<T> {
    let content = fs::read_to_string(path)?;
    let parsed = serde_json::from_str(&content)?;
    Ok(parsed)
}

pub fn write_json_file<T: Serialize>(path: &Path, data: &T) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let content = serde_json::to_string_pretty(data)?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, content)?;
    fs::rename(&tmp_path, path).or_else(|_| {
        // Windows 覆盖已存在文件时 rename 可能报已存在，回退直接覆盖
        fs::copy(&tmp_path, path)?;
        let _ = fs::remove_file(&tmp_path);
        Ok::<(), std::io::Error>(())
    })?;
    Ok(())
}

/// 差量同步统计信息
#[derive(Debug, Default, Clone, Copy)]
pub struct SyncStats {
    pub updated: usize,
    pub skipped: usize,
    pub removed: usize,
}

impl SyncStats {
    pub fn merge(&mut self, other: SyncStats) {
        self.updated += other.updated;
        self.skipped += other.skipped;
        self.removed += other.removed;
    }
}

/// 内容未变化时不写盘，保护文件 mtime 以保留 Gradle UP-TO-DATE / Configuration Cache
pub fn write_if_changed(path: &Path, content: impl AsRef<[u8]>) -> AppResult<bool> {
    let bytes = content.as_ref();
    if let Ok(existing) = fs::read(path) {
        if existing == bytes {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    fs::write(path, bytes)?;
    Ok(true)
}

fn file_sig(meta: &fs::Metadata) -> (u64, u128) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (meta.len(), mtime)
}

/// 判断目标文件是否已与源文件一致；
/// - 元数据 `(size, mtime)` 一致直接跳过；
/// - 对 <= 1MB 的源码/文本类文件，若 `size` 相同但 `mtime` 变新（如前端编译器每次重写全部生成产物），
///   额外执行微秒级字节比对，内容一致仍跳过写盘以保住目标 `mtime` 与 Kotlin/Gradle 增量缓存。
pub fn copy_or_hardlink_if_changed(
    src: &Path,
    dst: &Path,
    prefer_hardlink: bool,
) -> AppResult<bool> {
    let src_meta = fs::metadata(src)?;
    if let Ok(dst_meta) = fs::metadata(dst) {
        if dst_meta.is_file() {
            let (s_len, s_mtime) = file_sig(&src_meta);
            let (d_len, d_mtime) = file_sig(&dst_meta);
            if s_len == d_len {
                if s_mtime == d_mtime
                    || (d_mtime >= s_mtime && d_mtime - s_mtime <= 2_000_000_000)
                {
                    return Ok(false);
                }
                if !prefer_hardlink && s_len <= 1_048_576 {
                    if let (Ok(sb), Ok(db)) = (fs::read(src), fs::read(dst)) {
                        if sb == db {
                            return Ok(false);
                        }
                    }
                }
            }
            let _ = fs::remove_file(dst);
        }
    }

    if let Some(parent) = dst.parent() {
        ensure_dir(parent)?;
    }

    if prefer_hardlink && fs::hard_link(src, dst).is_ok() {
        return Ok(true);
    }

    fs::copy(src, dst)?;
    Ok(true)
}

/// 递归差量同步目录：仅更新变更文件、删除目标中多余旧文件，保留未变更文件的 mtime
pub fn sync_dir_incremental(
    src: &Path,
    dst: &Path,
    skip_names: &[&str],
    prefer_hardlink: bool,
) -> AppResult<SyncStats> {
    let mut stats = SyncStats::default();
    if !src.exists() {
        return Ok(stats);
    }
    ensure_dir(dst)?;

    let mut expected: HashSet<std::ffi::OsString> = HashSet::new();

    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if skip_names.iter().any(|s| *s == name_str) {
            continue;
        }
        expected.insert(name.clone());
        let src_path = entry.path();
        let dst_path = dst.join(&name);

        if entry.file_type()?.is_dir() {
            if dst_path.is_file() {
                let _ = fs::remove_file(&dst_path);
            }
            let sub = sync_dir_incremental(&src_path, &dst_path, skip_names, prefer_hardlink)?;
            stats.merge(sub);
        } else {
            if dst_path.is_dir() {
                let _ = fs::remove_dir_all(&dst_path);
            }
            if copy_or_hardlink_if_changed(&src_path, &dst_path, prefer_hardlink)? {
                stats.updated += 1;
            } else {
                stats.skipped += 1;
            }
        }
    }

    // 清理目标目录中不再存在的多余文件/子目录
    if let Ok(entries) = fs::read_dir(dst) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !expected.contains(&name) {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
                stats.removed += 1;
            }
        }
    }

    Ok(stats)
}

/// 将期望的 `文件名 -> 源路径` 映射差量同步至平铺目标目录（用于 app/libs 与 plugins/）
pub fn sync_files_map_incremental(
    desired: &BTreeMap<String, PathBuf>,
    dst_dir: &Path,
    prefer_hardlink: bool,
) -> AppResult<SyncStats> {
    let mut stats = SyncStats::default();
    ensure_dir(dst_dir)?;

    // 删除目标目录中不再需要的旧库
    if let Ok(entries) = fs::read_dir(dst_dir) {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if !desired.contains_key(&fname) {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
                stats.removed += 1;
            }
        }
    }

    // 差量硬链接或拷贝
    for (fname, src) in desired {
        let dst = dst_dir.join(fname);
        if copy_or_hardlink_if_changed(src, &dst, prefer_hardlink)? {
            stats.updated += 1;
        } else {
            stats.skipped += 1;
        }
    }

    Ok(stats)
}

/// 递归拷贝目录，可跳过指定子目录名
pub fn copy_dir_recursive(src: &Path, dst: &Path, skip_names: &[&str]) -> AppResult<()> {
    let _ = sync_dir_incremental(src, dst, skip_names, false)?;
    Ok(())
}

fn total_physical_memory_gb() -> Option<u64> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut mem = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut mem) };
        if ok != 0 && mem.ull_total_phys > 0 {
            return Some(mem.ull_total_phys / (1024 * 1024 * 1024));
        }
    }
    None
}

/// 根据本机物理内存动态计算推荐的 Gradle Daemon JVM 最大堆内存（MB）
pub fn recommended_gradle_xmx_mb() -> u64 {
    match total_physical_memory_gb() {
        Some(0..=8) => 2048,
        Some(9..=16) => 3072,
        Some(_) => 4096,
        None => 3072,
    }
}

/// 根据本机物理内存动态计算推荐的 Kotlin Compile Daemon JVM 最大堆内存（MB）
pub fn recommended_kotlin_xmx_mb() -> u64 {
    match total_physical_memory_gb() {
        Some(0..=8) => 2048,
        Some(9..=16) => 3072,
        Some(_) => 4096,
        None => 3072,
    }
}

/// 生成面向首编与增量双优的 gradle.properties：
/// - 统一使用大堆默认 G1GC，确保传统 uni-app 与 uni-app x 跨项目共享同一热 Gradle Daemon
/// - 保留 `org.gradle.caching=true` 与增量编译选项，避免破坏 `build-cache-1` 缓存键
pub fn render_optimized_gradle_properties(enable_jetifier: bool, is_uniappx: bool) -> String {
    let gradle_xmx = recommended_gradle_xmx_mb();
    let kotlin_xmx = recommended_kotlin_xmx_mb();
    let kotlin_extra = if is_uniappx {
        format!(
            "kotlin.incremental=true\n\
             kotlin.caching.enabled=true\n\
             kotlin.compiler.execution.strategy=daemon\n\
             kotlin.daemon.jvmargs=-Xmx{kotlin_xmx}m\n"
        )
    } else {
        String::new()
    };
    format!(
        "org.gradle.jvmargs=-Xmx{gradle_xmx}m -Dfile.encoding=UTF-8\n\
         org.gradle.daemon=true\n\
         org.gradle.parallel=true\n\
         org.gradle.caching=true\n\
         org.gradle.vfs.watch=true\n\
         android.useAndroidX=true\n\
         android.enableJetifier={enable_jetifier}\n\
         android.nonTransitiveRClass=false\n\
         {kotlin_extra}"
    )
}

/// 差量同步工作区 `gradle/wrapper/gradle-wrapper.properties`（内容未变不写盘）
pub fn sync_gradle_wrapper_properties(
    workspace_dir: &Path,
    gradle_version: &str,
    use_gradle_mirror: bool,
) -> AppResult<()> {
    let wrapper_props = workspace_dir
        .join("gradle")
        .join("wrapper")
        .join("gradle-wrapper.properties");
    if !wrapper_props.exists() {
        return Ok(());
    }
    let dist_url = if use_gradle_mirror {
        format!(
            "https\\://mirrors.cloud.tencent.com/gradle/gradle-{gradle_version}-bin.zip"
        )
    } else {
        format!(
            "https\\://services.gradle.org/distributions/gradle-{gradle_version}-bin.zip"
        )
    };
    let content = format!(
        "distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\ndistributionUrl={dist_url}\nzipStoreBase=GRADLE_USER_HOME\nzipStorePath=wrapper/dists\n"
    );
    let _ = write_if_changed(&wrapper_props, content)?;
    Ok(())
}

/// 快速计算项目源码目录的轻量指纹（跳过构建产物与依赖目录），用于判断无头前端编译是否可直接命中缓存
pub fn compute_source_tree_fingerprint(root: &Path, extra_key: &str) -> String {
    let skip_dirs = [
        ".git",
        ".svn",
        "node_modules",
        "unpackage",
        "dist",
        "build",
        ".hbuilderx",
        ".idea",
        ".vscode",
    ];
    let mut records: Vec<(String, u64, u128)> = Vec::new();
    let mut walker = walkdir::WalkDir::new(root).into_iter();
    while let Some(Ok(entry)) = walker.next() {
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            if entry.depth() > 0 && skip_dirs.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                walker.skip_current_dir();
            }
            continue;
        }
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                let rel = entry
                    .path()
                    .strip_prefix(root)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                let (len, mtime) = file_sig(&meta);
                records.push((rel, len, mtime));
            }
        }
    }
    records.sort_by(|a, b| a.0.cmp(&b.0));

    let mut ctx = md5::Context::new();
    ctx.consume(extra_key.as_bytes());
    ctx.consume(b"\n");
    for (rel, len, mtime) in records {
        ctx.consume(rel.as_bytes());
        ctx.consume(b"|");
        ctx.consume(len.to_le_bytes());
        ctx.consume(mtime.to_le_bytes());
        ctx.consume(b"\n");
    }
    format!("{:x}", ctx.compute())
}

/// 清洗 Windows 非法文件名字符
pub fn sanitize_filename(name: &str) -> String {
    let invalid = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    name.chars()
        .map(|c| if invalid.contains(&c) { '_' } else { c })
        .collect()
}

/// 安全解析含注释的 JSONC 文件（用于 HBuilderX / uni-app 的 manifest.json）
pub fn parse_jsonc_str(raw: &str) -> AppResult<serde_json::Value> {
    let cleaned = raw.trim_start_matches('\u{feff}');
    let stripped = json_comments::StripComments::new(cleaned.as_bytes());
    let val: serde_json::Value = serde_json::from_reader(stripped).map_err(|e| {
        AppError::coded(
            "MANIFEST_PARSE_ERROR",
            format!("解析 JSONC 文件失败: {e}"),
            Some("请检查 manifest.json 是否存在多余逗号或语法错误。".to_string()),
            Some(e.to_string()),
        )
    })?;
    Ok(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_optimized_gradle_properties_uses_default_g1gc_and_caching() {
        let ux = render_optimized_gradle_properties(true, true);
        assert!(ux.contains("org.gradle.jvmargs=-Xmx"));
        assert!(ux.contains("-Dfile.encoding=UTF-8"));
        assert!(ux.contains("org.gradle.caching=true"));
        assert!(ux.contains("android.enableJetifier=true"));
        assert!(ux.contains("kotlin.incremental=true"));
        assert!(ux.contains("kotlin.caching.enabled=true"));
        assert!(ux.contains("kotlin.compiler.execution.strategy=daemon"));
        assert!(ux.contains("kotlin.daemon.jvmargs=-Xmx"));
        assert!(!ux.contains("UseParallelGC"));
        assert!(!ux.contains("MaxMetaspaceSize"));
        assert!(!ux.contains("kotlin.parallel.tasks.in.project"));
        assert!(!ux.contains("jetifier.ignorelist"));

        let legacy = render_optimized_gradle_properties(false, false);
        assert!(!legacy.contains("kotlin.daemon.jvmargs"));
        assert!(legacy.contains("android.enableJetifier=false"));
    }
}
