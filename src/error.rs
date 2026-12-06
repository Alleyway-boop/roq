//! 查询链路的结果类别：审计 outcome 字符串与进程退出码的单一来源。

use std::process::ExitCode;

/// 退出码：0 成功 / 1 用法配置错 / 2 闸门拒绝 / 3 连接执行错。
const EXIT_OK: u8 = 0;
const EXIT_USAGE: u8 = 1;
const EXIT_GATE_REJECTED: u8 = 2;
const EXIT_RUNTIME: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    ConfigError,
    GateRejected,
    ConnectError,
    ExecError,
}

impl Outcome {
    /// 审计日志 outcome 字段值（与历史行一致，roq log --outcome 依赖这些值）。
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::ConfigError => "config-error",
            Outcome::GateRejected => "gate-rejected",
            Outcome::ConnectError => "connect-error",
            Outcome::ExecError => "exec-error",
        }
    }

    pub fn exit_code(self) -> u8 {
        match self {
            Outcome::Ok => EXIT_OK,
            Outcome::ConfigError => EXIT_USAGE,
            Outcome::GateRejected => EXIT_GATE_REJECTED,
            Outcome::ConnectError | Outcome::ExecError => EXIT_RUNTIME,
        }
    }

    pub fn to_exit(self) -> ExitCode {
        ExitCode::from(self.exit_code())
    }
}

/// 连接与执行链路的结构化错误：变体决定审计 outcome 与退出码，
/// `reason` 是写入审计的简短原因，`message` 是给用户看的 stderr 文案。
/// 库层只构造错误、不打印；统一由调用方（query / cmd_diff / cmd_config）输出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoqError {
    outcome: Outcome,
    reason: String,
    message: String,
}

impl RoqError {
    pub fn new(outcome: Outcome, reason: impl Into<String>, message: impl Into<String>) -> Self {
        RoqError {
            outcome,
            reason: reason.into(),
            message: message.into(),
        }
    }

    /// 连接失败（含建连、会话只读防护失败）。
    pub fn connect(reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Outcome::ConnectError, reason, message)
    }

    /// 语句执行或取行失败。
    pub fn exec(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self::new(Outcome::ExecError, reason.clone(), format!("[roq] 执行失败：{}", reason))
    }

    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// 审计 reason 字段。
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// 用户可见文案。
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for RoqError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RoqError {}

#[cfg(test)]
mod tests {
    use super::{Outcome, RoqError};

    #[test]
    fn roq_error_carries_outcome_reason_and_message() {
        let err = RoqError::connect("session-readonly: boom", "[roq] 设置会话只读失败（中止查询）：boom");
        assert_eq!(err.outcome(), Outcome::ConnectError);
        assert_eq!(err.outcome().exit_code(), 3);
        assert_eq!(err.reason(), "session-readonly: boom");
        assert_eq!(err.to_string(), "[roq] 设置会话只读失败（中止查询）：boom");
    }

    #[test]
    fn exec_error_maps_to_exec_outcome_with_prefixed_message() {
        let err = RoqError::exec("syntax");
        assert_eq!(err.outcome(), Outcome::ExecError);
        assert_eq!(err.reason(), "syntax");
        assert_eq!(err.message(), "[roq] 执行失败：syntax");
    }

    #[test]
    fn outcome_strings_and_exit_codes_match_historical_contract() {
        let table = [
            (Outcome::Ok, "ok", 0),
            (Outcome::ConfigError, "config-error", 1),
            (Outcome::GateRejected, "gate-rejected", 2),
            (Outcome::ConnectError, "connect-error", 3),
            (Outcome::ExecError, "exec-error", 3),
        ];
        for (outcome, name, code) in table {
            assert_eq!(outcome.as_str(), name);
            assert_eq!(outcome.exit_code(), code, "{name}");
        }
    }
}
