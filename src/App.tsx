import React, {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Alert,
  Button,
  Checkbox,
  ConfigProvider,
  Dropdown,
  Empty,
  Input,
  Modal,
  Segmented,
  Select,
  Space,
  Spin,
  Tabs,
  Tag,
  Tooltip,
  Typography,
  message,
  notification,
} from "antd";
import type { MenuProps } from "antd";
import zhCN from "antd/locale/zh_CN";
import {
  ClearOutlined,
  CopyOutlined,
  DeleteOutlined,
  EllipsisOutlined,
  ExclamationCircleFilled,
  FolderAddOutlined,
  FolderOpenOutlined,
  LoadingOutlined,
  PlusOutlined,
  QuestionCircleOutlined,
  SearchOutlined,
  SettingOutlined,
  StopOutlined,
  ThunderboltOutlined,
} from "@ant-design/icons";
import { listen } from "@tauri-apps/api/event";
import { api, formatError } from "./api";
import type {
  BuildHistoryItem,
  BuildLogEntry,
  BuildStatusSnapshot,
  EnvStatusReport,
  GlobalSettings,
  McpStatusInfo,
  McpToolMeta,
  ModuleRecipe,
  PreflightReport,
  ProjectConfig,
} from "./types";
import { BuildPanel } from "./components/BuildPanel";
import { computeEnvMissingCount } from "./components/EnvSettingsSection";
import type { SettingsSectionKey } from "./components/SettingsModal";
import { OverviewTab } from "./components/OverviewTab";
import { ConfigTab } from "./components/ConfigTab";
import {
  appendBuildLogs,
  pruneBuildLogs,
} from "./stores/buildLogStore";
import {
  getProjectKindMeta,
  isUniAppXKind,
  matchesSdkKind,
} from "./utils/projectKind";

// 按需懒加载非首屏重组件，显著降低 WebView 首帧解析编译开销
const SettingsModal = lazy(() =>
  import("./components/SettingsModal").then((m) => ({
    default: m.SettingsModal,
  }))
);
const ImportProjectModal = lazy(() =>
  import("./components/ImportProjectModal").then((m) => ({
    default: m.ImportProjectModal,
  }))
);
const ManifestAndroidPanel = lazy(() =>
  import("./components/ManifestAndroidPanel").then((m) => ({
    default: m.ManifestAndroidPanel,
  }))
);

const { Title, Text } = Typography;

const THEME_CONFIG = {
  token: {
    colorPrimary: "#1677ff",
    borderRadius: 8,
  },
};

const DEFENDER_DISMISSED_KEY = "apk_builder_defender_dismissed_dirs";

function normalizeWinPathKey(p: string): string {
  const s = p.trim().replace(/\//g, "\\").toLowerCase();
  if (s.length > 3) {
    return s.replace(/\\+$/, "");
  }
  return s;
}

function readDismissedDefenderDirs(): string[] {
  try {
    const raw = localStorage.getItem(DEFENDER_DISMISSED_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed)
      ? parsed.filter((x): x is string => typeof x === "string")
      : [];
  } catch {
    return [];
  }
}

function mapPreflightTabToSection(tab?: string): string {
  switch (tab) {
    case "env":
      return "env";
    case "signing":
      return "sec-signing";
    case "plugins":
    case "recipes":
      return "sec-plugins";
    case "resource":
      return "sec-resource";
    default:
      return "sec-basic";
  }
}

function isProjectQuickReady(
  proj: ProjectConfig,
  settings: GlobalSettings | null
): boolean {
  const isUniAppX = isUniAppXKind(proj.projectKind);
  const matchedSdk = settings?.dcloudSdks.find(
    (s) => s.id === proj.sdkProfileId
  );
  const sdkMatches = Boolean(
    matchedSdk && matchesSdkKind(proj.projectKind, matchedSdk.sdkKind)
  );
  const hasIdentity = Boolean(
    (isUniAppX || proj.dcloudAppkey?.trim()) &&
      proj.applicationId?.includes(".") &&
      proj.appId?.startsWith("__UNI__")
  );
  const hasSigning = Boolean(
    proj.signing?.keystorePath &&
      proj.signing?.keyAlias &&
      proj.signing?.hasSavedSecret
  );
  return sdkMatches && hasIdentity && hasSigning;
}

export default function App() {
  const [settings, setSettings] = useState<GlobalSettings | null>(null);
  const [envStatus, setEnvStatus] = useState<EnvStatusReport | null>(null);
  const [mcpStatus, setMcpStatus] = useState<McpStatusInfo | null>(null);
  const [mcpCatalog, setMcpCatalog] = useState<McpToolMeta[]>([]);
  const [recipes, setRecipes] = useState<ModuleRecipe[]>([]);
  const [projects, setProjects] = useState<ProjectConfig[]>([]);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null);
  const [history, setHistory] = useState<BuildHistoryItem[]>([]);

  const [workspaceTab, setWorkspaceTab] = useState<string>("overview");
  const [searchText, setSearchText] = useState("");
  const [syncingManifest, setSyncingManifest] = useState(false);

  const [importModalOpen, setImportModalOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] =
    useState<SettingsSectionKey>("general");
  const [dismissedDefenderDirs, setDismissedDefenderDirs] = useState<string[]>(
    () => readDismissedDefenderDirs()
  );
  const [addingDefenderExcl, setAddingDefenderExcl] = useState(false);

  // 抑制本窗口自己保存操作引发的 app:state-synced 冗余全量重拉
  const selfSyncSuppressUntilRef = useRef<Record<string, number>>({});
  const markSelfWrite = useCallback((scope: string, windowMs = 900) => {
    selfSyncSuppressUntilRef.current[scope] = Date.now() + windowMs;
  }, []);

  const openSettings = useCallback(
    (section: SettingsSectionKey = "general") => {
      setSettingsSection(section);
      setSettingsOpen(true);
    },
    []
  );

  // 静默预检：仅失败或有版本提醒时弹窗
  const [preflightBlockModal, setPreflightBlockModal] =
    useState<PreflightReport | null>(null);
  const [checkingPreflight, setCheckingPreflight] = useState(false);

  // 按 projectId 隔离多项目构建快照（彻底支持并行构建不串台；日志流完全下沉至 buildLogStore，零顶层重渲染）
  const [buildSnapshotsByProject, setBuildSnapshotsByProject] = useState<
    Record<string, BuildStatusSnapshot>
  >({});
  const [dismissedBuildIds, setDismissedBuildIds] = useState<
    Record<string, true>
  >({});

  const activeProject = useMemo(
    () => projects.find((p) => p.id === activeProjectId) || projects[0] || null,
    [projects, activeProjectId]
  );

  const activeProjectRef = useRef<ProjectConfig | null>(activeProject);
  activeProjectRef.current = activeProject;
  const projectsRef = useRef<ProjectConfig[]>(projects);
  projectsRef.current = projects;
  const settingsRef = useRef<GlobalSettings | null>(settings);
  settingsRef.current = settings;
  const cleaningWorkspaceRef = useRef(false);

  const activeBuildSnapshot = useMemo(() => {
    if (!activeProject) return null;
    const snap = buildSnapshotsByProject[activeProject.id];
    if (!snap) return null;
    if (dismissedBuildIds[snap.buildId] && snap.status !== "running") {
      return null;
    }
    return snap;
  }, [activeProject, buildSnapshotsByProject, dismissedBuildIds]);

  const refreshProjects = useCallback(async (selectId?: string) => {
    const list = await api.listProjects();
    setProjects(list);
    if (selectId) {
      setActiveProjectId(selectId);
    } else {
      setActiveProjectId((prev) =>
        prev && list.some((p) => p.id === prev) ? prev : list[0]?.id ?? null
      );
    }
  }, []);

  const refreshEnvStatusOnly = useCallback(async () => {
    const e = await api.checkEnvStatus();
    setEnvStatus(e);
  }, []);

  const refreshEnvAndSettings = useCallback(async () => {
    const [s, m] = await Promise.all([api.getSettings(), api.getMcpStatus()]);
    setSettings(s);
    setMcpStatus(m);
    const e = await api.checkEnvStatus();
    setEnvStatus(e);
  }, []);

  const refreshHistory = useCallback(async () => {
    const h = await api.getHistory();
    setHistory(h);
  }, []);

  const refreshRecipes = useCallback(async () => {
    const r = await api.listRecipes();
    setRecipes(r);
  }, []);

  // 首帧挂载后立即通知后端展示窗口（不用 rAF，避免 WebView2 对隐藏窗口暂停 rAF）
  useEffect(() => {
    const timer = setTimeout(() => {
      api.windowReady().catch(() => {});
    }, 0);
    return () => clearTimeout(timer);
  }, []);

  // 初始化加载：轻量核心状态并发秒返立即可交互，环境巡检独立后台加载不阻塞首屏
  useEffect(() => {
    (async () => {
      try {
        await Promise.all([
          api.getSettings().then(setSettings),
          api.getMcpStatus().then(setMcpStatus),
          refreshProjects(),
          refreshRecipes(),
          refreshHistory(),
          api.listMcpCatalog().then(setMcpCatalog),
          api.listBuildSnapshots().then((snaps) => {
            if (!snaps || snaps.length === 0) return;
            const byProj: Record<string, BuildStatusSnapshot> = {};
            for (const s of snaps) {
              if (!byProj[s.projectId]) {
                byProj[s.projectId] = s;
              }
            }
            setBuildSnapshotsByProject(byProj);
          }),
        ]);
      } catch (err) {
        message.error(formatError(err));
      }
    })();

    // 环境状态后台静默探测，不阻塞 settings 与项目列表渲染
    refreshEnvStatusOnly().catch(() => {});
  }, [refreshEnvStatusOnly, refreshHistory, refreshProjects, refreshRecipes]);

  // 订阅后端事件（含 MCP 外部同步、批量日志流、并行构建状态更新）
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const syncTimers: Record<string, ReturnType<typeof setTimeout>> = {};

    const register = async <T,>(
      event: string,
      handler: (ev: { payload: T }) => void
    ) => {
      const unlisten = await listen<T>(event, handler);
      if (disposed) {
        unlisten();
      } else {
        unlisteners.push(unlisten);
      }
    };

    const scheduleDebouncedSync = (scope: string, task: () => void) => {
      const suppressUntil = selfSyncSuppressUntilRef.current[scope] || 0;
      if (Date.now() < suppressUntil) {
        return;
      }
      if (syncTimers[scope]) clearTimeout(syncTimers[scope]);
      syncTimers[scope] = setTimeout(() => {
        delete syncTimers[scope];
        if (!disposed) task();
      }, 150);
    };

    (async () => {
      await register<{ scope: string; entityId?: string }>(
        "app:state-synced",
        (ev) => {
          const scope = ev.payload.scope;
          if (scope === "settings" || scope === "env") {
            scheduleDebouncedSync("settings", () => {
              refreshEnvAndSettings().catch(() => {});
            });
          } else if (scope === "projects") {
            scheduleDebouncedSync("projects", () => {
              refreshProjects().catch(() => {});
            });
          } else if (scope === "recipes") {
            scheduleDebouncedSync("recipes", () => {
              refreshRecipes().catch(() => {});
            });
          } else if (scope === "history") {
            scheduleDebouncedSync("history", () => {
              refreshHistory().catch(() => {});
            });
          }
        }
      );

      await register<{
        snapshot: BuildStatusSnapshot;
        source?: string;
      }>("build:started", (ev) => {
        const snap = ev.payload.snapshot;
        const source = ev.payload.source || snap.triggerSource;
        setBuildSnapshotsByProject((prev) => {
          const existing = prev[snap.projectId];
          // 避免覆盖已推进到后续阶段的同一 buildId 快照
          if (existing && existing.buildId === snap.buildId) {
            return prev;
          }
          return { ...prev, [snap.projectId]: snap };
        });
        setDismissedBuildIds((prev) => {
          if (!prev[snap.buildId]) return prev;
          const copy = { ...prev };
          delete copy[snap.buildId];
          return copy;
        });
        if (source === "mcp") {
          if (projectsRef.current.some((p) => p.id === snap.projectId)) {
            setActiveProjectId(snap.projectId);
          } else {
            refreshProjects(snap.projectId).catch(() => {});
          }
          requestAnimationFrame(() => {
            document
              .querySelector(".workspace-body")
              ?.scrollTo({ top: 0, behavior: "smooth" });
          });
          notification.info({
            message: "AI 已派发打包任务",
            description: `${snap.projectName} · 已通过 MCP 启动构建`,
          });
        }
      });

      await register<{
        buildId: string;
        projectId?: string;
        stageIndex: number;
        stageName: string;
        progress: number;
      }>("build:stage-changed", (ev) => {
        const { buildId, projectId, stageIndex, stageName, progress } =
          ev.payload;
        setBuildSnapshotsByProject((prev) => {
          const targetProjId =
            projectId ||
            Object.keys(prev).find((pid) => prev[pid]?.buildId === buildId);
          if (!targetProjId) return prev;
          const existing = prev[targetProjId];
          if (!existing || existing.buildId !== buildId) {
            const matchedProject = projectsRef.current.find(
              (p) => p.id === targetProjId
            );
            return {
              ...prev,
              [targetProjId]: {
                buildId,
                projectId: targetProjId,
                projectName: matchedProject?.displayName || targetProjId,
                status: "running",
                stageIndex,
                stageName,
                progress,
                totalLogLines: 0,
              },
            };
          }
          return {
            ...prev,
            [targetProjId]: {
              ...existing,
              status: "running",
              stageIndex,
              stageName,
              progress,
            },
          };
        });
      });

      // 批量日志事件直通外部 buildLogStore，完全绕开 App.tsx 的 React state，实现 0 顶层重渲染
      await register<{
        buildId: string;
        projectId?: string;
        entries: BuildLogEntry[];
      }>("build:logs-batch", (ev) => {
        appendBuildLogs(ev.payload.buildId, ev.payload.entries);
      });

      // 兼容单行日志事件
      await register<{ buildId: string; entry: BuildLogEntry }>(
        "build:log",
        (ev) => {
          appendBuildLogs(ev.payload.buildId, [ev.payload.entry]);
        }
      );

      await register<{ snapshot: BuildStatusSnapshot }>(
        "build:finished",
        (ev) => {
          const snap = ev.payload.snapshot;
          setBuildSnapshotsByProject((prev) => {
            const next = { ...prev, [snap.projectId]: snap };
            pruneBuildLogs(new Set(Object.values(next).map((s) => s.buildId)));
            return next;
          });
          setDismissedBuildIds((prev) => {
            if (!prev[snap.buildId]) return prev;
            const copy = { ...prev };
            delete copy[snap.buildId];
            return copy;
          });
          refreshHistory().catch(() => {});
          refreshProjects().catch(() => {});
          if (snap.status === "success" && snap.resultApk) {
            notification.success({
              message: "APK 打包完成",
              description: `${snap.projectName} · ${snap.resultApk.fileName}`,
            });
          } else if (snap.status === "failed") {
            notification.error({
              message: "构建失败",
              description: snap.diagnosis?.title || "请查看构建日志排查错误",
            });
          }
        }
      );
    })();

    return () => {
      disposed = true;
      Object.values(syncTimers).forEach((t) => clearTimeout(t));
      unlisteners.forEach((fn) => fn());
    };
  }, [refreshEnvAndSettings, refreshHistory, refreshProjects, refreshRecipes]);

  const patchProject = useCallback((partial: Partial<ProjectConfig>) => {
    const cur = activeProjectRef.current;
    if (!cur) return;
    setProjects((prev) =>
      prev.map((p) => (p.id === cur.id ? { ...p, ...partial } : p))
    );
  }, []);

  const saveProjectImmediate = useCallback(
    async (proj: ProjectConfig) => {
      markSelfWrite("projects");
      const saved = await api.saveProject(proj);
      setProjects((prev) => prev.map((p) => (p.id === saved.id ? saved : p)));
      return saved;
    },
    [markSelfWrite]
  );

  const patchAndSaveProject = useCallback(
    async (partial: Partial<ProjectConfig>) => {
      const cur = activeProjectRef.current;
      if (!cur) return;
      const merged = { ...cur, ...partial };
      setProjects((prev) =>
        prev.map((p) => (p.id === merged.id ? merged : p))
      );
      try {
        await saveProjectImmediate(merged);
      } catch (err) {
        message.error(formatError(err));
      }
    },
    [saveProjectImmediate]
  );

  const handleSyncManifest = useCallback(async () => {
    const cur = activeProjectRef.current;
    if (!cur || syncingManifest) return;
    setSyncingManifest(true);
    try {
      markSelfWrite("projects");
      await api.saveProject(cur);
      const draft = await api.inspectProjectResource(cur.id);
      const shouldFillPkg =
        !cur.applicationId.trim() ||
        cur.applicationId.trim().startsWith("com.corp.");
      const nextProjectKind =
        draft.projectKind || cur.projectKind || "uniapp";
      const allSdks = settingsRef.current?.dcloudSdks || [];
      const currentSdk = allSdks.find((s) => s.id === cur.sdkProfileId);
      const keepCurrentSdk =
        currentSdk && matchesSdkKind(nextProjectKind, currentSdk.sdkKind);
      const fallbackSdk = keepCurrentSdk
        ? currentSdk
        : allSdks.find((s) => matchesSdkKind(nextProjectKind, s.sdkKind));

      const nextProj: ProjectConfig = {
        ...cur,
        projectKind: nextProjectKind,
        sdkProfileId: keepCurrentSdk
          ? cur.sdkProfileId
          : fallbackSdk?.id || "",
        ...(fallbackSdk && !keepCurrentSdk
          ? { compileSdk: fallbackSdk.defaultCompileSdk || cur.compileSdk }
          : {}),
        appId: draft.appId,
        appName: draft.appName,
        ...(shouldFillPkg && draft.applicationId
          ? { applicationId: draft.applicationId }
          : {}),
        versionName: draft.versionName,
        versionCode: draft.versionCode,
        minSdk: draft.minSdk,
        targetSdk: draft.targetSdk,
        abiFilters:
          draft.abiFilters && draft.abiFilters.length > 0
            ? draft.abiFilters
            : cur.abiFilters,
        uts: { ...cur.uts, detectedModules: draft.utsDetected },
      };
      const saved = await saveProjectImmediate(nextProj);
      message.success(
        `已从 manifest.json 同步：${saved.appName} (${saved.appId}) · v${saved.versionName} (${saved.versionCode})`
      );
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setSyncingManifest(false);
    }
  }, [markSelfWrite, saveProjectImmediate, syncingManifest]);

  const startBuildNow = useCallback(async (projectId: string) => {
    setPreflightBlockModal(null);
    try {
      const snap = await api.startBuild(projectId);
      setBuildSnapshotsByProject((prev) => {
        if (prev[snap.projectId]?.buildId === snap.buildId) {
          return prev;
        }
        return { ...prev, [snap.projectId]: snap };
      });
      setDismissedBuildIds((prev) => {
        if (!prev[snap.buildId]) return prev;
        const copy = { ...prev };
        delete copy[snap.buildId];
        return copy;
      });
    } catch (err) {
      message.error(formatError(err));
    }
  }, []);

  // 静默预检触发打包：全绿无提醒时直接开打，发现错误或提醒时弹窗
  const handleTriggerBuild = useCallback(async () => {
    const cur = activeProjectRef.current;
    if (!cur || checkingPreflight) return;
    setCheckingPreflight(true);
    try {
      await saveProjectImmediate(cur);
      const report = await api.preflightCheck(cur.id);
      if (!report.passed || report.hasWarnings) {
        setPreflightBlockModal(report);
        return;
      }
      await startBuildNow(cur.id);
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setCheckingPreflight(false);
    }
  }, [checkingPreflight, saveProjectImmediate, startBuildNow]);

  const handleCancelBuild = useCallback(async (buildId?: string) => {
    try {
      await api.cancelBuild(buildId);
      message.warning("已请求中止构建并清理子进程树");
    } catch (err) {
      message.error(formatError(err));
    }
  }, []);

  const jumpToConfigSection = useCallback(
    (sectionId: string) => {
      if (sectionId === "env") {
        openSettings("env");
        return;
      }
      setWorkspaceTab("config");
      setTimeout(() => {
        const el = document.getElementById(sectionId);
        if (el) el.scrollIntoView({ behavior: "smooth", block: "start" });
      }, 80);
    },
    [openSettings]
  );

  const handleCloseBuildPanel = useCallback(() => {
    if (!activeBuildSnapshot) return;
    setDismissedBuildIds((prev) => ({
      ...prev,
      [activeBuildSnapshot.buildId]: true,
    }));
  }, [activeBuildSnapshot]);

  const handleOpenNetworkSettings = useCallback(() => {
    openSettings("network");
  }, [openSettings]);

  const handleCleanActiveWorkspace = useCallback(async () => {
    const cur = activeProjectRef.current;
    if (!cur || cleaningWorkspaceRef.current) return;
    cleaningWorkspaceRef.current = true;
    const msgKey = "clean-workspace";
    message.loading({
      key: msgKey,
      content: "正在停止 Gradle 守护进程并清理工作区缓存...",
      duration: 0,
    });
    try {
      await api.cleanWorkspace(cur.id);
      message.success({
        key: msgKey,
        content: "已清理当前项目的 Gradle 工作区缓存",
      });
    } catch (err) {
      message.error({
        key: msgKey,
        content: formatError(err),
        duration: 6,
      });
    } finally {
      cleaningWorkspaceRef.current = false;
    }
  }, []);

  const handleSaveProjectProp = useCallback(
    async (proj: ProjectConfig) => {
      await saveProjectImmediate(proj);
    },
    [saveProjectImmediate]
  );

  const handleReloadRecipes = useCallback(async () => {
    markSelfWrite("recipes");
    const list = await api.reloadRecipes();
    setRecipes(list);
  }, [markSelfWrite]);

  const handleGoManifestTab = useCallback(() => {
    setWorkspaceTab("manifest");
  }, []);

  const defenderStatus = envStatus?.defenderStatus ?? null;
  const showDefenderBanner = Boolean(
    defenderStatus?.supported &&
      defenderStatus.realtimeEnabled &&
      !defenderStatus.excluded &&
      !dismissedDefenderDirs.includes(
        normalizeWinPathKey(defenderStatus.targetDir)
      )
  );

  const handleQuickAddDefenderExclusion = useCallback(async () => {
    setAddingDefenderExcl(true);
    try {
      const res = await api.addDefenderExclusion();
      await refreshEnvStatusOnly();
      if (res.excluded) {
        message.success(
          "已将缓存目录加入 Windows Defender 排除列表，首次构建将显著提速"
        );
      }
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setAddingDefenderExcl(false);
    }
  }, [refreshEnvStatusOnly]);

  const handleDismissDefenderBanner = useCallback(() => {
    const key = normalizeWinPathKey(defenderStatus?.targetDir || "");
    if (!key) return;
    setDismissedDefenderDirs((prev) => {
      if (prev.includes(key)) return prev;
      const next = [...prev, key];
      try {
        localStorage.setItem(DEFENDER_DISMISSED_KEY, JSON.stringify(next));
      } catch {
        // 忽略存储配额异常
      }
      return next;
    });
  }, [defenderStatus?.targetDir]);

  const envMissingCount = useMemo(
    () => computeEnvMissingCount(envStatus, settings),
    [envStatus, settings]
  );

  const compatibleSdks = useMemo(() => {
    const list = settings?.dcloudSdks || [];
    if (!activeProject) return list;
    return list.filter((s) =>
      matchesSdkKind(activeProject.projectKind, s.sdkKind)
    );
  }, [settings?.dcloudSdks, activeProject]);

  const activeKindMeta = useMemo(
    () => getProjectKindMeta(activeProject?.projectKind),
    [activeProject?.projectKind]
  );

  const filteredProjects = useMemo(() => {
    const kw = searchText.trim().toLowerCase();
    if (!kw) return projects;
    return projects.filter(
      (p) =>
        p.displayName.toLowerCase().includes(kw) ||
        p.applicationId.toLowerCase().includes(kw)
    );
  }, [projects, searchText]);

  const isActiveProjectRunning = activeBuildSnapshot?.status === "running";

  const moreMenuItems: MenuProps["items"] = useMemo(
    () => [
      {
        key: "dup",
        icon: <CopyOutlined />,
        label: "复制项目配置",
        onClick: async () => {
          const cur = activeProjectRef.current;
          if (!cur) return;
          try {
            markSelfWrite("projects");
            const dup = await api.duplicateProject(cur.id);
            await refreshProjects(dup.id);
            message.success("已复制项目");
          } catch (err) {
            message.error(formatError(err));
          }
        },
      },
      {
        key: "relocate",
        icon: <FolderOpenOutlined />,
        label: "重新定位源码目录",
        onClick: async () => {
          const cur = activeProjectRef.current;
          if (!cur) return;
          try {
            const dir = await api.pickDirectory("选择迁移后的本地项目源码目录");
            if (!dir) return;
            markSelfWrite("projects");
            const updated = await api.relocateProjectDirectory(cur.id, dir);
            setProjects((prev) =>
              prev.map((p) => (p.id === updated.id ? updated : p))
            );
            message.success("已重新绑定源码目录");
          } catch (err) {
            message.error(formatError(err));
          }
        },
      },
      {
        key: "clean",
        icon: <ClearOutlined />,
        label: "清理 Gradle 工作区缓存",
        onClick: handleCleanActiveWorkspace,
      },
      { type: "divider" },
      {
        key: "del",
        danger: true,
        icon: <DeleteOutlined />,
        label: "删除项目",
        onClick: () => {
          const cur = activeProjectRef.current;
          if (!cur) return;
          Modal.confirm({
            title: `确定删除「${cur.displayName}」？`,
            content: "仅删除打包配置与缓存工作区，不会影响本地源码目录。",
            okText: "删除",
            okButtonProps: { danger: true },
            cancelText: "取消",
            onOk: async () => {
              try {
                markSelfWrite("projects");
                await api.deleteProject(cur.id);
                await refreshProjects();
                message.success("已删除项目");
              } catch (err) {
                message.error(formatError(err));
              }
            },
          });
        },
      },
    ],
    [handleCleanActiveWorkspace, markSelfWrite, refreshProjects]
  );

  const defenderBanner =
    showDefenderBanner && defenderStatus ? (
      <Alert
        type="warning"
        showIcon
        style={{ marginBottom: 14, borderRadius: 10 }}
        message={`Windows Defender 正在实时扫描缓存目录（${defenderStatus.targetDir}），会导致首次编译变慢 1~2 倍`}
        action={
          <Space size={6}>
            <Button
              size="small"
              type="primary"
              icon={<ThunderboltOutlined />}
              loading={addingDefenderExcl}
              onClick={handleQuickAddDefenderExclusion}
            >
              一键自动排除
            </Button>
            <Button
              size="small"
              type="text"
              onClick={handleDismissDefenderBanner}
            >
              不再提示
            </Button>
          </Space>
        }
      />
    ) : null;

  return (
    <ConfigProvider locale={zhCN} theme={THEME_CONFIG}>
      <div className="app-shell">
        {/* ==================== 左侧窄栏：项目列表 + 环境/设置入口 ==================== */}
        <aside className="app-sidebar">
          <div className="sidebar-brand">
            <Text strong style={{ fontSize: 13.5, color: "#334155" }}>
              项目 ({projects.length})
            </Text>
            <Tooltip title="导入本地 uni-app 项目">
              <Button
                type="primary"
                size="small"
                icon={<PlusOutlined />}
                onClick={() => setImportModalOpen(true)}
              >
                导入
              </Button>
            </Tooltip>
          </div>

          <div className="sidebar-projects">
            {projects.length > 4 && (
              <Input
                size="small"
                allowClear
                placeholder="筛选项目..."
                prefix={<SearchOutlined style={{ color: "#94a3b8" }} />}
                value={searchText}
                onChange={(e) => setSearchText(e.target.value)}
                style={{ marginBottom: 10 }}
              />
            )}

            {filteredProjects.length === 0 ? (
              <div style={{ padding: "32px 12px", textAlign: "center" }}>
                <Text
                  type="secondary"
                  style={{ fontSize: 12.5, display: "block", marginBottom: 12 }}
                >
                  暂无打包项目
                </Text>
                <Button
                  size="small"
                  type="primary"
                  ghost
                  icon={<FolderAddOutlined />}
                  onClick={() => setImportModalOpen(true)}
                >
                  导入本地目录
                </Button>
              </div>
            ) : (
              filteredProjects.map((proj) => {
                const isActive = activeProject && proj.id === activeProject.id;
                const projBuild = buildSnapshotsByProject[proj.id];
                const isProjBuilding = projBuild?.status === "running";
                const ready = isProjectQuickReady(proj, settings);
                return (
                  <div
                    key={proj.id}
                    className={`proj-item ${isActive ? "active" : ""}`}
                    onClick={() => setActiveProjectId(proj.id)}
                  >
                    <div className="proj-avatar">
                      {(proj.appName || proj.displayName || "A").slice(0, 1)}
                    </div>
                    <div className="proj-meta">
                      <div className="proj-name">{proj.displayName}</div>
                      <div className="proj-sub">
                        <span
                          className={`status-dot ${
                            isProjBuilding ? "pulse" : ""
                          }`}
                          style={{
                            background: isProjBuilding
                              ? "#1677ff"
                              : !ready
                              ? "#faad14"
                              : "#52c41a",
                          }}
                        />
                        <span className="mono">v{proj.versionName}</span>
                        <span>·</span>
                        <span>
                          {proj.buildType === "custom_base"
                            ? "基座"
                            : proj.buildType === "debug"
                            ? "Debug"
                            : "正式"}
                        </span>
                      </div>
                    </div>
                    {isProjBuilding && (
                      <Tooltip
                        title={`正在构建 (${projBuild?.progress || 0}%)`}
                      >
                        <LoadingOutlined
                          spin
                          style={{
                            color: "#1677ff",
                            fontSize: 15,
                            flexShrink: 0,
                          }}
                        />
                      </Tooltip>
                    )}
                  </div>
                );
              })
            )}
          </div>

          {/* 底部固定轻入口：系统设置 */}
          <div className="sidebar-footer">
            <div
              className="footer-entry"
              onClick={() => openSettings("general")}
            >
              <Space size={8}>
                <SettingOutlined style={{ color: "#64748b" }} />
                <span>系统设置</span>
              </Space>
              <Space size={6}>
                {envMissingCount > 0 && (
                  <Tooltip title={`编译环境缺 ${envMissingCount} 项，点击前往补齐`}>
                    <span
                      className="status-dot"
                      style={{ background: "#faad14" }}
                      onClick={(e) => {
                        e.stopPropagation();
                        openSettings("env");
                      }}
                    />
                  </Tooltip>
                )}
                {mcpStatus?.running && (
                  <Tooltip title={`MCP 运行中 (${mcpStatus.url})`}>
                    <Tag
                      color="green"
                      style={{
                        margin: 0,
                        fontSize: 11,
                        lineHeight: "18px",
                        padding: "0 6px",
                      }}
                      onClick={(e) => {
                        e.stopPropagation();
                        openSettings("mcp");
                      }}
                    >
                      MCP
                    </Tag>
                  </Tooltip>
                )}
              </Space>
            </div>
          </div>
        </aside>

        {/* ==================== 右侧主工作区 ==================== */}
        <main className="app-main">
          {!activeProject ? (
            <div
              style={{
                flex: 1,
                display: "flex",
                flexDirection: "column",
                padding: "16px 24px 0",
              }}
            >
              {defenderBanner}
              <div
                style={{
                  flex: 1,
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <Empty description="从本地导入一个 uni-app 项目即可开始离线打包">
                  <Button
                    type="primary"
                    icon={<FolderAddOutlined />}
                    onClick={() => setImportModalOpen(true)}
                  >
                    选择本地目录导入项目
                  </Button>
                </Empty>
              </div>
            </div>
          ) : (
            <>
              {/* 顶部聚焦发版头 */}
              <header className="workspace-header">
                <div className="workspace-header-inner">
                  <div className="workspace-title-row">
                    <Space size={10} wrap>
                      <Title level={4} style={{ margin: 0 }}>
                        {activeProject.displayName}
                      </Title>
                      <Tag color={activeKindMeta.color} style={{ margin: 0 }}>
                        {activeKindMeta.label}
                      </Tag>
                      <Space size={6}>
                        <Select
                          size="small"
                          variant="filled"
                          popupMatchSelectWidth={false}
                          style={{ minWidth: 180 }}
                          placeholder={activeKindMeta.sdkPlaceholder}
                          notFoundContent={activeKindMeta.sdkNotFound}
                          value={
                            compatibleSdks.some(
                              (s) => s.id === activeProject.sdkProfileId
                            )
                              ? activeProject.sdkProfileId
                              : undefined
                          }
                          onChange={(val) => {
                            const s = compatibleSdks.find((x) => x.id === val);
                            patchAndSaveProject({
                              sdkProfileId: val,
                              compileSdk:
                                s?.defaultCompileSdk ||
                                activeProject.compileSdk,
                            });
                          }}
                          options={compatibleSdks.map((s) => ({
                            value: s.id,
                            label: s.label,
                          }))}
                        />
                        <Tooltip title={activeKindMeta.sdkTooltip}>
                          <span
                            style={{
                              color: "#94a3b8",
                              cursor: "help",
                              display: "inline-flex",
                              alignItems: "center",
                            }}
                          >
                            <QuestionCircleOutlined style={{ fontSize: 13 }} />
                          </span>
                        </Tooltip>
                      </Space>
                    </Space>

                    <Space size={8}>
                      <Dropdown
                        menu={{ items: moreMenuItems }}
                        trigger={["click"]}
                      >
                        <Button icon={<EllipsisOutlined />} />
                      </Dropdown>
                      {isActiveProjectRunning ? (
                        <Button
                          danger
                          icon={<StopOutlined />}
                          onClick={() =>
                            handleCancelBuild(activeBuildSnapshot?.buildId)
                          }
                        >
                          停止构建
                        </Button>
                      ) : (
                        <Button
                          type="primary"
                          loading={checkingPreflight}
                          icon={<ThunderboltOutlined />}
                          onClick={handleTriggerBuild}
                        >
                          开始打包
                        </Button>
                      )}
                    </Space>
                  </div>

                  {/* 日常高频发版条 */}
                  <div className="workspace-action-bar">
                    <Space size={14} wrap>
                      <Segmented
                        size="small"
                        value={activeProject.buildType}
                        onChange={(v) =>
                          patchAndSaveProject({ buildType: String(v) })
                        }
                        options={[
                          { label: "正式包", value: "release" },
                          { label: "自定义基座", value: "custom_base" },
                          { label: "Debug", value: "debug" },
                        ]}
                      />
                      <Text
                        type="secondary"
                        className="mono"
                        style={{ fontSize: 13 }}
                      >
                        v{activeProject.versionName}
                      </Text>
                    </Space>
                  </div>

                  {/* 固定在顶部的 Tab 栏 */}
                  <Tabs
                    className="workspace-tabs"
                    activeKey={workspaceTab}
                    onChange={setWorkspaceTab}
                    items={[
                      { key: "overview", label: "概览与记录" },
                      { key: "config", label: "项目配置" },
                      { key: "manifest", label: "manifest.json" },
                    ]}
                  />
                </div>
              </header>

              {/* 主滚动区 */}
              <div className="workspace-body">
                <div className="workspace-inner">
                  {defenderBanner}

                  {/* 按项目隔离、零顶层日志重渲染的构建面板 */}
                  <BuildPanel
                    snapshot={activeBuildSnapshot}
                    onClose={handleCloseBuildPanel}
                    onCancelBuild={handleCancelBuild}
                    onOpenSettings={handleOpenNetworkSettings}
                    onCleanWorkspace={handleCleanActiveWorkspace}
                  />

                  {workspaceTab === "overview" && (
                    <OverviewTab
                      project={activeProject}
                      recipes={recipes}
                      history={history}
                      syncingManifest={syncingManifest}
                      onSyncManifest={handleSyncManifest}
                      onJumpToConfigSection={jumpToConfigSection}
                      onHistoryChanged={refreshHistory}
                    />
                  )}

                  {workspaceTab === "config" && settings && (
                    <ConfigTab
                      project={activeProject}
                      settings={settings}
                      recipes={recipes}
                      syncingManifest={syncingManifest}
                      onPatchProject={patchProject}
                      onSaveProject={handleSaveProjectProp}
                      onSyncManifest={handleSyncManifest}
                      onReloadRecipes={handleReloadRecipes}
                      onGoManifestTab={handleGoManifestTab}
                    />
                  )}

                  {workspaceTab === "manifest" && (
                    <Suspense
                      fallback={
                        <div style={{ padding: 48, textAlign: "center" }}>
                          <Spin />
                        </div>
                      }
                    >
                      <ManifestAndroidPanel
                        key={activeProject.id}
                        project={activeProject}
                        onProjectUpdated={(saved) =>
                          setProjects((prev) =>
                            prev.map((p) => (p.id === saved.id ? saved : p))
                          )
                        }
                      />
                    </Suspense>
                  )}
                </div>
              </div>
            </>
          )}
        </main>
      </div>

      {/* ==================== 懒加载弹窗 ==================== */}
      {settings && settingsOpen && (
        <Suspense fallback={null}>
          <SettingsModal
            open={settingsOpen}
            initialSection={settingsSection}
            onClose={() => setSettingsOpen(false)}
            settings={settings}
            envStatus={envStatus}
            envMissingCount={envMissingCount}
            mcpStatus={mcpStatus}
            mcpCatalog={mcpCatalog}
            activeProject={activeProject}
            onRefreshEnv={refreshEnvAndSettings}
            onSaveSettings={async (next) => {
              markSelfWrite("settings");
              const saved = await api.saveSettings(next);
              setSettings(saved);
              const [e, m] = await Promise.all([
                api.checkEnvStatus(),
                api.getMcpStatus(),
              ]);
              setEnvStatus(e);
              setMcpStatus(m);
            }}
            onToggleMcp={async (enabled, port) => {
              markSelfWrite("settings");
              const st = await api.toggleMcpService(enabled, port);
              setMcpStatus(st);
              setSettings(await api.getSettings());
            }}
          />
        </Suspense>
      )}

      {importModalOpen && (
        <Suspense fallback={null}>
          <ImportProjectModal
            open={importModalOpen}
            onClose={() => setImportModalOpen(false)}
            sdkProfiles={settings?.dcloudSdks || []}
            onCreated={(saved) => {
              setProjects((prev) => [saved, ...prev]);
              setActiveProjectId(saved.id);
              setWorkspaceTab("config");
            }}
          />
        </Suspense>
      )}

      {/* 静默预检：仅发现阻塞项或版本不对齐提醒时弹窗 */}
      <Modal
        title={
          <Space>
            <ExclamationCircleFilled
              style={{
                color:
                  preflightBlockModal && !preflightBlockModal.passed
                    ? "#ff4d4f"
                    : "#faad14",
              }}
            />
            <span>
              {preflightBlockModal && !preflightBlockModal.passed
                ? `打包前还差 ${
                    preflightBlockModal.items.filter((i) => !i.ok).length
                  } 项必填配置`
                : "打包前版本对齐提醒（可忽略）"}
            </span>
          </Space>
        }
        open={Boolean(preflightBlockModal)}
        onCancel={() => setPreflightBlockModal(null)}
        width={580}
        footer={[
          <Button key="close" onClick={() => setPreflightBlockModal(null)}>
            关闭
          </Button>,
          preflightBlockModal?.passed && (
            <Button
              key="ignore-start"
              type="primary"
              icon={<ThunderboltOutlined />}
              onClick={() => {
                if (activeProject) startBuildNow(activeProject.id);
              }}
            >
              忽略提醒，继续打包
            </Button>
          ),
        ]}
      >
        <Space direction="vertical" style={{ width: "100%" }} size={10}>
          {(preflightBlockModal?.items || [])
            .filter((i) => !i.ok || i.level === "warning")
            .map((item) => {
              const isWarn = item.ok && item.level === "warning";
              return (
                <div
                  key={item.key}
                  style={{
                    padding: "10px 12px",
                    borderRadius: 8,
                    border: `1px solid ${isWarn ? "#ffe58f" : "#ffccc7"}`,
                    background: isWarn ? "#fffbe6" : "#fff2f0",
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "flex-start",
                      gap: 12,
                    }}
                  >
                    <div>
                      <Space size={6}>
                        <Text strong>{item.title}</Text>
                        {isWarn && (
                          <Tag
                            color="warning"
                            style={{ margin: 0, fontSize: 11 }}
                          >
                            可忽略
                          </Tag>
                        )}
                      </Space>
                      <div
                        style={{
                          fontSize: 12,
                          color: "#475569",
                          marginTop: 3,
                        }}
                      >
                        {item.detail}
                      </div>
                    </div>
                    <Button
                      size="small"
                      type="primary"
                      ghost
                      onClick={() => {
                        setPreflightBlockModal(null);
                        jumpToConfigSection(mapPreflightTabToSection(item.tab));
                      }}
                    >
                      {isWarn ? "检查 SDK" : "去修复"}
                    </Button>
                  </div>
                  {item.suggestion && (
                    <div
                      style={{
                        marginTop: 8,
                        padding: "8px 10px",
                        borderRadius: 6,
                        background: "rgba(255,255,255,0.8)",
                        border: "1px dashed #ffd591",
                        fontSize: 12,
                        lineHeight: 1.6,
                        color: "#475569",
                        whiteSpace: "pre-line",
                      }}
                    >
                      {item.suggestion}
                    </div>
                  )}
                  {isWarn && item.key === "runtime_version" && activeProject && (
                    <div style={{ marginTop: 8 }}>
                      <Checkbox
                        checked={Boolean(
                          activeProject.ignoreRuntimeVersionMismatch
                        )}
                        onChange={async (e) => {
                          const checked = e.target.checked;
                          const updated = {
                            ...activeProject,
                            ignoreRuntimeVersionMismatch: checked,
                          };
                          try {
                            const saved = await saveProjectImmediate(updated);
                            const refreshed = await api.preflightCheck(
                              saved.id
                            );
                            setPreflightBlockModal(refreshed);
                            message.success(
                              checked
                                ? "已开启：打包时自动向产物写入 ignoreVersion: true"
                                : "已关闭自动写入 ignoreVersion"
                            );
                          } catch (err) {
                            message.error(formatError(err));
                          }
                        }}
                      >
                        <Text style={{ fontSize: 12 }}>
                          打包时自动向产物写入{" "}
                          <Text code style={{ fontSize: 11.5 }}>
                            ignoreVersion: true
                          </Text>
                          （消除手机端提示弹窗）
                        </Text>
                      </Checkbox>
                    </div>
                  )}
                </div>
              );
            })}
        </Space>
      </Modal>
    </ConfigProvider>
  );
}
