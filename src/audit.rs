//! 审计日志（JSONL，按月分文件）。结果存档见 [`crate::archive`]。

use std::fs;
use std::io::Write;

use crate::config::default_config_base;

/// 本地时间戳（ISO 8601 含毫秒与时区）。
pub(crate) fn now_local() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string()
}

/// JSON 字符串转义（控制字符、引号、反斜杠；非 ASCII 原样保留 UTF-8）。
pub fn json_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    for c in raw.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// 组装一条审计日志（JSONL 一行）。extra 形如 `,"reason":"..."`，可为空。
/// engine 为 profile 的引擎规范名（"mysql"/"oracle"），紧随 profile 记录；
/// profile 未命中（配置错误）时引擎无从得知，记空串——与该路径 db 为空串同一约定。
pub fn audit_line(
    profile: &str,
    engine: &str,
    db: &str,
    sql: &str,
    rows: usize,
    truncated: bool,
    ms: u128,
    outcome: &str,
    extra: &str,
    result_file: &str,
) -> String {
    format!(
        "{{\"ts\":\"{}\",\"profile\":\"{}\",\"engine\":\"{}\",\"db\":\"{}\",\"sql\":\"{}\",\"rows\":{},\"truncated\":{},\"ms\":{},\"outcome\":\"{}\"{},\"result\":\"{}\"}}",
        now_local(),
        json_escape(profile),
        json_escape(engine),
        json_escape(db),
        json_escape(sql),
        rows,
        truncated,
        ms,
        outcome,
        extra,
        json_escape(result_file)
    )
}

/// 一条审计记录的具名字段形态：替代 10 个位置参数，字段不会被调换顺序。
/// reason 为 Some 且非空时才输出 reason 键（与历史行格式一致）。
#[derive(Debug, Default, Clone)]
pub struct AuditEntry<'a> {
    pub profile: &'a str,
    pub engine: &'a str,
    pub db: &'a str,
    pub sql: &'a str,
    pub rows: usize,
    pub truncated: bool,
    pub ms: u128,
    pub outcome: &'a str,
    pub reason: Option<&'a str>,
    pub result_file: &'a str,
}

impl AuditEntry<'_> {
    /// 序列化为 JSONL 一行。
    pub fn to_line(&self) -> String {
        let extra = match self.reason {
            Some(reason) if !reason.is_empty() => {
                format!(",\"reason\":\"{}\"", json_escape(reason))
            }
            _ => String::new(),
        };
        audit_line(
            self.profile,
            self.engine,
            self.db,
            self.sql,
            self.rows,
            self.truncated,
            self.ms,
            self.outcome,
            &extra,
            self.result_file,
        )
    }
}

/// 追加审计日志到 ~/.roq/logs/roq-YYYYMM.jsonl（按月分文件）。
/// 尽力而为：写入失败仅告警，绝不影响查询本身。
pub fn append_audit_log(entry: &str) {
    let dir = match default_config_base() {
        Ok(base) => base.join("logs"),
        Err(_) => return,
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("[roq] 警告：审计日志目录创建失败（{}）", e);
        return;
    }
    let file = dir.join(chrono::Local::now().format("roq-%Y%m.jsonl").to_string());
    let mut f = match fs::OpenOptions::new().create(true).append(true).open(&file) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("[roq] 警告：审计日志写入失败（{}）", e);
            return;
        }
    };
    if let Err(e) = f.write_all(format!("{}\n", entry).as_bytes()) {
        eprintln!("[roq] 警告：审计日志写入失败（{}）", e);
    }
}

#[cfg(test)]
mod tests {
    use super::{audit_line, json_escape, AuditEntry};

    #[test]
    fn json_escape_covers_controls_and_quotes() {
        assert_eq!(json_escape("a\"b\\c"), "a\\\"b\\\\c");
        assert_eq!(json_escape("\n\t\r"), "\\n\\t\\r");
        assert_eq!(json_escape("\u{1}"), "\\u0001");
        assert_eq!(json_escape("中文保持原样"), "中文保持原样");
    }

    #[test]
    fn audit_line_carries_engine_after_profile() {
        let line = audit_line("dev", "oracle", "db", "", 1, false, 5, "ok", "", "");
        assert!(line.contains("\"profile\":\"dev\",\"engine\":\"oracle\""), "engine 紧随 profile：{}", line);
    }

    #[test]
    fn audit_entry_emits_reason_only_when_present_and_escapes_it() {
        let base = AuditEntry {
            profile: "dev",
            engine: "oracle",
            outcome: "ok",
            ..Default::default()
        };
        assert!(!base.to_line().contains("reason"), "无 reason 不应出现该键");
        let empty = AuditEntry { reason: Some(""), ..base.clone() };
        assert!(!empty.to_line().contains("reason"), "空 reason 不应出现该键");
        let rejected = AuditEntry {
            reason: Some("a\"b"),
            outcome: "gate-rejected",
            ..base
        };
        let line = rejected.to_line();
        assert!(line.contains("\"reason\":\"a\\\"b\""), "reason 应被 JSON 转义：{}", line);
        assert!(serde_json::from_str::<serde_json::Value>(&line).is_ok(), "整行应为合法 JSON：{}", line);
    }
}
