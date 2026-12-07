import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Alert,
  Button,
  Input,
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
  SearchOutlined,
  VerticalAlignBottomOutlined,
} from "@ant-design/icons";
import { api, formatError } from "../api";
import { clearBuildLogs, useBuildLogs } from "../stores/buildLogStore";
import type { BuildStatusSnapshot } from "../types";

const { Text } = Typography;

const BUILD_STAGES = [
  { title: "准备资源" },
  { title: "模板渲染" },
  { title: "图标处理" },
  { title: "编译签名" },
  { title: "归档交付" },
];

const LOG_ROW_HEIGHT = 20;
const OVERSCAN_ROWS = 12;

interface BuildPanelProps {
  snapshot: BuildStatusSnapshot | null;
  onClose: () => void;
  onCancelBuild: (buildId: string) => void;
  onOpenSettings: () => void;
  onCleanWorkspace?: () => void;
}

export const BuildPanel: React.FC<BuildPanelProps> = React.memo(
  ({ snapshot, onClose, onCancelBuild, onOpenSettings, onCleanWorkspace }) => {
    const [logFilter, setLogFilter] = useState("all");
    const [logSearch, setLogSearch] = useState("");
    const [logExpanded, setLogExpanded] = useState(false);
    const [showLogs, setShowLogs] = useState(false);
    const [autoStick, setAutoStick] = useState(true);
    const [scrollTop, setScrollTop] = useState(0);

    const terminalRef = useRef<HTMLDivElement | null>(null);
    const logs = useBuildLogs(snapshot?.buildId);

    const filteredLogs = useMemo(() => {
      const kw = logSearch.trim().toLowerCase();
      if (logFilter === "all" && !kw) return logs;
      return logs.filter((l) => {
        if (logFilter === "error" && l.level !== "error" && l.level !== "warn") {
          return false;
        }
        if (logFilter === "stage" && l.level !== "stage" && l.level !== "success") {
          return false;
        }
        if (kw && !l.text.toLowerCase().includes(kw)) {
          return false;
        }
        return true;
      });
    }, [logs, logFilter, logSearch]);

    const viewportHeight = logExpanded ? 420 : 230;
    const totalHeight = filteredLogs.length * LOG_ROW_HEIGHT;
    const startIndex = Math.max(
      0,
      Math.floor(scrollTop / LOG_ROW_HEIGHT) - OVERSCAN_ROWS
    );
    const visibleCount = Math.ceil(viewportHeight / LOG_ROW_HEIGHT) + OVERSCAN_ROWS * 2;
    const endIndex = Math.min(filteredLogs.length, startIndex + visibleCount);
    const visibleSlice = useMemo(
      () => filteredLogs.slice(startIndex, endIndex),
      [filteredLogs, startIndex, endIndex]
    );

    // 仅在吸底锁定开启时自动滚至最新日志，避免强行打断用户向上翻看报错
    useEffect(() => {
      const el = terminalRef.current;
      if (!el || !showLogs || !autoStick) return;
      const targetTop = Math.max(0, el.scrollHeight - el.clientHeight);
      el.scrollTop = targetTop;
      setScrollTop(targetTop);
    }, [filteredLogs.length, showLogs, autoStick, logExpanded]);

    const handleScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
      const el = e.currentTarget;
      const nextTop = el.scrollTop;
      setScrollTop(nextTop);
      const distanceToBottom = el.scrollHeight - el.clientHeight - nextTop;
      setAutoStick(distanceToBottom <= 28);
    }, []);

    const scrollToBottom = useCallback(() => {
      const el = terminalRef.current;
      if (!el) return;
      const targetTop = Math.max(0, el.scrollHeight - el.clientHeight);
      el.scrollTop = targetTop;
      setScrollTop(targetTop);
      setAutoStick(true);
    }, []);

    const handleCopyLogs = useCallback(() => {
      if (filteredLogs.length === 0) return;
      const text = filteredLogs.map((l) => `[${l.ts}] ${l.text}`).join("\n");
      navigator.clipboard?.writeText(text).catch(() => {});
      message.success(`已复制 ${filteredLogs.length} 行日志`);
    }, [filteredLogs]);

    if (!snapshot) return null;
    const status = snapshot.status;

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
            {snapshot.triggerSource === "mcp" && (
              <Tag color="purple" style={{ margin: 0 }}>
                MCP
              </Tag>
            )}
            <Text strong>{snapshot.projectName}</Text>
            <Text type="secondary" style={{ fontSize: 12 }}>
              {status === "running"
                ? `正在执行：${snapshot.stageName} (${snapshot.progress || 0}%)`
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
              {showLogs
                ? "隐藏日志"
                : `查看日志${logs.length > 0 ? ` (${logs.length})` : ""}`}
            </Button>
            {status === "running" ? (
              <Button
                size="small"
                danger
                onClick={() => onCancelBuild(snapshot.buildId)}
              >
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
                  <Button
                    size="small"
                    type="primary"
                    ghost
                    onClick={onOpenSettings}
                  >
                    打开系统设置检查代理/镜像
                  </Button>
                </Space>
              </div>
            }
          />
        )}

        {/* 虚拟滚动构建日志终端 */}
        {showLogs && (
          <div style={{ position: "relative" }}>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
                flexWrap: "wrap",
                marginBottom: 6,
              }}
            >
              <Space size={8} wrap>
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
                <Input
                  size="small"
                  allowClear
                  placeholder="过滤关键词..."
                  prefix={<SearchOutlined style={{ color: "#94a3b8" }} />}
                  value={logSearch}
                  onChange={(e) => setLogSearch(e.target.value)}
                  style={{ width: 170 }}
                />
              </Space>
              <Space size={4}>
                <Button
                  size="small"
                  type="text"
                  icon={<CopyOutlined />}
                  onClick={handleCopyLogs}
                  disabled={filteredLogs.length === 0}
                >
                  复制
                </Button>
                <Button
                  size="small"
                  type="text"
                  onClick={() => setLogExpanded((v) => !v)}
                >
                  {logExpanded ? "收起高度" : "展开高度"}
                </Button>
                <Button
                  size="small"
                  type="text"
                  onClick={() => clearBuildLogs(snapshot.buildId)}
                >
                  清空
                </Button>
              </Space>
            </div>
            <div
              ref={terminalRef}
              onScroll={handleScroll}
              className={`terminal-box ${logExpanded ? "expanded" : ""}`}
            >
              {filteredLogs.length === 0 ? (
                <div style={{ color: "#64748b" }}>等待构建日志输出...</div>
              ) : (
                <div
                  style={{
                    position: "relative",
                    height: totalHeight,
                    width: "100%",
                  }}
                >
                  <div
                    style={{
                      position: "absolute",
                      top: startIndex * LOG_ROW_HEIGHT,
                      left: 0,
                      right: 0,
                    }}
                  >
                    {visibleSlice.map((entry, offset) => (
                      <div
                        key={startIndex + offset}
                        className={`terminal-line terminal-line-virtual terminal-${entry.level}`}
                        title={entry.text}
                      >
                        <span className="terminal-ts">[{entry.ts}]</span>
                        <span>{entry.text}</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
            {!autoStick && filteredLogs.length > 0 && (
              <Button
                size="small"
                type="primary"
                icon={<VerticalAlignBottomOutlined />}
                onClick={scrollToBottom}
                style={{
                  position: "absolute",
                  right: 14,
                  bottom: 12,
                  boxShadow: "0 2px 8px rgba(0, 0, 0, 0.35)",
                }}
              >
                回到底部
              </Button>
            )}
          </div>
        )}
      </div>
    );
  }
);
