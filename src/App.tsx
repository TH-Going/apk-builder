import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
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
  Tabs,
  Tag,
  Tooltip,
  Typography,
  message,
  notification,
} from "antd";
import type { MenuProps } from "antd";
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
import {
  SettingsModal,
  type SettingsSectionKey,
} from "./components/SettingsModal";
import { ImportProjectModal } from "./components/ImportProjectModal";
import { OverviewTab } from "./components/OverviewTab";
import { ConfigTab } from "./components/ConfigTab";
import { ManifestAndroidPanel } from "./components/ManifestAndroidPanel";
import {
  getProjectKindMeta,
  isUniAppXKind,
  matchesSdkKind,
} from "./utils/projectKind";

const { Title, Text } = Typography;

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

  // 构建状态（内嵌在工作区顶部）
  const [buildSnapshot, setBuildSnapshot] =
    useState<BuildStatusSnapshot | null>(null);
  const [buildLogs, setBuildLogs] = useState<BuildLogEntry[]>([]);

  const activeProject = useMemo(
    () => projects.find((p) => p.id === activeProjectId) || projects[0] || null,
    [projects, activeProjectId]
  );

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

  const refreshEnvAndSettings = useCallback(async () => {
    const [s, e, m] = await Promise.all([
      api.getSettings(),
      api.checkEnvStatus(),
      api.getMcpStatus(),
    ]);
    setSettings(s);
    setEnvStatus(e);
    setMcpStatus(m);
  }, []);

  const refreshHistory = useCallback(async () => {
    const h = await api.getHistory();
    setHistory(h);
  }, []);

  const refreshRecipes = useCallback(async () => {
    const r = await api.listRecipes();
    setRecipes(r);
  }, []);

  // 初始化加载全部状态
  useEffect(() => {
    (async () => {
      try {
        await Promise.all([
          refreshEnvAndSettings(),
          refreshProjects(),
          refreshRecipes(),
          refreshHistory(),
          api.listMcpCatalog().then(setMcpCatalog),
          api.getBuildStatus().then((snap) => {
            if (snap) setBuildSnapshot(snap);
          }),
        ]);
      } catch (err) {
        message.error(formatError(err));
      }
    })();
  }, [refreshEnvAndSettings, refreshHistory, refreshProjects, refreshRecipes]);

  // 订阅后端事件（含 MCP 修改同步与构建流式日志）
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];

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

    (async () => {
      await register<{ scope: string; entityId?: string }>(
        "app:state-synced",
        (ev) => {
          const scope = ev.payload.scope;
          if (scope === "settings" || scope === "env") {
            refreshEnvAndSettings().catch(() => {});
          } else if (scope === "projects") {
            refreshProjects().catch(() => {});
          } else if (scope === "recipes") {
            refreshRecipes().catch(() => {});
          }
        }
      );

      await register<{
        buildId: string;
        stageIndex: number;
        stageName: string;
        progress: number;
      }>("build:stage-changed", (ev) => {
        setBuildSnapshot((prev) =>
          prev
            ? {
                ...prev,
                buildId: ev.payload.buildId,
                status: "running",
                stageIndex: ev.payload.stageIndex,
                stageName: ev.payload.stageName,
                progress: ev.payload.progress,
              }
            : prev
        );
      });

      await register<{ buildId: string; entry: BuildLogEntry }>(
        "build:log",
        (ev) => {
          setBuildLogs((prev) => {
            const next = [...prev, ev.payload.entry];
            return next.length > 2000 ? next.slice(next.length - 2000) : next;
          });
        }
      );

      await register<{ snapshot: BuildStatusSnapshot }>(
        "build:finished",
        (ev) => {
          const snap = ev.payload.snapshot;
          setBuildSnapshot(snap);
          refreshHistory().catch(() => {});
          refreshProjects().catch(() => {});
          if (snap.status === "success" && snap.resultApk) {
            notification.success({
              message: "APK 打包完成",
              description: snap.resultApk.fileName,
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
      unlisteners.forEach((fn) => fn());
    };
  }, [refreshEnvAndSettings, refreshHistory, refreshProjects, refreshRecipes]);

  const patchProject = useCallback(
    (partial: Partial<ProjectConfig>) => {
      if (!activeProject) return;
      setProjects((prev) =>
        prev.map((p) => (p.id === activeProject.id ? { ...p, ...partial } : p))
      );
    },
    [activeProject]
  );

  const saveProjectImmediate = useCallback(async (proj: ProjectConfig) => {
    const saved = await api.saveProject(proj);
    setProjects((prev) => prev.map((p) => (p.id === saved.id ? saved : p)));
    return saved;
  }, []);

  const patchAndSaveProject = useCallback(
    async (partial: Partial<ProjectConfig>) => {
      if (!activeProject) return;
      const merged = { ...activeProject, ...partial };
      setProjects((prev) =>
        prev.map((p) => (p.id === merged.id ? merged : p))
      );
      try {
        await saveProjectImmediate(merged);
      } catch (err) {
        message.error(formatError(err));
      }
    },
    [activeProject, saveProjectImmediate]
  );

  const handleSyncManifest = async () => {
    if (!activeProject || syncingManifest) return;
    setSyncingManifest(true);
    try {
      await api.saveProject(activeProject);
      const draft = await api.inspectProjectResource(activeProject.id);
      const shouldFillPkg =
        !activeProject.applicationId.trim() ||
        activeProject.applicationId.trim().startsWith("com.corp.");
      const nextProjectKind =
        draft.projectKind || activeProject.projectKind || "uniapp";
      const allSdks = settings?.dcloudSdks || [];
      const currentSdk = allSdks.find(
        (s) => s.id === activeProject.sdkProfileId
      );
      const keepCurrentSdk =
        currentSdk && matchesSdkKind(nextProjectKind, currentSdk.sdkKind);
      const fallbackSdk = keepCurrentSdk
        ? currentSdk
        : allSdks.find((s) => matchesSdkKind(nextProjectKind, s.sdkKind));

      const nextProj: ProjectConfig = {
        ...activeProject,
        projectKind: nextProjectKind,
        sdkProfileId: keepCurrentSdk
          ? activeProject.sdkProfileId
          : fallbackSdk?.id || "",
        ...(fallbackSdk && !keepCurrentSdk
          ? { compileSdk: fallbackSdk.defaultCompileSdk || activeProject.compileSdk }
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
            : activeProject.abiFilters,
        uts: { ...activeProject.uts, detectedModules: draft.utsDetected },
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
  };

  const startBuildNow = async (projectId: string) => {
    setPreflightBlockModal(null);
    setBuildLogs([]);
    try {
      const snap = await api.startBuild(projectId);
      setBuildSnapshot(snap);
    } catch (err) {
      message.error(formatError(err));
    }
  };

  // 静默预检触发打包：全绿无提醒时直接开打，发现错误或提醒时弹窗
  const handleTriggerBuild = async () => {
    if (!activeProject || checkingPreflight) return;
    setCheckingPreflight(true);
    try {
      await saveProjectImmediate(activeProject);
      const report = await api.preflightCheck(activeProject.id);
      if (!report.passed || report.hasWarnings) {
        setPreflightBlockModal(report);
        return;
      }
      await startBuildNow(activeProject.id);
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setCheckingPreflight(false);
    }
  };

  const handleCancelBuild = async () => {
    try {
      await api.cancelBuild(buildSnapshot?.buildId);
      message.warning("已请求中止构建并清理子进程树");
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const jumpToConfigSection = (sectionId: string) => {
    if (sectionId === "env") {
      openSettings("env");
      return;
    }
    setWorkspaceTab("config");
    setTimeout(() => {
      const el = document.getElementById(sectionId);
      if (el) el.scrollIntoView({ behavior: "smooth", block: "start" });
    }, 80);
  };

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

  const filteredProjects = projects.filter(
    (p) =>
      p.displayName.toLowerCase().includes(searchText.toLowerCase()) ||
      p.applicationId.toLowerCase().includes(searchText.toLowerCase())
  );

  const isRunning = buildSnapshot?.status === "running";

  const moreMenuItems: MenuProps["items"] = [
    {
      key: "dup",
      icon: <CopyOutlined />,
      label: "复制项目配置",
      onClick: async () => {
        if (!activeProject) return;
        try {
          const dup = await api.duplicateProject(activeProject.id);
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
        if (!activeProject) return;
        try {
          const dir = await api.pickDirectory("选择迁移后的本地项目源码目录");
          if (!dir) return;
          const updated = await api.relocateProjectDirectory(
            activeProject.id,
            dir
          );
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
      onClick: async () => {
        if (!activeProject) return;
        try {
          await api.cleanWorkspace(activeProject.id);
          message.success("已清理当前项目的 Gradle 缓存");
        } catch (err) {
          message.error(formatError(err));
        }
      },
    },
    { type: "divider" },
    {
      key: "del",
      danger: true,
      icon: <DeleteOutlined />,
      label: "删除项目",
      onClick: () => {
        if (!activeProject) return;
        Modal.confirm({
          title: `确定删除「${activeProject.displayName}」？`,
          content: "仅删除打包配置与缓存工作区，不会影响本地源码目录。",
          okText: "删除",
          okButtonProps: { danger: true },
          cancelText: "取消",
          onOk: async () => {
            try {
              await api.deleteProject(activeProject.id);
              await refreshProjects();
              message.success("已删除项目");
            } catch (err) {
              message.error(formatError(err));
            }
          },
        });
      },
    },
  ];

  return (
    <ConfigProvider
      theme={{
        token: {
          colorPrimary: "#1677ff",
          borderRadius: 8,
        },
      }}
    >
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
                const isProjBuilding =
                  isRunning && buildSnapshot?.projectId === proj.id;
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
                      <Tooltip title="正在构建中">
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
                      {isRunning ? (
                        <Button
                          danger
                          icon={<StopOutlined />}
                          onClick={handleCancelBuild}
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
                  {/* 按需展开的构建进度/结果/日志面板 */}
                  <BuildPanel
                    snapshot={buildSnapshot}
                    logs={buildLogs}
                    onClose={() => setBuildSnapshot(null)}
                    onClearLogs={() => setBuildLogs([])}
                    onCancelBuild={handleCancelBuild}
                    onOpenSettings={() => openSettings("network")}
                    onCleanWorkspace={async () => {
                      if (!activeProject) return;
                      try {
                        await api.cleanWorkspace(activeProject.id);
                        message.success("已清理当前项目的 Gradle 缓存");
                      } catch (err) {
                        message.error(formatError(err));
                      }
                    }}
                  />

                  {workspaceTab === "overview" && (
                    <OverviewTab
                      project={activeProject}
                      recipes={recipes}
                      history={history}
                      syncingManifest={syncingManifest}
                      onSyncManifest={handleSyncManifest}
                      onJumpToConfigSection={jumpToConfigSection}
                    />
                  )}

                  {workspaceTab === "config" && settings && (
                    <ConfigTab
                      project={activeProject}
                      settings={settings}
                      recipes={recipes}
                      syncingManifest={syncingManifest}
                      onPatchProject={patchProject}
                      onSaveProject={async (proj) => {
                        await saveProjectImmediate(proj);
                      }}
                      onSyncManifest={handleSyncManifest}
                      onReloadRecipes={async () => {
                        const list = await api.reloadRecipes();
                        setRecipes(list);
                      }}
                      onGoManifestTab={() => setWorkspaceTab("manifest")}
                    />
                  )}

                  {workspaceTab === "manifest" && (
                    <ManifestAndroidPanel
                      key={activeProject.id}
                      project={activeProject}
                      onProjectUpdated={(saved) =>
                        setProjects((prev) =>
                          prev.map((p) => (p.id === saved.id ? saved : p))
                        )
                      }
                    />
                  )}
                </div>
              </div>
            </>
          )}
        </main>
      </div>

      {/* ==================== 弹窗 ==================== */}
      {settings && (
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
            const st = await api.toggleMcpService(enabled, port);
            setMcpStatus(st);
            setSettings(await api.getSettings());
          }}
        />
      )}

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
