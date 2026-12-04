use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub details: Option<String>,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{message}")]
    Coded {
        code: String,
        message: String,
        hint: Option<String>,
        details: Option<String>,
    },

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 序列化错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("模板渲染错误: {0}")]
    Template(#[from] minijinja::Error),

    #[error("内部错误: {0}")]
    Anyhow(#[from] anyhow::Error),
}

impl AppError {
    pub fn coded(
        code: impl Into<String>,
        message: impl Into<String>,
        hint: Option<String>,
        details: Option<String>,
    ) -> Self {
        Self::Coded {
            code: code.into(),
            message: message.into(),
            hint,
            details,
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::coded("NOT_FOUND", message, None, None)
    }

    pub fn invalid_input(message: impl Into<String>, hint: Option<String>) -> Self {
        Self::coded("INVALID_INPUT", message, hint, None)
    }

    pub fn to_payload(&self) -> ErrorPayload {
        match self {
            AppError::Coded {
                code,
                message,
                hint,
                details,
            } => ErrorPayload {
                code: code.clone(),
                message: message.clone(),
                hint: hint.clone(),
                details: details.clone(),
            },
            AppError::Io(e) => ErrorPayload {
                code: "IO_ERROR".to_string(),
                message: format!("文件或进程 IO 失败: {e}"),
                hint: Some("请检查目录权限或文件是否被其他进程占用。".to_string()),
                details: Some(e.to_string()),
            },
            AppError::Json(e) => ErrorPayload {
                code: "JSON_ERROR".to_string(),
                message: format!("JSON 解析失败: {e}"),
                hint: None,
                details: Some(e.to_string()),
            },
            AppError::Template(e) => ErrorPayload {
                code: "TEMPLATE_ERROR".to_string(),
                message: format!("工程模板渲染失败: {e}"),
                hint: None,
                details: Some(e.to_string()),
            },
            AppError::Anyhow(e) => ErrorPayload {
                code: "INTERNAL_ERROR".to_string(),
                message: e.to_string(),
                hint: None,
                details: Some(format!("{e:?}")),
            },
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_payload().serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;
