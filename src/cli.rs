//! 命令行参数解析与用法说明。

use std::path::PathBuf;

use crate::config::Engine;
use crate::render::OutputFormat;

/// 默认最多输出行数（终端与存档共用上限）。
pub const DEFAULT_MAX_ROWS: usize = 500;
/// 终端展示的默认单元格字符数上限（存档不截断）。
pub const DEFAULT_MAX_CELL: usize = 200;
/// diff 不一致时差异样本默认行数（每侧，--sample 可调，0 关闭）。
pub const DEFAULT_DIFF_SAMPLE: usize = 5;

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

#[derive(Debug)]
pub struct Cli {
    pub profile: String,
    pub sql: Option<String>,
    /// 快捷子命令意图（tables/schema/columns/explain）：与 `sql` 恰有其一，由解析层保证。
    pub shortcut: Option<Shortcut>,
    pub max_rows: usize,
    pub max_cell: usize,
    /// 用户是否显式传了 --max-cell（true 时 SHOW CREATE TABLE 的截断豁免不生效）。
    pub max_cell_explicit: bool,
    pub format: OutputFormat,
    /// 结果输出文件（--out）：替代终端输出与自动存档，审计 result 记此路径。
    pub out: Option<PathBuf>,
    /// 抑制 stderr 提示信息（--quiet）：错误与退出码不受影响，审计照写。
    pub quiet: bool,
    pub list: bool,
    pub config: Option<PathBuf>,
}

/// 顶层命令：查询（默认）或 config 子命令。
#[derive(Debug)]
pub enum Command {
    Query(Cli),
    Config(ConfigCmd),
    Log(LogArgs),
    Skill(SkillCmd),
    Diff(DiffArgs),
}

/// `roq diff` 子命令参数：同一条 SQL 在两个 profile 上比对。
#[derive(Debug)]
pub struct DiffArgs {
    /// 恰好两个：左/右参与比对的配置名。
    pub profiles: Vec<String>,
    pub sql: Option<String>,
    /// 每侧比对行数上限（任一侧截断时行摘要仅覆盖已取前缀）。
    pub max_rows: usize,
    /// 机器可读输出（人类可读为默认表格）。
    pub json: bool,
    /// 配置文件或目录（与查询的 --config 同义；默认 ~/.roq 加载规则不变）。
    pub config: Option<PathBuf>,
    /// 不一致时两侧各展示至多 N 行差异样本（默认 5，0 关闭）。
    pub sample: usize,
}

/// skill 安装目标：解析层保证三选一（缺省 Claude 全局），类型上杜绝非法组合。
#[derive(Debug, PartialEq, Eq)]
pub enum SkillTarget {
    /// ~/.claude/skills/roq/（缺省，跨项目生效）。
    ClaudeGlobal,
    /// 当前项目 .claude/skills/roq/（仅本项目生效）。
    ClaudeProject,
    /// ~/.codex/skills/roq/（OpenAI Codex CLI 全局）。
    CodexGlobal,
}

/// `roq skill` 子命令：安装随二进制打包的 AI 使用技能（SKILL.md）。
#[derive(Debug)]
pub enum SkillCmd {
    Install {
        /// 安装目标（Claude 全局/项目、Codex 全局）。
        target: SkillTarget,
        /// 目标已存在且内容不同时仍覆盖。
        force: bool,
    },
}

/// `roq log` 子命令参数（默认范围=今天）。
#[derive(Debug)]
pub struct LogArgs {
    pub month: bool,
    pub last: Option<usize>,
    pub profile: Option<String>,
    pub outcome: Option<String>,
    pub json: bool,
}

/// `roq config` 子命令集。
#[derive(Debug)]
pub enum ConfigCmd {
    Add {
        name: String,
        host: String,
        /// --port 显式传入值；None（未传）时由写入路径按引擎缺省落 port 行（mysql 3306 / oracle 1521）。
        port: Option<u16>,
        user: String,
        password: Option<String>,
        password_env: Option<String>,
        database: String,
        ssl: bool,
        file: Option<PathBuf>,
        /// 覆盖重录：同名节已存在时替换而非拒绝（节不存在仍报错）。
        update: bool,
        /// 目标引擎（--engine，缺省 mysql；oracle 与 --ssl 互斥，解析期即拒绝）。
        engine: Engine,
    },
    Remove {
        name: String,
        file: Option<PathBuf>,
        yes: bool,
    },
    Test {
        name: String,
    },
    List,
    /// 历史明文密码就地转 DPAPI 密文（仅 Windows）；--config 指定文件或目录，
    /// 覆盖 ~/.roq 之外登记（config add --file）的配置。
    Migrate {
        config: Option<PathBuf>,
    },
}

pub fn usage() -> String {
    [
        "roq —— 只读数据库查询工具（MySQL / Oracle）".to_string(),
        String::new(),
        "用法: roq [--profile 名] [--max-rows N] [--max-cell N] [--config 路径] [--list] \"SQL语句\"".to_string(),
        "      roq tables [模式] [--profile 名 ...]              # SHOW TABLES 快捷方式（子串自动包 %，显式 % 按通配符）".to_string(),
        "      roq schema <表|库.表> [--profile 名 ...]          # SHOW CREATE TABLE 快捷方式".to_string(),
        "      roq columns <表|库.表> [列模式] [--profile 名 ...]  # SHOW FULL COLUMNS（含字段注释，列模式可过滤）".to_string(),
        "      roq explain \"SQL语句\" [--profile 名 ...]          # 自动加 EXPLAIN 前缀".to_string(),
        "      roq skill install [--global | --project | --codex] [--force]  # 安装 AI 使用技能".to_string(),
        "      roq diff --profile 左 --profile 右 \"SQL\" [--json] [--sample N]   # 同一条 SQL 两库对账比对".to_string(),
        "      roq config <add|test|list|migrate|remove>  # 连接配置管理（roq config --help 看全部）".to_string(),
        "      roq log [--today | --month | --last N] [--json]  # 查看审计日志".to_string(),
        "      roq --help".to_string(),
        String::new(),
        "  --profile, -p   连接配置名（默认 dev；生产库请显式 --profile prod）".to_string(),
        "  --max-rows      最多输出行数（默认 500）".to_string(),
        "  --max-cell      单元格最大字符数（默认 200，超出截断；仅 tsv 终端显示生效，存档全量）".to_string(),
        "  --format        输出格式 tsv/json/csv（默认 tsv）。json 为单文档对象，csv 遵循 RFC 4180".to_string(),
        "  --out           结果写入文件（纯数据，按 --format；替代终端输出与自动存档，审计记此路径）".to_string(),
        "  --quiet, -q     抑制 stderr 提示信息（错误与退出码不受影响；审计照写）".to_string(),
        "  --config        配置文件或目录（目录=扫描其中 *.conf；默认 ~/.roq/profiles.conf + profiles.d/*.conf）".to_string(),
        "  --list          列出可用配置名".to_string(),
        String::new(),
        "仅接受单条只读语句：SELECT / SHOW / EXPLAIN / DESC / DESCRIBE / WITH / TABLE / VALUES；engine=oracle 仅允许 SELECT / WITH（SHOW/DESC/EXPLAIN 为 MySQL/SQL*Plus 方言或会写入 PLAN_TABLE）".to_string(),
        "tsv：NULL 显示为 \\N，\\t \\n \\r 为转义序列；json：NULL 为 null（单元格不截断）；csv：NULL 为空字段。".to_string(),
    ]
    .join("\n")
}

/// 顶层解析：`config` / `log` / `tables` / `schema` / `explain` 开头走对应子命令，其余走查询。
/// 快捷子命令解析期只存意图，物化为 SQL 后与手写查询走同一条闸门+审计+存档链路。
pub fn parse_command(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("config") => Ok(Command::Config(parse_config_cmd(&args[1..])?)),
        Some("log") => Ok(Command::Log(parse_log_cmd(&args[1..])?)),
        Some("skill") => Ok(Command::Skill(parse_skill_cmd(&args[1..])?)),
        Some("diff") => Ok(Command::Diff(parse_diff_cmd(&args[1..])?)),
        Some("tables") => shortcut_tables(&args[1..]),
        Some("schema") => shortcut_schema(&args[1..]),
        Some("columns") => shortcut_columns(&args[1..]),
        Some("explain") => shortcut_explain(&args[1..]),
        _ => Ok(Command::Query(parse_args(args)?)),
    }
}

fn shortcut_tables(args: &[String]) -> Result<Command, String> {
    let (mut cli, positional) = parse_query_parts(args)?;
    cli.shortcut = Some(match positional.as_slice() {
        [] => Shortcut::Tables(None),
        [pattern] => Shortcut::Tables(Some(pattern.clone())),
        extra => {
            return Err(format!(
                "tables 至多接受一个位置参数（过滤模式）：{}",
                extra.join(" ")
            ))
        }
    });
    Ok(Command::Query(cli))
}

fn shortcut_schema(args: &[String]) -> Result<Command, String> {
    let (mut cli, positional) = parse_query_parts(args)?;
    let [table] = positional.as_slice() else {
        return Err("schema 需要恰好一个表名（可用 库.表 两段）".to_string());
    };
    cli.shortcut = Some(Shortcut::Schema(table.clone()));
    Ok(Command::Query(cli))
}

/// `roq columns`：字段/类型/可空/默认值/注释，比 schema 的完整 DDL 紧凑，
/// 带 COMMENT 列是排查时快速看懂表结构的首选。第二位置参数为列名过滤模式。
fn shortcut_columns(args: &[String]) -> Result<Command, String> {
    let (mut cli, positional) = parse_query_parts(args)?;
    cli.shortcut = Some(match positional.as_slice() {
        [table] => Shortcut::Columns(table.clone(), None),
        [table, pattern] => Shortcut::Columns(table.clone(), Some(pattern.clone())),
        extra => {
            return Err(format!(
                "columns 需要 1-2 个位置参数（表名 [列模式]，可用 库.表 两段）：{}",
                extra.join(" ")
            ))
        }
    });
    Ok(Command::Query(cli))
}

fn shortcut_explain(args: &[String]) -> Result<Command, String> {
    let (mut cli, positional) = parse_query_parts(args)?;
    if positional.is_empty() {
        return Err("explain 需要 SQL 语句".to_string());
    }
    cli.shortcut = Some(Shortcut::Explain(positional.join(" ")));
    Ok(Command::Query(cli))
}

/// 表名段字符集校验：限字母/数字/下划线/$。mysql（反引号包裹）与 oracle（大写后单引号包裹）
/// 物化共用同一套；校验过的段不含引号与反斜杠，两种字面量包裹后都无需再转义。
fn valid_identifier(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// 表名限字母/数字/下划线/$，或 `库.表` 两段；各段反引号包裹（兼容 order 这类保留字表名）。
/// 校验失败即拒绝拼接，供 mysql 物化（schema / columns）使用。
fn quoted_table_name(table: &str) -> Result<String, String> {
    let parts: Vec<&str> = table.split('.').collect();
    if parts.len() > 2 || !parts.iter().all(|p| valid_identifier(p)) {
        return Err(format!(
            "表名 {} 不合法（仅允许字母/数字/下划线/$，或 库.表 两段）",
            table
        ));
    }
    Ok(parts.iter().map(|p| format!("`{}`", p)).collect::<Vec<_>>().join("."))
}

/// 生成 `SHOW CREATE TABLE`（完整 DDL）。
fn build_schema_sql(table: &str) -> Result<String, String> {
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
            format!("SHOW TABLES LIKE {}", like_pattern_literal(pattern, Engine::Mysql)?)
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

fn log_usage() -> String {
    [
        "roq log —— 查看审计日志（本月 ~/.roq/logs/roq-YYYYMM.jsonl）".to_string(),
        String::new(),
        "用法:".to_string(),
        "  roq log [--today | --month | --last N] [--profile 名] [--outcome 类别] [--json]"
            .to_string(),
        String::new(),
        "  --today     只看今天（默认）".to_string(),
        "  --month     看本月全部".to_string(),
        "  --last N    最近 N 条（不限日期）".to_string(),
        "  --profile   按配置名过滤".to_string(),
        "  --outcome   按结果过滤：ok / gate-rejected / connect-error / exec-error / config-error"
            .to_string(),
        "  --json      原样输出匹配的 JSONL 行".to_string(),
    ]
    .join("\n")
}

fn parse_log_cmd(args: &[String]) -> Result<LogArgs, String> {
    let mut log_args = LogArgs {
        month: false,
        last: None,
        profile: None,
        outcome: None,
        json: false,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--help" | "-h" => return Err(log_usage()),
            "--today" => {} // 默认行为，显式写出也接受
            "--month" => log_args.month = true,
            "--last" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--last 缺少参数".into());
                };
                log_args.last = Some(v.parse().map_err(|_| "--last 需要正整数")?);
                i += 1;
            }
            "--profile" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--profile 缺少参数".into());
                };
                log_args.profile = Some(v.clone());
                i += 1;
            }
            "--outcome" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--outcome 缺少参数".into());
                };
                log_args.outcome = Some(v.clone());
                i += 1;
            }
            "--json" => log_args.json = true,
            other => return Err(format!("无法识别的参数：{}", other)),
        }
        i += 1;
    }
    Ok(log_args)
}

fn config_usage() -> String {
    [
        "roq config —— 连接配置管理".to_string(),
        String::new(),
        "用法:".to_string(),
        "  roq config add <名> --host 主机 --user 用户 [--password 密码 | --password-env 变量名] --database 库 [--port 端口（mysql 缺省 3306 / oracle 缺省 1521）] [--engine mysql|oracle] [--ssl] [--file 路径] [--update]".to_string(),
        "  roq config remove <名> [--file 路径] --yes".to_string(),
        "  roq config test <名>".to_string(),
        "  roq config list".to_string(),
        "  roq config migrate [--config 路径]".to_string(),
        String::new(),
        "add 默认写入 ~/.roq/profiles.d/<名>.conf（一配置一文件）；同名已存在时拒绝，重录请用 config add --update 覆盖。".to_string(),
        "密码规则：--password 在 Windows 上默认 DPAPI 加密落盘（enc:v1:dpapi: 前缀，仅当前用户可解），".to_string(),
        "  交互终端下省略密码参数会隐藏式提示输入；非 Windows 不接受 --password（明文不落盘），".to_string(),
        "  跨平台/脚本场景请用 --password-env（密码经环境变量传入，不落盘）。".to_string(),
        "--engine 缺省 mysql（配置不写引擎行）；--engine oracle 写入 engine=oracle 行，且拒绝 --ssl（TCPS 未支持）。".to_string(),
        "migrate 把历史明文 password 就地转 DPAPI 密文（写前解密校验、幂等可重跑；仅 Windows）。".to_string(),
        "remove 仅当目标文件只含这一个配置节时才删文件，否则提示手动编辑；须 --yes 确认。".to_string(),
    ]
    .join("\n")
}

fn parse_config_cmd(args: &[String]) -> Result<ConfigCmd, String> {
    let mut name: Option<String> = None;
    let mut host: Option<String> = None;
    // --port 只记录"是否显式传入"（None=未传）：引擎缺省由写入路径按 engine.default_port() 决定，
    // 解析层不得自带 mysql 缺省，否则 `--engine oracle` 不带 --port 会落下 3306
    let mut port: Option<u16> = None;
    let mut user: Option<String> = None;
    let mut password: Option<String> = None;
    let mut password_env: Option<String> = None;
    let mut database: Option<String> = None;
    let mut ssl = false;
    let mut file: Option<PathBuf> = None;
    let mut config: Option<PathBuf> = None;
    let mut update = false;
    let mut yes = false;
    let mut engine = Engine::Mysql;
    let mut action: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let take = |slot: &mut Option<String>, flag: &str, i: usize| -> Result<(), String> {
            let Some(v) = args.get(i + 1) else {
                return Err(format!("{} 缺少参数", flag));
            };
            // 下一个参数是 flag 说明本 flag 漏了值：拒绝吞并（值以 -- 开头的场景不存在）
            if v.starts_with("--") {
                return Err(format!("{} 缺少参数（收到的是 flag {}）", flag, v));
            }
            *slot = Some(v.clone());
            Ok(())
        };
        match arg.as_str() {
            "--help" | "-h" => return Err(config_usage()),
            "add" | "remove" | "test" | "list" | "migrate" if action.is_none() => {
                action = Some(arg)
            }
            "--config" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--config 缺少参数".into());
                };
                config = Some(PathBuf::from(v));
                i += 1;
            }
            "--host" => {
                take(&mut host, arg, i)?;
                i += 1;
            }
            "--user" => {
                take(&mut user, arg, i)?;
                i += 1;
            }
            "--password" => {
                take(&mut password, arg, i)?;
                i += 1;
            }
            "--password-env" => {
                take(&mut password_env, arg, i)?;
                i += 1;
            }
            "--database" => {
                take(&mut database, arg, i)?;
                i += 1;
            }
            "--file" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--file 缺少参数".into());
                };
                file = Some(PathBuf::from(v));
                i += 1;
            }
            "--port" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--port 缺少参数".into());
                };
                port = Some(v.parse().map_err(|_| "--port 需要整数")?);
                i += 1;
            }
            "--engine" => {
                let Some(v) = args.get(i + 1) else {
                    return Err("--engine 缺少参数".into());
                };
                engine = Engine::parse(v)?;
                i += 1;
            }
            "--ssl" => ssl = true,
            "--update" => update = true,
            "--yes" => yes = true,
            other if action.is_some() && name.is_none() && !other.starts_with('-') => {
                name = Some(other.to_string())
            }
            other => return Err(format!("无法识别的参数：{}", other)),
        }
        i += 1;
    }
    match action {
        Some("list") => Ok(ConfigCmd::List),
        Some("migrate") => Ok(ConfigCmd::Migrate { config }),
        Some("test") => Ok(ConfigCmd::Test {
            name: name.ok_or("config test 需要 <名>")?,
        }),
        Some("remove") => Ok(ConfigCmd::Remove {
            name: name.ok_or("config remove 需要 <名>")?,
            file,
            yes,
        }),
        Some("add") => {
            // fail-fast：TCPS 连接未支持，oracle 与 --ssl 在解析期即互斥
            if engine == Engine::Oracle && ssl {
                return Err("--engine oracle 不支持 --ssl（TCPS 连接未支持）".to_string());
            }
            Ok(ConfigCmd::Add {
                name: name.ok_or("config add 需要 <名>")?,
                host: host.ok_or("config add 缺少 --host")?,
                port,
                user: user.ok_or("config add 缺少 --user")?,
                password,
                password_env,
                database: database.ok_or("config add 缺少 --database")?,
                ssl,
                file,
                update,
                engine,
            })
        }
        _ => Err(config_usage()),
    }
}

fn skill_usage() -> String {
    [
        "roq skill —— AI 使用技能（SKILL.md）分发".to_string(),
        String::new(),
        "用法:".to_string(),
        "  roq skill install [--global | --project | --codex] [--force]".to_string(),
        String::new(),
        "  --global    装到 ~/.claude/skills/roq/（默认，全部项目可用）".to_string(),
        "  --project   装到当前项目 .claude/skills/roq/（仅本项目可用）".to_string(),
        "  --codex     装到 ~/.codex/skills/roq/（OpenAI Codex CLI，全局）".to_string(),
        "  --force     目标已存在且内容不同时仍覆盖（内容相同则无需此 flag）".to_string(),
        String::new(),
        "skill 内容随二进制打包，版本永远与 roq 一致；更新 roq 后重跑 install 即可同步。".to_string(),
    ]
    .join("\n")
}

fn parse_skill_cmd(args: &[String]) -> Result<SkillCmd, String> {
    let mut global = false;
    let mut project = false;
    let mut codex = false;
    let mut force = false;
    let mut action: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Err(skill_usage()),
            "install" if action.is_none() => action = Some("install"),
            "--global" => global = true,
            "--project" => project = true,
            "--codex" => codex = true,
            "--force" => force = true,
            other => return Err(format!("无法识别的参数：{}", other)),
        }
    }
    if action.is_none() {
        return Err(skill_usage());
    }
    let target = match (global, project, codex) {
        // 缺省 --global：三个 flag 都没给时视为 Claude 全局
        (false, false, false) | (true, false, false) => SkillTarget::ClaudeGlobal,
        (false, true, false) => SkillTarget::ClaudeProject,
        (false, false, true) => SkillTarget::CodexGlobal,
        _ => return Err("--global、--project 与 --codex 三选一，一次只装一个目标".to_string()),
    };
    Ok(SkillCmd::Install { target, force })
}
/// 解析查询命令行参数。--help/--version 以 Err 返回完整文本（调用方直接打印后正常退出）。
pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let (mut cli, sql_parts) = parse_query_parts(args)?;
    if !sql_parts.is_empty() {
        cli.sql = Some(sql_parts.join(" "));
    }
    Ok(cli)
}

/// 查询 flag 集与位置参数的公共解析层（查询 / tables / schema / explain 共用）。
/// 返回填充了 flag 的 Cli 与按序收集的位置参数（查询模式即 SQL 片段）。
fn parse_query_parts(args: &[String]) -> Result<(Cli, Vec<String>), String> {
    let mut cli = Cli {
        profile: "dev".to_string(),
        sql: None,
        shortcut: None,
        max_rows: DEFAULT_MAX_ROWS,
        max_cell: DEFAULT_MAX_CELL,
        max_cell_explicit: false,
        format: OutputFormat::Tsv,
        out: None,
        quiet: false,
        list: false,
        config: None,
    };
    let mut sql_parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let next = || args.get(i + 1).cloned();
        match arg.as_str() {
            "--help" | "-h" => return Err(usage()),
            "--version" | "-v" => return Err(format!("roq {}", env!("CARGO_PKG_VERSION"))),
            "--list" => cli.list = true,
            "--config" => {
                let Some(v) = next() else {
                    return Err("--config 缺少参数".into());
                };
                cli.config = Some(PathBuf::from(v));
                i += 1;
            }
            "--profile" | "-p" => {
                let Some(v) = next() else {
                    return Err("--profile 缺少参数".into());
                };
                cli.profile = v;
                i += 1;
            }
            "--max-rows" => {
                let Some(v) = next() else {
                    return Err("--max-rows 缺少参数".into());
                };
                cli.max_rows = v.parse().map_err(|_| "--max-rows 需要正整数")?;
                i += 1;
            }
            "--max-cell" => {
                let Some(v) = next() else {
                    return Err("--max-cell 缺少参数".into());
                };
                cli.max_cell = v.parse().map_err(|_| "--max-cell 需要正整数")?;
                cli.max_cell_explicit = true;
                i += 1;
            }
            "--format" => {
                let Some(v) = next() else {
                    return Err("--format 缺少参数".into());
                };
                cli.format = OutputFormat::parse(&v)?;
                i += 1;
            }
            "--out" => {
                let Some(v) = next() else {
                    return Err("--out 缺少参数".into());
                };
                cli.out = Some(PathBuf::from(v));
                i += 1;
            }
            "--quiet" | "-q" => cli.quiet = true,
            _ => {
                // 未知 flag（"-" 开头、跳过连字符后首字符为字母）直接报用法错误，
                // 不再静默拼进 SQL 以莫名其妙的闸门拒绝收场；
                // "-3"、"-" 等非 flag 形态仍视作 SQL 片段（负数字面量）。
                if looks_like_flag(arg) {
                    return Err(format!("无法识别的参数：{}（--help 查看用法）", arg));
                }
                sql_parts.push(arg.clone());
            }
        }
        i += 1;
    }
    Ok((cli, sql_parts))
}

/// "形如 flag" 判定："-" 开头且跳过全部前导连字符后首字符为字母（--foo / -x）；
/// "-3"、"-" 等非 flag 形态不算，仍可作为 SQL 片段（负数字面量）。
fn looks_like_flag(arg: &str) -> bool {
    arg.starts_with('-')
        && arg
            .trim_start_matches('-')
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
}

fn diff_usage() -> String {
    [
        "roq diff —— 同一条 SQL 在两个 profile 上执行并比对（两库对账）".to_string(),
        String::new(),
        "用法:".to_string(),
        "  roq diff --profile 左 --profile 右 \"SQL\" [--json] [--max-rows N] [--sample N] [--config 路径]"
            .to_string(),
        String::new(),
        "  --profile ×2  参与比对的两个配置（必须显式给两个，不设默认，防对错库）".to_string(),
        "  --json        机器可读输出：{\"left\":{...},\"right\":{...},\"equal\":bool,\"sample\":{...}}".to_string(),
        "  --max-rows    每侧比对行数上限（默认 500；任一侧截断时行摘要仅覆盖已取前缀）".to_string(),
        "  --sample N    不一致时两侧各展示至多 N 行差异样本（默认 5；0 关闭）".to_string(),
        "  --config      配置文件或目录（与查询一致；默认 ~/.roq/profiles.conf + profiles.d/*.conf）"
            .to_string(),
        String::new(),
        "比对维度：列名（有序）、行数、行多重集摘要（顺序无关、重复敏感）。".to_string(),
        "退出码：0 一致 / 4 不一致；其余同查询（1 用法配置 / 2 闸门 / 3 连接执行）。".to_string(),
        "两侧各写一条审计日志（与手写查询同一底账）。".to_string(),
    ]
    .join("\n")
}

/// `roq diff` 解析：恰好两个 --profile，剩余位置参数拼为 SQL。
fn parse_diff_cmd(args: &[String]) -> Result<DiffArgs, String> {
    let mut profiles: Vec<String> = Vec::new();
    let mut max_rows = DEFAULT_MAX_ROWS;
    let mut json = false;
    let mut config: Option<PathBuf> = None;
    let mut sample = DEFAULT_DIFF_SAMPLE;
    let mut sql_parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let next = || args.get(i + 1).cloned();
        match arg.as_str() {
            "--help" | "-h" => return Err(diff_usage()),
            "--profile" | "-p" => {
                let Some(v) = next() else {
                    return Err("--profile 缺少参数".into());
                };
                if profiles.len() >= 2 {
                    return Err("diff 只接受两个 --profile（左/右各一）".into());
                }
                profiles.push(v);
                i += 1;
            }
            "--max-rows" => {
                let Some(v) = next() else {
                    return Err("--max-rows 缺少参数".into());
                };
                max_rows = v.parse().map_err(|_| "--max-rows 需要正整数")?;
                i += 1;
            }
            "--sample" => {
                let Some(v) = next() else {
                    return Err("--sample 缺少参数".into());
                };
                sample = v.parse().map_err(|_| "--sample 需要非负整数")?;
                i += 1;
            }
            "--config" => {
                let Some(v) = next() else {
                    return Err("--config 缺少参数".into());
                };
                config = Some(PathBuf::from(v));
                i += 1;
            }
            "--json" => json = true,
            other => {
                if looks_like_flag(other) {
                    return Err(format!("无法识别的参数：{}（--help 查看用法）", other));
                }
                sql_parts.push(other.to_string());
            }
        }
        i += 1;
    }
    if profiles.is_empty() {
        return Err(diff_usage());
    }
    if profiles.len() != 2 {
        return Err("diff 需要恰好两个 --profile（左/右各一），不设默认防对错库".into());
    }
    if sql_parts.is_empty() {
        return Err("diff 需要 SQL 语句".into());
    }
    Ok(DiffArgs {
        profiles,
        sql: Some(sql_parts.join(" ")),
        max_rows,
        json,
        config,
        sample,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_reads_out_quiet_and_sql_parts() {
        let cli = parse_args(&[
            "--out".to_string(),
            "data.tsv".to_string(),
            "--quiet".to_string(),
            "--format".to_string(),
            "json".to_string(),
            "SELECT".to_string(),
            "1".to_string(),
        ])
        .unwrap();
        assert_eq!(cli.out, Some(PathBuf::from("data.tsv")));
        assert!(cli.quiet);
        assert_eq!(cli.sql.as_deref(), Some("SELECT 1"), "SQL 片段应拼接");
        assert_eq!(cli.format, OutputFormat::Json);
        // 默认值不受影响
        assert!(!parse_args(&["SELECT 1".to_string()]).unwrap().quiet);
        assert_eq!(parse_args(&["SELECT 1".to_string()]).unwrap().out, None);
    }

    #[test]
    fn parse_args_rejects_missing_out_value() {
        let err = parse_args(&["--out".to_string()]).unwrap_err();
        assert!(err.contains("--out"), "报错应指出 --out：{}", err);
    }

    #[test]
    fn parse_args_rejects_unknown_flags() {
        let err = parse_args(&["--foo".to_string(), "SELECT 1".to_string()]).unwrap_err();
        assert!(err.contains("--foo"), "未知 flag 应报用法错误：{}", err);
        let err = parse_args(&["-x".to_string()]).unwrap_err();
        assert!(err.contains("-x"), "短 flag 形态也应报错：{}", err);
    }

    #[test]
    fn parse_args_keeps_dash_prefixed_literals_as_sql() {
        // 负数字面量与单独 "-" 不是 flag，仍作为 SQL 片段拼接
        let cli = parse_args(&["SELECT".to_string(), "1-2".to_string(), "-3".to_string()]).unwrap();
        assert_eq!(cli.sql.as_deref(), Some("SELECT 1-2 -3"));
        let cli = parse_args(&["SELECT".to_string(), "-".to_string()]).unwrap();
        assert_eq!(cli.sql.as_deref(), Some("SELECT -"));
    }

    // --max-cell 显式传参置 explicit 标志（SHOW CREATE TABLE 的截断豁免让位于显式限流）
    #[test]
    fn max_cell_explicit_flag_tracks_cli_input() {
        let cli = match parse_command(&[
            "--max-cell".to_string(),
            "50".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap()
        {
            Command::Query(cli) => cli,
            _ => panic!("应产出 Query 命令"),
        };
        assert!(cli.max_cell_explicit);
        assert_eq!(cli.max_cell, 50);
        let cli = match parse_command(&["SELECT 1".to_string()]).unwrap() {
            Command::Query(cli) => cli,
            _ => panic!("应产出 Query 命令"),
        };
        assert!(!cli.max_cell_explicit);
    }

    #[test]
    fn build_schema_sql_validates_and_backticks_segments() {
        assert_eq!(
            build_schema_sql("t_user").unwrap(),
            "SHOW CREATE TABLE `t_user`"
        );
        assert_eq!(
            build_schema_sql("mydb.t_user").unwrap(),
            "SHOW CREATE TABLE `mydb`.`t_user`"
        );
        for bad in ["", "t; DROP", "ta ble", "a.b.c", "`t`", "t-x"] {
            assert!(build_schema_sql(bad).is_err(), "应拒绝表名：{:?}", bad);
        }
    }

    #[test]
    fn parse_command_shortcuts_store_intent() {
        // tables：存意图且共用查询 flag（SQL 字面量见 materialize 物化测试）
        let Command::Query(cli) = parse_command(&[
            "tables".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ])
        .unwrap() else {
            panic!("tables 应产出 Query 命令");
        };
        assert_eq!(cli.shortcut, Some(Shortcut::Tables(None)));
        assert_eq!(cli.format, OutputFormat::Json);
        // schema：表名原样存意图（表名合法性校验移至物化层，按引擎执行）
        let Command::Query(cli) =
            parse_command(&["schema".to_string(), "t_user".to_string()]).unwrap()
        else {
            panic!("schema 应产出 Query 命令");
        };
        assert_eq!(cli.shortcut, Some(Shortcut::Schema("t_user".into())));
        // columns：两段名原样保存
        let Command::Query(cli) =
            parse_command(&["columns".to_string(), "mydb.t_user".to_string()]).unwrap()
        else {
            panic!("columns 应产出 Query 命令");
        };
        assert_eq!(
            cli.shortcut,
            Some(Shortcut::Columns("mydb.t_user".into(), None))
        );
        // 非法表名解析期不再拒绝：意图照存，由物化层按引擎拒绝（见 materialize 测试）
        let Command::Query(cli) =
            parse_command(&["columns".to_string(), "bad name".to_string()]).unwrap()
        else {
            panic!("columns 应产出 Query 命令");
        };
        assert_eq!(
            cli.shortcut,
            Some(Shortcut::Columns("bad name".into(), None))
        );
        let Command::Query(cli) =
            parse_command(&["schema".to_string(), "bad name".to_string()]).unwrap()
        else {
            panic!("schema 应产出 Query 命令");
        };
        assert_eq!(cli.shortcut, Some(Shortcut::Schema("bad name".into())));
        // explain：多片段拼接为单条语句意图
        let Command::Query(cli) =
            parse_command(&["explain".to_string(), "SELECT".to_string(), "1".to_string()]).unwrap()
        else {
            panic!("explain 应产出 Query 命令");
        };
        assert_eq!(cli.shortcut, Some(Shortcut::Explain("SELECT 1".into())));
        // 错误形态：参数个数与引擎无关，仍在解析期拒绝
        assert!(parse_command(&["tables".to_string(), "多余".to_string(), "更多".to_string()]).is_err());
        assert!(parse_command(&["schema".to_string()]).is_err());
        assert!(parse_command(&["columns".to_string()]).is_err());
        assert!(parse_command(&["explain".to_string()]).is_err());
    }

    #[test]
    fn tables_with_pattern_stores_pattern_intent() {
        match parse_command(&["tables".to_string(), "mark".to_string()]) {
            Ok(Command::Query(cli)) => assert_eq!(
                cli.shortcut,
                Some(Shortcut::Tables(Some("mark".into())))
            ),
            _ => panic!("tables 带模式应产出 Query 命令"),
        }
    }

    #[test]
    fn tables_with_percent_stores_verbatim_pattern() {
        match parse_command(&["tables".to_string(), "t_report%".to_string()]) {
            Ok(Command::Query(cli)) => assert_eq!(
                cli.shortcut,
                Some(Shortcut::Tables(Some("t_report%".into())))
            ),
            _ => panic!(),
        }
    }

    #[test]
    fn tables_with_snake_case_stores_substring_pattern() {
        match parse_command(&["tables".to_string(), "t_user".to_string()]) {
            Ok(Command::Query(cli)) => assert_eq!(
                cli.shortcut,
                Some(Shortcut::Tables(Some("t_user".into())))
            ),
            _ => panic!(),
        }
    }

    #[test]
    fn tables_pattern_escapes_single_quote_and_passes_gate() {
        match parse_command(&["tables".to_string(), "a'b".to_string()]) {
            Ok(Command::Query(cli)) => {
                assert_eq!(cli.shortcut, Some(Shortcut::Tables(Some("a'b".into()))));
                let sql = materialize_sql(cli.shortcut.as_ref().unwrap(), Engine::Mysql)
                    .expect("应物化成功");
                assert_eq!(sql, "SHOW TABLES LIKE '%a''b%'");
                assert!(crate::gate::gate(&sql, Engine::Mysql).is_ok(), "生成 SQL 应能过闸门：{sql}");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn tables_rejects_extra_positional_args() {
        assert!(parse_command(&["tables".to_string(), "a".to_string(), "b".to_string()]).is_err());
    }

    #[test]
    fn columns_with_pattern_stores_filter_intent() {
        match parse_command(&["columns".to_string(), "t_user".to_string(), "task_num".to_string()]) {
            Ok(Command::Query(cli)) => assert_eq!(
                cli.shortcut,
                Some(Shortcut::Columns("t_user".into(), Some("task_num".into())))
            ),
            _ => panic!(),
        }
    }

    #[test]
    fn columns_without_pattern_stores_bare_intent() {
        match parse_command(&["columns".to_string(), "t_user".to_string()]) {
            Ok(Command::Query(cli)) => {
                assert_eq!(cli.shortcut, Some(Shortcut::Columns("t_user".into(), None)))
            }
            _ => panic!(),
        }
    }

    #[test]
    fn columns_rejects_zero_and_three_positional_args() {
        assert!(parse_command(&["columns".to_string()]).is_err());
        assert!(parse_command(&["columns".to_string(), "a".to_string(), "b".to_string(), "c".to_string()]).is_err());
    }

    #[test]
    fn tables_pattern_rejects_backslash() {
        // 反斜杠拒绝属方言校验，随物化层按引擎执行：解析层只存意图
        let err = materialize_sql(&Shortcut::Tables(Some("a\\b".into())), Engine::Mysql).unwrap_err();
        assert!(err.contains("反斜杠"), "报错应说明反斜杠：{err}");
        assert!(err.contains("MySQL"), "mysql 版文案应指向转义前缀语义：{err}");
        // oracle 版说明两引擎转义语义不一致，不得沿用 mysql 单方措辞
        let err = materialize_sql(&Shortcut::Tables(Some("a\\b".into())), Engine::Oracle).unwrap_err();
        assert!(err.contains("反斜杠"), "报错应说明反斜杠：{err}");
        assert!(
            err.contains("oracle") && err.contains("mysql"),
            "oracle 版文案应说明两引擎语义不一致：{err}"
        );
        assert!(!err.contains("MySQL 会"), "oracle 版不得再用 mysql 单方措辞：{err}");
    }

    #[test]
    fn columns_pattern_rejects_backslash() {
        assert!(
            materialize_sql(
                &Shortcut::Columns("t_user".into(), Some("a\\b".into())),
                Engine::Mysql
            )
            .is_err()
        );
    }

    #[test]
    fn tables_pattern_coexists_with_flags() {
        match parse_command(&["tables".to_string(), "mark".to_string(), "--format".to_string(), "json".to_string()]) {
            Ok(Command::Query(cli)) => {
                assert_eq!(cli.shortcut, Some(Shortcut::Tables(Some("mark".into()))));
                assert!(matches!(cli.format, OutputFormat::Json));
            }
            _ => panic!(),
        }
    }

    /// `sql` 与 `shortcut` 恰有其一：手写查询只填 sql，快捷子命令只填 shortcut（解析层保证）。
    #[test]
    fn cli_sql_and_shortcut_are_mutually_exclusive() {
        let Command::Query(cli) = parse_command(&["SELECT 1".to_string()]).unwrap() else {
            panic!("应产出 Query 命令");
        };
        assert_eq!(cli.sql.as_deref(), Some("SELECT 1"));
        assert_eq!(cli.shortcut, None);
        let Command::Query(cli) = parse_command(&["tables".to_string()]).unwrap() else {
            panic!("tables 应产出 Query 命令");
        };
        assert_eq!(cli.sql, None);
        assert!(cli.shortcut.is_some());
    }

    #[test]
    fn materialize_mysql_matches_legacy_output() {
        // 与改造前生成的 SQL 逐字节一致（快捷子命令 mysql 行为零变化）
        let cases = [
            (Shortcut::Tables(None), "SHOW TABLES"),
            (Shortcut::Tables(Some("%mark%".into())), "SHOW TABLES LIKE '%mark%'"),
            (Shortcut::Schema("t_user".into()), "SHOW CREATE TABLE `t_user`"),
            (Shortcut::Schema("mydb.t_user".into()), "SHOW CREATE TABLE `mydb`.`t_user`"),
            (Shortcut::Columns("t".into(), None), "SHOW FULL COLUMNS FROM `t`"),
            (Shortcut::Explain("SELECT 1".into()), "EXPLAIN SELECT 1"),
        ];
        for (s, expected) in cases {
            assert_eq!(materialize_sql(&s, Engine::Mysql).unwrap(), expected);
        }
        // 非法表名仍在物化层拒绝
        assert!(materialize_sql(&Shortcut::Schema("bad name".into()), Engine::Mysql).is_err());
        assert!(materialize_sql(&Shortcut::Tables(Some("a\\b".into())), Engine::Mysql).is_err());
    }

    /// 迁移自既有解析期断言的字节级期望：brief 主测试未覆盖的模式变体，覆盖不得丢失。
    #[test]
    fn materialize_mysql_pattern_variants_match_legacy() {
        let cases = [
            // 子串自动包 %（含 snake_case）
            (Shortcut::Tables(Some("mark".into())), "SHOW TABLES LIKE '%mark%'"),
            (Shortcut::Tables(Some("t_user".into())), "SHOW TABLES LIKE '%t_user%'"),
            // 显式 % 按通配符原样使用
            (Shortcut::Tables(Some("t_report%".into())), "SHOW TABLES LIKE 't_report%'"),
            (Shortcut::Columns("t_user".into(), None), "SHOW FULL COLUMNS FROM `t_user`"),
            (Shortcut::Columns("mydb.t_user".into(), None), "SHOW FULL COLUMNS FROM `mydb`.`t_user`"),
            (
                Shortcut::Columns("t_user".into(), Some("task_num".into())),
                "SHOW FULL COLUMNS FROM `t_user` LIKE '%task_num%'",
            ),
        ];
        for (s, expected) in cases {
            assert_eq!(materialize_sql(&s, Engine::Mysql).unwrap(), expected);
        }
    }

    #[test]
    fn materialize_oracle_generates_dictionary_sql_and_refuses_explain() {
        let cases = [
            (Shortcut::Tables(None), "SELECT table_name FROM user_tables ORDER BY table_name"),
            (Shortcut::Tables(Some("mark".into())),
             "SELECT table_name FROM user_tables WHERE UPPER(table_name) LIKE UPPER('%mark%') ORDER BY table_name"),
            (Shortcut::Schema("t_user".into()),
             "SELECT DBMS_METADATA.GET_DDL('TABLE', 'T_USER') FROM dual"),
            (Shortcut::Schema("other.t_user".into()),
             "SELECT DBMS_METADATA.GET_DDL('TABLE', 'T_USER', 'OTHER') FROM dual"),
            (Shortcut::Columns("t_user".into(), None),
             "SELECT c.column_name, c.data_type, c.data_length, c.data_precision, c.data_scale, c.nullable, c.data_default, cc.comments FROM user_tab_columns c LEFT JOIN user_col_comments cc ON cc.table_name = c.table_name AND cc.column_name = c.column_name WHERE c.table_name = 'T_USER' ORDER BY c.column_id"),
            (Shortcut::Columns("t_user".into(), Some("obj".into())),
             "SELECT c.column_name, c.data_type, c.data_length, c.data_precision, c.data_scale, c.nullable, c.data_default, cc.comments FROM user_tab_columns c LEFT JOIN user_col_comments cc ON cc.table_name = c.table_name AND cc.column_name = c.column_name WHERE c.table_name = 'T_USER' AND UPPER(c.column_name) LIKE UPPER('%obj%') ORDER BY c.column_id"),
        ];
        for (s, expected) in cases {
            assert_eq!(materialize_sql(&s, Engine::Oracle).unwrap(), expected);
        }
        // Oracle 拒绝 explain（EXPLAIN PLAN 真实写 PLAN_TABLE）
        let err = materialize_sql(&Shortcut::Explain("SELECT 1".into()), Engine::Oracle).unwrap_err();
        assert!(err.contains("PLAN_TABLE"), "拒绝文案应说明原因：{}", err);
        // oracle 表名校验沿用同一字符集（反引号不存在于 oracle）
        assert!(materialize_sql(&Shortcut::Schema("bad name".into()), Engine::Oracle).is_err());
    }

    #[test]
    fn parse_skill_install_defaults_to_claude_global() {
        let Command::Skill(SkillCmd::Install { target, force }) =
            parse_command(&["skill".to_string(), "install".to_string()]).unwrap()
        else {
            panic!("skill install 应产出 Skill 命令");
        };
        assert_eq!(target, SkillTarget::ClaudeGlobal, "缺省应为 Claude 全局安装");
        assert!(!force);
    }

    /// flag 后紧跟另一个 flag 时必须报缺参，不得把 flag 名当参数值静默吞下
    /// （如 --password --database 把 "--database" 存成密码）。
    #[test]
    fn config_flag_value_cannot_be_next_flag() {
        let err = parse_command(&[
            "config".to_string(),
            "add".to_string(),
            "x".to_string(),
            "--host".to_string(),
            "--user".to_string(),
            "u".to_string(),
            "--database".to_string(),
            "d".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("缺少参数"), "应报缺参：{}", err);
    }

    /// migrate 的 --config 透传：外部登记的配置清单要能指定给 migrate。
    #[test]
    fn parse_migrate_config_flag_passes_through() {
        let Command::Config(ConfigCmd::Migrate { config }) = parse_command(&[
            "config".to_string(),
            "migrate".to_string(),
            "--config".to_string(),
            "D:\\ops\\prod.conf".to_string(),
        ])
        .unwrap()
        else {
            panic!("migrate 应产出 Migrate 命令");
        };
        assert_eq!(
            config,
            Some(PathBuf::from("D:\\ops\\prod.conf")),
            "--config 应透传给 Migrate"
        );
    }

    #[test]
    fn parse_skill_install_targets_and_rejections() {
        let Command::Skill(SkillCmd::Install { target, force }) = parse_command(&[
            "skill".to_string(),
            "install".to_string(),
            "--project".to_string(),
            "--force".to_string(),
        ])
        .unwrap() else {
            panic!("应产出 Skill 命令");
        };
        assert_eq!(target, SkillTarget::ClaudeProject);
        assert!(force);
        let Command::Skill(SkillCmd::Install { target, .. }) = parse_command(&[
            "skill".to_string(),
            "install".to_string(),
            "--codex".to_string(),
        ])
        .unwrap() else {
            panic!("--codex 应产出 Skill 命令");
        };
        assert_eq!(target, SkillTarget::CodexGlobal);
        // 三目标两两互斥
        for [a, b] in [
            ["--global", "--project"],
            ["--global", "--codex"],
            ["--project", "--codex"],
        ] {
            let err = parse_command(&[
                "skill".to_string(),
                "install".to_string(),
                a.to_string(),
                b.to_string(),
            ])
            .unwrap_err();
            assert!(err.contains("三选一"), "{} 与 {} 应拒绝互斥：{}", a, b, err);
        }
        let err = parse_command(&["skill".to_string(), "install".to_string(), "--foo".to_string()])
            .unwrap_err();
        assert!(err.contains("--foo"), "未知 flag 应报错：{}", err);
        let err = parse_command(&["skill".to_string()]).unwrap_err();
        assert!(err.contains("roq skill"), "缺动作应回用法：{}", err);
    }

    #[test]
    fn parse_config_add_reads_update_flag() {
        let base: Vec<String> = [
            "config",
            "add",
            "n",
            "--host",
            "h",
            "--user",
            "u",
            "--password",
            "p",
            "--database",
            "d",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let Command::Config(ConfigCmd::Add { update, .. }) = parse_command(&base).unwrap() else {
            panic!("应产出 Config Add 命令");
        };
        assert!(!update, "缺省不应启用 --update");
        let mut with_update = base.clone();
        with_update.push("--update".to_string());
        let Command::Config(ConfigCmd::Add { update, .. }) = parse_command(&with_update).unwrap()
        else {
            panic!("应产出 Config Add 命令");
        };
        assert!(update, "--update 应解析为 update=true");
    }

    /// --engine 解析：缺省 mysql；oracle 进 Add；坏值与 oracle+ssl 都报用法错误
    #[test]
    fn parse_config_add_engine_flag_routes_and_rejects() {
        let base: Vec<String> = [
            "config",
            "add",
            "n",
            "--host",
            "h",
            "--user",
            "u",
            "--password",
            "p",
            "--database",
            "d",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let Command::Config(ConfigCmd::Add { engine, .. }) = parse_command(&base).unwrap() else {
            panic!("应产出 Config Add 命令");
        };
        assert_eq!(engine, Engine::Mysql, "缺省应为 mysql");
        let mut oracle_args = base.clone();
        oracle_args.push("--engine".to_string());
        oracle_args.push("oracle".to_string());
        let Command::Config(ConfigCmd::Add { engine, .. }) = parse_command(&oracle_args).unwrap()
        else {
            panic!("应产出 Config Add 命令");
        };
        assert_eq!(engine, Engine::Oracle, "--engine oracle 应进 Add");
        let mut bad_args = base.clone();
        bad_args.push("--engine".to_string());
        bad_args.push("bad".to_string());
        let err = parse_command(&bad_args).unwrap_err();
        assert!(err.contains("mysql 或 oracle"), "坏值应报用法错误：{}", err);
        let mut oracle_ssl = oracle_args.clone();
        oracle_ssl.push("--ssl".to_string());
        let err = parse_command(&oracle_ssl).unwrap_err();
        assert!(err.contains("ssl"), "oracle+ssl 应报用法错误：{}", err);
    }

    /// --port 未传时 Add 携带 None（引擎缺省由写入路径按 engine.default_port() 决定），
    /// 显式传入时按值——解析层不得自带 mysql 缺省，否则 oracle 会落下 3306。
    #[test]
    fn parse_config_add_port_absent_is_none_and_explicit_is_some() {
        let base: Vec<String> = [
            "config",
            "add",
            "n",
            "--host",
            "h",
            "--user",
            "u",
            "--password",
            "p",
            "--database",
            "d",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let Command::Config(ConfigCmd::Add { port, .. }) = parse_command(&base).unwrap() else {
            panic!("应产出 Config Add 命令");
        };
        assert_eq!(port, None, "未传 --port 应为 None，不得预填 mysql 缺省");
        let mut with_port = base.clone();
        with_port.push("--port".to_string());
        with_port.push("1521".to_string());
        let Command::Config(ConfigCmd::Add { port, .. }) = parse_command(&with_port).unwrap()
        else {
            panic!("应产出 Config Add 命令");
        };
        assert_eq!(port, Some(1521), "显式 --port 应按传入值");
    }

    #[test]
    fn parse_diff_takes_exactly_two_profiles_and_sql_parts() {
        let Command::Diff(args) = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "dev".to_string(),
            "--profile".to_string(),
            "prod-copy".to_string(),
            "SELECT".to_string(),
            "1".to_string(),
            "--json".to_string(),
            "--config".to_string(),
            "/tmp/conf.d".to_string(),
            "--sample".to_string(),
            "10".to_string(),
        ])
        .unwrap() else {
            panic!("diff 应产出 Diff 命令");
        };
        assert_eq!(args.profiles, vec!["dev", "prod-copy"]);
        assert_eq!(args.sql.as_deref(), Some("SELECT 1"));
        assert!(args.json);
        assert_eq!(args.max_rows, DEFAULT_MAX_ROWS);
        assert_eq!(args.config, Some(PathBuf::from("/tmp/conf.d")));
        assert_eq!(args.sample, 10);
        // 缺省：无 --config、样本默认值
        let Command::Diff(args) = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "a".to_string(),
            "--profile".to_string(),
            "b".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap() else {
            panic!("diff 应产出 Diff 命令");
        };
        assert_eq!(args.config, None);
        assert_eq!(args.sample, DEFAULT_DIFF_SAMPLE);
    }

    #[test]
    fn parse_diff_rejects_wrong_profile_count_and_missing_sql() {
        // 缺动作回用法
        assert!(parse_command(&["diff".to_string()]).is_err());
        // 只给一个 --profile
        let err = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "dev".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("两个"), "单 profile 应报错：{}", err);
        // 三个 --profile
        let err = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "a".to_string(),
            "--profile".to_string(),
            "b".to_string(),
            "--profile".to_string(),
            "c".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("两个"), "三 profile 应报错：{}", err);
        // 缺 SQL
        let err = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "a".to_string(),
            "--profile".to_string(),
            "b".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("SQL"), "缺 SQL 应报错：{}", err);
        // 未知 flag
        let err = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "a".to_string(),
            "--profile".to_string(),
            "b".to_string(),
            "--foo".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("--foo"), "未知 flag 应报错：{}", err);
        // --sample 非法值
        let err = parse_command(&[
            "diff".to_string(),
            "--profile".to_string(),
            "a".to_string(),
            "--profile".to_string(),
            "b".to_string(),
            "--sample".to_string(),
            "x".to_string(),
            "SELECT 1".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("--sample"), "非法样本数应报错：{}", err);
    }
}
