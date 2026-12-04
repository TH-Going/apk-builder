import React, { useEffect, useMemo, useState } from "react";
import {
  Badge,
  Button,
  Drawer,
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

interface EnvDrawerProps {
  open: boolean;
  onClose: () => void;
  settings: GlobalSettings;
  envStatus: EnvStatusReport | null;
  onRefreshEnv: () => Promise<void>;
  onSaveSettings: (next: GlobalSettings) => Promise<void>;
}

export const EnvDrawer: React.FC<EnvDrawerProps> = ({
  open,
  onClose,
  settings,
  envStatus,
  onRefreshEnv,
  onSaveSettings,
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
    if (settings.mise.mode !== "manualPaths") {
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
      list.push({ type: "bootstrap", id: "android-sdk", label: "轻量 Android SDK" });
    } else {
      (envStatus.androidComponents || []).forEach((c) => {
        if (!isOptionalAndroidComp(c) && c.status !== "installed") {
          list.push({ type: "android", id: c.id, label: c.label });
        }
      });
    }
    if (!envStatus.uniCompilerAvailable) {
      list.push({ type: "uni", id: "uni-compiler", label: "uni-app 无头编译器" });
    }
    return list;
  }, [envStatus, settings]);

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
        const coreIds = ["platforms;android-36", "build-tools;36.0.0", "platform-tools"];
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
      const dir = await api.pickDirectory("选择已解压的 DCloud Android 离线 SDK 根目录");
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
    try {
      const dir = await api.pickDirectory("选择 ANDROID_HOME 目录");
      if (!dir) return;
      await onSaveSettings({ ...settings, androidSdkDir: dir });
      await onRefreshEnv();
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const isEnvReady =
    missingRequired.length === 0 && settings.dcloudSdks.length > 0;

  return (
    <Drawer
      title={
        <Space size={8}>
          <span>环境与 SDK</span>
          {isEnvReady ? (
            <Tooltip title="JDK、Node、Android SDK、无头编译器与 DCloud 离线 SDK 均已配置完成">
              <Tag color="success" style={{ margin: 0, fontWeight: 400 }}>
                编译环境已就绪
              </Tag>
            </Tooltip>
          ) : (
            <Tooltip
              title={
                missingRequired.length > 0
                  ? `缺少：${missingRequired.map((x) => x.label).join("、")}${
                      settings.dcloudSdks.length === 0
                        ? "；且尚未导入 DCloud 离线 SDK"
                        : ""
                    }`
                  : "请先在下方导入 DCloud 官方离线 SDK 目录"
              }
            >
              <Tag color="warning" style={{ margin: 0, fontWeight: 400 }}>
                {missingRequired.length > 0
                  ? `待补齐 ${missingRequired.length} 项`
                  : "未导入离线 SDK"}
              </Tag>
            </Tooltip>
          )}
        </Space>
      }
      placement="right"
      width={620}
      open={open}
      onClose={onClose}
      extra={
        <Space>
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
              一键补齐（{missingRequired.length}）
            </Button>
          )}
        </Space>
      }
    >
      <Space direction="vertical" style={{ width: "100%" }} size={18}>
        {downloadProgress && (
          <div>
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

        {/* 1. DCloud 离线 SDK */}
        <div>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 8,
            }}
          >
            <Space size={8}>
              <Text strong>DCloud 离线 SDK</Text>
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
                      <Text strong>{r.label}</Text>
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
                      style={{ fontSize: 11.5, color: "#64748b", marginTop: 2 }}
                    >
                      {r.sdkRoot}
                    </div>
                  </div>
                ),
              },
              {
                title: "",
                width: 64,
                render: (_, r) => (
                  <Popconfirm
                    title={`移除 ${r.label}？`}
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

        {/* 2. 工具链与编译器 */}
        <div>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 8,
            }}
          >
            <Text strong>基础运行时（JDK / Node / pnpm）</Text>
            <Segmented
              size="small"
              value={
                settings.mise.mode === "manualPaths"
                  ? "manualPaths"
                  : "managedMise"
              }
              onChange={(v) =>
                onSaveSettings({
                  ...settings,
                  mise: {
                    ...settings.mise,
                    mode: v === "manualPaths" ? "manualPaths" : "managedMise",
                  },
                })
              }
              options={[
                { label: "自动托管", value: "managedMise" },
                { label: "本机路径", value: "manualPaths" },
              ]}
            />
          </div>

          {settings.mise.mode === "manualPaths" ? (
            <Space direction="vertical" style={{ width: "100%" }} size={10}>
              <div>
                <FieldLabel text="JAVA_HOME" />
                <Input
                  size="small"
                  className="mono"
                  value={settings.mise.manualJavaHome || ""}
                  onChange={(e) =>
                    onSaveSettings({
                      ...settings,
                      mise: { ...settings.mise, manualJavaHome: e.target.value },
                    })
                  }
                />
              </div>
              <div>
                <FieldLabel text="Node.js 目录" />
                <Input
                  size="small"
                  className="mono"
                  value={settings.mise.manualNodeDir || ""}
                  onChange={(e) =>
                    onSaveSettings({
                      ...settings,
                      mise: { ...settings.mise, manualNodeDir: e.target.value },
                    })
                  }
                />
              </div>
            </Space>
          ) : (
            <Table
              size="small"
              pagination={false}
              rowKey={(r) => `${r.name}@${r.version}`}
              dataSource={envStatus?.miseTools || []}
              columns={[
                {
                  title: "运行时",
                  render: (_, r) => (
                    <Space size={6}>
                      <Text className="mono" strong>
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
                  width: 90,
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
          )}
        </div>

        {/* 3. Android SDK & 无头编译器 */}
        <div>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 8,
            }}
          >
            <Text strong>Android SDK 与无头编译器</Text>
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
            <div>
              <div style={{ fontWeight: 500, fontSize: 13 }}>
                uni-app 前端无头编译器
              </div>
              <div className="mono" style={{ fontSize: 11.5, color: "#64748b" }}>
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

          <div style={{ marginTop: 8, marginBottom: 8 }}>
            <FieldLabel text="ANDROID_HOME" />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                size="small"
                className="mono"
                value={settings.androidSdkDir}
                onChange={(e) =>
                  onSaveSettings({ ...settings, androidSdkDir: e.target.value })
                }
              />
              <Button size="small" onClick={handlePickAndroidSdkDir}>
                更改
              </Button>
            </Space.Compact>
          </div>

          <Table
            size="small"
            pagination={false}
            rowKey="id"
            dataSource={envStatus?.androidComponents || []}
            columns={[
              {
                title: "Android 组件",
                render: (_, r) => (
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
                ),
              },
              {
                title: "状态",
                width: 90,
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
      </Space>
    </Drawer>
  );
};
