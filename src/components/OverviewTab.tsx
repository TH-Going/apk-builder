import React, { useState } from "react";
import {
  Button,
  Col,
  Row,
  Space,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import {
  ApiOutlined,
  AppstoreOutlined,
  CopyOutlined,
  FolderOpenOutlined,
  SafetyCertificateOutlined,
  SyncOutlined,
} from "@ant-design/icons";
import { api, formatError } from "../api";
import type {
  BuildHistoryItem,
  ModuleRecipe,
  ProjectConfig,
} from "../types";

const { Text } = Typography;

export function getProjectSourceDir(proj: ProjectConfig): string {
  return proj.resourceSource.type === "ExportedDir"
    ? proj.resourceSource.path
    : proj.resourceSource.projectDir;
}

export function getProjectSourceSummary(proj: ProjectConfig): string {
  if (proj.resourceSource.type === "CliViteProject") {
    return `自动编译 · ${proj.resourceSource.packageManager} ${proj.resourceSource.buildScript} · Node ${
      proj.resourceSource.nodeVersion || "20.18.0"
    }`;
  }
  if (proj.resourceSource.type === "ExportedDir") {
    return "已导出 www 资源";
  }
  return "自动无头编译最新代码";
}

interface OverviewTabProps {
  project: ProjectConfig;
  recipes: ModuleRecipe[];
  history: BuildHistoryItem[];
  syncingManifest: boolean;
  onSyncManifest: () => void;
  onJumpToConfigSection: (sectionId: string) => void;
}

export const OverviewTab: React.FC<OverviewTabProps> = ({
  project,
  recipes,
  history,
  syncingManifest,
  onSyncManifest,
  onJumpToConfigSection,
}) => {
  const [showAllHistory, setShowAllHistory] = useState(false);

  const enabledRecipeList = recipes.filter(
    (r) => project.enabledRecipes && project.enabledRecipes[r.id]?.enabled
  );

  const projectHistory = showAllHistory
    ? history
    : history.filter((h) => h.projectId === project.id);

  const copyText = (text: string, label: string) => {
    navigator.clipboard?.writeText(text).catch(() => {});
    message.success(`已复制 ${label}`);
  };

  const handleOpenPath = async (targetPath: string) => {
    if (!targetPath) return;
    try {
      await api.revealInExplorer(targetPath);
    } catch (err) {
      message.error(formatError(err));
    }
  };

  const sourceDir = getProjectSourceDir(project);

  return (
    <div>
      {/* 4 块精简配置摘要（2×2） */}
      <Row gutter={[14, 14]} style={{ marginBottom: 18 }}>
        {/* 1. 项目源码 */}
        <Col xs={24} md={12}>
          <div className="summary-card">
            <div className="summary-card-head">
              <span className="summary-card-title">
                <FolderOpenOutlined style={{ color: "#1677ff" }} />
                项目源码
              </span>
              <Button
                size="small"
                type="link"
                style={{ padding: 0 }}
                onClick={() => handleOpenPath(sourceDir)}
              >
                打开目录
              </Button>
            </div>
            <div
              className="mono"
              style={{
                fontSize: 12,
                color: "#475569",
                whiteSpace: "nowrap",
                overflow: "hidden",
                textOverflow: "ellipsis",
              }}
              title={sourceDir}
            >
              {sourceDir}
            </div>
            <div
              style={{
                marginTop: 8,
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
              }}
            >
              <Text type="secondary" style={{ fontSize: 12 }}>
                {getProjectSourceSummary(project)}
              </Text>
              <Button
                size="small"
                type="text"
                loading={syncingManifest}
                icon={<SyncOutlined />}
                onClick={onSyncManifest}
              >
                同步
              </Button>
            </div>
          </div>
        </Col>

        {/* 2. 签名证书 */}
        <Col xs={24} md={12}>
          <div className="summary-card">
            <div className="summary-card-head">
              <span className="summary-card-title">
                <SafetyCertificateOutlined
                  style={{
                    color: project.signing.hasSavedSecret
                      ? "#52c41a"
                      : "#faad14",
                  }}
                />
                签名证书
              </span>
              <Button
                size="small"
                type="link"
                style={{ padding: 0 }}
                onClick={() => onJumpToConfigSection("sec-signing")}
              >
                管理
              </Button>
            </div>
            <div style={{ fontSize: 12.5, color: "#334155" }}>
              {project.signing.keystorePath ? (
                <Space size={6}>
                  <Text strong className="mono">
                    {project.signing.keyAlias || "未填别名"}
                  </Text>
                  <Tag
                    color={
                      project.signing.hasSavedSecret ? "success" : "warning"
                    }
                    style={{ margin: 0 }}
                  >
                    {project.signing.hasSavedSecret ? "密码已托管" : "未存密码"}
                  </Tag>
                </Space>
              ) : (
                <Text type="warning">尚未配置签名证书</Text>
              )}
            </div>
            <div style={{ marginTop: 8 }}>
              {project.signing.sha1 ? (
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
                            {project.signing.md5
                              .replaceAll(":", "")
                              .toLowerCase()}
                          </div>
                        </div>
                      }
                    >
                      <Button
                        size="small"
                        onClick={() =>
                          copyText(
                            project.signing.md5
                              .replaceAll(":", "")
                              .toLowerCase(),
                            "微信格式 MD5"
                          )
                        }
                      >
                        微信 MD5
                      </Button>
                    </Tooltip>
                  )}
                </Space>
              ) : (
                <Button
                  size="small"
                  type="primary"
                  ghost
                  onClick={() => onJumpToConfigSection("sec-signing")}
                >
                  配置或一键生成证书
                </Button>
              )}
            </div>
          </div>
        </Col>

        {/* 3. 模块与插件 */}
        <Col xs={24} md={12}>
          <div className="summary-card">
            <div className="summary-card-head">
              <span className="summary-card-title">
                <ApiOutlined style={{ color: "#722ed1" }} />
                模块与插件
              </span>
              <Button
                size="small"
                type="link"
                style={{ padding: 0 }}
                onClick={() => onJumpToConfigSection("sec-plugins")}
              >
                管理
              </Button>
            </div>
            <Space wrap size={[6, 6]}>
              {enabledRecipeList.map((r) => (
                <Tag key={r.id} color={r.tagColor} style={{ margin: 0 }}>
                  {r.name}
                </Tag>
              ))}
              {project.uts.detectedModules.length > 0 && (
                <Tag color="purple" style={{ margin: 0 }}>
                  UTS ×{project.uts.detectedModules.length}
                </Tag>
              )}
              {project.nativePlugins.length > 0 && (
                <Tag style={{ margin: 0 }}>
                  AAR ×{project.nativePlugins.length}
                </Tag>
              )}
              {enabledRecipeList.length === 0 &&
                project.uts.detectedModules.length === 0 &&
                project.nativePlugins.length === 0 && (
                  <Text type="secondary" style={{ fontSize: 12.5 }}>
                    未启用三方模块或原生插件
                  </Text>
                )}
            </Space>
          </div>
        </Col>

        {/* 4. 应用与编译摘要 */}
        <Col xs={24} md={12}>
          <div className="summary-card">
            <div className="summary-card-head">
              <span className="summary-card-title">
                <AppstoreOutlined style={{ color: "#0ea5e9" }} />
                应用与编译摘要
              </span>
              <Button
                size="small"
                type="link"
                style={{ padding: 0 }}
                onClick={() => onJumpToConfigSection("sec-basic")}
              >
                编辑
              </Button>
            </div>
            <div
              style={{
                fontSize: 12.5,
                color: "#475569",
                display: "flex",
                flexDirection: "column",
                gap: 4,
              }}
            >
              <div>
                appid <Text className="mono">{project.appId}</Text> · AppKey{" "}
                {project.dcloudAppkey ? (
                  <Text type="success">已填</Text>
                ) : (
                  <Text type="danger">未填</Text>
                )}
              </div>
              <div style={{ fontSize: 12, color: "#64748b" }}>
                图标 {project.icons.iconPath ? "已配" : "未配"} · 启动图{" "}
                {project.icons.splashPath
                  ? project.icons.splashIsNinePatch
                    ? ".9.png"
                    : "已配"
                  : "未配"}{" "}
                · API {project.minSdk}~{project.compileSdk}
              </div>
            </div>
          </div>
        </Col>
      </Row>

      {/* 当前项目最近出包记录 */}
      <div className="config-section" style={{ padding: "14px 18px" }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            marginBottom: 10,
          }}
        >
          <Text strong style={{ fontSize: 14 }}>
            {showAllHistory ? "全部项目出包记录" : "最近出包记录"}
          </Text>
          <Button
            size="small"
            type="link"
            onClick={() => setShowAllHistory((v) => !v)}
          >
            {showAllHistory ? "仅看当前项目" : "查看全部项目"}
          </Button>
        </div>
        <Table
          size="small"
          pagination={false}
          rowKey="id"
          dataSource={projectHistory}
          locale={{
            emptyText: "该项目暂无出包记录，点击右上角「开始打包」生成首个 APK",
          }}
          columns={[
            ...(showAllHistory
              ? [
                  {
                    title: "项目",
                    dataIndex: "projectName",
                    render: (v: string) => <Text strong>{v}</Text>,
                  },
                ]
              : []),
            {
              title: "版本",
              dataIndex: "version",
              className: "mono",
              render: (v: string) => (v || "").replace(/\s*\([^)]*\)\s*$/, ""),
            },
            {
              title: "类型",
              dataIndex: "buildType",
              width: 110,
              render: (v: string) => (
                <Tag
                  color={v === "custom_base" ? "orange" : "blue"}
                  style={{ margin: 0 }}
                >
                  {v === "custom_base"
                    ? "自定义基座"
                    : v === "debug"
                    ? "Debug"
                    : "正式包"}
                </Tag>
              ),
            },
            {
              title: "体积 / 耗时",
              render: (_: unknown, r: BuildHistoryItem) => (
                <Text type="secondary" style={{ fontSize: 12.5 }}>
                  {r.size} · {r.duration}
                </Text>
              ),
            },
            {
              title: "时间",
              dataIndex: "time",
              width: 150,
              render: (v: string) => (
                <Text type="secondary" style={{ fontSize: 12.5 }}>
                  {v}
                </Text>
              ),
            },
            {
              title: "",
              width: 100,
              align: "right",
              render: (_: unknown, r: BuildHistoryItem) => (
                <Button
                  type="link"
                  size="small"
                  icon={<FolderOpenOutlined />}
                  onClick={() => handleOpenPath(r.apkPath)}
                >
                  打开目录
                </Button>
              ),
            },
          ]}
        />
      </div>
    </div>
  );
};
