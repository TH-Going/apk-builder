import React, { useEffect, useMemo, useState } from "react";
import {
  Button,
  Checkbox,
  Col,
  Modal,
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
  DeleteOutlined,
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
  return "";
}

interface OverviewTabProps {
  project: ProjectConfig;
  recipes: ModuleRecipe[];
  history: BuildHistoryItem[];
  syncingManifest: boolean;
  onSyncManifest: () => void;
  onJumpToConfigSection: (sectionId: string) => void;
  onHistoryChanged: () => Promise<void> | void;
}

export const OverviewTab: React.FC<OverviewTabProps> = React.memo(({
  project,
  recipes,
  history,
  syncingManifest,
  onSyncManifest,
  onJumpToConfigSection,
  onHistoryChanged,
}) => {
  const [showAllHistory, setShowAllHistory] = useState(false);
  const [selectedRowKeys, setSelectedRowKeys] = useState<string[]>([]);
  const [deleteTargetItems, setDeleteTargetItems] = useState<BuildHistoryItem[] | null>(null);
  const [deleteApkFiles, setDeleteApkFiles] = useState(true);
  const [deleting, setDeleting] = useState(false);

  const enabledRecipeList = recipes.filter(
    (r) => project.enabledRecipes && project.enabledRecipes[r.id]?.enabled
  );

  const projectHistory = useMemo(
    () =>
      showAllHistory
        ? history
        : history.filter((h) => h.projectId === project.id),
    [history, project.id, showAllHistory]
  );

  // 切换项目或「查看全部/当前」后过滤失效选择，避免误删不可见条目
  useEffect(() => {
    const visibleIds = new Set(projectHistory.map((h) => h.id));
    setSelectedRowKeys((prev) => {
      const next = prev.filter((id) => visibleIds.has(id));
      return next.length === prev.length ? prev : next;
    });
  }, [projectHistory]);

  const selectedItems = useMemo(() => {
    if (selectedRowKeys.length === 0) return [];
    const selectedSet = new Set(selectedRowKeys);
    return projectHistory.filter((h) => selectedSet.has(h.id));
  }, [projectHistory, selectedRowKeys]);

  const targetApkFileNames = useMemo(() => {
    if (!deleteTargetItems) return [];
    const seen = new Set<string>();
    const names: string[] = [];
    for (const item of deleteTargetItems) {
      const raw = item.apkPath?.trim();
      if (!raw) continue;
      const key = raw.replaceAll("\\", "/").toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      names.push(raw.split(/[\\/]/).pop() || raw);
    }
    return names;
  }, [deleteTargetItems]);

  const openDeleteModal = (items: BuildHistoryItem[]) => {
    if (items.length === 0) return;
    setDeleteApkFiles(items.some((i) => Boolean(i.apkPath?.trim())));
    setDeleteTargetItems(items);
  };

  const handleConfirmDelete = async () => {
    if (!deleteTargetItems || deleteTargetItems.length === 0 || deleting) return;
    setDeleting(true);
    try {
      const ids = deleteTargetItems.map((i) => i.id);
      const res = await api.deleteHistory(ids, deleteApkFiles);
      const deletedSet = new Set(ids);
      setSelectedRowKeys((prev) => prev.filter((id) => !deletedSet.has(id)));
      setDeleteTargetItems(null);
      await onHistoryChanged();

      const parts = [`已删除 ${res.deletedRecords} 条记录`];
      if (deleteApkFiles) {
        if (res.deletedFiles > 0) {
          parts.push(`已删除 ${res.deletedFiles} 个安装包`);
        }
        if (res.missingFiles > 0) {
          parts.push(`${res.missingFiles} 个文件已不存在`);
        }
      }
      if (res.failedFiles.length > 0) {
        message.warning(`${parts.join("，")}；部分文件未删除：${res.failedFiles.join("、")}`);
      } else {
        message.success(parts.join("，"));
      }
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setDeleting(false);
    }
  };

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
              {getProjectSourceSummary(project) ? (
                <Text type="secondary" style={{ fontSize: 12 }}>
                  {getProjectSourceSummary(project)}
                </Text>
              ) : (
                <span />
              )}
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
                gap: 8,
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
              <Space wrap size={[6, 6]}>
                <Tag
                  color={project.icons.iconPath ? "success" : "default"}
                  style={{ margin: 0 }}
                >
                  图标 {project.icons.iconPath ? "已配" : "未配"}
                </Tag>
                <Tag
                  color={project.icons.splashPath ? "success" : "default"}
                  style={{ margin: 0 }}
                >
                  启动图{" "}
                  {project.icons.splashPath
                    ? project.icons.splashIsNinePatch
                      ? ".9.png"
                      : "已配"
                    : "未配"}
                </Tag>
                <Tag color="blue" style={{ margin: 0 }}>
                  API {project.minSdk}~{project.compileSdk}
                </Tag>
              </Space>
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
          <Space size={8}>
            {selectedItems.length > 0 && (
              <>
                <Text type="secondary" style={{ fontSize: 12 }}>
                  已选 {selectedItems.length} 项
                </Text>
                <Button
                  size="small"
                  type="text"
                  onClick={() => setSelectedRowKeys([])}
                >
                  取消选择
                </Button>
                <Button
                  size="small"
                  danger
                  icon={<DeleteOutlined />}
                  onClick={() => openDeleteModal(selectedItems)}
                >
                  批量删除 ({selectedItems.length})
                </Button>
              </>
            )}
            <Button
              size="small"
              type="link"
              onClick={() => setShowAllHistory((v) => !v)}
            >
              {showAllHistory ? "仅看当前项目" : "查看全部项目"}
            </Button>
          </Space>
        </div>
        <Table
          size="small"
          pagination={false}
          rowKey="id"
          dataSource={projectHistory}
          rowSelection={
            projectHistory.length > 0
              ? {
                  selectedRowKeys,
                  onChange: (keys) => setSelectedRowKeys(keys.map(String)),
                }
              : undefined
          }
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
                <Text
                  type="secondary"
                  style={{ fontSize: 12.5, whiteSpace: "nowrap" }}
                >
                  {v}
                </Text>
              ),
            },
            {
              title: "",
              width: 168,
              align: "right",
              render: (_: unknown, r: BuildHistoryItem) => (
                <Space size={2}>
                  <Button
                    type="link"
                    size="small"
                    icon={<FolderOpenOutlined />}
                    onClick={() => handleOpenPath(r.apkPath)}
                  >
                    打开目录
                  </Button>
                  <Button
                    type="link"
                    danger
                    size="small"
                    icon={<DeleteOutlined />}
                    onClick={() => openDeleteModal([r])}
                  >
                    删除
                  </Button>
                </Space>
              ),
            },
          ]}
        />
      </div>

      <Modal
        title={
          deleteTargetItems && deleteTargetItems.length > 1
            ? `批量删除 ${deleteTargetItems.length} 条出包记录`
            : "删除出包记录"
        }
        open={Boolean(deleteTargetItems)}
        onCancel={() => {
          if (!deleting) setDeleteTargetItems(null);
        }}
        okText="确认删除"
        cancelText="取消"
        okButtonProps={{ danger: true, loading: deleting }}
        cancelButtonProps={{ disabled: deleting }}
        onOk={handleConfirmDelete}
        destroyOnClose
      >
        <Space direction="vertical" size={12} style={{ width: "100%" }}>
          <Text>
            确定要移除选中的 {deleteTargetItems?.length ?? 0} 条出包记录吗？
          </Text>
          {targetApkFileNames.length > 0 ? (
            <>
              <Checkbox
                checked={deleteApkFiles}
                onChange={(e) => setDeleteApkFiles(e.target.checked)}
              >
                同时删除本地已有的 APK 安装包文件（删除后不可恢复）
              </Checkbox>
              {deleteApkFiles && (
                <div
                  style={{
                    background: "#f8fafc",
                    border: "1px solid #e2e8f0",
                    borderRadius: 6,
                    padding: "8px 12px",
                    fontSize: 12,
                    color: "#475569",
                  }}
                >
                  {targetApkFileNames.slice(0, 5).map((name) => (
                    <div
                      key={name}
                      className="mono"
                      style={{
                        whiteSpace: "nowrap",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                      }}
                    >
                      • {name}
                    </div>
                  ))}
                  {targetApkFileNames.length > 5 && (
                    <div style={{ color: "#64748b", marginTop: 4 }}>
                      … 等共 {targetApkFileNames.length} 个安装包文件
                    </div>
                  )}
                </div>
              )}
            </>
          ) : (
            <Text type="secondary" style={{ fontSize: 12.5 }}>
              选中记录未关联本地 APK 文件路径，仅移除历史记录。
            </Text>
          )}
        </Space>
      </Modal>
    </div>
  );
});
