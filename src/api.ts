import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AarInspectionResult,
  AppMetaInfo,
  BuildHistoryItem,
  BuildStatusSnapshot,
  DcloudSdkProfile,
  DefenderExclusionStatus,
  DeleteHistoryResult,
  EnvStatusReport,
  GlobalSettings,
  KeystoreInspectResult,
  ManifestAndroidConfig,
  McpStatusInfo,
  McpToolMeta,
  ModuleRecipe,
  PreflightReport,
  ProjectConfig,
  ScannedProjectDraft,
  UpdateCheckResult,
} from "./types";

export const api = {
  // 对话框与外链
  pickDirectory: async (title = "选择目录"): Promise<string | null> => {
    const res = await open({ directory: true, multiple: false, title });
    return typeof res === "string" ? res : null;
  },
  pickFile: async (
    title: string,
    extensions?: string[]
  ): Promise<string | null> => {
    const res = await open({
      directory: false,
      multiple: false,
      title,
      filters: extensions ? [{ name: title, extensions }] : undefined,
    });
    return typeof res === "string" ? res : null;
  },
  openExternalUrl: (url: string) => openUrl(url),

  // 全局设置与环境
  getSettings: () => invoke<GlobalSettings>("env_get_settings"),
  saveSettings: (settings: GlobalSettings) =>
    invoke<GlobalSettings>("env_save_settings", { settings }),
  checkEnvStatus: () => invoke<EnvStatusReport>("env_check_status"),
  installMiseTools: (tools: string[]) =>
    invoke<void>("env_install_mise_tools", { tools }),
  bootstrapAndroidSdk: (targetDir?: string) =>
    invoke<string>("env_bootstrap_android_sdk", {
      targetDir: targetDir ?? null,
    }),
  installUniCompiler: () => invoke<string>("env_install_uni_compiler"),
  installAndroidComponents: (components: string[]) =>
    invoke<void>("env_install_android_components", { components }),
  registerDcloudSdk: (sdkRoot: string) =>
    invoke<DcloudSdkProfile>("env_register_dcloud_sdk", { sdkRoot }),
  removeDcloudSdk: (sdkId: string) =>
    invoke<void>("env_remove_dcloud_sdk", { sdkId }),
  addDefenderExclusion: () =>
    invoke<DefenderExclusionStatus>("env_add_defender_exclusion"),

  // 项目管理
  listProjects: () => invoke<ProjectConfig[]>("project_list"),
  getProject: (projectId: string) =>
    invoke<ProjectConfig>("project_get", { projectId }),
  scanDirectory: (dirPath: string) =>
    invoke<ScannedProjectDraft>("project_scan_directory", { dirPath }),
  saveProject: (project: ProjectConfig) =>
    invoke<ProjectConfig>("project_save", { project }),
  duplicateProject: (projectId: string) =>
    invoke<ProjectConfig>("project_duplicate", { projectId }),
  deleteProject: (projectId: string) =>
    invoke<void>("project_delete", { projectId }),
  inspectProjectResource: (projectId: string) =>
    invoke<ScannedProjectDraft>("project_inspect_resource", { projectId }),
  cleanWorkspace: (projectId: string) =>
    invoke<void>("project_clean_workspace", { projectId }),
  readManifest: (projectId: string) =>
    invoke<ManifestAndroidConfig>("project_read_manifest", { projectId }),
  writeManifest: (projectId: string, manifest: ManifestAndroidConfig) =>
    invoke<ProjectConfig>("project_write_manifest", { projectId, manifest }),
  relocateProjectDirectory: (projectId: string, dirPath: string) =>
    invoke<ProjectConfig>("project_relocate_directory", { projectId, dirPath }),

  // 配方与原生插件
  listRecipes: () => invoke<ModuleRecipe[]>("recipe_list"),
  reloadRecipes: () => invoke<ModuleRecipe[]>("recipe_reload"),
  inspectAar: (aarPath: string) =>
    invoke<AarInspectionResult>("plugin_inspect_aar", { aarPath }),

  // 签名证书
  generateKeystore: (req: {
    projectId: string;
    keystorePath: string;
    keyAlias: string;
    storePassword: string;
    keyPassword: string;
    commonName: string;
    validityYears: number;
  }) => invoke<KeystoreInspectResult>("signing_generate_keystore", { req }),
  inspectKeystore: (params: {
    keystorePath: string;
    preferredAlias: string;
    storePassword?: string;
    projectId?: string;
  }) => invoke<KeystoreInspectResult>("signing_inspect_keystore", params),
  saveSigningSecret: (
    projectId: string,
    storePassword: string,
    keyPassword: string
  ) =>
    invoke<void>("signing_save_secret", {
      projectId,
      storePassword,
      keyPassword,
    }),

  // 构建与产物
  preflightCheck: (projectId: string) =>
    invoke<PreflightReport>("build_preflight_check", { projectId }),
  startBuild: (projectId: string) =>
    invoke<BuildStatusSnapshot>("build_start", { projectId }),
  cancelBuild: (buildId?: string) =>
    invoke<void>("build_cancel", { buildId: buildId ?? null }),
  getBuildStatus: (buildId?: string) =>
    invoke<BuildStatusSnapshot | null>("build_get_status", {
      buildId: buildId ?? null,
    }),
  listBuildSnapshots: () =>
    invoke<BuildStatusSnapshot[]>("build_list_snapshots"),
  getHistory: (projectId?: string) =>
    invoke<BuildHistoryItem[]>("build_get_history", {
      projectId: projectId ?? null,
    }),
  deleteHistory: (ids: string[], deleteFiles: boolean) =>
    invoke<DeleteHistoryResult>("build_delete_history", {
      ids,
      deleteFiles,
    }),
  revealInExplorer: (path: string) =>
    invoke<void>("artifact_reveal_in_explorer", { path }),

  // MCP
  getMcpStatus: () => invoke<McpStatusInfo>("mcp_get_status"),
  toggleMcpService: (enabled: boolean, port?: number) =>
    invoke<McpStatusInfo>("mcp_toggle_service", {
      enabled,
      port: port ?? null,
    }),
  getAiSetupPrompt: () => invoke<string>("mcp_get_ai_setup_prompt"),
  listMcpCatalog: () => invoke<McpToolMeta[]>("mcp_list_catalog"),

  // 应用元信息与版本更新（唯一源：GitHub latest.json）
  getAppMeta: () => invoke<AppMetaInfo>("app_get_meta"),
  windowReady: () => invoke<void>("app_window_ready"),
  checkAppUpdate: () => invoke<UpdateCheckResult>("updater_check"),
  installAppUpdate: () => invoke<boolean>("updater_install"),
};

export function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object") {
    const e = err as { message?: string; hint?: string };
    if (e.message && e.hint) return `${e.message}（${e.hint}）`;
    if (e.message) return e.message;
  }
  return "操作失败";
}
