import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Alert,
  Button,
  Input,
  InputNumber,
  Modal,
  Progress,
  Segmented,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import {
  ApiOutlined,
  CloudDownloadOutlined,
  CopyOutlined,
  GlobalOutlined,
  InfoCircleOutlined,
  ReloadOutlined,
  SettingOutlined,
  SyncOutlined,
  ThunderboltOutlined,
  ToolOutlined,
} from "@ant-design/icons";
import { listen } from "@tauri-apps/api/event";
import { relaunch } from "@tauri-apps/plugin-process";
import { api, formatError } from "../api";
import type {
  AppMetaInfo,
  EnvStatusReport,
  GlobalSettings,
  McpStatusInfo,
  McpToolMeta,
  ProjectConfig,
  UpdateCheckResult,
  UpdateProgressPayload,
} from "../types";
import { renderApkFilenamePreview } from "../utils/apkName";
import { EnvSettingsSection } from "./EnvSettingsSection";
import { FieldLabel } from "./FieldLabel";

const { Text } = Typography;

export type SettingsSectionKey = "general" | "env" | "network" | "mcp" | "about";

interface SettingsModalProps {
  open: boolean;
  initialSection?: SettingsSectionKey;
  onClose: () => void;
  settings: GlobalSettings;
  envStatus: EnvStatusReport | null;
  envMissingCount: number;
  mcpStatus: McpStatusInfo | null;
  mcpCatalog: McpToolMeta[];
  activeProject: ProjectConfig | null;
  onRefreshEnv: () => Promise<void>;
  onSaveSettings: (next: GlobalSettings) => Promise<void>;
  onToggleMcp: (enabled: boolean, port?: number) => Promise<void>;
}

function hasEditableSettingsDiff(
  a: GlobalSettings,
  b: GlobalSettings
): boolean {
  return (
    a.dataRoot !== b.dataRoot ||
    a.defaultOutputDir !== b.defaultOutputDir ||
    a.apkNameTemplate !== b.apkNameTemplate ||
    a.autoRevealAfterBuild !== b.autoRevealAfterBuild ||
    a.redactLogs !== b.redactLogs ||
    a.buildConcurrency !== b.buildConcurrency ||
    a.androidSdkDir !== b.androidSdkDir ||
    a.hbuilderxCliPath !== b.hbuilderxCliPath ||
    a.mise.mode !== b.mise.mode ||
    (a.mise.manualJavaHome || "") !== (b.mise.manualJavaHome || "") ||
    (a.mise.manualNodeDir || "") !== (b.mise.manualNodeDir || "") ||
    a.mise.nodeMirrorUrl !== b.mise.nodeMirrorUrl ||
    a.network.httpProxy !== b.network.httpProxy ||
    a.network.useAliyunMaven !== b.network.useAliyunMaven ||
    a.network.useGradleMirror !== b.network.useGradleMirror ||
    a.mcp.port !== b.mcp.port
  );
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  open,
  initialSection = "general",
  onClose,
  settings,
  envStatus,
  envMissingCount,
  mcpStatus,
  mcpCatalog,
  activeProject,
  onRefreshEnv,
  onSaveSettings,
  onToggleMcp,
}) => {
  const [activeSection, setActiveSection] =
    useState<SettingsSectionKey>(initialSection);
  const [draft, setDraft] = useState<GlobalSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [togglingMcp, setTogglingMcp] = useState(false);
  const [promptModalOpen, setPromptModalOpen] = useState(false);
  const [aiPrompt, setAiPrompt] = useState("");
  const [appMeta, setAppMeta] = useState<AppMetaInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [updateProgress, setUpdateProgress] =
    useState<UpdateProgressPayload | null>(null);
  const [updateInstalled, setUpdateInstalled] = useState(false);
  const [addingDefenderExcl, setAddingDefenderExcl] = useState(false);

  const prevOpenRef = useRef(false);

  // 仅在弹窗打开瞬间初始化草稿与初始分页，避免外部实时状态刷新覆盖用户未保存输入
  useEffect(() => {
    if (open && !prevOpenRef.current) {
      setDraft(settings);
      setActiveSection(initialSection);
      api
        .getAiSetupPrompt()
        .then(setAiPrompt)
        .catch(() => {});
      api
        .getAppMeta()
        .then(setAppMeta)
        .catch(() => {});
    }
    prevOpenRef.current = open;
  }, [open, initialSection, settings]);

  // 弹窗已打开时，仅同步实时生效的非表单字段（dcloudSdks、mcp.enabled），不破坏未保存草稿
  useEffect(() => {
    if (!open) return;
    setDraft((prev) => ({
      ...prev,
      dcloudSdks: settings.dcloudSdks,
      mcp: {
        ...prev.mcp,
        enabled: settings.mcp.enabled,
      },
    }));
  }, [open, settings.dcloudSdks, settings.mcp.enabled]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<UpdateProgressPayload>("updater:progress", (ev) => {
      setUpdateProgress(ev.payload);
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, []);

  const isDirty = useMemo(
    () => hasEditableSettingsDiff(draft, settings),
    [draft, settings]
  );

  const handleSave = async (): Promise<boolean> => {
    setSaving(true);
    try {
      // 保留后端实时维护的 dcloudSdks 和 mcp.enabled，合并用户编辑的表单字段
      const merged: GlobalSettings = {
        ...draft,
        dcloudSdks: settings.dcloudSdks,
        mcp: {
          ...draft.mcp,
          enabled: settings.mcp.enabled,
        },
      };
      await onSaveSettings(merged);
      setDraft(merged);
      message.success("系统设置已保存");
      return true;
    } catch (err) {
      message.error(formatError(err));
      return false;
    } finally {
      setSaving(false);
    }
  };

  const handleDiscard = () => {
    setDraft(settings);
    message.info("已放弃未保存的更改");
  };

  const handleRequestClose = () => {
    if (!isDirty) {
      onClose();
      return;
    }
    Modal.confirm({
      title: "有未保存的设置更改",
      content: "关闭前是否保存当前修改？",
      okText: "保存并关闭",
      cancelText: "放弃更改",
      onOk: async () => {
        const ok = await handleSave();
        if (ok) onClose();
      },
      onCancel: () => {
        setDraft(settings);
        onClose();
      },
    });
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setUpdateError(null);
    setUpdateInstalled(false);
    try {
      const res = await api.checkAppUpdate();
      setUpdateInfo(res);
      if (res.hasUpdate && res.version) {
        message.info(`发现新版本 v${res.version}`);
      } else {
        message.success(`当前已是最新版本 (v${res.currentVersion})`);
      }
    } catch (err) {
      setUpdateError(formatError(err));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleInstallUpdate = async () => {
    setInstallingUpdate(true);
    setUpdateError(null);
    setUpdateProgress({
      phase: "downloading",
      downloaded: 0,
      total: null,
      percent: 0,
    });
    try {
      const installed = await api.installAppUpdate();
      if (installed) {
        setUpdateInstalled(true);
        message.success("更新已下载并校验完成，正在重启应用...");
        try {
          await relaunch();
        } catch {
          // Windows NSIS 安装器会自动退出进程，或由用户点击立即重启
        }
      } else {
        message.info("当前已是最新版本");
      }
    } catch (err) {
      setUpdateError(formatError(err));
    } finally {
      setInstallingUpdate(false);
    }
  };

  const formatSizeMb = (bytes?: number | null) => {
    if (!bytes || bytes <= 0) return "";
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  };

  const mcpUrl = mcpStatus?.url || `http://127.0.0.1:${draft.mcp.port}/mcp`;

  const handleCopyPrompt = async () => {
    try {
      const promptText = aiPrompt || (await api.getAiSetupPrompt());
      setAiPrompt(promptText);
      await navigator.clipboard.writeText(promptText);
      message.success("已复制 AI 自动配置提示词");
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handleToggleMcpSwitch = async (checked: boolean) => {
    setTogglingMcp(true);
    try {
      await onToggleMcp(checked, draft.mcp.port);
      message.success(checked ? "本地 MCP 服务已启动" : "本地 MCP 服务已停止");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setTogglingMcp(false);
    }
  };

  const handlePickOutputDir = async () => {
    const dir = await api.pickDirectory("选择默认 APK 输出目录");
    if (dir) {
      setDraft((prev) => ({ ...prev, defaultOutputDir: dir }));
    }
  };

  const handlePickDataRoot = async () => {
    const dir = await api.pickDirectory(
      "选择缓存与数据目录（存放缓存与运行时）"
    );
    if (dir) {
      setDraft((prev) => ({ ...prev, dataRoot: dir }));
    }
  };

  const handleAddDefenderExclusion = async () => {
    setAddingDefenderExcl(true);
    try {
      const res = await api.addDefenderExclusion();
      await onRefreshEnv();
      if (res.excluded) {
        message.success("已成功将该目录加入 Windows Defender 排除列表");
      }
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setAddingDefenderExcl(false);
    }
  };

  const defenderStatus = envStatus?.defenderStatus ?? null;

  const navItems: Array<{
    key: SettingsSectionKey;
    label: string;
    icon: React.ReactNode;
    badge?: React.ReactNode;
  }> = [
    {
      key: "general",
      label: "常规与构建",
      icon: <SettingOutlined />,
    },
    {
      key: "env",
      label: "编译环境与 SDK",
      icon: <ToolOutlined />,
      badge:
        envMissingCount > 0 ? (
          <span className="settings-nav-badge warn">{envMissingCount}</span>
        ) : (
          <span className="status-dot" style={{ background: "#52c41a" }} />
        ),
    },
    {
      key: "network",
      label: "网络与镜像",
      icon: <GlobalOutlined />,
    },
    {
      key: "mcp",
      label: "AI 与 MCP",
      icon: <ApiOutlined />,
      badge: mcpStatus?.running ? (
        <span className="status-dot" style={{ background: "#52c41a" }} />
      ) : undefined,
    },
    {
      key: "about",
      label: "关于与更新",
      icon: <InfoCircleOutlined />,
      badge: updateInfo?.hasUpdate ? (
        <span className="status-dot" style={{ background: "#1677ff" }} />
      ) : undefined,
    },
  ];

  return (
    <>
      <Modal
        open={open}
        onCancel={handleRequestClose}
        width={880}
        centered
        footer={null}
        closable
        destroyOnClose={false}
        className="settings-modal"
        styles={{ body: { padding: 0 } }}
      >
        <div className="settings-shell">
          {/* 左侧分类导航 */}
          <aside className="settings-nav">
            <div className="settings-nav-header">系统设置</div>
            <div className="settings-nav-list">
              {navItems.map((item) => (
                <div
                  key={item.key}
                  className={`settings-nav-item ${
                    activeSection === item.key ? "active" : ""
                  }`}
                  onClick={() => setActiveSection(item.key)}
                >
                  <span className="settings-nav-item-main">
                    <span className="settings-nav-icon">{item.icon}</span>
                    <span>{item.label}</span>
                  </span>
                  {item.badge}
                </div>
              ))}
            </div>
            <div className="settings-nav-footer">
              <Text type="secondary" className="mono" style={{ fontSize: 11.5 }}>
                {appMeta?.appName || "apk-builder"} v{appMeta?.version || "0.1.0"}
              </Text>
            </div>
          </aside>

          {/* 右侧内容与固定底栏 */}
          <section className="settings-content-wrap">
            <div className="settings-content-topbar" />

            <div className="settings-content-body">
              {/* 1. 常规与构建 */}
              {activeSection === "general" && (
                <Space direction="vertical" style={{ width: "100%" }} size={16}>
                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">出包与目录</span>
                    </div>
                    <Space
                      direction="vertical"
                      style={{ width: "100%", paddingBottom: 4 }}
                      size={14}
                    >
                      <div>
                        <FieldLabel text="默认 APK 输出目录" />
                        <Space.Compact style={{ width: "100%" }}>
                          <Input
                            className="mono"
                            value={draft.defaultOutputDir}
                            onChange={(e) =>
                              setDraft((prev) => ({
                                ...prev,
                                defaultOutputDir: e.target.value,
                              }))
                            }
                          />
                          <Button onClick={handlePickOutputDir}>选择</Button>
                        </Space.Compact>
                      </div>
                      <div>
                        <FieldLabel
                          text="APK 命名模板"
                          tip="可用字段：{appName} 应用名、{appId} appid、{applicationId} 包名、{versionName} 版本名、{versionCode} 版本号、{buildType} 构建类型、{date} 日期(YYYYMMDD)、{timestamp} 时间戳"
                        />
                        <Input
                          className="mono"
                          value={draft.apkNameTemplate}
                          onChange={(e) =>
                            setDraft((prev) => ({
                              ...prev,
                              apkNameTemplate: e.target.value,
                            }))
                          }
                        />
                        <div
                          style={{
                            fontSize: 12,
                            color: "#64748b",
                            marginTop: 5,
                          }}
                        >
                          预览：
                          <Text code style={{ fontSize: 11.5 }}>
                            {renderApkFilenamePreview(
                              draft.apkNameTemplate,
                              activeProject
                            )}
                          </Text>
                        </div>
                      </div>
                    </Space>
                    <div
                      className="setting-row"
                      style={{
                        marginTop: 10,
                        borderTop: "1px solid #f1f5f9",
                      }}
                    >
                      <div>
                        <div className="setting-row-title">
                          出包后自动定位 APK
                        </div>
                        <div className="setting-row-desc">
                          构建完成后自动打开资源管理器并选中生成的 APK 文件
                        </div>
                      </div>
                      <Switch
                        checked={draft.autoRevealAfterBuild}
                        onChange={(v) =>
                          setDraft((prev) => ({
                            ...prev,
                            autoRevealAfterBuild: v,
                          }))
                        }
                      />
                    </div>
                  </div>

                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">构建行为</span>
                    </div>
                    <div className="setting-row" style={{ paddingTop: 4 }}>
                      <div>
                        <div className="setting-row-title">跨项目构建队列</div>
                        <div className="setting-row-desc">
                          控制多个项目同时触发打包时的并发策略
                        </div>
                      </div>
                      <Segmented
                        value={draft.buildConcurrency}
                        onChange={(v) =>
                          setDraft((prev) => ({
                            ...prev,
                            buildConcurrency: String(v),
                          }))
                        }
                        options={[
                          { label: "串行", value: "serial" },
                          { label: "并行", value: "parallel" },
                        ]}
                      />
                    </div>
                    <div className="setting-row">
                      <div>
                        <div className="setting-row-title">
                          构建日志敏感信息脱敏
                        </div>
                        <div className="setting-row-desc">
                          自动隐藏日志中的签名密码、Keystore 凭据等敏感字段
                        </div>
                      </div>
                      <Switch
                        checked={draft.redactLogs}
                        onChange={(v) =>
                          setDraft((prev) => ({ ...prev, redactLogs: v }))
                        }
                      />
                    </div>
                  </div>

                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">存储与缓存</span>
                    </div>
                    <div style={{ paddingBottom: 12 }}>
                      <FieldLabel
                        text="缓存与数据目录"
                        tip="统一存放项目工作区、JDK/Node 运行时、Gradle 全局缓存、无头编译器等全部运行时数据；默认位于安装目录下的 cache 文件夹，仅支持通过选择更改"
                      />
                      <Space.Compact style={{ width: "100%" }}>
                        <Input
                          className="mono"
                          readOnly
                          value={draft.dataRoot}
                          style={{ cursor: "default", background: "#f8fafc" }}
                        />
                        <Button onClick={handlePickDataRoot}>选择</Button>
                      </Space.Compact>
                    </div>
                    <div
                      className="setting-row"
                      style={{
                        borderTop: "1px solid #f1f5f9",
                      }}
                    >
                      <div style={{ paddingRight: 12 }}>
                        <div className="setting-row-title">
                          <Space size={8} wrap>
                            <span>Windows Defender 编译加速</span>
                            {defenderStatus?.supported ? (
                              defenderStatus.excluded ? (
                                <Tag color="success" style={{ margin: 0 }}>
                                  已排除
                                </Tag>
                              ) : !defenderStatus.realtimeEnabled ? (
                                <Tag style={{ margin: 0 }}>实时防护未开启</Tag>
                              ) : (
                                <Tag color="warning" style={{ margin: 0 }}>
                                  未排除（首编可能慢 1~2 倍）
                                </Tag>
                              )
                            ) : (
                              <Tag style={{ margin: 0 }}>未检测到或非标准服务</Tag>
                            )}
                          </Space>
                        </div>
                        <div className="setting-row-desc">
                          {defenderStatus?.detail ||
                            "将缓存与数据目录加入系统排除项，可大幅减少 Kotlin/D8 阶段磁盘实时扫描阻塞"}
                        </div>
                      </div>
                      {defenderStatus?.supported &&
                        defenderStatus.realtimeEnabled &&
                        !defenderStatus.excluded && (
                          <Button
                            size="small"
                            type="primary"
                            ghost
                            icon={<ThunderboltOutlined />}
                            loading={addingDefenderExcl}
                            onClick={handleAddDefenderExclusion}
                          >
                            一键加入排除
                          </Button>
                        )}
                    </div>
                  </div>
                </Space>
              )}

              {/* 2. 编译环境与 SDK（原 EnvDrawer 完整内聚） */}
              {activeSection === "env" && (
                <EnvSettingsSection
                  settings={settings}
                  draft={draft}
                  envStatus={envStatus}
                  onPatchDraft={setDraft}
                  onRefreshEnv={onRefreshEnv}
                />
              )}

              {/* 3. 网络与镜像 */}
              {activeSection === "network" && (
                <Space direction="vertical" style={{ width: "100%" }} size={16}>
                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">网络代理</span>
                    </div>
                    <div style={{ paddingBottom: 12 }}>
                      <FieldLabel
                        text="HTTP / HTTPS 代理"
                        tip="自动透传给 mise、sdkmanager 与 Gradle，留空则直连"
                      />
                      <Input
                        className="mono"
                        placeholder="例如：http://127.0.0.1:7890"
                        value={draft.network.httpProxy}
                        onChange={(e) =>
                          setDraft((prev) => ({
                            ...prev,
                            network: {
                              ...prev.network,
                              httpProxy: e.target.value,
                            },
                          }))
                        }
                      />
                    </div>
                  </div>

                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">国内镜像加速</span>
                    </div>
                    <div className="setting-row" style={{ paddingTop: 4 }}>
                      <div>
                        <div className="setting-row-title">
                          自动注入阿里云 Maven 镜像
                        </div>
                        <div className="setting-row-desc">
                          加速 Gradle 构建期间拉取 Android / 第三方 Maven 依赖
                        </div>
                      </div>
                      <Switch
                        checked={draft.network.useAliyunMaven}
                        onChange={(v) =>
                          setDraft((prev) => ({
                            ...prev,
                            network: { ...prev.network, useAliyunMaven: v },
                          }))
                        }
                      />
                    </div>
                    <div className="setting-row">
                      <div>
                        <div className="setting-row-title">
                          使用国内镜像拉取 Gradle 分发包
                        </div>
                        <div className="setting-row-desc">
                          首次初始化或切换 Gradle 版本时避免官网下载超时
                        </div>
                      </div>
                      <Switch
                        checked={draft.network.useGradleMirror}
                        onChange={(v) =>
                          setDraft((prev) => ({
                            ...prev,
                            network: { ...prev.network, useGradleMirror: v },
                          }))
                        }
                      />
                    </div>
                    <div
                      style={{
                        borderTop: "1px solid #f1f5f9",
                        padding: "12px 0",
                      }}
                    >
                      <FieldLabel
                        text="Node.js 下载镜像"
                        tip="mise 自动安装 Node 运行时使用的镜像源地址"
                      />
                      <Input
                        className="mono"
                        value={draft.mise.nodeMirrorUrl}
                        onChange={(e) =>
                          setDraft((prev) => ({
                            ...prev,
                            mise: {
                              ...prev.mise,
                              nodeMirrorUrl: e.target.value,
                            },
                          }))
                        }
                      />
                    </div>
                  </div>
                </Space>
              )}

              {/* 4. AI 与 MCP */}
              {activeSection === "mcp" && (
                <Space direction="vertical" style={{ width: "100%" }} size={16}>
                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">本地 MCP 服务</span>
                      <Tag
                        color={mcpStatus?.running ? "success" : "default"}
                        style={{ margin: 0, fontSize: 11.5 }}
                      >
                        {mcpStatus?.running ? "运行中" : "已停止"}
                      </Tag>
                    </div>
                    <div className="setting-row" style={{ paddingTop: 4 }}>
                      <div>
                        <div className="setting-row-title">启用本地 MCP 服务</div>
                        <div className="setting-row-desc">
                          {settings.mcp.enabled ? (
                            <span className="mono">{mcpUrl}</span>
                          ) : (
                            "关闭后 AI 助手无法通过 MCP 调用本地打包工具"
                          )}
                        </div>
                      </div>
                      <Switch
                        loading={togglingMcp}
                        checked={settings.mcp.enabled}
                        onChange={handleToggleMcpSwitch}
                      />
                    </div>
                    <div className="setting-row">
                      <div>
                        <div className="setting-row-title">监听端口</div>
                        <div className="setting-row-desc">
                          修改端口后点击右下角「保存更改」生效
                        </div>
                      </div>
                      <InputNumber
                        style={{ width: 120 }}
                        min={1024}
                        max={65535}
                        value={draft.mcp.port}
                        onChange={(v) =>
                          setDraft((prev) => ({
                            ...prev,
                            mcp: { ...prev.mcp, port: v || 19876 },
                          }))
                        }
                      />
                    </div>
                  </div>

                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">AI 客户端接入</span>
                    </div>
                    <div className="setting-row" style={{ paddingTop: 4 }}>
                      <div>
                        <div className="setting-row-title">
                          一键发给 AI 自动配置
                        </div>
                        <div className="setting-row-desc">
                          包含本机 MCP 地址与接入指引，当前开放{" "}
                          {mcpCatalog.length} 项工具
                        </div>
                      </div>
                      <Space size={8}>
                        <Button
                          size="small"
                          onClick={() => setPromptModalOpen(true)}
                        >
                          查看清单
                        </Button>
                        <Button
                          size="small"
                          type="primary"
                          ghost
                          icon={<CopyOutlined />}
                          onClick={handleCopyPrompt}
                        >
                          复制提示词
                        </Button>
                      </Space>
                    </div>
                  </div>
                </Space>
              )}

              {/* 5. 关于与更新 */}
              {activeSection === "about" && (
                <Space direction="vertical" style={{ width: "100%" }} size={16}>
                  <div className="settings-card">
                    <div className="settings-card-head">
                      <span className="settings-card-title">版本与更新</span>
                    </div>
                    <div className="setting-row" style={{ paddingTop: 4 }}>
                      <div style={{ minWidth: 0 }}>
                        <Space size={8} wrap>
                          <span style={{ fontWeight: 600, fontSize: 14 }}>
                            {appMeta?.appName || "apk-builder"}{" "}
                            <Text className="mono" type="secondary">
                              v{appMeta?.version || "0.1.0"}
                            </Text>
                          </span>
                          {updateInfo?.hasUpdate && updateInfo.version && (
                            <Tag
                              color="processing"
                              style={{ margin: 0, fontSize: 11 }}
                            >
                              新版本 v{updateInfo.version}
                            </Tag>
                          )}
                          {updateInfo &&
                            !updateInfo.hasUpdate &&
                            !updateError && (
                              <Tag
                                color="success"
                                style={{ margin: 0, fontSize: 11 }}
                              >
                                已是最新
                              </Tag>
                            )}
                        </Space>
                        <div className="setting-row-desc" style={{ marginTop: 3 }}>
                          更新源：GitHub Releases (latest.json) ·{" "}
                          <a
                            onClick={() =>
                              api.openExternalUrl(
                                appMeta?.repository ||
                                  "https://github.com/TH-Going/apk-builder"
                              )
                            }
                          >
                            仓库主页 ↗
                          </a>
                        </div>
                      </div>
                      <Button
                        icon={<SyncOutlined spin={checkingUpdate} />}
                        loading={checkingUpdate}
                        disabled={installingUpdate}
                        onClick={handleCheckUpdate}
                      >
                        检查更新
                      </Button>
                    </div>

                    {updateInfo?.hasUpdate && updateInfo.version && (
                      <div
                        style={{
                          borderTop: "1px solid #f1f5f9",
                          padding: "12px 0",
                        }}
                      >
                        <div
                          style={{
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            gap: 12,
                            marginBottom: 8,
                          }}
                        >
                          <Text strong style={{ fontSize: 13 }}>
                            可升级至 v{updateInfo.version}
                          </Text>
                          {updateInstalled ? (
                            <Button
                              size="small"
                              type="primary"
                              icon={<ReloadOutlined />}
                              onClick={() => relaunch()}
                            >
                              立即重启生效
                            </Button>
                          ) : (
                            <Button
                              size="small"
                              type="primary"
                              icon={<CloudDownloadOutlined />}
                              loading={installingUpdate}
                              onClick={handleInstallUpdate}
                            >
                              下载并安装
                            </Button>
                          )}
                        </div>
                        {updateInfo.body && (
                          <div
                            style={{
                              fontSize: 12,
                              color: "#475569",
                              background: "#f8fafc",
                              border: "1px solid #e6ebf2",
                              borderRadius: 6,
                              padding: "8px 10px",
                              whiteSpace: "pre-wrap",
                              maxHeight: 160,
                              overflowY: "auto",
                              marginBottom: installingUpdate ? 8 : 0,
                            }}
                          >
                            {updateInfo.body}
                          </div>
                        )}
                        {installingUpdate && updateProgress && (
                          <div style={{ marginTop: 8 }}>
                            <div
                              style={{
                                display: "flex",
                                justifyContent: "space-between",
                                fontSize: 11.5,
                                color: "#64748b",
                                marginBottom: 2,
                              }}
                            >
                              <span>
                                {updateProgress.phase === "installing"
                                  ? "正在校验签名并安装..."
                                  : "正在从 GitHub 下载更新包..."}
                              </span>
                              {updateProgress.downloaded > 0 && (
                                <span className="mono">
                                  {formatSizeMb(updateProgress.downloaded)}
                                  {updateProgress.total
                                    ? ` / ${formatSizeMb(updateProgress.total)}`
                                    : ""}
                                </span>
                              )}
                            </div>
                            <Progress
                              size="small"
                              percent={updateProgress.percent ?? 0}
                              status="active"
                            />
                          </div>
                        )}
                      </div>
                    )}

                    {updateError && (
                      <div style={{ paddingBottom: 12 }}>
                        <Alert
                          type="warning"
                          showIcon
                          message={
                            <span style={{ fontSize: 12 }}>{updateError}</span>
                          }
                        />
                      </div>
                    )}
                  </div>
                </Space>
              )}
            </div>

            {/* 底部统一操作栏：有未保存更改时高亮提示 */}
            <div className={`settings-footer ${isDirty ? "dirty" : ""}`}>
              <div className="settings-footer-status">
                {isDirty && (
                  <Space size={6}>
                    <span
                      className="status-dot"
                      style={{ background: "#faad14" }}
                    />
                    <Text style={{ fontSize: 12.5, color: "#b45309" }}>
                      有未保存的设置更改
                    </Text>
                  </Space>
                )}
              </div>
              <Space size={8}>
                {isDirty && (
                  <Button size="small" onClick={handleDiscard}>
                    放弃更改
                  </Button>
                )}
                <Button
                  size="small"
                  type="primary"
                  disabled={!isDirty}
                  loading={saving}
                  onClick={handleSave}
                >
                  保存更改
                </Button>
              </Space>
            </div>
          </section>
        </div>
      </Modal>

      {/* AI 接入提示词 & 工具清单弹窗 */}
      <Modal
        title="AI 自动配置提示词 & MCP 工具清单"
        open={promptModalOpen}
        onCancel={() => setPromptModalOpen(false)}
        width={680}
        footer={[
          <Button key="close" onClick={() => setPromptModalOpen(false)}>
            关闭
          </Button>,
          <Button
            key="copy"
            type="primary"
            icon={<CopyOutlined />}
            onClick={() => {
              handleCopyPrompt();
              setPromptModalOpen(false);
            }}
          >
            复制提示词
          </Button>,
        ]}
      >
        <Space direction="vertical" style={{ width: "100%" }} size={12}>
          <pre
            style={{
              background: "#0f172a",
              color: "#d6deeb",
              padding: 12,
              borderRadius: 8,
              fontSize: 12,
              maxHeight: 200,
              overflow: "auto",
              whiteSpace: "pre-wrap",
            }}
          >
            {aiPrompt || "加载中..."}
          </pre>
          <Table
            size="small"
            pagination={false}
            scroll={{ y: 200 }}
            rowKey="name"
            dataSource={mcpCatalog}
            columns={[
              {
                title: "模块",
                dataIndex: "group",
                width: 92,
                render: (v) => (
                  <Tag style={{ margin: 0, fontSize: 11 }}>{v}</Tag>
                ),
              },
              {
                title: "工具",
                dataIndex: "name",
                className: "mono",
                width: 220,
              },
              { title: "说明", dataIndex: "desc" },
            ]}
          />
        </Space>
      </Modal>
    </>
  );
};
