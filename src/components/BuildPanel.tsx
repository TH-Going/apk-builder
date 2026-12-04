import React, { useEffect, useRef, useState } from "react";
import {
  Alert,
  Button,
  Progress,
  Segmented,
  Space,
  Steps,
  Tag,
  Tooltip,
  Typography,
  message,
} from "antd";
import {
  CheckCircleOutlined,
  CloseCircleOutlined,
  CloseOutlined,
  CopyOutlined,
  FolderOpenOutlined,
  LoadingOutlined,
} from "@ant-design/icons";
import { api, formatError } from "../api";
import type { BuildLogEntry, BuildStatusSnapshot } from "../types";

const { Text } = Typography;

const BUILD_STAGES = [
  { title: "准备资源" },
  { title: "模板渲染" },
  { title: "图标处理" },
  { title: "编译签名" },
  { title: "归档交付" },
];

interface BuildPanelProps {
  snapshot: BuildStatusSnapshot | null;
  logs: BuildLogEntry[];
  onClose: () => void;
  onClearLogs: () => void;
  onCancelBuild: () => void;
  onOpenSettings: () => void;
  onCleanWorkspace?: () => void;
}

export const BuildPanel: React.FC<BuildPanelProps> = ({
  snapshot,
  logs,
  onClose,
  onClearLogs,
  onCancelBuild,
  onOpenSettings,
  onCleanWorkspace,
}) => {
  const [logFilter, setLogFilter] = useState("all");
  const [logExpanded, setLogExpanded] = useState(false);
  const [showLogs, setShowLogs] = useState(false);
  const terminalRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (terminalRef.current && showLogs) {
      terminalRef.current.scrollTop = terminalRef.current.scrollHeight;
    }
  }, [logs, showLogs, logFilter]);

  if (!snapshot) return null;
  const status = snapshot.status;
  const filteredLogs = logs.filter((l) => {
    if (logFilter === "all") return true;
    if (logFilter === "error") return l.level === "error" || l.level === "warn";
    return l.level === "stage" || l.level === "success";
  });

  const handleRevealApk = async (fullPath: string) => {
    try {
      await api.revealInExplorer(fullPath);
    } catch (err) {
      message.error(formatError(err));
    }
  };

  return (
    <div
      className="config-section"
      style={{
        borderColor:
          status === "failed"
            ? "#ffa39e"
            : status === "success"
            ? "#b7eb8f"
            : "#91caff",
        background: "#ffffff",
        marginBottom: 18,
      }}
    >
      {/* 顶部状态与步骤条 */}
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          marginBottom: 12,
        }}
      >
        <Space size={8}>
          {status === "running" && (
            <Tag color="processing" icon={<LoadingOutlined spin />}>
              构建中
            </Tag>
          )}
          {status === "success" && (
            <Tag color="success" icon={<CheckCircleOutlined />}>
              构建成功
            </Tag>
          )}
          {status === "failed" && (
            <Tag color="error" icon={<CloseCircleOutlined />}>
              构建失败
            </Tag>
          )}
          {status === "cancelled" && <Tag color="warning">已中止</Tag>}
          <Text strong>{snapshot.projectName}</Text>
          <Text type="secondary" style={{ fontSize: 12 }}>
            {status === "running"
              ? `正在执行：${snapshot.stageName}`
              : snapshot.resultApk
              ? `耗时 ${(snapshot.resultApk.durationMs / 1000).toFixed(1)}s`
              : ""}
          </Text>
        </Space>
        <Space size={6}>
          <Button
            size="small"
            type="text"
            onClick={() => setShowLogs((v) => !v)}
          >
            {showLogs ? "隐藏日志" : "查看日志"}
          </Button>
          {status === "running" ? (
            <Button size="small" danger onClick={onCancelBuild}>
              停止构建
            </Button>
          ) : (
            <Button
              size="small"
              type="text"
              icon={<CloseOutlined />}
              onClick={onClose}
            />
          )}
        </Space>
      </div>

      <Steps
        size="small"
        current={snapshot.stageIndex ?? 0}
        status={
          status === "failed"
            ? "error"
            : status === "success"
            ? "finish"
            : "process"
        }
        items={BUILD_STAGES}
      />
      <Progress
        percent={snapshot.progress || 0}
        size="small"
        showInfo={false}
        status={
          status === "failed"
            ? "exception"
            : status === "success"
            ? "success"
            : "active"
        }
        style={{ marginTop: 8, marginBottom: 12 }}
      />

      {/* 成功产物直达栏 */}
      {status === "success" && snapshot.resultApk && (
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 12,
            padding: "10px 14px",
            borderRadius: 8,
            background: "#f6ffed",
            border: "1px solid #d9f7be",
            marginBottom: showLogs ? 12 : 0,
          }}
        >
          <Space size={8} style={{ minWidth: 0 }} wrap>
            <Text strong style={{ fontSize: 13.5 }}>
              {snapshot.resultApk.fileName}
            </Text>
            <Text type="secondary" style={{ fontSize: 12 }}>
              {snapshot.resultApk.sizeHuman}
            </Text>
          </Space>
          <Space>
            <Tooltip title={snapshot.resultApk.fullPath}>
              <Button
                size="small"
                icon={<CopyOutlined />}
                onClick={() => {
                  navigator.clipboard
                    ?.writeText(snapshot.resultApk!.fullPath)
                    .catch(() => {});
                  message.success("已复制 APK 路径");
                }}
              >
                复制路径
              </Button>
            </Tooltip>
            <Button
              size="small"
              type="primary"
              icon={<FolderOpenOutlined />}
              onClick={() => handleRevealApk(snapshot.resultApk!.fullPath)}
            >
              打开所在目录
            </Button>
          </Space>
        </div>
      )}

      {/* 失败诊断条 */}
      {status === "failed" && snapshot.diagnosis && (
        <Alert
          type="error"
          showIcon
          style={{ marginBottom: showLogs ? 12 : 0 }}
          message={<Text strong>{snapshot.diagnosis.title}</Text>}
          description={
            <div style={{ fontSize: 12.5 }}>
              <div>{snapshot.diagnosis.reason}</div>
              <div style={{ marginTop: 4, color: "#475569" }}>
                建议：{snapshot.diagnosis.suggestion}
              </div>
              <Space style={{ marginTop: 8 }}>
                {onCleanWorkspace && (
                  <Button size="small" onClick={onCleanWorkspace}>
                    清理 Gradle 缓存
                  </Button>
                )}
                <Button size="small" type="primary" ghost onClick={onOpenSettings}>
                  打开系统设置检查代理/镜像
                </Button>
              </Space>
            </div>
          }
        />
      )}

      {/* 构建日志终端 */}
      {showLogs && (
        <div>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 6,
            }}
          >
            <Segmented
              size="small"
              value={logFilter}
              onChange={(v) => setLogFilter(String(v))}
              options={[
                { label: "全部", value: "all" },
                { label: "阶段", value: "stage" },
                { label: "告警/错误", value: "error" },
              ]}
            />
            <Space size={6}>
              <Button
                size="small"
                type="text"
                onClick={() => setLogExpanded((v) => !v)}
              >
                {logExpanded ? "收起高度" : "展开高度"}
              </Button>
              <Button size="small" type="text" onClick={onClearLogs}>
                清空
              </Button>
            </Space>
          </div>
          <div
            ref={terminalRef}
            className={`terminal-box ${logExpanded ? "expanded" : ""}`}
          >
            {filteredLogs.length === 0 ? (
              <div style={{ color: "#64748b" }}>等待构建日志输出...</div>
            ) : (
              filteredLogs.map((entry, idx) => (
                <div key={idx} className={`terminal-line terminal-${entry.level}`}>
                  <span className="terminal-ts">[{entry.ts}]</span>
                  <span>{entry.text}</span>
                </div>
              ))
            )}
          </div>
        </div>
      )}
    </div>
  );
};
