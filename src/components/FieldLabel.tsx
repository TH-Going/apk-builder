import React from "react";
import { Tooltip } from "antd";
import { QuestionCircleOutlined } from "@ant-design/icons";

interface FieldLabelProps {
  text: string;
  tip?: string;
  extra?: React.ReactNode;
}

export const FieldLabel: React.FC<FieldLabelProps> = ({ text, tip, extra }) => (
  <div className="field-label" style={{ justifyContent: "space-between" }}>
    <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
      <span>{text}</span>
      {tip && (
        <Tooltip title={tip}>
          <span style={{ color: "#94a3b8", cursor: "help" }}>
            <QuestionCircleOutlined style={{ fontSize: 11.5 }} />
          </span>
        </Tooltip>
      )}
    </span>
    {extra}
  </div>
);
