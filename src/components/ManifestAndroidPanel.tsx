import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  Button,
  Checkbox,
  Col,
  Divider,
  Input,
  InputNumber,
  Row,
  Segmented,
  Space,
  Spin,
  Tag,
  Typography,
  message,
} from "antd";
import { PlusOutlined, SyncOutlined } from "@ant-design/icons";
import dayjs from "dayjs";
import { api, formatError } from "../api";
import type { ManifestAndroidConfig, ProjectConfig } from "../types";
import { FieldLabel } from "./FieldLabel";

const { Text } = Typography;

const ANDROID_PERMISSIONS_PRESET = [
  { key: "android.permission.INTERNET", label: "网络访问 (INTERNET)" },
  {
    key: "android.permission.ACCESS_NETWORK_STATE",
    label: "网络状态 (ACCESS_NETWORK_STATE)",
  },
  {
    key: "android.permission.ACCESS_WIFI_STATE",
    label: "Wi-Fi 状态 (ACCESS_WIFI_STATE)",
  },
  { key: "android.permission.CAMERA", label: "相机拍照/扫码 (CAMERA)" },
  {
    key: "android.permission.READ_MEDIA_IMAGES",
    label: "读取相册图片 (READ_MEDIA_IMAGES)",
  },
  {
    key: "android.permission.WRITE_EXTERNAL_STORAGE",
    label: "外部存储写入 (WRITE_EXTERNAL_STORAGE)",
  },
  {
    key: "android.permission.ACCESS_FINE_LOCATION",
    label: "精确位置 (ACCESS_FINE_LOCATION)",
  },
  {
    key: "android.permission.ACCESS_COARSE_LOCATION",
    label: "粗略位置 (ACCESS_COARSE_LOCATION)",
  },
  {
    key: "android.permission.BLUETOOTH_CONNECT",
    label: "蓝牙连接 (BLUETOOTH_CONNECT)",
  },
  {
    key: "android.permission.BLUETOOTH_SCAN",
    label: "蓝牙扫描 (BLUETOOTH_SCAN)",
  },
  {
    key: "android.permission.POST_NOTIFICATIONS",
    label: "系统通知 (POST_NOTIFICATIONS)",
  },
  { key: "android.permission.VIBRATE", label: "震动反馈 (VIBRATE)" },
  {
    key: "android.permission.REQUEST_INSTALL_PACKAGES",
    label: "应用内安装更新 (REQUEST_INSTALL_PACKAGES)",
  },
  { key: "android.permission.WAKE_LOCK", label: "保持唤醒 (WAKE_LOCK)" },
];

const ANDROID_APP_MODULES = [
  { key: "Camera", label: "相机 (Camera)" },
  { key: "Barcode", label: "扫码 (Barcode)" },
  { key: "Geolocation", label: "定位 (Geolocation)" },
  { key: "Maps", label: "地图 (Maps)" },
  { key: "Push", label: "消息推送 (Push)" },
  { key: "Payment", label: "支付 (Payment)" },
  { key: "OAuth", label: "登录授权 (OAuth)" },
  { key: "Share", label: "社交分享 (Share)" },
  { key: "Bluetooth", label: "蓝牙 (Bluetooth)" },
  { key: "SQLite", label: "本地数据库 (SQLite)" },
  { key: "VideoPlayer", label: "视频播放 (VideoPlayer)" },
  { key: "Record", label: "录音 (Record)" },
];

function validateAndDeriveVersion(raw: string): {
  valid: boolean;
  versionName?: string;
  versionCode?: number;
  error: string;
} {
  const trimmed = String(raw || "").trim();
  const match = trimmed.match(/^(\d+)\.(\d+)\.(\d+)$/);
  if (!match) {
    return { valid: false, error: "格式须为 x.y.z（如 1.0.5）" };
  }
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  if (major > 99 || minor > 99 || patch > 99) {
    return { valid: false, error: "每段数字需在 0~99 之间" };
  }
  if (major === 0 && minor === 0 && patch === 0) {
    return { valid: false, error: "版本号不能为 0.0.0" };
  }
  const code =
    minor <= 9 && patch <= 9
      ? major * 100 + minor * 10 + patch
      : major * 10000 + minor * 100 + patch;
  return { valid: true, versionName: trimmed, versionCode: code, error: "" };
}

interface ManifestAndroidPanelProps {
  project: ProjectConfig;
  onProjectUpdated: (saved: ProjectConfig) => void;
}

export const ManifestAndroidPanel: React.FC<ManifestAndroidPanelProps> = ({
  project,
  onProjectUpdated,
}) => {
  const [manifestData, setManifestData] =
    useState<ManifestAndroidConfig | null>(null);
  const [loading, setLoading] = useState(true);
  const [syncState, setSyncState] = useState<"synced" | "saving" | "error">(
    "synced"
  );
  const [lastSavedAt, setLastSavedAt] = useState(dayjs().format("HH:mm:ss"));
  const [versionNameDraft, setVersionNameDraft] = useState(
    project.versionName || ""
  );
  const [versionNameError, setVersionNameError] = useState("");
  const [customPerm, setCustomPerm] = useState("");
  const syncTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const loadManifest = useCallback(
    async (showToast = false) => {
      setLoading(true);
      try {
        const data = await api.readManifest(project.id);
        setManifestData(data);
        setVersionNameDraft(data.versionName || "");
        setVersionNameError("");
        setLastSavedAt(dayjs().format("HH:mm:ss"));
        setSyncState("synced");
        if (showToast) {
          message.success("已重新读取 manifest.json");
        }
      } catch (err) {
        message.error(formatError(err));
      } finally {
        setLoading(false);
      }
    },
    [project.id]
  );

  useEffect(() => {
    loadManifest(false);
    return () => {
      if (syncTimerRef.current) clearTimeout(syncTimerRef.current);
    };
  }, [loadManifest]);

  const commitAutoSync = (partial: Partial<ManifestAndroidConfig>) => {
    if (!manifestData) return;
    const next: ManifestAndroidConfig = { ...manifestData, ...partial };
    setManifestData(next);
    setSyncState("saving");

    if (syncTimerRef.current) clearTimeout(syncTimerRef.current);
    syncTimerRef.current = setTimeout(async () => {
      try {
        const savedProj = await api.writeManifest(project.id, next);
        onProjectUpdated(savedProj);
        setLastSavedAt(dayjs().format("HH:mm:ss"));
        setSyncState("synced");
      } catch (err) {
        setSyncState("error");
        message.error(formatError(err));
      }
    }, 320);
  };

  if (loading && !manifestData) {
    return (
      <div style={{ padding: 48, textAlign: "center" }}>
        <Spin tip="正在读取 manifest.json..." />
      </div>
    );
  }

  if (!manifestData) return null;

  const handleAddCustomPermission = () => {
    const raw = customPerm.trim();
    if (!raw) return;
    const fullPerm = raw.includes(".")
      ? raw
      : `android.permission.${raw.toUpperCase()}`;
    if ((manifestData.permissions || []).includes(fullPerm)) {
      message.info("该权限已存在");
      return;
    }
    commitAutoSync({
      permissions: [...(manifestData.permissions || []), fullPerm],
    });
    setCustomPerm("");
  };

  const customPermissions = (manifestData.permissions || []).filter(
    (p) => !ANDROID_PERMISSIONS_PRESET.some((preset) => preset.key === p)
  );

  return (
    <div>
      {/* 顶部文件自动同步状态条 */}
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 10,
          padding: "10px 14px",
          marginBottom: 16,
          background: "#ffffff",
          border: "1px solid #e6ebf2",
          borderRadius: 10,
        }}
      >
        <Space size={6}>
          <span
            className={`status-dot ${syncState === "saving" ? "pulse" : ""}`}
            style={{
              background:
                syncState === "error"
                  ? "#ff4d4f"
                  : syncState === "saving"
                  ? "#1677ff"
                  : "#52c41a",
            }}
          />
          <Text
            style={{
              fontSize: 12.5,
              fontWeight: 500,
              color:
                syncState === "error"
                  ? "#ff4d4f"
                  : syncState === "saving"
                  ? "#1677ff"
                  : "#15803d",
            }}
          >
            {syncState === "saving"
              ? "正在保存..."
              : syncState === "error"
              ? "写入失败，请重试"
              : `最近改动 · ${lastSavedAt}`}
          </Text>
          {!manifestData.manifestPath && (
            <Tag color="warning" style={{ margin: 0, fontSize: 11 }}>
              未定位到物理文件，仅保存在项目配置
            </Tag>
          )}
        </Space>

        <Button
          size="small"
          loading={loading}
          icon={<SyncOutlined />}
          onClick={() => loadManifest(true)}
        >
          重新读取
        </Button>
      </div>

      {/* 分区 1：基础信息 */}
      <div className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">基础信息</span>
        </div>
        <Row gutter={[16, 14]}>
          <Col xs={24} md={8}>
            <FieldLabel text="应用名称 (name)" />
            <Input
              value={manifestData.appName}
              onChange={(e) => commitAutoSync({ appName: e.target.value })}
            />
          </Col>
          <Col xs={24} md={8}>
            <FieldLabel text="appid" />
            <Input
              className="mono"
              value={manifestData.appId}
              onChange={(e) => commitAutoSync({ appId: e.target.value })}
            />
          </Col>
          <Col xs={12} md={4}>
            <FieldLabel
              text="版本名 (versionName)"
              tip="标准三段数字格式，如 1.0.5、2.4.1"
            />
            <Input
              className="mono"
              placeholder="1.0.0"
              status={versionNameError ? "error" : undefined}
              value={versionNameDraft}
              onChange={(e) => {
                const val = e.target.value;
                setVersionNameDraft(val);
                const res = validateAndDeriveVersion(val);
                if (!res.valid) {
                  setVersionNameError(res.error);
                  return;
                }
                setVersionNameError("");
                commitAutoSync({
                  versionName: res.versionName!,
                  versionCode: res.versionCode!,
                });
              }}
            />
            {versionNameError && (
              <div style={{ fontSize: 11.5, color: "#ff4d4f", marginTop: 3 }}>
                {versionNameError}
              </div>
            )}
          </Col>
          <Col xs={12} md={4}>
            <FieldLabel
              text="版本号 (versionCode)"
              tip="根据 versionName 自动计算，不可手动编辑"
            />
            <div className="readonly-value mono">
              {manifestData.versionCode}
            </div>
          </Col>
          <Col span={24}>
            <FieldLabel text="应用描述 (description)" />
            <Input.TextArea
              autoSize={{ minRows: 2, maxRows: 6 }}
              placeholder="简要描述应用用途"
              value={manifestData.description}
              onChange={(e) => commitAutoSync({ description: e.target.value })}
            />
          </Col>
        </Row>
      </div>

      {/* 分区 2：Android 打包与兼容 */}
      <div className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">Android 打包与兼容</span>
          <Text type="secondary" className="mono" style={{ fontSize: 11.5 }}>
            app-plus.distribute.android / compatible
          </Text>
        </div>
        <Row gutter={[16, 14]}>
          <Col xs={12} md={6}>
            <FieldLabel
              text="minSdkVersion"
              tip="最低支持的 Android API 版本（建议 ≥ 21）"
            />
            <InputNumber
              style={{ width: "100%" }}
              min={21}
              max={34}
              value={manifestData.minSdk}
              onChange={(v) => commitAutoSync({ minSdk: v || 21 })}
            />
          </Col>
          <Col xs={12} md={6}>
            <FieldLabel text="targetSdkVersion" tip="目标 Android API 版本" />
            <InputNumber
              style={{ width: "100%" }}
              min={28}
              max={36}
              value={manifestData.targetSdk}
              onChange={(v) => commitAutoSync({ targetSdk: v || 34 })}
            />
          </Col>
          <Col xs={24} md={12}>
            <FieldLabel
              text="URL Scheme (schemes)"
              tip="供外部浏览器或其他 App 唤起当前应用，多个用英文逗号隔开"
            />
            <Input
              className="mono"
              placeholder="例如：myapp"
              value={manifestData.schemes}
              onChange={(e) => commitAutoSync({ schemes: e.target.value })}
            />
          </Col>
          <Col xs={24} md={12}>
            <FieldLabel text="CPU 架构 (abiFilters)" />
            <Checkbox.Group
              value={manifestData.abiFilters}
              onChange={(vals) => {
                const list = vals.map(String);
                if (list.length === 0) {
                  message.warning("至少保留一个 CPU 架构");
                  return;
                }
                commitAutoSync({ abiFilters: list });
              }}
              options={["arm64-v8a", "armeabi-v7a", "x86"]}
            />
          </Col>
          <Col xs={24} md={12}>
            <FieldLabel text="屏幕方向 (orientation)" />
            <Segmented
              size="small"
              value={manifestData.screenOrientation}
              onChange={(v) =>
                commitAutoSync({ screenOrientation: String(v) })
              }
              options={[
                { label: "竖屏锁定", value: "portrait-primary" },
                { label: "横屏锁定", value: "landscape-primary" },
                { label: "跟随旋转", value: "auto" },
              ]}
            />
          </Col>
          <Col span={24}>
            <Space size={20} wrap>
              <Checkbox
                checked={Boolean(manifestData.ignoreVersion)}
                onChange={(e) =>
                  commitAutoSync({ ignoreVersion: e.target.checked })
                }
              >
                忽略 Runtime 版本不匹配提示（compatible.ignoreVersion）
              </Checkbox>
              <Checkbox
                checked={Boolean(manifestData.splashAutoclose)}
                onChange={(e) =>
                  commitAutoSync({ splashAutoclose: e.target.checked })
                }
              >
                自动关闭启动封面（splashscreen.autoclose）
              </Checkbox>
              <Checkbox
                checked={Boolean(manifestData.splashWaiting)}
                onChange={(e) =>
                  commitAutoSync({ splashWaiting: e.target.checked })
                }
              >
                启动时显示等待圈（splashscreen.waiting）
              </Checkbox>
            </Space>
          </Col>
        </Row>
      </div>

      {/* 分区 3：Android 权限声明 */}
      <div className="config-section">
        <div className="config-section-header">
          <Space size={8}>
            <span className="config-section-title">Android 权限声明</span>
            <Tag style={{ margin: 0 }}>
              {(manifestData.permissions || []).length} 项
            </Tag>
          </Space>
          <Text type="secondary" className="mono" style={{ fontSize: 11.5 }}>
            distribute.android.permissions
          </Text>
        </div>
        <Row gutter={[12, 8]}>
          {ANDROID_PERMISSIONS_PRESET.map((perm) => {
            const checked = (manifestData.permissions || []).includes(perm.key);
            return (
              <Col xs={24} md={12} key={perm.key}>
                <Checkbox
                  checked={checked}
                  onChange={(e) => {
                    const prev = manifestData.permissions || [];
                    const next = e.target.checked
                      ? [...prev, perm.key]
                      : prev.filter((x) => x !== perm.key);
                    commitAutoSync({ permissions: next });
                  }}
                >
                  <Text style={{ fontSize: 12.5 }}>{perm.label}</Text>
                </Checkbox>
              </Col>
            );
          })}
        </Row>

        {customPermissions.length > 0 && (
          <div style={{ marginTop: 12 }}>
            <Text
              type="secondary"
              style={{ fontSize: 12, display: "block", marginBottom: 6 }}
            >
              自定义权限：
            </Text>
            <Space wrap size={[6, 6]}>
              {customPermissions.map((p) => (
                <Tag
                  key={p}
                  closable
                  className="mono"
                  onClose={() =>
                    commitAutoSync({
                      permissions: (manifestData.permissions || []).filter(
                        (x) => x !== p
                      ),
                    })
                  }
                >
                  {p}
                </Tag>
              ))}
            </Space>
          </div>
        )}

        <div style={{ marginTop: 12, maxWidth: 420 }}>
          <Space.Compact style={{ width: "100%" }}>
            <Input
              size="small"
              className="mono"
              placeholder="添加自定义权限，如 android.permission.NFC"
              value={customPerm}
              onChange={(e) => setCustomPerm(e.target.value)}
              onPressEnter={handleAddCustomPermission}
            />
            <Button
              size="small"
              icon={<PlusOutlined />}
              onClick={handleAddCustomPermission}
            >
              添加
            </Button>
          </Space.Compact>
        </div>
      </div>

      {/* 分区 4：App 原生模块与隐私弹窗 */}
      <div className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">App 原生模块与隐私弹窗</span>
          <Text type="secondary" className="mono" style={{ fontSize: 11.5 }}>
            app-plus.modules / privacy
          </Text>
        </div>
        <div style={{ marginBottom: 14 }}>
          <FieldLabel text="已启用 App 模块（app-plus.modules）" />
          <Checkbox.Group
            style={{ width: "100%", marginTop: 4 }}
            value={manifestData.modules || []}
            onChange={(vals) => commitAutoSync({ modules: vals.map(String) })}
          >
            <Row gutter={[12, 8]}>
              {ANDROID_APP_MODULES.map((m) => (
                <Col xs={12} md={6} key={m.key}>
                  <Checkbox value={m.key}>
                    <Text style={{ fontSize: 12.5 }}>{m.label}</Text>
                  </Checkbox>
                </Col>
              ))}
            </Row>
          </Checkbox.Group>
        </div>

        <Divider style={{ margin: "12px 0" }} />

        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <div>
            <Text strong style={{ fontSize: 13 }}>
              启动隐私政策弹窗模式 (privacy.prompt)
            </Text>
            <div style={{ fontSize: 12, color: "#64748b" }}>
              控制 Android 首次启动是否弹出原生隐私协议同意弹窗
            </div>
          </div>
          <Segmented
            size="small"
            value={manifestData.privacyPrompt || "template"}
            onChange={(v) => commitAutoSync({ privacyPrompt: String(v) })}
            options={[
              { label: "标准模板", value: "template" },
              { label: "自定义", value: "custom" },
              { label: "不弹窗", value: "none" },
            ]}
          />
        </div>
      </div>
    </div>
  );
};
