use regex::Regex;
use std::sync::OnceLock;

/// 对日志行中的敏感口令、密钥参数做脱敏替换
pub fn redact_line(line: &str, secrets: &[String]) -> String {
    let mut out = line.to_string();
    for s in secrets {
        if s.len() >= 4 {
            out = out.replace(s, "******");
        }
    }

    static RE_PASS: OnceLock<Regex> = OnceLock::new();
    let re = RE_PASS.get_or_init(|| {
        Regex::new(r"(?i)(storePassword|keyPassword|SIGN_STORE_PASS|SIGN_KEY_PASS|-storepass|-keypass)\s*[=:\s]\s*([^\s'&]+)")
            .expect("valid regex")
    });
    re.replace_all(&out, "$1=******").to_string()
}
