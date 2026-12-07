import React, { useState } from "react";
import {
  Button,
  Checkbox,
  Col,
  Collapse,
  Divider,
  Input,
  InputNumber,
  Modal,
  Row,
  Segmented,
  Select,
  Space,
  Switch,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import {
  CodeOutlined,
  CopyOutlined,
  FolderOpenOutlined,
  FolderOutlined,
  KeyOutlined,
  PlusOutlined,
  ReloadOutlined,
  SafetyCertificateOutlined,
  SaveOutlined,
  SyncOutlined,
} from "@ant-design/icons";
import { api, formatError } from "../api";
import type {
  GlobalSettings,
  ModuleRecipe,
  NativePluginItem,
  ProjectConfig,
} from "../types";
import { FieldLabel } from "./FieldLabel";
import { getProjectSourceDir } from "./OverviewTab";
import { isUniAppXKind } from "../utils/projectKind";
import { formatDisplayDateTime } from "../utils/dateFormat";

const { Text } = Typography;

function normalizeFingerprint(val?: string): string {
  return (val || "").replace(/[^a-fA-F0-9]/g, "").toUpperCase();
}

function getAppKeyValidation(
  appkey: string,
  signing: ProjectConfig["signing"]
): { status: "error" | "warning"; message: string } | null {
  const trimmed = appkey.trim();
  if (!trimmed) return null;

  const keyHex = normalizeFingerprint(trimmed);
  const certFps = [signing.sha1, signing.md5, signing.sha256]
    .map(normalizeFingerprint)
    .filter(Boolean);

  if (trimmed.includes(":") || (keyHex.length > 0 && certFps.includes(keyHex))) {
    return {
      status: "error",
      message:
        "检测到填写的是证书指纹（SHA1/MD5/SHA256），不是 DCloud AppKey！SHA1 仅用于去 DCloud 开发者中心申请，请填入后台生成的 32 位纯字符 AppKey。",
    };
  }

  if (/\s/.test(trimmed) || !/^[A-Za-z0-9]{32}$/.test(trimmed)) {
    return {
      status: "warning",
      message: "DCloud AppKey 通常为 32 位字母数字字符串（不含冒号或空格）。",
    };
  }

  return null;
}

interface ConfigTabProps {
  project: ProjectConfig;
  settings: GlobalSettings;
  recipes: ModuleRecipe[];
  syncingManifest: boolean;
  onPatchProject: (partial: Partial<ProjectConfig>) => void;
  onSaveProject: (proj: ProjectConfig) => Promise<void>;
  onSyncManifest: () => void;
  onReloadRecipes: () => Promise<void>;
  onGoManifestTab: () => void;
}

export const ConfigTab: React.FC<ConfigTabProps> = React.memo(({
  project,
  settings,
  recipes,
  syncingManifest,
  onPatchProject,
  onSaveProject,
  onSyncManifest,
  onReloadRecipes,
  onGoManifestTab,
}) => {
  const [saving, setSaving] = useState(false);
  const [reloadingRecipes, setReloadingRecipes] = useState(false);
  const [storePassInput, setStorePassInput] = useState("");
  const [keyPassInput, setKeyPassInput] = useState("");
  const [savingSecret, setSavingSecret] = useState(false);
  const [recipeJsonModal, setRecipeJsonModal] = useState<ModuleRecipe | null>(
    null
  );

  const [keygenOpen, setKeygenOpen] = useState(false);
  const [generatingKey, setGeneratingKey] = useState(false);
  const [keygenDraft, setKeygenDraft] = useState({
    keystorePath: `${settings.dataRoot}\\certs\\${project.id || "app"}-release.jks`,
    keyAlias: "release-key",
    storePassword: "",
    commonName: "Internal Corp",
    validityYears: 30,
  });

  const [newPluginOpen, setNewPluginOpen] = useState(false);
  const [pluginDraft, setPluginDraft] = useState({
    name: "",
    aarPath: "",
    className: "",
    type: "module",
    hooksClass: "",
  });

  const isUniAppX = isUniAppXKind(project.projectKind);
  const appkeyValidation = isUniAppX
    ? null
    : getAppKeyValidation(project.dcloudAppkey, project.signing);

  const copyText = (text: string, label: string) => {
    navigator.clipboard?.writeText(text).catch(() => {});
    message.success(`已复制 ${label}`);
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveProject(project);
      message.success("配置已保存");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setSaving(false);
    }
  };

  const handleOpenSourceDir = async () => {
    const dir = getProjectSourceDir(project);
    if (!dir) return;
    try {
      await api.revealInExplorer(dir);
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handlePickImage = async (field: "iconPath" | "splashPath" | "pushPath", title: string) => {
    try {
      const file = await api.pickFile(title, ["png", "jpg", "jpeg", "webp"]);
      if (!file) return;
      if (field === "splashPath") {
        onPatchProject({
          icons: {
            ...project.icons,
            splashPath: file,
            splashIsNinePatch: file.toLowerCase().endsWith(".9.png"),
          },
        });
      } else {
        onPatchProject({
          icons: { ...project.icons, [field]: file },
        });
      }
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handlePickKeystore = async () => {
    try {
      const file = await api.pickFile("选择 Keystore 签名证书", [
        "jks",
        "keystore",
        "p12",
      ]);
      if (!file) return;
      onPatchProject({
        signing: { ...project.signing, keystorePath: file },
      });
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handleSaveSecretAndInspect = async () => {
    if (!storePassInput) {
      message.warning("请输入 Store Password");
      return;
    }
    setSavingSecret(true);
    try {
      await onSaveProject(project);
      await api.saveSigningSecret(
        project.id,
        storePassInput,
        keyPassInput || storePassInput
      );
      let updated: ProjectConfig = {
        ...project,
        signing: { ...project.signing, hasSavedSecret: true },
      };
      if (project.signing.keystorePath) {
        try {
          const info = await api.inspectKeystore({
            keystorePath: project.signing.keystorePath,
            preferredAlias: project.signing.keyAlias,
            storePassword: storePassInput,
            projectId: project.id,
          });
          updated = {
            ...updated,
            signing: {
              ...updated.signing,
              keyAlias: info.keyAlias || updated.signing.keyAlias,
              sha1: info.sha1,
              md5: info.md5,
              sha256: info.sha256,
              validUntil: info.validUntil,
              hasSavedSecret: true,
            },
          };
        } catch (inspectErr) {
          message.warning(`密码已保存，但读取指纹失败：${formatError(inspectErr)}`);
        }
      }
      await onSaveProject(updated);
      setStorePassInput("");
      setKeyPassInput("");
      message.success("密码已加密保存至 Windows 凭据库");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setSavingSecret(false);
    }
  };

  const handleGenerateKeystore = async () => {
    if (keygenDraft.storePassword.length < 6) {
      message.warning("密码至少 6 位");
      return;
    }
    setGeneratingKey(true);
    try {
      const info = await api.generateKeystore({
        projectId: project.id,
        keystorePath: keygenDraft.keystorePath,
        keyAlias: keygenDraft.keyAlias,
        storePassword: keygenDraft.storePassword,
        keyPassword: keygenDraft.storePassword,
        commonName: keygenDraft.commonName,
        validityYears: keygenDraft.validityYears,
      });
      const updated: ProjectConfig = {
        ...project,
        signing: {
          keystorePath: info.keystorePath,
          keyAlias: info.keyAlias,
          hasSavedSecret: true,
          sha1: info.sha1,
          md5: info.md5,
          sha256: info.sha256,
          validUntil: info.validUntil,
        },
      };
      await onSaveProject(updated);
      setKeygenOpen(false);
      setKeygenDraft((prev) => ({ ...prev, storePassword: "" }));
      message.success("证书已生成，密码已写入凭据库");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setGeneratingKey(false);
    }
  };

  const handlePickAndInspectAar = async () => {
    try {
      const file = await api.pickFile("选择 Android 原生插件 (.aar)", ["aar"]);
      if (!file) return;
      const info = await api.inspectAar(file);
      setPluginDraft((prev) => ({
        ...prev,
        aarPath: file,
        name:
          prev.name ||
          info.fileName.replace(/\.aar$/i, "").replace(/[^A-Za-z0-9_-]/g, ""),
        className: prev.className || info.candidateClasses[0] || "",
      }));
      message.success("已解析 AAR 元信息");
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const handleAddPlugin = () => {
    if (!pluginDraft.name.trim() || !pluginDraft.className.trim()) {
      message.warning("请填写插件名和入口类名");
      return;
    }
    const nextItem: NativePluginItem = {
      id: `np-${Date.now()}`,
      name: pluginDraft.name.trim(),
      aarPath: pluginDraft.aarPath.trim(),
      className: pluginDraft.className.trim(),
      type: pluginDraft.type,
      hooksClass: pluginDraft.hooksClass.trim(),
    };
    onPatchProject({
      nativePlugins: [...project.nativePlugins, nextItem],
    });
    setPluginDraft({
      name: "",
      aarPath: "",
      className: "",
      type: "module",
      hooksClass: "",
    });
    setNewPluginOpen(false);
    message.success("已添加 AAR 插件（记得保存配置）");
  };

  const handleReloadRecipesClick = async () => {
    setReloadingRecipes(true);
    try {
      await onReloadRecipes();
      message.success("已热重载模块配方");
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setReloadingRecipes(false);
    }
  };

  const sourceDir = getProjectSourceDir(project);

  return (
    <div>
      {/* 分区 1：基础标识 */}
      <div id="sec-basic" className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">基础标识</span>
          <Space size={8}>
            <Button
              size="small"
              loading={syncingManifest}
              icon={<SyncOutlined />}
              onClick={onSyncManifest}
            >
              从 manifest.json 同步
            </Button>
            <Button
              size="small"
              type="primary"
              ghost
              loading={saving}
              icon={<SaveOutlined />}
              onClick={handleSave}
            >
              保存更改
            </Button>
          </Space>
        </div>

        {/* 自动读取自 manifest.json 与本地工程的只读信息 */}
        <div className="readonly-box" style={{ marginBottom: 14 }}>
          <Row gutter={[16, 12]} align="middle">
            <Col xs={24} md={10}>
              <FieldLabel text="应用名称" />
              <div style={{ fontWeight: 600, fontSize: 13.5, color: "#0f172a" }}>
                {project.appName}
              </div>
            </Col>
            <Col xs={24} md={10}>
              <FieldLabel text="appid" />
              <div
                className="mono"
                style={{ fontWeight: 500, fontSize: 13, color: "#0f172a" }}
              >
                {project.appId}
              </div>
            </Col>
            <Col xs={24} md={4} style={{ textAlign: "right" }}>
              <a style={{ fontSize: 12 }} onClick={onGoManifestTab}>
                编辑 manifest ↗
              </a>
            </Col>
            <Col
              span={24}
              style={{ borderTop: "1px solid #e6ebf2", paddingTop: 10 }}
            >
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 12,
                }}
              >
                <div style={{ minWidth: 0 }}>
                  <FieldLabel text="项目源码目录" />
                  <div
                    className="mono"
                    style={{
                      fontSize: 12.5,
                      color: "#334155",
                      whiteSpace: "nowrap",
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                    }}
                    title={sourceDir}
                  >
                    {sourceDir}
                  </div>
                </div>
                <Button
                  size="small"
                  icon={<FolderOpenOutlined />}
                  onClick={handleOpenSourceDir}
                >
                  打开目录
                </Button>
              </div>
            </Col>
          </Row>
        </div>

        {/* 离线打包专属可编辑项 */}
        <Row gutter={[16, 14]}>
          <Col xs={24} md={10}>
            <FieldLabel
              text="Android 包名 (applicationId)"
              tip="离线打包用包名；若 manifest.json 配了 packagename，同步时会自动带入"
            />
            <Input
              className="mono"
              value={project.applicationId}
              onChange={(e) =>
                onPatchProject({ applicationId: e.target.value })
              }
            />
          </Col>
          <Col xs={24} md={14}>
            <FieldLabel
              text={isUniAppX ? "DCloud AppKey（uni-app x 可选）" : "DCloud AppKey"}
              tip={
                isUniAppX
                  ? "uni-app x 原生 SDK 使用 DCLOUD_UNI_APPID 启动，通常无需传统 5+ AppKey"
                  : "在 DCloud 开发者后台使用包名 + SHA1 + appid 申请"
              }
            />
            <Input
              className="mono"
              status={
                appkeyValidation?.status === "error"
                  ? "error"
                  : appkeyValidation?.status === "warning"
                  ? "warning"
                  : undefined
              }
              placeholder={
                isUniAppX
                  ? "uni-app x 可留空"
                  : "填写 DCloud 离线打包 AppKey"
              }
              value={project.dcloudAppkey}
              onChange={(e) => onPatchProject({ dcloudAppkey: e.target.value })}
            />
            {appkeyValidation && (
              <div
                style={{
                  fontSize: 11.5,
                  marginTop: 4,
                  color:
                    appkeyValidation.status === "error" ? "#ff4d4f" : "#d97706",
                }}
              >
                {appkeyValidation.message}
              </div>
            )}
          </Col>
        </Row>
      </div>

      {/* 分区 2：应用图标与启动图 */}
      <div id="sec-resource" className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">应用图标与启动图</span>
        </div>
        <Row gutter={[16, 14]}>
          <Col xs={24} md={8}>
            <FieldLabel
              text="应用图标"
              tip="推荐 1024×1024 PNG，构建时自动切多密度图"
            />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                size="small"
                className="mono"
                value={project.icons.iconPath}
                onChange={(e) =>
                  onPatchProject({
                    icons: { ...project.icons, iconPath: e.target.value },
                  })
                }
              />
              <Button
                size="small"
                icon={<FolderOutlined />}
                onClick={() => handlePickImage("iconPath", "选择应用图标")}
              />
            </Space.Compact>
          </Col>
          <Col xs={24} md={8}>
            <FieldLabel text="启动图" tip="支持普通 PNG 或 .9.png 原样透传" />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                size="small"
                className="mono"
                value={project.icons.splashPath}
                onChange={(e) =>
                  onPatchProject({
                    icons: {
                      ...project.icons,
                      splashPath: e.target.value,
                      splashIsNinePatch: e.target.value
                        .toLowerCase()
                        .endsWith(".9.png"),
                    },
                  })
                }
              />
              <Button
                size="small"
                icon={<FolderOutlined />}
                onClick={() => handlePickImage("splashPath", "选择启动图")}
              />
            </Space.Compact>
          </Col>
          <Col xs={24} md={8}>
            <FieldLabel text="推送图标（可选）" />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                size="small"
                className="mono"
                value={project.icons.pushPath}
                onChange={(e) =>
                  onPatchProject({
                    icons: { ...project.icons, pushPath: e.target.value },
                  })
                }
              />
              <Button
                size="small"
                icon={<FolderOutlined />}
                onClick={() => handlePickImage("pushPath", "选择推送图标")}
              />
            </Space.Compact>
          </Col>
        </Row>
      </div>

      {/* 分区 3：三方模块与原生插件 */}
      <div id="sec-plugins" className="config-section">
        <div className="config-section-header">
          <span className="config-section-title">三方模块与原生插件</span>
          <Space>
            <Button
              size="small"
              loading={reloadingRecipes}
              icon={<ReloadOutlined />}
              onClick={handleReloadRecipesClick}
            >
              重载配方
            </Button>
            <Button
              size="small"
              type="primary"
              ghost
              icon={<PlusOutlined />}
              onClick={() => setNewPluginOpen(true)}
            >
              添加自研 AAR
            </Button>
          </Space>
        </div>

        <Space direction="vertical" style={{ width: "100%" }} size={8}>
          {recipes.map((recipe) => {
            const st = project.enabledRecipes?.[recipe.id] || {
              enabled: false,
              params: {},
            };
            return (
              <div
                key={recipe.id}
                className={`recipe-row ${st.enabled ? "enabled" : ""}`}
              >
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                  }}
                >
                  <Space size={10} wrap>
                    <Switch
                      size="small"
                      checked={st.enabled}
                      onChange={(checked) =>
                        onPatchProject({
                          enabledRecipes: {
                            ...project.enabledRecipes,
                            [recipe.id]: {
                              enabled: checked,
                              params: st.params || {},
                            },
                          },
                        })
                      }
                    />
                    <Text strong style={{ fontSize: 13.5 }}>
                      {recipe.name}
                    </Text>
                    <Tag
                      color={recipe.tagColor}
                      style={{ margin: 0, fontSize: 11 }}
                    >
                      {recipe.category}
                    </Tag>
                    <Text type="secondary" style={{ fontSize: 12 }}>
                      {recipe.description}
                    </Text>
                  </Space>
                  <Tooltip title="查看配方 JSON">
                    <Button
                      type="text"
                      size="small"
                      icon={<CodeOutlined />}
                      onClick={() => setRecipeJsonModal(recipe)}
                    />
                  </Tooltip>
                </div>

                {st.enabled && recipe.fields.length > 0 && (
                  <Row
                    gutter={[12, 10]}
                    style={{
                      marginTop: 10,
                      paddingTop: 10,
                      borderTop: "1px dashed #d9e6f7",
                      marginLeft: 32,
                    }}
                  >
                    {recipe.fields.map((field) => (
                      <Col xs={24} md={12} key={field.key}>
                        <div className="field-label">
                          {field.required && <Text type="danger">*</Text>}
                          <span>{field.label}</span>
                        </div>
                        {field.fieldType === "readonly_info" ? (
                          <Text type="secondary" style={{ fontSize: 12 }}>
                            {field.placeholder}
                          </Text>
                        ) : (
                          <Input
                            size="small"
                            className="mono"
                            placeholder={field.placeholder}
                            value={st.params?.[field.key] || ""}
                            onChange={(e) =>
                              onPatchProject({
                                enabledRecipes: {
                                  ...project.enabledRecipes,
                                  [recipe.id]: {
                                    enabled: true,
                                    params: {
                                      ...(st.params || {}),
                                      [field.key]: e.target.value,
                                    },
                                  },
                                },
                              })
                            }
                          />
                        )}
                      </Col>
                    ))}
                  </Row>
                )}
              </div>
            );
          })}
        </Space>

        <Divider style={{ margin: "14px 0" }} />

        {/* UTS 与自研 AAR 紧凑并排 */}
        <Row gutter={16}>
          <Col xs={24} md={12}>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                marginBottom: 8,
              }}
            >
              <Text strong style={{ fontSize: 13 }}>
                UTS 原生插件
              </Text>
              <Segmented
                size="small"
                value={project.uts.mode}
                onChange={(v) =>
                  onPatchProject({ uts: { ...project.uts, mode: String(v) } })
                }
                options={[
                  { label: "自动", value: "auto" },
                  { label: "强制", value: "force" },
                  { label: "关闭", value: "disable" },
                ]}
              />
            </div>
            {project.uts.detectedModules.length > 0 ? (
              <Space wrap size={[6, 6]}>
                {project.uts.detectedModules.map((m) => (
                  <Tag color="purple" key={m}>
                    {m}
                  </Tag>
                ))}
              </Space>
            ) : (
              <Text type="secondary" style={{ fontSize: 12 }}>
                未检测到 uni_modules/utssdk
              </Text>
            )}
          </Col>

          <Col xs={24} md={12}>
            <Text
              strong
              style={{ fontSize: 13, display: "block", marginBottom: 8 }}
            >
              自研 AAR 插件（{project.nativePlugins.length}）
            </Text>
            {project.nativePlugins.length === 0 ? (
              <Text type="secondary" style={{ fontSize: 12 }}>
                暂无本地 AAR 插件
              </Text>
            ) : (
              <Space direction="vertical" style={{ width: "100%" }} size={6}>
                {project.nativePlugins.map((np) => (
                  <div
                    key={np.id}
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      padding: "6px 10px",
                      background: "#f8fafc",
                      borderRadius: 6,
                    }}
                  >
                    <div>
                      <Text strong style={{ fontSize: 12.5 }}>
                        {np.name}
                      </Text>
                      <div
                        className="mono"
                        style={{ fontSize: 11, color: "#64748b" }}
                      >
                        {np.className}
                      </div>
                    </div>
                    <Button
                      type="link"
                      danger
                      size="small"
                      onClick={() =>
                        onPatchProject({
                          nativePlugins: project.nativePlugins.filter(
                            (x) => x.id !== np.id
                          ),
                        })
                      }
                    >
                      移除
                    </Button>
                  </div>
                ))}
              </Space>
            )}
          </Col>
        </Row>
      </div>

      {/* 分区 4：签名证书 */}
      <div id="sec-signing" className="config-section">
        <div className="config-section-header">
          <Space size={8}>
            <span className="config-section-title">签名证书</span>
            <Tag
              color={project.signing.hasSavedSecret ? "success" : "warning"}
              style={{ margin: 0 }}
            >
              {project.signing.hasSavedSecret ? "密码已加密托管" : "未保存密码"}
            </Tag>
          </Space>
          <Button
            size="small"
            type="primary"
            ghost
            icon={<KeyOutlined />}
            onClick={() => {
              setKeygenDraft({
                keystorePath: `${settings.dataRoot}\\certs\\${project.id || "app"}-release.jks`,
                keyAlias: project.signing.keyAlias || "release-key",
                storePassword: "",
                commonName: "Internal Corp",
                validityYears: 30,
              });
              setKeygenOpen(true);
            }}
          >
            一键生成新证书
          </Button>
        </div>

        <Row gutter={[16, 14]}>
          <Col xs={24} md={14}>
            <FieldLabel text="签名证书文件 (.jks / .keystore)" />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                className="mono"
                value={project.signing.keystorePath}
                onChange={(e) =>
                  onPatchProject({
                    signing: { ...project.signing, keystorePath: e.target.value },
                  })
                }
              />
              <Button icon={<FolderOutlined />} onClick={handlePickKeystore}>
                选择
              </Button>
            </Space.Compact>
          </Col>
          <Col xs={24} md={10}>
            <FieldLabel text="密钥别名 (Key Alias)" />
            <Input
              className="mono"
              value={project.signing.keyAlias}
              onChange={(e) =>
                onPatchProject({
                  signing: { ...project.signing, keyAlias: e.target.value },
                })
              }
            />
          </Col>
          <Col xs={24} md={10}>
            <FieldLabel text="证书库密码（留空保持已存密码）" />
            <Input.Password
              placeholder="••••••••"
              value={storePassInput}
              onChange={(e) => setStorePassInput(e.target.value)}
            />
          </Col>
          <Col xs={24} md={10}>
            <FieldLabel text="密钥密码（留空同证书库密码）" />
            <Input.Password
              placeholder="••••••••"
              value={keyPassInput}
              onChange={(e) => setKeyPassInput(e.target.value)}
            />
          </Col>
          <Col xs={24} md={4} style={{ display: "flex", alignItems: "flex-end" }}>
            <Button
              block
              type="primary"
              loading={savingSecret}
              onClick={handleSaveSecretAndInspect}
            >
              保存凭据
            </Button>
          </Col>
        </Row>

        {project.signing.sha1 && (
          <div
            style={{
              marginTop: 14,
              padding: "8px 12px",
              background: "#f8fafc",
              border: "1px solid #edf2f7",
              borderRadius: 8,
              fontSize: 12,
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              flexWrap: "wrap",
              gap: 8,
            }}
          >
            <Space size={6}>
              <SafetyCertificateOutlined style={{ color: "#52c41a" }} />
              <Text type="secondary">
                证书指纹已就绪
                {project.signing.validUntil
                  ? ` · 有效期至 ${formatDisplayDateTime(project.signing.validUntil)}`
                  : ""}
              </Text>
            </Space>
            <Space size={6}>
              <Tooltip
                overlayStyle={{ maxWidth: 440 }}
                title={
                  <span className="mono" style={{ fontSize: 11.5 }}>
                    SHA1: {project.signing.sha1}
                  </span>
                }
              >
                <Button
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyText(project.signing.sha1, "SHA1")}
                >
                  复制 SHA1
                </Button>
              </Tooltip>
              {project.signing.md5 && (
                <Tooltip
                  overlayStyle={{ maxWidth: 440 }}
                  title={
                    <div className="mono" style={{ fontSize: 11.5 }}>
                      <div>MD5: {project.signing.md5}</div>
                      <div style={{ opacity: 0.8 }}>
                        微信格式:{" "}
                        {project.signing.md5.replaceAll(":", "").toLowerCase()}
                      </div>
                    </div>
                  }
                >
                  <Button
                    size="small"
                    icon={<CopyOutlined />}
                    onClick={() =>
                      copyText(
                        project.signing.md5.replaceAll(":", "").toLowerCase(),
                        "微信 MD5"
                      )
                    }
                  >
                    微信 MD5
                  </Button>
                </Tooltip>
              )}
            </Space>
          </div>
        )}
      </div>

      {/* 分区 5：高级编译参数（默认折叠） */}
      <Collapse
        style={{
          background: "#ffffff",
          borderRadius: 10,
          borderColor: "#e6ebf2",
        }}
        items={[
          {
            key: "advanced",
            label: (
              <Space size={10}>
                <Text strong>高级编译参数</Text>
                <Text type="secondary" style={{ fontSize: 12 }}>
                  API {project.minSdk}~{project.compileSdk} ·{" "}
                  {project.abiFilters.join("/")} · 外观:{" "}
                  {project.darkMode === "dark"
                    ? "深色"
                    : project.darkMode === "auto"
                    ? "跟随系统"
                    : "浅色"}
                </Text>
              </Space>
            ),
            children: (
              <Row gutter={[16, 14]}>
                <Col xs={8}>
                  <FieldLabel text="compileSdk" />
                  <InputNumber
                    style={{ width: "100%" }}
                    min={30}
                    max={36}
                    value={project.compileSdk}
                    onChange={(v) => onPatchProject({ compileSdk: v || 36 })}
                  />
                </Col>
                <Col xs={8}>
                  <FieldLabel
                    text="targetSdk"
                    tip="自动读取自 manifest.json；targetSdk ≥ 34 时自动注入 useLegacyPackaging 兼容配置"
                    extra={
                      <Text type="secondary" style={{ fontSize: 11 }}>
                        manifest.json
                      </Text>
                    }
                  />
                  <div className="readonly-value mono">{project.targetSdk}</div>
                </Col>
                <Col xs={8}>
                  <FieldLabel
                    text="minSdk"
                    tip="自动读取自 manifest.json（只读）"
                    extra={
                      <Text type="secondary" style={{ fontSize: 11 }}>
                        manifest.json
                      </Text>
                    }
                  />
                  <div className="readonly-value mono">{project.minSdk}</div>
                </Col>
                <Col xs={24} md={12}>
                  <FieldLabel
                    text="CPU 架构过滤 (abiFilters)"
                    tip="自动读取自 manifest.json 的 distribute.android.abiFilters（只读）"
                    extra={
                      <Text type="secondary" style={{ fontSize: 11 }}>
                        manifest.json
                      </Text>
                    }
                  />
                  <div className="readonly-value">
                    <Space wrap size={[6, 4]}>
                      {project.abiFilters.map((abi) => (
                        <Tag key={abi} className="mono" style={{ margin: 0 }}>
                          {abi}
                        </Tag>
                      ))}
                    </Space>
                  </div>
                </Col>
                <Col xs={24} md={12}>
                  <FieldLabel text="外观主题" />
                  <Segmented
                    size="small"
                    value={project.darkMode}
                    onChange={(v) => onPatchProject({ darkMode: String(v) })}
                    options={[
                      { label: "浅色", value: "light" },
                      { label: "深色", value: "dark" },
                      { label: "跟随系统", value: "auto" },
                    ]}
                  />
                </Col>
                <Col span={24}>
                  <Space size={20} wrap>
                    <Checkbox
                      checked={project.googlePlayCompliant}
                      onChange={(e) =>
                        onPatchProject({
                          googlePlayCompliant: e.target.checked,
                        })
                      }
                    >
                      上架 Google Play（自动剔除应用内更新 AAR）
                    </Checkbox>
                    <Checkbox
                      checked={project.minifyEnabled}
                      onChange={(e) =>
                        onPatchProject({ minifyEnabled: e.target.checked })
                      }
                    >
                      启用 ProGuard 混淆
                    </Checkbox>
                  </Space>
                </Col>
                <Col span={24}>
                  <FieldLabel text="自定义输出目录（留空使用全局默认目录）" />
                  <Input
                    className="mono"
                    placeholder={settings.defaultOutputDir}
                    value={project.outputDirOverride || ""}
                    onChange={(e) =>
                      onPatchProject({ outputDirOverride: e.target.value })
                    }
                  />
                </Col>
              </Row>
            ),
          },
        ]}
      />

      {/* 配方 JSON 查看 */}
      <Modal
        title={`配方定义：${recipeJsonModal?.name || ""}`}
        open={Boolean(recipeJsonModal)}
        onCancel={() => setRecipeJsonModal(null)}
        footer={<Button onClick={() => setRecipeJsonModal(null)}>关闭</Button>}
        width={560}
      >
        <pre
          style={{
            background: "#0f172a",
            color: "#d6deeb",
            padding: 12,
            borderRadius: 8,
            fontSize: 12,
            maxHeight: 360,
            overflow: "auto",
          }}
        >
          {recipeJsonModal ? JSON.stringify(recipeJsonModal, null, 2) : ""}
        </pre>
      </Modal>

      {/* 一键生成证书 */}
      <Modal
        title="一键生成签名证书 (.jks)"
        open={keygenOpen}
        confirmLoading={generatingKey}
        okText="生成证书"
        cancelText="取消"
        onCancel={() => setKeygenOpen(false)}
        onOk={handleGenerateKeystore}
      >
        <Space direction="vertical" style={{ width: "100%" }} size={10}>
          <div>
            <FieldLabel text="保存路径" />
            <Input
              className="mono"
              value={keygenDraft.keystorePath}
              onChange={(e) =>
                setKeygenDraft({ ...keygenDraft, keystorePath: e.target.value })
              }
            />
          </div>
          <Row gutter={10}>
            <Col span={12}>
              <FieldLabel text="密钥别名 (Key Alias)" />
              <Input
                className="mono"
                value={keygenDraft.keyAlias}
                onChange={(e) =>
                  setKeygenDraft({ ...keygenDraft, keyAlias: e.target.value })
                }
              />
            </Col>
            <Col span={12}>
              <FieldLabel text="密码（至少 6 位）" />
              <Input.Password
                value={keygenDraft.storePassword}
                onChange={(e) =>
                  setKeygenDraft({
                    ...keygenDraft,
                    storePassword: e.target.value,
                  })
                }
              />
            </Col>
          </Row>
        </Space>
      </Modal>

      {/* 添加自研 AAR */}
      <Modal
        title="添加自研原生插件 (.aar)"
        open={newPluginOpen}
        okText="添加插件"
        cancelText="取消"
        onCancel={() => setNewPluginOpen(false)}
        onOk={handleAddPlugin}
      >
        <Space direction="vertical" style={{ width: "100%" }} size={10}>
          <div>
            <FieldLabel text="AAR 文件路径" />
            <Space.Compact style={{ width: "100%" }}>
              <Input
                className="mono"
                value={pluginDraft.aarPath}
                onChange={(e) =>
                  setPluginDraft({ ...pluginDraft, aarPath: e.target.value })
                }
              />
              <Button onClick={handlePickAndInspectAar}>选择解析</Button>
            </Space.Compact>
          </div>
          <Row gutter={10}>
            <Col span={14}>
              <FieldLabel text="插件名称" />
              <Input
                className="mono"
                value={pluginDraft.name}
                onChange={(e) =>
                  setPluginDraft({ ...pluginDraft, name: e.target.value })
                }
              />
            </Col>
            <Col span={10}>
              <FieldLabel text="类型" />
              <Select
                style={{ width: "100%" }}
                value={pluginDraft.type}
                onChange={(v) => setPluginDraft({ ...pluginDraft, type: v })}
                options={[
                  { value: "module", label: "功能模块 (module)" },
                  { value: "component", label: "原生组件 (component)" },
                ]}
              />
            </Col>
          </Row>
          <div>
            <FieldLabel text="入口类名" />
            <Input
              className="mono"
              value={pluginDraft.className}
              onChange={(e) =>
                setPluginDraft({ ...pluginDraft, className: e.target.value })
              }
            />
          </div>
        </Space>
      </Modal>
    </div>
  );
});
