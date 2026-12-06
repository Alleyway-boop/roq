//! 本地只读闸门：语句在触网之前先在这里过审。
//!
//! fail-closed 设计：宁可误拒（提示改写），绝不漏放；
//! 词边界匹配保证 `update_time`、`create_time` 等列名不误伤。
//!
//! 引擎分流：mysql/oracle 方言差异集中在 `strip_and_check` 的四处
//! （`#` 是否注释、`--` 注释条件、引号内反斜杠是否转义、反引号是否合法）
//! 与首词白名单（oracle 仅 SELECT/WITH）；禁词表与 SELECT/WITH 全句扫描两引擎共享。

use crate::config::Engine;

/// 语句首关键词白名单——mysql（全大写比较）。
const LEADING_ALLOWED_MYSQL: &[&str] = &[
    "SELECT", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "WITH", "TABLE", "VALUES",
];

/// 语句首关键词白名单——oracle：字典视图查询只需 SELECT/WITH。
const LEADING_ALLOWED_ORACLE: &[&str] = &["SELECT", "WITH"];

/// 全句扫描禁词：写/管理/文件/锁类。
const FORBIDDEN_TOKENS: &[&str] = &[
    "INSERT",
    "UPDATE",
    "DELETE",
    "REPLACE",
    "CREATE",
    "ALTER",
    "DROP",
    "TRUNCATE",
    "RENAME",
    "GRANT",
    "REVOKE",
    "LOCK",
    "UNLOCK",
    "CALL",
    "SET",
    "LOAD",
    "HANDLER",
    "DO",
    "INTO",
    "OUTFILE",
    "DUMPFILE",
    "KILL",
    "SHUTDOWN",
    "PREPARE",
    "EXECUTE",
    "DEALLOCATE",
    "SIGNAL",
    "RESIGNAL",
    "RESET",
    "PURGE",
    "ANALYZE",
    "OPTIMIZE",
    "REPAIR",
    "FLUSH",
    "INSTALL",
    "UNINSTALL",
    "IMPORT",
    "BINLOG",
    "CACHE",
    "START",
    "STOP",
    "XA",
    "SAVEPOINT",
    "ROLLBACK",
    "COMMIT",
    "CHANGE",
    "LOAD_FILE",
    "GET_LOCK",
    "RELEASE_LOCK",
    "BENCHMARK",
    "SLEEP",
];

/// 语句长度上限（字节），防止把整段内容塞进参数。
const MAX_SQL_LEN: usize = 100_000;

/// 提取语句中的词元（含引号/反引号内文本——宁可误拒，不可漏放）。
/// 仅保留含字母的词元，纯数字跳过。
pub fn extract_tokens(sql: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, tokens: &mut Vec<String>| {
        if current.chars().any(|c| c.is_ascii_alphabetic()) {
            tokens.push(std::mem::take(current));
        } else {
            current.clear();
        }
    };
    for ch in sql.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            current.push(ch.to_ascii_uppercase());
        } else if !current.is_empty() {
            flush(&mut current, &mut tokens);
        }
    }
    if !current.is_empty() {
        flush(&mut current, &mut tokens);
    }
    tokens
}

/// 引擎方言差异的数据化描述：闸门扫描与白名单只读这些字段，不再逐处比较 Engine 枚举；
/// 新增引擎只需补一份数据。
#[derive(Debug, PartialEq, Eq)]
struct Dialect {
    /// `#` 是否为行注释（mysql 是；oracle 中是普通字符，如 OBJ#）。
    hash_is_comment: bool,
    /// `--` 是否立即成为注释（oracle 是；mysql 要求后随空白或行尾）。
    dashdash_is_immediate_comment: bool,
    /// 引号内反斜杠是否转义下一字符（mysql 是；oracle 为字面量）。
    backslash_escapes: bool,
    /// 反引号是否为合法标识符引号（mysql 是；oracle 非法，fail-closed 拒绝）。
    backtick_allowed: bool,
    /// 语句首关键词白名单。
    leading_allowed: &'static [&'static str],
}

const MYSQL_DIALECT: Dialect = Dialect {
    hash_is_comment: true,
    dashdash_is_immediate_comment: false,
    backslash_escapes: true,
    backtick_allowed: true,
    leading_allowed: LEADING_ALLOWED_MYSQL,
};

const ORACLE_DIALECT: Dialect = Dialect {
    hash_is_comment: false,
    dashdash_is_immediate_comment: true,
    backslash_escapes: false,
    backtick_allowed: false,
    leading_allowed: LEADING_ALLOWED_ORACLE,
};

impl Dialect {
    fn of(engine: Engine) -> &'static Dialect {
        match engine {
            Engine::Mysql => &MYSQL_DIALECT,
            Engine::Oracle => &ORACLE_DIALECT,
        }
    }
}

/// 引号/注释感知扫描：剥离行注释（返回的语句语义等价、无注释）；
/// 字符串与注释之外的 `;` 视为多语句注入；引号未闭合直接拒绝（fail-closed）。
/// 方言分流（按 engine）：
/// - `#`：mysql 行注释；oracle 普通字符（OBJ# 等合法列名，不得截断）。
/// - `--`：mysql 要求后随空白或行尾；oracle 立即注释。
/// - 引号内 `\`：mysql 转义（消费下一字符）；oracle 字面量。
/// - 反引号：oracle 非法（fail-closed 显式拒绝）；mysql 标识符引号。
fn strip_and_check(sql: &str, engine: Engine) -> Result<String, String> {
    #[derive(PartialEq)]
    enum ScanState {
        Normal,
        Single,
        Double,
        Backtick,
        LineComment,
    }
    let dialect = Dialect::of(engine);
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut state = ScanState::Normal;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match state {
            ScanState::Normal => match c {
                '\'' => {
                    state = ScanState::Single;
                    out.push(c);
                }
                '"' => {
                    state = ScanState::Double;
                    out.push(c);
                }
                '`' => {
                    if !dialect.backtick_allowed {
                        return Err("Oracle 不使用反引号（标识符用双引号包裹或直接书写）；请改写后重试".to_string());
                    }
                    state = ScanState::Backtick;
                    out.push(c);
                }
                '#' if dialect.hash_is_comment => state = ScanState::LineComment,
                // oracle 的 -- 立即注释（先于 mysql 分支匹配；mysql 走下方原条件）
                '-' if dialect.dashdash_is_immediate_comment && chars.get(i + 1) == Some(&'-') => {
                    state = ScanState::LineComment;
                    i += 1;
                }
                '-' if i + 2 <= chars.len()
                    && chars.get(i + 1) == Some(&'-')
                    && chars.get(i + 2).map_or(true, |next| next.is_whitespace()) =>
                {
                    state = ScanState::LineComment;
                    i += 1;
                }
                ';' => return Err("检测到多条语句（分号）；仅允许单条只读语句".to_string()),
                _ => out.push(c),
            },
            ScanState::Single | ScanState::Double => {
                out.push(c);
                let quote = if state == ScanState::Single {
                    '\''
                } else {
                    '"'
                };
                // 反斜杠转义仅 mysql 生效；oracle 中为字面量，不消费下一字符
                if dialect.backslash_escapes && c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 1;
                } else if c == quote {
                    state = ScanState::Normal;
                }
            }
            ScanState::Backtick => {
                out.push(c);
                if c == '`' {
                    state = ScanState::Normal;
                }
            }
            ScanState::LineComment => {
                if c == '\n' {
                    state = ScanState::Normal;
                    out.push(c);
                }
            }
        }
        i += 1;
    }
    if matches!(
        state,
        ScanState::Single | ScanState::Double | ScanState::Backtick
    ) {
        return Err("引号未闭合".to_string());
    }
    Ok(out)
}

/// 已通过只读闸门的 SQL。字段私有：除 [`gate`] 外无法构造，
/// 连接层只接受本类型，使"必须过闸门"由编译器保证而非调用约定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatedSql(String);

impl GatedSql {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for GatedSql {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for GatedSql {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 内部固定探测语句（如 `config test` 的版本查询）：字面量由代码持有、不含用户输入，
/// 但仍逐条过一遍 [`gate`]，保证连接层唯一入口始终是 [`GatedSql`]。
/// 闸门拒绝即说明字面量本身写错，属程序缺陷，直接 panic 暴露。
pub fn gate_internal_literal(literal: &'static str, engine: Engine) -> GatedSql {
    gate(literal, engine).unwrap_or_else(|reason| panic!("内部探测语句被闸门拒绝：{literal}（{reason}）"))
}

/// 本地只读闸门：通过则返回规范化 SQL（已剥离行注释），否则返回拒绝原因。
/// 按引擎分流首词白名单与注释/转义/引号方言；禁词表与全句扫描两引擎一致。
pub fn gate(sql_raw: &str, engine: Engine) -> Result<GatedSql, String> {
    let mut sql = sql_raw.trim().to_string();
    if sql.is_empty() {
        return Err("空语句".to_string());
    }
    if sql.len() > MAX_SQL_LEN {
        return Err(format!("语句超过 {} 字符上限", MAX_SQL_LEN));
    }
    if sql.contains('\0') {
        return Err("包含 NUL 字符".to_string());
    }
    if sql.contains("/*") || sql.contains("*/") {
        return Err("包含块注释 /* */（版本注释可执行代码，一律拒绝）；请移除后重试".to_string());
    }
    // 仅允许去掉一个行尾分号；其余分号交由扫描器按引号/注释上下文判定。
    if sql.ends_with(';') {
        sql.pop();
        sql = sql.trim_end().to_string();
    }
    let sql = strip_and_check(&sql, engine)?;
    let tokens = extract_tokens(&sql);
    let Some(first) = tokens.first() else {
        return Err("未识别到任何语句关键词".to_string());
    };
    let leading_allowed = Dialect::of(engine).leading_allowed;
    if !leading_allowed.contains(&first.as_str()) {
        return Err(match engine {
            Engine::Mysql => format!(
                "首关键词 {} 不在只读白名单（SELECT/SHOW/EXPLAIN/DESC/DESCRIBE/WITH/TABLE/VALUES）内",
                first
            ),
            Engine::Oracle => format!(
                "首关键词 {} 不在 oracle 只读白名单（{}）内",
                first,
                LEADING_ALLOWED_ORACLE.join("/")
            ),
        });
    }
    // EXPLAIN ANALYZE 会真实执行底层语句，明确拒绝（oracle 白名单无 EXPLAIN，分支不可达）。
    if engine == Engine::Mysql && first == "EXPLAIN" && tokens.get(1).map(String::as_str) == Some("ANALYZE") {
        return Err("EXPLAIN ANALYZE 会真实执行底层语句，已拒绝".to_string());
    }
    // SHOW/EXPLAIN/DESC 后接对象名或执行计划，跳过禁词扫描（如 SHOW CREATE TABLE）；
    // SELECT/WITH/TABLE/VALUES 走全句禁词扫描（WITH 后可接 UPDATE/DELETE，必须查）。
    if matches!(first.as_str(), "SELECT" | "WITH" | "TABLE" | "VALUES") {
        for token in &tokens {
            if FORBIDDEN_TOKENS.contains(&token.as_str()) {
                return Err(format!(
                    "语句包含写/管理类关键词 {}；本工具仅允许只读查询",
                    token
                ));
            }
        }
    }
    Ok(GatedSql(sql))
}

#[cfg(test)]
mod tests {
    use super::{gate, Dialect};
    use crate::config::Engine;

    #[test]
    fn rejects_write_and_admin_statements() {
        for sql in [
            "DELETE FROM t WHERE id=1",
            "UPDATE t SET a=1",
            "INSERT INTO t VALUES (1)",
            "SET @a=1",
            "TRUNCATE TABLE t",
            "DROP TABLE t",
            "CALL p()",
        ] {
            assert!(gate(sql, Engine::Mysql).is_err(), "应拒绝：{}", sql);
        }
    }

    #[test]
    fn rejects_smuggling_attempts() {
        for sql in [
            "SELECT 1; DELETE FROM t",
            "SELECT 1; SELECT 2",
            "SELECT /* DELETE FROM t */ 1",
            "EXPLAIN ANALYZE DELETE FROM t",
            "SELECT * FROM t INTO OUTFILE '/tmp/x'",
            "WITH c AS (SELECT 1) DELETE FROM t",
            "SELECT SLEEP(10)",
            "SELECT LOAD_FILE('/etc/passwd')",
            "SELECT 'unterminated",
        ] {
            assert!(gate(sql, Engine::Mysql).is_err(), "应拒绝：{}", sql);
        }
    }

    #[test]
    fn accepts_readonly_statements() {
        for sql in [
            "SELECT 1",
            "SELECT COUNT(*) FROM t_question WHERE update_time > '2026-01-01'",
            "SHOW CREATE TABLE t_task",
            "EXPLAIN SELECT id FROM t",
            "DESC t_question",
            "WITH c AS (SELECT 1) SELECT * FROM c",
        ] {
            assert!(gate(sql, Engine::Mysql).is_ok(), "应放行：{}", sql);
        }
    }

    #[test]
    fn semicolon_inside_string_literal_is_legal() {
        // HTML 数据查询高频形态：&nbsp; 含分号，不得误判多语句
        let gated = gate("SELECT id FROM t WHERE analysis LIKE '%&nbsp;%'", Engine::Mysql).unwrap();
        assert!(gated.contains("&nbsp;"));
    }

    #[test]
    fn line_comments_are_stripped_and_harmless() {
        let gated = gate("SELECT 1 AS a -- 注释里写 DELETE 也没事", Engine::Mysql).unwrap();
        assert!(!gated.contains("DELETE"));
        assert!(gated.starts_with("SELECT 1 AS a"));
        let gated = gate("-- 前置注释\nSELECT 2 AS b", Engine::Mysql).unwrap();
        assert!(gated.contains("SELECT 2 AS b"));
    }

    #[test]
    fn double_minus_without_space_is_arithmetic() {
        // MySQL 规定 `--` 后必须跟空白才是注释；5--3 是减法，须原样保留
        let gated = gate("SELECT 5--3 AS x", Engine::Mysql).unwrap();
        assert!(gated.contains("5--3"));
    }

    #[test]
    fn doubled_single_quote_escapes() {
        assert!(gate("SELECT 'it''s' AS q", Engine::Mysql).is_ok());
    }

    #[test]
    fn trailing_semicolon_is_tolerated_once() {
        assert!(gate("SELECT 1 ;", Engine::Mysql).is_ok() || gate("SELECT 1;", Engine::Mysql).is_ok());
    }

    #[test]
    fn oracle_accepts_select_and_with_only() {
        for sql in ["SELECT 1 FROM dual", "WITH c AS (SELECT 1 FROM dual) SELECT * FROM c"] {
            assert!(gate(sql, Engine::Oracle).is_ok(), "应放行：{}", sql);
        }
        for sql in ["SHOW TABLES", "DESC t", "EXPLAIN SELECT 1", "TABLE t", "VALUES (1)"] {
            assert!(gate(sql, Engine::Oracle).is_err(), "应拒绝（非 oracle 白名单首词）：{}", sql);
        }
    }

    #[test]
    fn oracle_hash_and_comment_semantics_differ_from_mysql() {
        // OBJ# 是合法列名：mysql 会把 # 后当注释截掉（旧行为），oracle 必须原样保留
        let gated = gate("SELECT OBJ#, COUNT(*) FROM USER_OBJ$ WHERE OBJ# > 1", Engine::Oracle).unwrap();
        assert!(gated.contains("OBJ# > 1"), "oracle 下 # 不得截断语句：{}", gated);
        // oracle 的 -- 立即注释：5--3 是 "5" 加注释，不是减法
        let gated = gate("SELECT 5--3 FROM dual", Engine::Oracle).unwrap();
        assert!(gated.starts_with("SELECT 5"), "oracle 的 -- 即注释，3 应被剥离：{}", gated);
        // mysql 回归：5--3 是减法，须保留
        let gated = gate("SELECT 5--3 AS x", Engine::Mysql).unwrap();
        assert!(gated.contains("5--3"));
    }

    #[test]
    fn oracle_string_literals_survive_scan() {
        // 单引号加倍 + 字面量含分号/#/--：不得误判多语句、不得被改写
        let gated = gate("SELECT 'it''s; ok--fine' FROM dual", Engine::Oracle).unwrap();
        assert!(gated.contains("it''s; ok--fine"));
        assert!(gate("SELECT 'a' ; DELETE FROM t", Engine::Oracle).is_err());
        // oracle 反引号非法，报可读错误而非"引号未闭合"
        let err = gate("SELECT `col` FROM t", Engine::Oracle).unwrap_err();
        assert!(err.contains("反引号"), "应点名反引号：{}", err);
    }

    #[test]
    fn oracle_rejects_plsql_and_for_update() {
        // PL/SQL 匿名块（BEGIN 非白名单首词）、FOR UPDATE（禁词 UPDATE 全句扫描）
        assert!(gate("BEGIN NULL; END;", Engine::Oracle).is_err());
        assert!(gate("SELECT 1 FROM t FOR UPDATE", Engine::Oracle).is_err());
        assert!(gate("SELECT 1 FROM dual; SELECT 2 FROM dual", Engine::Oracle).is_err());
    }

    #[test]
    fn oracle_backslash_before_closing_quote_is_literal_and_leaves_quote_unterminated() {
        // oracle 引号内反斜杠是字面量：'a\' 已闭合，随后的 ' 开启一个未闭合字符串 → fail-closed 拒绝
        let err = gate("SELECT 'a\\'' FROM dual", Engine::Oracle).unwrap_err();
        assert!(err.contains("引号未闭合"), "应报引号未闭合：{}", err);
    }

    #[test]
    fn oracle_trailing_line_comment_is_stripped() {
        // 行尾 -- 在 oracle 下立即成为注释，须被剥离且不影响放行
        let gated = gate("SELECT 1 FROM dual--", Engine::Oracle).unwrap();
        assert!(!gated.contains("--"), "行尾注释应被剥离：{}", gated);
    }

    #[test]
    fn oracle_hash_inside_string_literal_is_preserved() {
        // 字符串字面量里的 # 既不是注释也不得被改写
        let gated = gate("SELECT '#x' FROM dual", Engine::Oracle).unwrap();
        assert!(gated.contains("'#x'"), "字面量内 # 应原样保留：{}", gated);
    }

    #[test]
    fn dialect_fields_match_engine_semantics() {
        let mysql = Dialect::of(Engine::Mysql);
        assert!(mysql.hash_is_comment && mysql.backslash_escapes && mysql.backtick_allowed);
        assert!(!mysql.dashdash_is_immediate_comment);
        assert!(mysql.leading_allowed.contains(&"SHOW"));
        let oracle = Dialect::of(Engine::Oracle);
        assert!(!oracle.hash_is_comment && !oracle.backslash_escapes && !oracle.backtick_allowed);
        assert!(oracle.dashdash_is_immediate_comment);
        assert_eq!(oracle.leading_allowed, &["SELECT", "WITH"]);
    }
}
