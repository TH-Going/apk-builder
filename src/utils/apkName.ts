import dayjs from "dayjs";
import type { ProjectConfig } from "../types";

export function renderApkFilenamePreview(
  template: string,
  project?: ProjectConfig | null
): string {
  const dateStr = dayjs().format("YYYYMMDD");
  const tsStr = dayjs().format("YYYYMMDD_HHmmss");
  const base =
    template?.trim() ||
    "{appName}_v{versionName}_{date}";

  const replaced = base
    .replaceAll("{appName}", project?.appName || "App")
    .replaceAll("{appId}", project?.appId || "__UNI__")
    .replaceAll("{applicationId}", project?.applicationId || "com.app")
    .replaceAll("{versionName}", project?.versionName || "1.0.0")
    .replaceAll("{versionCode}", String(project?.versionCode || 1))
    .replaceAll("{buildType}", project?.buildType || "release")
    .replaceAll("{date}", dateStr)
    .replaceAll("{timestamp}", tsStr)
    .replace(/[\\/:*?"<>|]/g, "_");

  return replaced.toLowerCase().endsWith(".apk") ? replaced : `${replaced}.apk`;
}
