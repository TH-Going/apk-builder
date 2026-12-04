import React, { useEffect, useState } from "react";
import {
  Alert,
  Button,
  Checkbox,
  Col,
  Collapse,
  Drawer,
  Input,
  InputNumber,
  Modal,
  Progress,
  Row,
  Segmented,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from "antd";
import {
  CloudDownloadOutlined,
  CopyOutlined,
  ReloadOutlined,
  RightOutlined,
  SyncOutlined,
} from "@ant-design/icons";
import { listen } from "@tauri-apps/api/event";
import { relaunch } from "@tauri-apps/plugin-process";
import { api, formatError } from "../api";
import type {
  AppMetaInfo,
  GlobalSettings,
  McpStatusInfo,
  McpToolMeta,
  ProjectConfig,
  UpdateCheckResult,
  UpdateProgressPayload,
} from "../types";
import { renderApkFilenamePreview } from "../utils/apkName";
import { FieldLabel } from "./FieldLabel";

const { Text } = Typography;

interface SettingsDrawerProps {
  open: boolean;
  onClose: () => void;
  settings: GlobalSettings;
  envMissingCount: number;
  onOpenEnvDrawer: () => void;
  mcpStatus: McpStatusInfo | null;
  mcpCatalog: McpToolMeta[];
  activeProject: ProjectConfig | null;
  onSaveSettings: (next: GlobalSettings) => Promise<void>;
  onToggleMcp: (enabled: boolean, port?: number) => Promise<void>;
}

export const SettingsDrawer: React.FC<SettingsDrawerProps> = ({
  open,
  onClose,
  settings,
  envMissingCount,
  onOpenEnvDrawer,
  mcpStatus,
  mcpCatalog,
  activeProject,
  onSaveSettings,
  onToggleMcp,
}) => {
  const [draft, setDraft] = useState<GlobalSettings>(settings);
  const [saving, setSaving] = useState(false);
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

  useEffect(() => {
    if (open) {
      setDraft(settings);
      api
        .getAiSetupPrompt()
        .then(setAiPrompt)
        .catch(() => {});
      api
        .getAppMeta()
        .then(setAppMeta)
        .catch(() => {});
    }
  }, [settings, open]);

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
      const errMsg = formatError(err);
      setUpdateError(errMsg);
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
    setDraft((prev) => ({ ...prev, mcp: { ...prev.mcp, enabled: checked } }));
    try {
      await onToggleMcp(checked, draft.mcp.port);
      message.success(checked ? "本地 MCP 服务已启动" : "本地 MCP 服务已停止");
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveSettings(draft);
      message.success("全局设置已保存");
      onClose();
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setSaving(false);
    }
  };

  const handlePickOutputDir = async () => {
    const dir = await api.pickDirectory("选择默认 APK 输出目录");
    if (dir) {
      setDraft((prev) => ({ ...prev, defaultOutputDir: dir }));
    }
  };

  const handlePickDataRoot = async () => {
    const dir = await api.pickDirectory("选择缓存与数据目录（存放缓存与运行时）");
    if (dir) {
      setDraft((prev) => ({ ...prev, dataRoot: dir }));
    }
  };

  return (
    <>
      <Drawer
        title="系统设置"
        placement="right"
        width={540}
        open={open}
        onClose={onClose}
        extra={
          <Button
            type="primary"
            size="small"
            loading={saving}
            onClick={handleSave}
          >
            保存
          </Button>
        }
      >
        <Space direction="vertical" style={{ width: "100%" }} size={20}>
          {/* 0. 编译环境与离线 SDK */}
          <div>
            <Text strong style={{ display: "block", marginBottom: 8 }}>
              编译环境与离线 SDK
            </Text>
            <div
              style={{
                border: "1px solid #e6ebf2",
                borderRadius: 10,
                padding: "4px 14px",
              }}
            >
              <div
                className="setting-row"
                style={{ cursor: "pointer" }}
                onClick={onOpenEnvDrawer}
              >
                <div>
                  <Space size={8}>
                    <span
                      className="status-dot"
                      style={{
                        background:
                          envMissingCount === 0 ? "#52c41a" : "#faad14",
                      }}
                    />
                    <span style={{ fontWeight: 500, fontSize: 13.5 }}>
                      {envMissingCount === 0
                        ? "环境就绪"
                        : `环境缺 ${envMissingCount} 项`}
                    </span>
                  </Space>
                  <div
                    style={{ fontSize: 12, color: "#64748b", marginTop: 2 }}
                  >
                    JDK、Node、Android SDK、无头编译器与离线 SDK（已导入{" "}
                    {settings.dcloudSdks.length} 个）
                  </div>
                </div>
                <Button size="small" type="link" style={{ padding: 0 }}>
                  环境与 SDK <RightOutlined style={{ fontSize: 11 }} />
                </Button>
              </div>
            </div>
          </div>

          {/* 1. AI 与 MCP */}
          <div>
            <Text strong style={{ display: "block", marginBottom: 8 }}>
              MCP 与 AI 自动接入
            </Text>
            <div
              style={{
                border: "1px solid #e6ebf2",
                borderRadius: 10,
                padding: "4px 14px",
              }}
            >
              <div className="setting-row">
                <div>
                  <div style={{ fontWeight: 500, fontSize: 13.5 }}>
                    本地 MCP 服务
                  </div>
                  <div style={{ fontSize: 12, color: "#64748b" }}>
                    {draft.mcp.enabled ? (
                      <span className="mono">{mcpUrl}</span>
                    ) : (
                      "关闭后 AI 无法调用打包工具"
                    )}
                  </div>
                </div>
                <Switch
                  checked={draft.mcp.enabled}
                  onChange={handleToggleMcpSwitch}
                />
              </div>
              <div className="setting-row">
                <div>
                  <div style={{ fontWeight: 500, fontSize: 13.5 }}>
                    一键发给 AI 接入
                  </div>
                  <Button
                    type="link"
                    size="small"
                    style={{ padding: 0, fontSize: 12 }}
                    onClick={() => setPromptModalOpen(true)}
                  >
                    查看提示词与 {mcpCatalog.length} 项工具清单
                  </Button>
                </div>
                <Button
                  size="small"
                  type="primary"
                  ghost
                  icon={<CopyOutlined />}
                  onClick={handleCopyPrompt}
                >
                  复制配置提示词
                </Button>
              </div>
            </div>
          </div>

          {/* 2. 常用路径与代理 */}
          <div>
            <Text strong style={{ display: "block", marginBottom: 10 }}>
              目录与网络
            </Text>
            <Space direction="vertical" style={{ width: "100%" }} size={12}>
              <div>
                <FieldLabel text="默认 APK 输出目录" />
                <Space.Compact style={{ width: "100%" }}>
                  <Input
                    className="mono"
                    value={draft.defaultOutputDir}
                    onChange={(e) =>
                      setDraft({ ...draft, defaultOutputDir: e.target.value })
                    }
                  />
                  <Button onClick={handlePickOutputDir}>选择</Button>
                </Space.Compact>
              </div>
              <div>
                <FieldLabel
                  text="HTTP / HTTPS 代理"
                  tip="自动透传给 mise、sdkmanager 与 Gradle，留空直连"
                />
                <Input
                  className="mono"
                  placeholder="例如：http://127.0.0.1:7890"
                  value={draft.network.httpProxy}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      network: { ...draft.network, httpProxy: e.target.value },
                    })
                  }
                />
              </div>
              <div className="setting-row" style={{ paddingBottom: 0 }}>
                <div>
                  <div style={{ fontWeight: 500, fontSize: 13 }}>
                    出包后自动在资源管理器定位 APK
                  </div>
                </div>
                <Switch
                  size="small"
                  checked={draft.autoRevealAfterBuild}
                  onChange={(v) =>
                    setDraft({ ...draft, autoRevealAfterBuild: v })
                  }
                />
              </div>
            </Space>
          </div>

          {/* 3. 版本更新（唯一源：GitHub latest.json） */}
          <div>
            <Text strong style={{ display: "block", marginBottom: 8 }}>
              版本更新
            </Text>
            <div
              style={{
                border: "1px solid #e6ebf2",
                borderRadius: 10,
                padding: "4px 14px",
              }}
            >
              <div className="setting-row">
                <div style={{ minWidth: 0 }}>
                  <Space size={8} wrap>
                    <span style={{ fontWeight: 500, fontSize: 13.5 }}>
                      {appMeta?.appName || "apk-builder"}{" "}
                      <Text className="mono" type="secondary">
                        v{appMeta?.version || "0.1.0"}
                      </Text>
                    </span>
                    {updateInfo?.hasUpdate && updateInfo.version && (
                      <Tag color="processing" style={{ margin: 0, fontSize: 11 }}>
                        新版本 v{updateInfo.version}
                      </Tag>
                    )}
                    {updateInfo && !updateInfo.hasUpdate && !updateError && (
                      <Tag color="success" style={{ margin: 0, fontSize: 11 }}>
                        已是最新
                      </Tag>
                    )}
                  </Space>
                  <div style={{ fontSize: 12, color: "#64748b", marginTop: 2 }}>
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
                  size="small"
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
                    padding: "10px 0 12px",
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
                        maxHeight: 120,
                        overflowY: "auto",
                        marginBottom: installingUpdate ? 8 : 0,
                      }}
                    >
                      {updateInfo.body}
                    </div>
                  )}
                  {installingUpdate && updateProgress && (
                    <div style={{ marginTop: 6 }}>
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
                <div style={{ paddingBottom: 10 }}>
                  <Alert
                    type="warning"
                    showIcon
                    message={<span style={{ fontSize: 12 }}>{updateError}</span>}
                  />
                </div>
              )}
            </div>
          </div>

          {/* 4. 高级设置（折叠） */}
          <Collapse
            ghost
            size="small"
            items={[
              {
                key: "adv",
                label: (
                  <Text type="secondary" strong>
                    高级设置（命名模板 / 镜像 / 缓存目录 / 端口）
                  </Text>
                ),
                children: (
                  <Space direction="vertical" style={{ width: "100%" }} size={12}>
                    <div>
                      <FieldLabel
                        text="缓存与数据目录"
                        tip="统一存放项目工作区、JDK/Node 运行时、Gradle 全局缓存、无头编译器等全部运行时数据；默认位于安装目录下的 cache 文件夹，仅支持通过选择更改"
                      />
                      <Space.Compact style={{ width: "100%" }}>
                        <Input
                          size="small"
                          className="mono"
                          readOnly
                          value={draft.dataRoot}
                          style={{ cursor: "default", background: "#f8fafc" }}
                        />
                        <Button size="small" onClick={handlePickDataRoot}>
                          选择
                        </Button>
                      </Space.Compact>
                    </div>
                    <div>
                      <FieldLabel
                        text="APK 命名模板"
                        tip="可用字段：{appName} 应用名、{appId} appid、{applicationId} 包名、{versionName} 版本名、{versionCode} 版本号、{buildType} 构建类型、{date} 日期(YYYYMMDD)、{timestamp} 时间戳"
                      />
                      <Input
                        size="small"
                        className="mono"
                        value={draft.apkNameTemplate}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            apkNameTemplate: e.target.value,
                          })
                        }
                      />
                      <div
                        style={{
                          fontSize: 11.5,
                          color: "#64748b",
                          marginTop: 4,
                        }}
                      >
                        预览：
                        <Text code style={{ fontSize: 11 }}>
                          {renderApkFilenamePreview(
                            draft.apkNameTemplate,
                            activeProject
                          )}
                        </Text>
                      </div>
                    </div>
                    <div>
                      <FieldLabel text="HBuilderX CLI 路径（可选）" />
                      <Input
                        size="small"
                        className="mono"
                        value={draft.hbuilderxCliPath}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            hbuilderxCliPath: e.target.value,
                          })
                        }
                      />
                    </div>
                    <div>
                      <FieldLabel text="Node 下载镜像" />
                      <Input
                        size="small"
                        className="mono"
                        value={draft.mise.nodeMirrorUrl}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            mise: {
                              ...draft.mise,
                              nodeMirrorUrl: e.target.value,
                            },
                          })
                        }
                      />
                    </div>
                    <Row gutter={12}>
                      <Col span={12}>
                        <FieldLabel text="MCP 监听端口" />
                        <InputNumber
                          size="small"
                          style={{ width: "100%" }}
                          min={1024}
                          max={65535}
                          value={draft.mcp.port}
                          onChange={(v) =>
                            setDraft({
                              ...draft,
                              mcp: { ...draft.mcp, port: v || 19876 },
                            })
                          }
                        />
                      </Col>
                      <Col span={12}>
                        <FieldLabel text="跨项目构建队列" />
                        <Segmented
                          size="small"
                          block
                          value={draft.buildConcurrency}
                          onChange={(v) =>
                            setDraft({
                              ...draft,
                              buildConcurrency: String(v),
                            })
                          }
                          options={[
                            { label: "串行", value: "serial" },
                            { label: "并行", value: "parallel" },
                          ]}
                        />
                      </Col>
                    </Row>
                    <Space direction="vertical" size={6}>
                      <Checkbox
                        checked={draft.network.useAliyunMaven}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            network: {
                              ...draft.network,
                              useAliyunMaven: e.target.checked,
                            },
                          })
                        }
                      >
                        自动注入阿里云 Maven 镜像
                      </Checkbox>
                      <Checkbox
                        checked={draft.network.useGradleMirror}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            network: {
                              ...draft.network,
                              useGradleMirror: e.target.checked,
                            },
                          })
                        }
                      >
                        使用国内镜像拉取 Gradle 分发包
                      </Checkbox>
                      <Checkbox
                        checked={draft.redactLogs}
                        onChange={(e) =>
                          setDraft({ ...draft, redactLogs: e.target.checked })
                        }
                      >
                        构建日志敏感信息脱敏
                      </Checkbox>
                    </Space>
                  </Space>
                ),
              },
            ]}
          />
        </Space>
      </Drawer>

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
              { title: "工具", dataIndex: "name", className: "mono", width: 220 },
              { title: "说明", dataIndex: "desc" },
            ]}
          />
        </Space>
      </Modal>
    </>
  );
};
