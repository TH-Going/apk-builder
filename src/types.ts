export type RuntimeMode = "managedMise" | "systemMise" | "manualPaths";

export interface MiseSettings {
  mode: RuntimeMode;
  manualJavaHome?: string | null;
  manualNodeDir?: string | null;
  nodeMirrorUrl: string;
}

export interface NetworkSettings {
  useAliyunMaven: boolean;
  useGradleMirror: boolean;
  httpProxy: string;
}

export interface DcloudSdkProfile {
  id: string;
  label: string;
  sdkRoot: string;
  templateId: string;
  sdkKind?: "uniapp" | "uniappx_vapor" | "uniappx_vdom" | string;
  requiredJava: string;
  defaultCompileSdk: number;
  defaultBuildTools: string;
  gradleVersion: string;
  agpVersion: string;
  baseAarsCount: number;
}

export interface McpSettings {
  enabled: boolean;
  port: number;
}

export interface GlobalSettings {
  dataRoot: string;
  defaultOutputDir: string;
  apkNameTemplate: string;
  mise: MiseSettings;
  androidSdkDir: string;
  hbuilderxCliPath: string;
  dcloudSdks: DcloudSdkProfile[];
  network: NetworkSettings;
  mcp: McpSettings;
  autoRevealAfterBuild: boolean;
  redactLogs: boolean;
  buildConcurrency: string;
}

export type ResourceSource =
  | { type: "ExportedDir"; path: string }
  | { type: "HBuilderXProject"; projectDir: string; projectName: string }
  | {
      type: "CliViteProject";
      projectDir: string;
      packageManager: string;
      buildScript: string;
      nodeVersion?: string | null;
      distRelativePath: string;
    };

export interface IconConfig {
  iconPath: string;
  pushPath: string;
  splashPath: string;
  splashIsNinePatch: boolean;
}

export interface EnabledRecipeState {
  enabled: boolean;
  params: Record<string, string>;
}

export interface UtsConfig {
  mode: "auto" | "force" | "disable" | string;
  detectedModules: string[];
}

export interface NativePluginItem {
  id: string;
  name: string;
  aarPath: string;
  className: string;
  type: "module" | "component" | string;
  hooksClass: string;
}

export interface SigningMetadata {
  keystorePath: string;
  keyAlias: string;
  hasSavedSecret: boolean;
  sha1: string;
  md5: string;
  sha256: string;
  validUntil: string;
}

export interface ProjectConfig {
  id: string;
  displayName: string;
  sdkProfileId: string;
  projectKind?: "uniapp" | "uniappx_vapor" | "uniappx_vdom" | "uniappx" | string;
  appId: string;
  appName: string;
  applicationId: string;
  dcloudAppkey: string;
  versionName: string;
  versionCode: number;
  autoIncrementVersionCode: boolean;
  minSdk: number;
  targetSdk: number;
  compileSdk: number;
  abiFilters: string[];
  darkMode: "light" | "dark" | "auto" | string;
  buildType: "release" | "debug" | "custom_base" | string;
  googlePlayCompliant: boolean;
  minifyEnabled: boolean;
  ignoreRuntimeVersionMismatch?: boolean;
  resourceSource: ResourceSource;
  icons: IconConfig;
  enabledRecipes: Record<string, EnabledRecipeState>;
  uts: UtsConfig;
  nativePlugins: NativePluginItem[];
  signing: SigningMetadata;
  outputDirOverride?: string | null;
  lastBuildAt?: string | null;
  lastBuildStatus?: string | null;
  lastApkPath?: string | null;
}

export interface ScannedProjectDraft {
  folderName: string;
  scannedDir: string;
  scannedFilesCount: number;
  manifestPath?: string | null;
  resourceType: string;
  projectKind?: "uniapp" | "uniappx_vapor" | "uniappx_vdom" | "uniappx" | string;
  appId: string;
  appName: string;
  applicationId: string;
  versionName: string;
  versionCode: number;
  abiFilters: string[];
  minSdk: number;
  targetSdk: number;
  resourceSource: ResourceSource;
  enabledRecipes: Record<string, EnabledRecipeState>;
  utsDetected: string[];
  nativePlugins: NativePluginItem[];
  iconPath: string;
  splashPath: string;
  splashIsNinePatch: boolean;
}

export interface RecipeField {
  key: string;
  label: string;
  fieldType: string;
  required: boolean;
  placeholder: string;
}

export interface ModuleRecipe {
  id: string;
  name: string;
  category: string;
  tagColor: string;
  description: string;
  fields: RecipeField[];
  sdkLibs: string[];
  gradle: {
    repositories: string[];
    dependencies: string[];
    manifestPlaceholders: Record<string, string>;
  };
  manifest: {
    permissions: string[];
    queriesPackages: string[];
    applicationSnippets: string[];
  };
  dcloudProperties: {
    features: { name: string; value: string }[];
    services: { name: string; value: string }[];
  };
  generatedSources: { targetSubpath: string; content: string }[];
}

export interface KeystoreInspectResult {
  keystorePath: string;
  keyAlias: string;
  aliases: string[];
  sha1: string;
  md5: string;
  sha256: string;
  validUntil: string;
  hasSavedSecret: boolean;
}

export interface MiseToolStatus {
  name: string;
  version: string;
  status: string;
  usedBy: string;
  installPath?: string | null;
}

export interface AndroidComponentStatus {
  id: string;
  label: string;
  status: string;
}

export interface DefenderExclusionStatus {
  supported: boolean;
  realtimeEnabled: boolean;
  excluded: boolean;
  targetDir: string;
  detail: string;
}

export interface EnvStatusReport {
  miseAvailable: boolean;
  misePath?: string | null;
  miseVersion: string;
  miseDataDir: string;
  miseTools: MiseToolStatus[];
  androidSdkDir: string;
  androidSdkValid: boolean;
  sdkmanagerPath?: string | null;
  androidComponents: AndroidComponentStatus[];
  hbuilderxCliValid: boolean;
  dcloudSdksCount: number;
  uniCompilerAvailable: boolean;
  uniCompilerSource: string;
  uniCompilerPath?: string | null;
  defenderStatus?: DefenderExclusionStatus | null;
}

export interface McpStatusInfo {
  enabled: boolean;
  running: boolean;
  port: number;
  url: string;
  toolsCount: number;
}

export interface McpToolMeta {
  group: string;
  name: string;
  desc: string;
}

export interface PreflightCheckItem {
  key: string;
  title: string;
  ok: boolean;
  level?: "ok" | "warning" | "error";
  detail: string;
  suggestion?: string | null;
  tab: string;
}

export interface PreflightReport {
  passed: boolean;
  hasWarnings?: boolean;
  items: PreflightCheckItem[];
}

export interface BuildLogEntry {
  ts: string;
  level: string;
  text: string;
}

export interface BuildDiagnosis {
  title: string;
  reason: string;
  suggestion: string;
}

export interface BuildArtifactResult {
  fileName: string;
  fullPath: string;
  sizeBytes: number;
  sizeHuman: string;
  version: string;
  buildType: string;
  durationMs: number;
  finishedAt: string;
}

export interface BuildStatusSnapshot {
  buildId: string;
  projectId: string;
  projectName: string;
  status: string;
  stageIndex: number;
  stageName: string;
  progress: number;
  resultApk?: BuildArtifactResult | null;
  diagnosis?: BuildDiagnosis | null;
  totalLogLines: number;
  triggerSource?: "ui" | "mcp" | string;
}

export interface BuildHistoryItem {
  id: string;
  projectId: string;
  projectName: string;
  version: string;
  buildType: string;
  status: string;
  duration: string;
  size: string;
  time: string;
  apkPath: string;
}

export interface DeleteHistoryResult {
  deletedRecords: number;
  deletedFiles: number;
  missingFiles: number;
  failedFiles: string[];
}

export interface AarInspectionResult {
  aarPath: string;
  fileName: string;
  packageName?: string | null;
  permissions: string[];
  candidateClasses: string[];
}

export interface ManifestAndroidConfig {
  manifestPath?: string | null;
  appName: string;
  appId: string;
  versionName: string;
  versionCode: number;
  description: string;
  minSdk: number;
  targetSdk: number;
  abiFilters: string[];
  schemes: string;
  screenOrientation: "portrait-primary" | "landscape-primary" | "auto" | string;
  ignoreVersion: boolean;
  splashAutoclose: boolean;
  splashWaiting: boolean;
  privacyPrompt: "template" | "custom" | "none" | string;
  permissions: string[];
  modules: string[];
}

export interface AppMetaInfo {
  appName: string;
  version: string;
  repository: string;
  updateEndpoint: string;
}

export interface UpdateCheckResult {
  currentVersion: string;
  hasUpdate: boolean;
  version?: string | null;
  body?: string | null;
  date?: string | null;
  endpoint: string;
}

export interface UpdateProgressPayload {
  phase: "downloading" | "installing" | "done" | string;
  downloaded: number;
  total?: number | null;
  percent?: number | null;
}
