import React, { useEffect, useMemo, useState } from "react";
import {
  Badge,
  Button,
  Input,
  Popconfirm,
  Progress,
  Segmented,
  Space,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import {
  DownloadOutlined,
  PlusOutlined,
  SyncOutlined,
} from "@ant-design/icons";
import { listen } from "@tauri-apps/api/event";
import { api, formatError } from "../api";
import type {
  AndroidComponentStatus,
  EnvStatusReport,
  GlobalSettings,
  MiseToolStatus,
} from "../types";
import { FieldLabel } from "./FieldLabel";

const { Text } = Typography;

const DCLOUD_DOWNLOAD_URL =
  "https://nativesupport.dcloud.net.cn/AppDocs/download/android.html";
const UNIAPPX_DOWNLOAD_URL =
  "https://doc.dcloud.net.cn/uni-app-x/native/download/android.html";

export function isOptionalMiseTool(
  t: MiseToolStatus,
  settings?: GlobalSettings | null
): boolean {
  if (t.name === "java" && t.version.includes("11")) return true;
  if (t.name === "java" && t.version.includes("21")) {
    const hasVaporSdk = Boolean(
      settings?.dcloudSdks.some((s) => s.sdkKind === "uniappx_vapor")
    );
    return !hasVaporSdk;
  }
  return false;
}

export function isOptionalAndroidComp(c: AndroidComponentStatus): boolean {
  return c.id === "platforms;android-35" || c.id === "platforms;android-34";
}

export function computeEnvMissingCount(
  envStatus: EnvStatusReport | null,
  settings: GlobalSettings | null
): number {
  if (!envStatus || !settings) return 0;
  let count = 0;
  if (settings.mise.mode !== "manualPaths") {
    (envStatus.miseTools || []).forEach((t) => {
      if (!isOptionalMiseTool(t, settings) && t.status !== "installed") count++;
    });
  }
  if (!envStatus.sdkmanagerPath) {
    count++;
  } else {
    (envStatus.androidComponents || []).forEach((c) => {
      if (!isOptionalAndroidComp(c) && c.status !== "installed") count++;
    });
  }
  if (!envStatus.uniCompilerAvailable) count++;
  if (settings.dcloudSdks.length === 0) count++;
  return count;
}

interface EnvSettingsSectionProps {
  settings: GlobalSettings;
  draft: GlobalSettings;
  envStatus: EnvStatusReport | null;
  onPatchDraft: (updater: (prev: GlobalSettings) => GlobalSettings) => void;
  onRefreshEnv: () => Promise<void>;
}

export const EnvSettingsSection: React.FC<EnvSettingsSectionProps> = ({
  settings,
  draft,
  envStatus,
  onPatchDraft,
  onRefreshEnv,
}) => {
  const [checking, setChecking] = useState(false);
  const [installingKey, setInstallingKey] = useState<string | null>(null);
  const [downloadProgress, setDownloadProgress] = useState<{
    percent: number;
    text: string;
  } | null>(null);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<{ taskId: string; percent: number; message: string }>(
      "env:download-progress",
      (ev) => {
        setDownloadProgress({
          percent: ev.payload.percent,
          text: ev.payload.message,
        });
      }
    ).then((fn) => {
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

  const missingRequired = useMemo(() => {
    const list: Array<{ type: string; id: string; label: string }> = [];
    if (!envStatus) return list;
    if (draft.mise.mode !== "manualPaths") {
      (envStatus.miseTools || []).forEach((t) => {
        if (!isOptionalMiseTool(t, settings) && t.status !== "installed") {
          list.push({
            type: "mise",
            id: `${t.name}@${t.version}`,
            label: `${t.name}@${t.version}`,
          });
        }
      });
    }
    if (!envStatus.sdkmanagerPath) {
      list.push({
        type: "bootstrap",
        id: "android-sdk",
        label: "轻量 Android SDK",
      });
    } else {
      (envStatus.androidComponents || []).forEach((c) => {
        if (!isOptionalAndroidComp(c) && c.status !== "installed") {
          list.push({ type: "android", id: c.id, label: c.label });
        }
      });
    }
    if (!envStatus.uniCompilerAvailable) {
      list.push({
        type: "uni",
        id: "uni-compiler",
        label: "uni-app 无头编译器",
      });
    }
    return list;
  }, [envStatus, settings, draft.mise.mode]);

  const handleRefresh = async () => {
    setChecking(true);
    try {
      await onRefreshEnv();
      message.success("环境检测完成");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setChecking(false);
    }
  };

  const handleInstallAllMissing = async () => {
    if (missingRequired.length === 0) return;
    setInstallingKey("__all__");
    try {
      const miseSpecs = missingRequired
        .filter((x) => x.type === "mise")
        .map((x) => x.id);
      if (miseSpecs.length > 0) {
        setDownloadProgress({
          percent: 15,
          text: `正在通过 mise 安装 ${miseSpecs.join(" / ")}...`,
        });
        await api.installMiseTools(miseSpecs);
      }

      if (missingRequired.some((x) => x.type === "bootstrap")) {
        setDownloadProgress({
          percent: 40,
          text: "正在下载轻量 Android Command-line Tools...",
        });
        await api.bootstrapAndroidSdk();
        const coreIds = [
          "platforms;android-36",
          "build-tools;36.0.0",
          "platform-tools",
        ];
        setDownloadProgress({
          percent: 65,
          text: `正在安装核心 Android 组件 (${coreIds.join(" / ")})...`,
        });
        await api.installAndroidComponents(coreIds);
      } else {
        const androidIds = missingRequired
          .filter((x) => x.type === "android")
          .map((x) => x.id);
        if (androidIds.length > 0) {
          setDownloadProgress({
            percent: 65,
            text: `正在安装 Android 组件 (${androidIds.join(" / ")})...`,
          });
          await api.installAndroidComponents(androidIds);
        }
      }

      if (missingRequired.some((x) => x.type === "uni")) {
        setDownloadProgress({
          percent: 85,
          text: "正在安装 uni-app 独立托管无头编译器...",
        });
        await api.installUniCompiler();
      }

      await onRefreshEnv();
      message.success("核心编译环境已全部就绪");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setInstallingKey(null);
      setTimeout(() => setDownloadProgress(null), 1200);
    }
  };

  const handleInstallSingle = async (
    type: "mise" | "android" | "uni" | "bootstrap",
    id: string
  ) => {
    setInstallingKey(id);
    try {
      if (type === "mise") {
        await api.installMiseTools([id]);
      } else if (type === "android") {
        await api.installAndroidComponents([id]);
      } else if (type === "uni") {
        await api.installUniCompiler();
      } else if (type === "bootstrap") {
        await api.bootstrapAndroidSdk();
      }
      await onRefreshEnv();
      message.success(`${id} 安装完成`);
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setInstallingKey(null);
      setTimeout(() => setDownloadProgress(null), 1200);
    }
  };

  const handleImportDcloudSdk = async () => {
    try {
      const dir = await api.pickDirectory(
        "选择已解压的 DCloud Android 离线 SDK 根目录"
      );
      if (!dir) return;
      const profile = await api.registerDcloudSdk(dir);
      await onRefreshEnv();
      message.success(`已导入 ${profile.label}`);
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handleRemoveDcloudSdk = async (id: string) => {
    try {
      await api.removeDcloudSdk(id);
      await onRefreshEnv();
      message.success("已移除登记");
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handlePickAndroidSdkDir = async () => {
    const dir = await api.pickDirectory("选择 ANDROID_HOME 目录");
    if (dir) {
      onPatchDraft((prev) => ({ ...prev, androidSdkDir: dir }));
    }
  };

  const handlePickJavaHome = async () => {
    const dir = await api.pickDirectory("选择 JAVA_HOME 目录");
    if (dir) {
      onPatchDraft((prev) => ({
        ...prev,
        mise: { ...prev.mise, manualJavaHome: dir },
      }));
    }
  };

  const handlePickNodeDir = async () => {
    const dir = await api.pickDirectory("选择 Node.js 目录");
    if (dir) {
      onPatchDraft((prev) => ({
        ...prev,
        mise: { ...prev.mise, manualNodeDir: dir },
      }));
    }
  };

  const isEnvReady =
    missingRequired.length === 0 && settings.dcloudSdks.length > 0;

  return (
    <Space direction="vertical" style={{ width: "100%" }} size={16}>
      {/* 顶部环境状态概览条 */}
      <div className="settings-card">
        <div className="setting-row" style={{ padding: "10px 0" }}>
          <div>
            <Space size={8}>
              <span
                className="status-dot"
                style={{
                  background: isEnvReady ? "#52c41a" : "#faad14",
                }}
              />
              <Text strong style={{ fontSize: 13.5 }}>
                {isEnvReady
                  ? "编译环境已就绪"
                  : missingRequired.length > 0
                  ? `待补齐 ${missingRequired.length} 项基础环境`
                  : "尚未导入 DCloud 离线 SDK"}
              </Text>
              {isEnvReady && (
                <Tag color="success" style={{ margin: 0, fontSize: 11 }}>
                  可正常打包
                </Tag>
              )}
            </Space>
            <div style={{ fontSize: 12, color: "#64748b", marginTop: 3 }}>
              {isEnvReady
                ? `JDK、Node、Android SDK、无头编译器与 ${settings.dcloudSdks.length} 个离线 SDK 均已就绪`
                : missingRequired.length > 0
                ? `缺少：${missingRequired.map((x) => x.label).join("、")}${
                    settings.dcloudSdks.length === 0
                      ? "；且尚未导入 DCloud 离线 SDK"
                      : ""
                  }`
                : "请先在下方导入已解压的 DCloud 官方离线 SDK 目录"}
            </div>
          </div>
          <Space size={8} style={{ flexShrink: 0 }}>
            <Button
              size="small"
              loading={checking}
              icon={<SyncOutlined />}
              onClick={handleRefresh}
            >
              重新检测
            </Button>
            {missingRequired.length > 0 && (
              <Button
                size="small"
                type="primary"
                loading={installingKey === "__all__"}
                icon={<DownloadOutlined />}
                onClick={handleInstallAllMissing}
              >
                一键补齐 ({missingRequired.length})
              </Button>
            )}
          </Space>
        </div>

        {downloadProgress && (
          <div
            style={{
              borderTop: "1px solid #f1f5f9",
              padding: "10px 0 8px",
            }}
          >
            <Text type="secondary" style={{ fontSize: 12 }}>
              {downloadProgress.text}
            </Text>
            <Progress
              percent={downloadProgress.percent}
              size="small"
              status="active"
            />
          </div>
        )}
      </div>

      {/* 1. DCloud 离线 SDK */}
      <div className="settings-card">
        <div className="settings-card-head">
          <Space size={10} wrap>
            <span className="settings-card-title">DCloud 离线 SDK</span>
            <a
              style={{ fontSize: 12 }}
              onClick={() => api.openExternalUrl(DCLOUD_DOWNLOAD_URL)}
            >
              uni-app 下载 ↗
            </a>
            <a
              style={{ fontSize: 12 }}
              onClick={() => api.openExternalUrl(UNIAPPX_DOWNLOAD_URL)}
            >
              uni-app x 下载 ↗
            </a>
          </Space>
          <Button
            size="small"
            type="primary"
            ghost
            icon={<PlusOutlined />}
            onClick={handleImportDcloudSdk}
          >
            导入 SDK 目录
          </Button>
        </div>
        <div style={{ paddingBottom: 8 }}>
          <Table
            size="small"
            pagination={false}
            rowKey="id"
            dataSource={settings.dcloudSdks}
            locale={{ emptyText: "尚未导入 DCloud 离线 SDK" }}
            columns={[
              {
                title: "版本与目录",
                render: (_, r) => (
                  <div>
                    <Space size={6} wrap>
                      <Text strong style={{ fontSize: 13 }}>
                        {r.label}
                      </Text>
                      <Tag
                        color={
                          r.sdkKind === "uniappx_vapor"
                            ? "purple"
                            : r.sdkKind === "uniappx_vdom"
                            ? "cyan"
                            : "blue"
                        }
                        style={{ margin: 0, fontSize: 11 }}
                      >
                        {r.sdkKind === "uniappx_vapor"
                          ? "uni-app x · Vapor"
                          : r.sdkKind === "uniappx_vdom"
                          ? "uni-app x · VDOM"
                          : "uni-app"}
                      </Tag>
                      <Text type="secondary" style={{ fontSize: 11.5 }}>
                        API {r.defaultCompileSdk} · Gradle {r.gradleVersion}
                      </Text>
                    </Space>
                    <div
                      className="mono"
                      style={{
                        fontSize: 11.5,
                        color: "#64748b",
                        marginTop: 2,
                        wordBreak: "break-all",
                      }}
                    >
                      {r.sdkRoot}
                    </div>
                  </div>
                ),
              },
              {
                title: "",
                width: 60,
                align: "right",
                render: (_, r) => (
                  <Popconfirm
                    title={`移除 ${r.label}？`}
                    okText="移除"
                    cancelText="取消"
                    okButtonProps={{ danger: true }}
                    onConfirm={() => handleRemoveDcloudSdk(r.id)}
                  >
                    <Button type="link" danger size="small">
                      移除
                    </Button>
                  </Popconfirm>
                ),
              },
            ]}
          />
        </div>
      </div>

      {/* 2. 基础运行时 */}
      <div className="settings-card">
        <div className="settings-card-head">
          <span className="settings-card-title">
            基础运行时（JDK / Node / pnpm）
          </span>
          <Segmented
            size="small"
            value={
              draft.mise.mode === "manualPaths" ? "manualPaths" : "managedMise"
            }
            onChange={(v) =>
              onPatchDraft((prev) => ({
                ...prev,
                mise: {
                  ...prev.mise,
                  mode: v === "manualPaths" ? "manualPaths" : "managedMise",
                },
              }))
            }
            options={[
              { label: "自动托管", value: "managedMise" },
              { label: "本机路径", value: "manualPaths" },
            ]}
          />
        </div>

        {draft.mise.mode === "manualPaths" ? (
          <Space
            direction="vertical"
            style={{ width: "100%", paddingBottom: 12 }}
            size={12}
          >
            <div>
              <FieldLabel text="JAVA_HOME" />
              <Space.Compact style={{ width: "100%" }}>
                <Input
                  className="mono"
                  placeholder="例如：C:\Program Files\Java\jdk-17"
                  value={draft.mise.manualJavaHome || ""}
                  onChange={(e) =>
                    onPatchDraft((prev) => ({
                      ...prev,
                      mise: { ...prev.mise, manualJavaHome: e.target.value },
                    }))
                  }
                />
                <Button onClick={handlePickJavaHome}>选择</Button>
              </Space.Compact>
            </div>
            <div>
              <FieldLabel text="Node.js 目录" />
              <Space.Compact style={{ width: "100%" }}>
                <Input
                  className="mono"
                  placeholder="例如：C:\Program Files\nodejs"
                  value={draft.mise.manualNodeDir || ""}
                  onChange={(e) =>
                    onPatchDraft((prev) => ({
                      ...prev,
                      mise: { ...prev.mise, manualNodeDir: e.target.value },
                    }))
                  }
                />
                <Button onClick={handlePickNodeDir}>选择</Button>
              </Space.Compact>
            </div>
          </Space>
        ) : (
          <div style={{ paddingBottom: 8 }}>
            <Table
              size="small"
              pagination={false}
              rowKey={(r) => `${r.name}@${r.version}`}
              dataSource={envStatus?.miseTools || []}
              columns={[
                {
                  title: "运行时",
                  render: (_, r) => (
                    <Space size={6} wrap>
                      <Text className="mono" strong style={{ fontSize: 12.5 }}>
                        {r.name}@{r.version}
                      </Text>
                      <Text type="secondary" style={{ fontSize: 11.5 }}>
                        {r.usedBy}
                      </Text>
                    </Space>
                  ),
                },
                {
                  title: "状态",
                  width: 88,
                  align: "right",
                  render: (_, r) =>
                    r.status === "installed" ? (
                      <Badge status="success" text="就绪" />
                    ) : (
                      <Button
                        size="small"
                        type="link"
                        disabled={!envStatus?.miseAvailable}
                        loading={installingKey === `${r.name}@${r.version}`}
                        onClick={() =>
                          handleInstallSingle("mise", `${r.name}@${r.version}`)
                        }
                      >
                        安装
                      </Button>
                    ),
                },
              ]}
            />
          </div>
        )}
      </div>

      {/* 3. Android SDK 与前端编译器 */}
      <div className="settings-card">
        <div className="settings-card-head">
          <span className="settings-card-title">Android SDK 与前端编译器</span>
          {!envStatus?.sdkmanagerPath && (
            <Button
              size="small"
              type="primary"
              ghost
              loading={installingKey === "android-sdk"}
              onClick={() => handleInstallSingle("bootstrap", "android-sdk")}
            >
              下载轻量 Android SDK
            </Button>
          )}
        </div>

        <div className="setting-row" style={{ paddingTop: 4 }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ fontWeight: 500, fontSize: 13 }}>
              uni-app 前端无头编译器
            </div>
            <div
              className="mono"
              style={{
                fontSize: 11.5,
                color: "#64748b",
                wordBreak: "break-all",
              }}
            >
              {envStatus?.uniCompilerAvailable
                ? envStatus.uniCompilerPath || envStatus.uniCompilerSource
                : "未安装（安装后免开 HBuilderX）"}
            </div>
          </div>
          {envStatus?.uniCompilerAvailable ? (
            <Badge status="success" text="就绪" />
          ) : (
            <Button
              size="small"
              type="primary"
              ghost
              loading={installingKey === "uni-compiler"}
              onClick={() => handleInstallSingle("uni", "uni-compiler")}
            >
              安装
            </Button>
          )}
        </div>

        <div
          style={{
            borderTop: "1px solid #f1f5f9",
            padding: "12px 0",
          }}
        >
          <Space direction="vertical" style={{ width: "100%" }} size={12}>
            <div>
              <FieldLabel text="ANDROID_HOME" />
              <Space.Compact style={{ width: "100%" }}>
                <Input
                  className="mono"
                  value={draft.androidSdkDir}
                  onChange={(e) =>
                    onPatchDraft((prev) => ({
                      ...prev,
                      androidSdkDir: e.target.value,
                    }))
                  }
                />
                <Button onClick={handlePickAndroidSdkDir}>选择</Button>
              </Space.Compact>
            </div>
            <div>
              <FieldLabel
                text="HBuilderX CLI 路径（可选）"
                tip="仅在需要调用本机 HBuilderX cli.exe 编译前端资源时填写，已安装无头编译器时可留空"
              />
              <Input
                className="mono"
                placeholder="可选，例如：D:\HBuilderX\cli.exe"
                value={draft.hbuilderxCliPath}
                onChange={(e) =>
                  onPatchDraft((prev) => ({
                    ...prev,
                    hbuilderxCliPath: e.target.value,
                  }))
                }
              />
            </div>
          </Space>
        </div>

        <div style={{ paddingBottom: 8 }}>
          <Table
            size="small"
            pagination={false}
            rowKey="id"
            dataSource={envStatus?.androidComponents || []}
            columns={[
              {
                title: "Android 组件",
                render: (_, r) => (
                  <Tooltip title={r.id}>
                    <div>
                      <Text style={{ fontSize: 12.5 }}>{r.label}</Text>
                      <Text
                        type="secondary"
                        className="mono"
                        style={{ fontSize: 11, marginLeft: 8 }}
                      >
                        {r.id}
                      </Text>
                    </div>
                  </Tooltip>
                ),
              },
              {
                title: "状态",
                width: 88,
                align: "right",
                render: (_, r) =>
                  r.status === "installed" ? (
                    <Badge status="success" text="就绪" />
                  ) : (
                    <Button
                      size="small"
                      type="link"
                      disabled={!envStatus?.sdkmanagerPath}
                      loading={installingKey === r.id}
                      onClick={() => handleInstallSingle("android", r.id)}
                    >
                      安装
                    </Button>
                  ),
              },
            ]}
          />
        </div>
      </div>
    </Space>
  );
};
