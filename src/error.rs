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

#[cfg(test)]
mod tests {
    use super::Outcome;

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
