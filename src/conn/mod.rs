//! 连接适配层：MySQL 与 Oracle 的驱动差异收敛在 [`RoqConn`] 之后。
//!
//! [`connect_readonly`] 统一"建连 + 第二层只读防护"（会话只读 SET、回读断言、慢查询保险丝）；
//! [`RoqConn::query`] / [`RoqConn::query_first_string`] 统一取行，行在迭代时归一为
//! [`CellValue`]。调用方（query / cmd_diff / cmd_config）只见引擎无关接口，不直接接触驱动类型。

use std::time::Duration;

use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder, SslOpts};

use crate::config::{Engine, Profile};
use crate::error::RoqError;
use crate::gate::GatedSql;
use crate::render::{raw_cell, CellValue};

mod oracle;
use oracle::{oracle_connect, oracle_row_cells};

/// 连接超时（秒）。
const CONNECT_TIMEOUT_SECS: u64 = 8;
/// 单次读超时（秒），覆盖流式取数全程。
const READ_TIMEOUT_SECS: u64 = 60;
/// 服务端 SELECT 执行时间上限（毫秒），防慢查询拖垮库。
const MAX_EXECUTION_TIME_MS: u32 = 30_000;

/// 由 profile 构建 MySQL 连接参数（适配层内部共用）。
/// 密码由调用方先经 [`Profile::resolved_password`] 解析后传入。
fn build_opts(profile: &Profile, password: &str) -> Opts {
    let mut builder = OptsBuilder::new()
        .ip_or_hostname(Some(profile.host.clone()))
        .tcp_port(profile.port)
        .user(Some(profile.user.clone()))
        .pass(Some(password.to_string()))
        .db_name(Some(profile.database.clone()))
        .tcp_connect_timeout(Some(Duration::from_secs(CONNECT_TIMEOUT_SECS)))
        .read_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS)));
    // 若配置声明 ssl=true 则启用 TLS（加密但不校验证书，等价 JDBC useSSL=true 默认语义；
    // MySQL 服务端普遍自签证书，严格校验会挡掉绝大多数真实端点）。
    if profile.ssl {
        builder = builder
            .ssl_opts(Some(SslOpts::default().with_danger_accept_invalid_certs(true)));
    }
    Opts::from(builder)
}


/// 引擎无关的连接句柄：驱动差异（建连、会话只读、取行）全部收敛在此 enum 之后。
pub enum RoqConn {
    Mysql(Conn),
    Oracle(oracledb::Connection),
}

/// 建连 + 第二层只读防护：会话只读 SET、回读断言、慢查询保险丝。
/// 失败时返回 [`RoqError`]（reason 供审计，message 供用户）；库层不打印，由调用方统一输出并记 connect-error。
pub fn connect_readonly(
    profile: &Profile,
    password: &str,
    notice: &dyn Fn(String),
) -> Result<RoqConn, RoqError> {
    match profile.engine {
        Engine::Mysql => {
            let mut conn = Conn::new(build_opts(profile, password))
                .map_err(|e| RoqError::connect(e.to_string(), format!("[roq] 连接失败：{}", e)))?;
            // 第二层防护：会话级只读。失败即中止（不允许降级为可写会话）。
            if let Err(e) = conn.query_drop("SET SESSION TRANSACTION READ ONLY") {
                return Err(RoqError::connect(
                    format!("session-readonly: {e}"),
                    format!("[roq] 设置会话只读失败（中止查询）：{}", e),
                ));
            }
            // 回读断言：防止代理/内核静默忽略 SET，导致会话实际可写。
            let readonly_flag: Option<String> = conn
                .query_first("SELECT @@session.transaction_read_only")
                .map_err(|e| {
                    RoqError::connect(
                        format!("verify-readonly: {e}"),
                        format!("[roq] 回读只读标志失败（中止查询）：{}", e),
                    )
                })?;
            if readonly_flag.as_deref() != Some("1") {
                return Err(RoqError::connect(
                    "verify-readonly: flag!=1",
                    format!(
                        "[roq] 服务端确认会话非只读（值={:?}），中止查询",
                        readonly_flag
                    ),
                ));
            }
            // 慢查询保险丝：超时上限。个别内核不支持该变量时仅告警不阻断。
            if let Err(e) = conn.query_drop(format!(
                "SET SESSION max_execution_time={}",
                MAX_EXECUTION_TIME_MS
            )) {
                notice(format!("[roq] 警告：未能设置 max_execution_time（{}）", e));
            }
            Ok(RoqConn::Mysql(conn))
        }
        // Oracle 建连走 thin 驱动直连；第二层防护同样是会话只读，失败即中止。
        Engine::Oracle => {
            let conn = oracle_connect(profile, password)
                .map_err(|e| RoqError::connect(e.clone(), format!("[roq] 连接失败：{}", e)))?;
            // 慢查询保险丝：call timeout 覆盖该会话所有 socket 读写（Oracle 无
            // max_execution_time 等价物，这是唯一保险丝），设置失败即中止，不留无限等待的会话。
            if let Err(e) = conn.set_call_timeout(Some(Duration::from_secs(READ_TIMEOUT_SECS))) {
                return Err(RoqError::connect(
                    format!("call-timeout: {e}"),
                    format!("[roq] 设置会话超时失败（中止查询）：{}", e),
                ));
            }
            // 第二层防护：事务只读。Oracle 协议保证 SET TRANSACTION 不被静默忽略，
            // 失败即中止，无需 mysql 那样的回读断言（spec 第 3 节决策）。
            if let Err(e) = conn.execute("SET TRANSACTION READ ONLY", &[]) {
                return Err(RoqError::connect(
                    format!("session-readonly: {e}"),
                    format!("[roq] 设置会话只读失败（中止查询）：{}", e),
                ));
            }
            Ok(RoqConn::Oracle(conn))
        }
    }
}

/// 查询结果：列名 + 已归一行的流式迭代（每行 `Result<Vec<CellValue>, String>`）。
/// 列名在构造时取出；行迭代保持驱动语义，延迟逐行取回。
pub struct RoqResult<'a> {
    columns: Vec<String>,
    rows: Box<dyn Iterator<Item = Result<Vec<CellValue>, String>> + 'a>,
}

impl<'a> RoqResult<'a> {
    /// 结果集列名（顺序即服务端返回顺序）。
    pub fn columns(&self) -> &[String] {
        &self.columns
    }
}

impl Iterator for RoqResult<'_> {
    type Item = Result<Vec<CellValue>, String>;

    fn next(&mut self) -> Option<Self::Item> {
        self.rows.next()
    }
}

impl RoqConn {
    /// 执行一条已过闸门的查询并返回流式结果。
    /// 只接受 [`GatedSql`]：未过闸门的 SQL 在编译期就进不来。
    pub fn query(&mut self, gated: &GatedSql) -> Result<RoqResult<'_>, RoqError> {
        let sql = gated.as_str();
        match self {
            RoqConn::Mysql(conn) => {
                let result = conn
                    .query_iter(sql)
                    .map_err(|e| RoqError::exec(e.to_string()))?;
                let columns: Vec<String> = result
                    .columns()
                    .as_ref()
                    .iter()
                    .map(|col| col.name_str().to_string())
                    .collect();
                // 行错误原样透出（文本与驱动 Display 一致）；行内取值保持 unwrap 的驱动断言。
                let rows = result.map(|row| match row {
                    Ok(row) => Ok(row.unwrap().into_iter().map(raw_cell).collect()),
                    Err(e) => Err(e.to_string()),
                });
                Ok(RoqResult {
                    columns,
                    rows: Box::new(rows),
                })
            }
            RoqConn::Oracle(conn) => {
                let cursor = conn
                    .query(sql, &[])
                    .map_err(|e| RoqError::exec(e.to_string()))?;
                let columns: Vec<String> = cursor
                    .columns()
                    .iter()
                    .map(|meta| meta.name().to_string())
                    .collect();
                // 行错误原样透出；行内取值按列类型映射（见 oracle_cell），失败整行报 reason
                let rows = cursor.map(|row| match row {
                    Ok(row) => oracle_row_cells(&row, row.columns()),
                    Err(e) => Err(e.to_string()),
                });
                Ok(RoqResult {
                    columns,
                    rows: Box::new(rows),
                })
            }
        }
    }

    /// 执行已过闸门的查询并取首行首列的字符串值（无行返回 None）。
    pub fn query_first_string(&mut self, gated: &GatedSql) -> Result<Option<String>, RoqError> {
        let sql = gated.as_str();
        match self {
            RoqConn::Mysql(conn) => conn
                .query_first(sql)
                .map_err(|e| RoqError::exec(e.to_string())),
            // 首格走与整行相同的映射（NUMBER 等类型同样精度保真），Text/Num 原样，Null 归 None
            RoqConn::Oracle(conn) => {
                let mut cursor = conn
                    .query(sql, &[])
                    .map_err(|e| RoqError::exec(e.to_string()))?;
                match cursor.next() {
                    None => Ok(None),
                    Some(Err(e)) => Err(RoqError::exec(e.to_string())),
                    Some(Ok(row)) => {
                        let first = oracle_row_cells(&row, row.columns())
                            .map_err(RoqError::exec)?
                            .into_iter()
                            .next();
                        match first {
                            Some(CellValue::Text(text)) | Some(CellValue::Num(text)) => {
                                Ok(Some(text))
                            }
                            _ => Ok(None),
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::oracle::{format_oracle_datetime, oracle_blob_placeholder};

    #[test]
    fn timeouts_are_sane() {
        // 常量仅自证存在与量级，防止误改单位（秒/毫秒）
        assert_eq!(super::CONNECT_TIMEOUT_SECS, 8);
        assert_eq!(super::READ_TIMEOUT_SECS, 60);
        assert_eq!(super::MAX_EXECUTION_TIME_MS, 30_000);
    }

    #[test]
    fn oracle_datetime_format_is_fixed_and_deterministic() {
        // DATE 无小数秒；TIMESTAMP 保留到 6 位并去尾零（不用会话 NLS，保证存档确定）
        assert_eq!(
            format_oracle_datetime(2026, 11, 16, 8, 30, 5, None),
            "2026-11-16 08:30:05"
        );
        assert_eq!(
            format_oracle_datetime(2026, 11, 16, 8, 30, 5, Some(500_000_000)),
            "2026-11-16 08:30:05.5"
        );
        assert_eq!(
            format_oracle_datetime(2026, 11, 16, 8, 30, 5, Some(0)),
            "2026-11-16 08:30:05"
        );
    }

    #[test]
    fn oracle_blob_cell_is_placeholder_without_reading_content() {
        assert_eq!(oracle_blob_placeholder(Some(1024)), "<BLOB 1024 bytes>");
        assert_eq!(oracle_blob_placeholder(None), "<BLOB>");
    }
}
