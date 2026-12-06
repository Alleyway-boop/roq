//! 快捷子命令的意图与 SQL 物化：只生成 SQL，生成后必须走同一条闸门+审计+存档链路。

use crate::config::Engine;

/// 快捷子命令的解析期意图：只记录"用户要什么"，不绑定 SQL 方言；
/// profile 加载后由 [`materialize_sql`] 按引擎物化为具体 SQL。
#[derive(Debug, Clone, PartialEq)]
pub enum Shortcut {
    /// `roq tables [模式]`：None 为不过滤。
    Tables(Option<String>),
    /// `roq schema <表|库.表>`。
    Schema(String),
    /// `roq columns <表|库.表> [列模式]`。
    Columns(String, Option<String>),
    /// `roq explain "SQL语句"`（片段已拼接为单条语句）。
    Explain(String),
}

/// 表名段字符集校验：限字母/数字/下划线/$。mysql（反引号包裹）与 oracle（大写后单引号包裹）
/// 物化共用同一套；校验过的段不含引号与反斜杠，两种字面量包裹后都无需再转义。
pub(crate) fn valid_identifier(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// 表名限字母/数字/下划线/$，或 `库.表` 两段；各段反引号包裹（兼容 order 这类保留字表名）。
/// 校验失败即拒绝拼接，供 mysql 物化（schema / columns）使用。
pub(crate) fn quoted_table_name(table: &str) -> Result<String, String> {
    let parts: Vec<&str> = table.split('.').collect();
    if parts.len() > 2 || !parts.iter().all(|p| valid_identifier(p)) {
        return Err(format!(
            "表名 {} 不合法（仅允许字母/数字/下划线/$，或 库.表 两段）",
            table
        ));
    }
    Ok(parts
        .iter()
        .map(|p| format!("`{}`", p))
        .collect::<Vec<_>>()
        .join("."))
}

/// 生成 `SHOW CREATE TABLE`（完整 DDL）。
pub(crate) fn build_schema_sql(table: &str) -> Result<String, String> {
    Ok(format!("SHOW CREATE TABLE {}", quoted_table_name(table)?))
}

/// oracle 表名物化为（表字面量，属主字面量）：两段 `属主.表` 时首段映射
/// DBMS_METADATA.GET_DDL 第三参；字符集校验与 mysql 共用 [`valid_identifier`]，
/// 段名大写后进单引号字面量（oracle 字典默认大写存储，校验过的标识符无需转义）。
fn oracle_table_literals(table: &str) -> Result<(String, Option<String>), String> {
    let parts: Vec<&str> = table.split('.').collect();
    let literal = |seg: &str| format!("'{}'", seg.to_ascii_uppercase());
    match parts.as_slice() {
        [t] if valid_identifier(t) => Ok((literal(t), None)),
        [owner, t] if valid_identifier(owner) && valid_identifier(t) => {
            Ok((literal(t), Some(literal(owner))))
        }
        _ => Err(format!(
            "表名 {} 不合法（仅允许字母/数字/下划线/$，或 库.表 两段）",
            table
        )),
    }
}

/// 按引擎把快捷子命令意图物化为具体 SQL：mysql 与意图化改造前的输出逐字节一致，
/// oracle 走 user_* 数据字典与 DBMS_METADATA；方言相关校验（表名字符集、过滤模式转义）在本层完成。
pub fn materialize_sql(shortcut: &Shortcut, engine: Engine) -> Result<String, String> {
    match engine {
        Engine::Mysql => materialize_mysql(shortcut),
        Engine::Oracle => materialize_oracle(shortcut),
    }
}

/// mysql 物化：与意图化改造前快捷子命令生成的 SQL 逐字节一致（零行为变化）。
fn materialize_mysql(shortcut: &Shortcut) -> Result<String, String> {
    Ok(match shortcut {
        Shortcut::Tables(None) => "SHOW TABLES".to_string(),
        Shortcut::Tables(Some(pattern)) => {
            format!(
                "SHOW TABLES LIKE {}",
                like_pattern_literal(pattern, Engine::Mysql)?
            )
        }
        Shortcut::Schema(table) => build_schema_sql(table)?,
        Shortcut::Columns(table, None) => {
            format!("SHOW FULL COLUMNS FROM {}", quoted_table_name(table)?)
        }
        Shortcut::Columns(table, Some(pattern)) => format!(
            "SHOW FULL COLUMNS FROM {} LIKE {}",
            quoted_table_name(table)?,
            like_pattern_literal(pattern, Engine::Mysql)?
        ),
        Shortcut::Explain(sql) => format!("EXPLAIN {}", sql),
    })
}

/// oracle 物化：tables/columns 走 user_* 数据字典（仅当前 schema），schema 走 DBMS_METADATA；
/// 过滤模式两侧 UPPER()——oracle 字典大写存储且 LIKE 大小写敏感，不 UPPER 会静默空集。
/// EXPLAIN PLAN 会真实写入 PLAN_TABLE（DML），违反只读保障，生成前即拒绝（fail-closed）。
fn materialize_oracle(shortcut: &Shortcut) -> Result<String, String> {
    match shortcut {
        Shortcut::Tables(None) => {
            Ok("SELECT table_name FROM user_tables ORDER BY table_name".to_string())
        }
        Shortcut::Tables(Some(pattern)) => Ok(format!(
            "SELECT table_name FROM user_tables WHERE UPPER(table_name) LIKE UPPER({}) ORDER BY table_name",
            like_pattern_literal(pattern, Engine::Oracle)?
        )),
        Shortcut::Schema(table) => {
            let (table_literal, owner_literal) = oracle_table_literals(table)?;
            match owner_literal {
                Some(owner) => Ok(format!(
                    "SELECT DBMS_METADATA.GET_DDL('TABLE', {}, {}) FROM dual",
                    table_literal, owner
                )),
                None => Ok(format!(
                    "SELECT DBMS_METADATA.GET_DDL('TABLE', {}) FROM dual",
                    table_literal
                )),
            }
        }
        Shortcut::Columns(table, pattern) => {
            let (table_literal, owner_literal) = oracle_table_literals(table)?;
            // user_* 视图只覆盖当前 schema：带属主的两段名无法如实查询，显式拒绝而非静默空集
            if owner_literal.is_some() {
                return Err(format!(
                    "oracle 的 columns 暂不支持 库.表 两段（user_* 字典视图仅覆盖当前 schema）：{}",
                    table
                ));
            }
            let filter = pattern
                .as_ref()
                .map(|p| {
                    like_pattern_literal(p, Engine::Oracle)
                        .map(|lit| format!(" AND UPPER(c.column_name) LIKE UPPER({})", lit))
                })
                .transpose()?;
            Ok(format!(
                "SELECT c.column_name, c.data_type, c.data_length, c.data_precision, c.data_scale, c.nullable, c.data_default, cc.comments FROM user_tab_columns c LEFT JOIN user_col_comments cc ON cc.table_name = c.table_name AND cc.column_name = c.column_name WHERE c.table_name = {}{} ORDER BY c.column_id",
                table_literal,
                filter.as_deref().unwrap_or(""),
            ))
        }
        Shortcut::Explain(_) => Err(
            "Oracle 的 EXPLAIN PLAN 需写入 PLAN_TABLE（真实写入，违反只读保障），不支持 explain 子命令"
                .to_string(),
        ),
    }
}

/// LIKE 模式进单引号字面量：显式含 % 时按 LIKE 通配符原样使用（t_report% 做前缀匹配），
/// 其余（含 snake_case 的 `_`）视为子串自动包 %...%；单引号双写转义（SQL 标准写法，与 SQL mode 无关）。
/// 反斜杠一律拒绝，报错文案按引擎分流：mysql 默认模式把它当转义前缀（\b 即退格），
/// oracle 则视为字面量——两引擎转义语义不一致，统一拒绝而非静默改变语义。
fn like_pattern_literal(pattern: &str, engine: Engine) -> Result<String, String> {
    if pattern.contains('\\') {
        return Err(match engine {
            Engine::Mysql => "过滤模式不支持反斜杠（MySQL 会将其解释为转义前缀，语义易歧义）；请去掉反斜杠后重试".to_string(),
            Engine::Oracle => "过滤模式不支持反斜杠（mysql 视其为转义前缀而 oracle 视其为字面量，两引擎语义不一致，统一拒绝）；请去掉反斜杠后重试".to_string(),
        });
    }
    let escaped = pattern.replace('\'', "''");
    if pattern.contains('%') {
        Ok(format!("'{}'", escaped))
    } else {
        Ok(format!("'%{}%'", escaped))
    }
}
