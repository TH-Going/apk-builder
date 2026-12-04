import React, { useEffect, useState } from "react";
import { Button, Input, Modal, Space, Tag, Typography, message } from "antd";
import { FolderAddOutlined, LoadingOutlined } from "@ant-design/icons";
import { api, formatError } from "../api";
import type {
  DcloudSdkProfile,
  ProjectConfig,
  ScannedProjectDraft,
} from "../types";
import { getProjectKindMeta, matchesSdkKind } from "../utils/projectKind";
import { FieldLabel } from "./FieldLabel";

const { Text } = Typography;

interface ImportProjectModalProps {
  open: boolean;
  onClose: () => void;
  sdkProfiles: DcloudSdkProfile[];
  onCreated: (saved: ProjectConfig) => void;
}

export const ImportProjectModal: React.FC<ImportProjectModalProps> = ({
  open,
  onClose,
  sdkProfiles,
  onCreated,
}) => {
  const [newProjName, setNewProjName] = useState("");
  const [scanDraft, setScanDraft] = useState<ScannedProjectDraft | null>(null);
  const [scanning, setScanning] = useState(false);
  const [creating, setCreating] = useState(false);

  useEffect(() => {
    if (open) {
      setNewProjName("");
      setScanDraft(null);
      setScanning(false);
      setCreating(false);
    }
  }, [open]);

  const handlePickAndScan = async () => {
    try {
      const dir = await api.pickDirectory("选择本地 uni-app 项目目录");
      if (!dir) return;
      setScanning(true);
      const draft = await api.scanDirectory(dir);
      setScanDraft(draft);
      setNewProjName(draft.folderName);
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setScanning(false);
    }
  };

  const handleConfirm = async () => {
    if (!scanDraft) return;
    setCreating(true);
    try {
      const projectKind = scanDraft.projectKind || "uniapp";
      const defaultSdk = sdkProfiles.find((s) =>
        matchesSdkKind(projectKind, s.sdkKind)
      );
      const newProj: ProjectConfig = {
        id: "",
        displayName: (newProjName || scanDraft.folderName).trim(),
        sdkProfileId: defaultSdk?.id || "",
        projectKind,
        appId: scanDraft.appId,
        appName: scanDraft.appName,
        applicationId: scanDraft.applicationId,
        dcloudAppkey: "",
        versionName: scanDraft.versionName,
        versionCode: scanDraft.versionCode,
        autoIncrementVersionCode: false,
        minSdk: scanDraft.minSdk,
        targetSdk: scanDraft.targetSdk,
        compileSdk: defaultSdk?.defaultCompileSdk || 36,
        abiFilters:
          scanDraft.abiFilters && scanDraft.abiFilters.length > 0
            ? scanDraft.abiFilters
            : ["armeabi-v7a", "arm64-v8a"],
        darkMode: "light",
        buildType: "release",
        googlePlayCompliant: false,
        minifyEnabled: false,
        ignoreRuntimeVersionMismatch: false,
        resourceSource: scanDraft.resourceSource,
        icons: {
          iconPath: scanDraft.iconPath,
          pushPath: "",
          splashPath: scanDraft.splashPath,
          splashIsNinePatch: scanDraft.splashIsNinePatch,
        },
        enabledRecipes: scanDraft.enabledRecipes,
        uts: { mode: "auto", detectedModules: scanDraft.utsDetected },
        nativePlugins: scanDraft.nativePlugins,
        signing: {
          keystorePath: "",
          keyAlias: "",
          hasSavedSecret: false,
          sha1: "",
          md5: "",
          sha256: "",
          validUntil: "",
        },
        outputDirOverride: "",
      };
      const saved = await api.saveProject(newProj);
      onCreated(saved);
      onClose();
      message.success(`已导入项目「${saved.displayName}」`);
    } catch (err) {
      message.error(formatError(err));
    } finally {
      setCreating(false);
    }
  };

  return (
    <Modal
      title="导入本地 uni-app 项目"
      open={open}
      onCancel={onClose}
      width={520}
      footer={[
        <Button key="cancel" onClick={onClose}>
          取消
        </Button>,
        <Button
          key="ok"
          type="primary"
          loading={creating}
          disabled={!scanDraft || scanning}
          onClick={handleConfirm}
        >
          导入并打开
        </Button>,
      ]}
    >
      <Space direction="vertical" style={{ width: "100%" }} size={14}>
        <Text type="secondary" style={{ fontSize: 12.5 }}>
          选择项目目录，自动读取 manifest.json 与插件配置
        </Text>

        <div className="icon-dropzone" onClick={handlePickAndScan}>
          {scanning ? (
            <Space>
              <LoadingOutlined spin />
              <span>正在解析目录...</span>
            </Space>
          ) : scanDraft ? (
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                textAlign: "left",
                gap: 10,
              }}
            >
              <div style={{ minWidth: 0 }}>
                <Text strong>{scanDraft.folderName}</Text>
                <div
                  className="mono"
                  style={{
                    fontSize: 12,
                    color: "#64748b",
                    whiteSpace: "nowrap",
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                  }}
                >
                  {scanDraft.scannedDir}
                </div>
              </div>
              <Button size="small">重选</Button>
            </div>
          ) : (
            <div>
              <FolderAddOutlined
                style={{ fontSize: 26, color: "#1677ff", marginBottom: 6 }}
              />
              <div>
                <Text strong>点击选择本地项目目录</Text>
              </div>
              <Text type="secondary" style={{ fontSize: 12 }}>
                支持 CLI / Vite、HBuilderX 或已导出 App 资源目录
              </Text>
            </div>
          )}
        </div>

        {scanDraft && (
          <>
            <div>
              <FieldLabel text="项目显示名称" />
              <Input
                value={newProjName}
                onChange={(e) => setNewProjName(e.target.value)}
                onPressEnter={handleConfirm}
              />
            </div>
            <div
              style={{
                background: "#f8fafc",
                border: "1px solid #e6ebf2",
                borderRadius: 8,
                padding: "10px 12px",
                fontSize: 12.5,
              }}
            >
              <Space direction="vertical" size={4} style={{ width: "100%" }}>
                <div>
                  <Text type="secondary">识别结果：</Text>
                  <Text strong>{scanDraft.appName}</Text> ·{" "}
                  <span className="mono">{scanDraft.applicationId || "未填包名"}</span> ·{" "}
                  <span className="mono">
                    v{scanDraft.versionName} ({scanDraft.versionCode})
                  </span>
                </div>
                <div>
                  <Text type="secondary">appid：</Text>
                  <span className="mono">{scanDraft.appId}</span> ·{" "}
                  <Tag
                    color={getProjectKindMeta(scanDraft.projectKind).color}
                    style={{ margin: "0 2px", fontSize: 11.5 }}
                  >
                    {getProjectKindMeta(scanDraft.projectKind).label}
                  </Tag>{" "}
                  · UTS 插件 {scanDraft.utsDetected.length} 个
                </div>
              </Space>
            </div>
          </>
        )}
      </Space>
    </Modal>
  );
};
