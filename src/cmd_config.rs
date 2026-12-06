//! `roq config` 子命令：配置的增删测——AI 与人工都无需手写 INI。
//!
//! add 默认一配置一文件（~/.roq/profiles.d/<名>.conf），同名拒绝覆盖（重录用 --update），
//! 写入前做跨文件同名预检，写后回读校验；
//! 密码规则：--password 在 Windows 上默认 DPAPI 加密落盘（enc:v1:dpapi: 前缀），
//! 写后回读时真实解密一次比对原明文；非 Windows 拒绝 --password 明文落盘，引导 --password-env；
//! remove 仅当目标文件只含该配置节时才删整个文件，且须 --yes，多节文件提示手动编辑；
//! migrate（见 [`crate::cmd_config_migrate`]）把历史明文密码就地转 DPAPI 密文。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::ConfigCmd;
use crate::config::{
    default_config_base, load_config_sources, load_profiles, print_profiles, Engine,
};
use crate::conn::connect_readonly;
use crate::gate::gate_internal_literal;

pub fn run(cmd: ConfigCmd) -> ExitCode {
    let result = match cmd {
        ConfigCmd::List => match load_config_sources(None) {
            Ok(profiles) => {
                print_profiles(&profiles);
                return ExitCode::from(0);
            }
            Err(msg) => Err(msg),
        },
        // 其余分支返回 Result<String, String>，统一在下方出口打印/退出
        ConfigCmd::Add {
            name,
            host,
            port,
            user,
            password,
            password_env,
            database,
            ssl,
            file,
            update,
            engine,
        } => add(
            &name,
            &host,
            port,
            &user,
            password.as_deref(),
            password_env.as_deref(),
            &database,
            ssl,
            file,
            update,
            engine,
        ),
        ConfigCmd::Remove { name, file, yes } => remove(&name, file, yes),
        ConfigCmd::Test { name } => test(&name),
        ConfigCmd::Migrate { config } => crate::cmd_config_migrate::migrate(config.as_ref()),
    };
    match result {
        Ok(msg) => {
            if !msg.is_empty() {
                println!("{}", msg);
            }
            ExitCode::from(0)
        }
        Err(msg) => {
            eprintln!("[roq config] {}", msg);
            ExitCode::from(1)
        }
    }
}

/// 配置名做默认文件名，必须局限在安全字符集内。
fn validate_name(name: &str) -> Result<(), String> {
    let safe = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if safe {
        Ok(())
    } else {
        Err(format!("配置名 {} 仅允许字母/数字/下划线/连字符", name))
    }
}

fn add(
    name: &str,
    host: &str,
    port: Option<u16>,
    user: &str,
    password: Option<&str>,
    password_env: Option<&str>,
    database: &str,
    ssl: bool,
    file: Option<PathBuf>,
    update: bool,
    engine: Engine,
) -> Result<String, String> {
    let sources = crate::config::default_config_files()?;
    add_with_sources(
        name,
        host,
        port,
        user,
        password,
        password_env,
        database,
        ssl,
        file,
        update,
        engine,
        &sources,
    )
}

/// add 的可测形态：跨文件同名预检的候选源由调用方注入（生产为默认配置清单，
/// 测试经临时文件注入以复现多文件场景）。
fn add_with_sources(
    name: &str,
    host: &str,
    port: Option<u16>,
    user: &str,
    password: Option<&str>,
    password_env: Option<&str>,
    database: &str,
    ssl: bool,
    file: Option<PathBuf>,
    update: bool,
    engine: Engine,
    sources: &[PathBuf],
) -> Result<String, String> {
    // 双保险：oracle 与 --ssl 在解析层已互斥，直连本函数的调用方同样拒之门外（fail-closed）
    if engine == Engine::Oracle && ssl {
        return Err("--engine oracle 不支持 --ssl（TCPS 连接未支持）".to_string());
    }
    // --port 未显式传入时按引擎缺省落 port 行（mysql 3306 / oracle 1521）——
    // 与文档宣称一致，落盘文件自描述，不依赖加载侧"port 键缺失按引擎补缺省"的兜底
    let port = port.unwrap_or_else(|| engine.default_port());
    // 密码两形式互斥；--password 参数或交互录入的明文都带回供回读解密校验用
    let (secret_line, entry_plain) = build_secret_line(password, password_env)?;
    // 仅 oracle 落引擎行：前导换行使其紧跟 database 行独立成行（缺省即 mysql 不写冗余行）
    let engine_line = if engine == Engine::Oracle {
        "\nengine=oracle"
    } else {
        ""
    };
    let target = match file {
        Some(path) => path,
        None => {
            validate_name(name)?;
            default_config_base()?
                .join("profiles.d")
                .join(format!("{}.conf", name))
        }
    };
    let section = format!(
        "[{}]\nhost={}\nport={}\nuser={}\n{}database={}{}{}\n",
        name,
        host,
        port,
        user,
        secret_line,
        database,
        engine_line,
        if ssl { "\nssl=true" } else { "" }
    );
    // 跨文件同名预检：同名节只允许存在一处，落在其它文件时无论 update 与否都拒绝
    match locate_existing_section(name, &target, sources)? {
        Some(existing) if existing != target => {
            return Err(format!(
                "[{}] 已定义于 {}；同名配置只允许一处，覆盖请对该文件执行 config add --update --file <该文件>",
                name,
                existing.display()
            ));
        }
        Some(_) if !update => {
            return Err(format!(
                "[{}] 已存在于 {}；如需修改请手动编辑该文件，重录请用 config add --update",
                name,
                target.display()
            ));
        }
        Some(_) => replace_section(&target, &section, name)?,
        None if update => {
            return Err(format!(
                "[{}] 在 {} 中不存在，无法 --update 覆盖；去掉 --update 即为新增，或确认 --file 指向正确文件",
                name,
                target.display()
            ));
        }
        None if target.exists() => {
            // 既有内容须可解析才允许追加，避免把坏文件越写越坏
            load_profiles(&target)?;
            let mut text = fs::read_to_string(&target)
                .map_err(|e| format!("读取 {} 失败：{}", target.display(), e))?;
            text = text.trim_end().to_string();
            text.push_str("\n\n");
            text.push_str(&section);
            crate::config::write_file_atomic(&target, &text)?;
        }
        None => {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{}", e))?;
            }
            let header = "# roq 连接配置（roq config add 生成；含凭据，勿提交勿外传）\n";
            crate::config::write_file_atomic(&target, &format!("{}{}", header, section))?;
        }
    }
    apply_private_permissions(&target)?;
    // 写后回读校验：节可加载；密码路径再真实解密一次比对原明文，防密文损坏静默落盘
    let profiles = load_profiles(&target)?;
    let profile = profiles
        .get(name)
        .ok_or_else(|| "写入后回读校验失败".to_string())?;
    if let Some(plain) = password.or(entry_plain.as_deref()) {
        verify_readback_decrypts(profile, name, plain)?;
    }
    Ok(format!(
        "[{}] 已写入 {}（回读校验通过）{}",
        name,
        target.display(),
        if engine == Engine::Oracle {
            " engine=oracle"
        } else {
            ""
        }
    ))
}

/// 非 Windows 平台拒绝 `--password` 的引导文案：该平台无 DPAPI，明文落盘路径一律不给。
#[cfg(not(windows))]
const PASSWORD_NEEDS_ENCRYPTION_HINT: &str =
    "此平台暂不支持密码加密，请改用 --password-env（环境变量名），密码不落盘";

/// 构造配置节的凭据行。--password 两形式互斥（并存直接拒绝）；
/// `--password` 在 Windows 默认 DPAPI 加密落盘，非 Windows fail-closed 拒绝明文。
/// 第二个返回值是录入明文（--password 参数或交互录入，env 路径为 None），
/// 供回读时真解密比对——交互路径的明文不经过参数，必须从这里带回。
fn build_secret_line(
    password: Option<&str>,
    password_env: Option<&str>,
) -> Result<(String, Option<String>), String> {
    match (password, password_env) {
        (Some(_), Some(_)) => {
            Err("--password 与 --password-env 二选一，请只提供其一".to_string())
        }
        (Some(plain), None) => {
            if plain.is_empty() {
                return Err(
                    "--password 不能为空；空密码请先为账号设置密码，或改用 --password-env"
                        .to_string(),
                );
            }
            let line = build_encrypted_password_line(plain)?;
            Ok((line, Some(plain.to_string())))
        }
        (None, Some(var)) => Ok((format!("password_env={}\n", var), None)),
        (None, None) => prompt_or_missing_password(),
    }
}

/// `--password` 的落盘形态：Windows 用 DPAPI 加密（[`crate::config::ENC_PREFIX`] 前缀 +
/// base64 密文），非 Windows 无加密能力，拒绝明文落盘（fail-closed，不留任何明文路径）。
#[cfg(windows)]
fn build_encrypted_password_line(plain: &str) -> Result<String, String> {
    let cipher = crate::dpapi::protect(plain)?;
    Ok(format!(
        "password={}{}\n",
        crate::config::ENC_PREFIX,
        crate::b64::encode(&cipher)
    ))
}

#[cfg(not(windows))]
fn build_encrypted_password_line(_plain: &str) -> Result<String, String> {
    Err(PASSWORD_NEEDS_ENCRYPTION_HINT.to_string())
}

/// 未提供任何密码参数时：仅 Windows 交互终端下隐藏式读入（rpassword 不回显），
/// 空输入视为未提供走缺参报错；其余一律缺参报错——
/// 无 TTY 无法交互，非 Windows 即使有终端也不提示（无加密能力，交互录入只会明文落盘）。
fn prompt_or_missing_password() -> Result<(String, Option<String>), String> {
    use std::io::IsTerminal;
    #[cfg(windows)]
    if std::io::stdin().is_terminal() {
        let entered = rpassword::prompt_password("密码：")
            .map_err(|e| format!("读取密码失败：{}", e))?;
        let entered = entered.trim_end_matches(|c| c == '\r' || c == '\n');
        if !entered.is_empty() {
            let line = build_encrypted_password_line(entered)?;
            return Ok((line, Some(entered.to_string())));
        }
        // 空输入视为未提供，走下方缺参报错
    }
    #[cfg(not(windows))]
    if std::io::stdin().is_terminal() {
        return Err(PASSWORD_NEEDS_ENCRYPTION_HINT.to_string());
    }
    Err("缺少 --password 或 --password-env".to_string())
}

/// 密码路径的回读校验升级：从落盘文件按读侧同一条解密链路真实解开一次，
/// 必须与录入明文一致，否则判定密文损坏，拒绝确认写入。
#[cfg(windows)]
fn verify_readback_decrypts(
    profile: &crate::config::Profile,
    name: &str,
    plain: &str,
) -> Result<(), String> {
    let resolved = profile.resolved_password(name)?;
    if resolved != plain {
        return Err(format!(
            "回读解密校验失败：[{}] 密文解开与录入明文不一致（来源 {}），请重录",
            name, profile.source
        ));
    }
    Ok(())
}

/// 非 Windows 到不了密码路径（`--password` 已在写前被拒绝），保留对称桩保证编译。
#[cfg(not(windows))]
fn verify_readback_decrypts(
    _profile: &crate::config::Profile,
    _name: &str,
    _plain: &str,
) -> Result<(), String> {
    Ok(())
}

/// 在目标文件与候选源中定位同名节所在文件（目标优先）。
/// 任何源文件解析失败按“不存在”跳过（与 remove 的容错一致），不阻断预检。
fn locate_existing_section(
    name: &str,
    target: &Path,
    extra_sources: &[PathBuf],
) -> Result<Option<PathBuf>, String> {
    let contains_section = |path: &Path| -> bool {
        load_profiles(&path.to_path_buf())
            .map(|profiles| profiles.contains_key(name))
            .unwrap_or(false)
    };
    if contains_section(target) {
        return Ok(Some(target.to_path_buf()));
    }
    for source in extra_sources {
        if contains_section(source) {
            return Ok(Some(source.clone()));
        }
    }
    Ok(None)
}

/// 用新节文本替换目标文件中的既有同名节：按行扫描定位节头与下一节边界。
/// 节头匹配与 [`crate::config::load_profiles`] 同口径（trim 后比较），
/// 容忍手工编辑产生的缩进节头；节前既有内容（含文件头注释）原样保留。
fn replace_section(target: &Path, section: &str, name: &str) -> Result<(), String> {
    let text =
        fs::read_to_string(target).map_err(|e| format!("读取 {} 失败：{}", target.display(), e))?;
    let header = format!("[{}]", name);
    let mut updated = String::with_capacity(text.len() + section.len());
    let mut in_section = false;
    let mut replaced = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed == header {
            in_section = true;
            replaced = true;
            updated.push_str(section);
            continue;
        }
        if in_section && trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = false;
        }
        if !in_section {
            updated.push_str(line);
        }
    }
    if !replaced {
        return Err(format!("[{}] 在 {} 中未定位到节文本", name, target.display()));
    }
    crate::config::write_file_atomic(target, &updated)?;
    Ok(())
}

/// 落盘后收紧权限为属主可读写（Unix 0600）；Windows 无对应模式位，交由默认 ACL。
#[cfg(unix)]
fn apply_private_permissions(target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(target, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("设置 {} 权限失败：{}", target.display(), e))
}

#[cfg(not(unix))]
fn apply_private_permissions(_target: &Path) -> Result<(), String> {
    Ok(())
}

fn remove(name: &str, file: Option<PathBuf>, yes: bool) -> Result<String, String> {
    let sources: Vec<PathBuf> = match file {
        Some(path) => vec![path],
        None => crate::config::default_config_files()?,
    };
    for source in sources {
        let profiles = match load_profiles(&source) {
            Ok(profiles) => profiles,
            Err(_) => continue,
        };
        if profiles.contains_key(name) {
            if profiles.len() > 1 {
                return Err(format!(
                    "[{}] 所在文件 {} 还包含其它 {} 个配置；为防误删请手动编辑该文件删除此节",
                    name,
                    source.display(),
                    profiles.len() - 1
                ));
            }
            if !yes {
                return Err(format!(
                    "将删除文件 {}（仅含 [{}]）；确认请加 --yes",
                    source.display(),
                    name
                ));
            }
            fs::remove_file(&source)
                .map_err(|e| format!("删除 {} 失败：{}", source.display(), e))?;
            return Ok(format!(
                "已删除 {}（含唯一配置 [{}]）",
                source.display(),
                name
            ));
        }
    }
    Err(format!("未找到 [{}]", name))
}

fn test(name: &str) -> Result<String, String> {
    let profiles = load_config_sources(None)?;
    let profile = profiles
        .get(name)
        .ok_or_else(|| format!("[{}] 不存在；roq config list 查看全部", name))?;
    let password = profile
        .resolved_password(name)
        .map_err(|e| format!("[{}] {}", name, e))?;
    // 建连与会话只读防护走统一适配层（与查询执行同一条链路）；失败文案由适配层给出
    let mut conn = connect_readonly(profile, &password, &|msg| eprintln!("{}", msg))
        .map_err(|e| format!("[{}] {}", name, e.message()))?;
    // 版本探测按引擎分流：字面量 SQL，但仍经闸门取得 GatedSql（连接层只认已过闸门的语句）
    let version_sql = gate_internal_literal(
        match profile.engine {
            Engine::Mysql => "SELECT VERSION()",
            Engine::Oracle => "SELECT banner FROM v$version WHERE ROWNUM = 1",
        },
        profile.engine,
    );
    let version = conn
        .query_first_string(&version_sql)
        .map_err(|e| format!("[{}] 查询版本失败：{}", name, e.reason()))?;
    Ok(format!(
        "[{}] 连接成功 db={} server={} 会话只读=1（来源 {}）",
        name,
        profile.database,
        version.unwrap_or_default(),
        profile.source
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_conf(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("roq-cfg-{}-{}.conf", tag, std::process::id()))
    }

    #[test]
    fn add_creates_parseable_file_and_refuses_duplicate() {
        let path = temp_conf("add");
        let _ = fs::remove_file(&path);
        let msg = add(
            "demo",
            "h",
            Some(3307),
            "u",
            None,
            Some("PWD"),
            "d",
            true,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        assert!(msg.contains("回读校验通过"));
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(profiles["demo"].port, 3307);
        assert!(profiles["demo"].ssl);
        let err = add(
            "demo",
            "h2",
            Some(3306),
            "u2",
            None,
            Some("PWD2"),
            "d2",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap_err();
        assert!(err.contains("已存在"));
        // 追加第二个配置到同一文件：既有内容与注释保留
        add(
            "other",
            "h2",
            Some(3306),
            "u2",
            None,
            Some("PWD2"),
            "d2",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# roq 连接配置"));
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(profiles.len(), 2);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn add_rejects_unsafe_default_filename() {
        let err = add(
            "bad/name",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            None,
            false,
            Engine::Mysql,
        )
        .unwrap_err();
        assert!(err.contains("仅允许"));
    }

    #[test]
    fn add_with_password_env_writes_env_key_without_requiring_env() {
        let path = temp_conf("penv");
        let _ = fs::remove_file(&path);
        add(
            "envy",
            "h",
            Some(3306),
            "u",
            None,
            Some("MY_DB_PWD"),
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("password_env=MY_DB_PWD"));
        assert!(!text.contains("\npassword="));
        // 回读校验不依赖当前 shell 环境（未设置 MY_DB_PWD 也能通过）
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(profiles["envy"].password_env.as_deref(), Some("MY_DB_PWD"));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn add_rejects_both_password_and_password_env() {
        let err = add(
            "both",
            "h",
            Some(3306),
            "u",
            Some("p"),
            Some("V"),
            "d",
            false,
            Some(temp_conf("penv-x")),
            false,
            Engine::Mysql,
        )
        .unwrap_err();
        assert!(err.contains("二选一"), "报错应说明互斥：{}", err);
    }

    #[test]
    fn update_replaces_section_and_keeps_others() {
        let path = temp_conf("upd");
        let _ = fs::remove_file(&path);
        add(
            "a1",
            "h1",
            Some(3306),
            "u1",
            None,
            Some("PWD1"),
            "d1",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        add(
            "a2",
            "h2",
            Some(3307),
            "u2",
            None,
            Some("PWD2"),
            "d2",
            true,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let msg = add(
            "a1",
            "h9",
            Some(3308),
            "u9",
            None,
            Some("PWD9"),
            "d9",
            true,
            Some(path.clone()),
            true,
            Engine::Mysql,
        )
        .unwrap();
        assert!(msg.contains("回读校验通过"), "Ok 消息应含回读校验：{}", msg);
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(profiles.len(), 2, "其余节不应丢失");
        assert_eq!(profiles["a1"].host, "h9");
        assert_eq!(profiles["a1"].port, 3308);
        assert!(profiles["a1"].ssl);
        assert_eq!(profiles["a2"].host, "h2", "a2 应保持不变");
        assert_eq!(profiles["a2"].port, 3307);
        assert!(profiles["a2"].ssl);
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("# roq 连接配置"),
            "文件头注释应保留：{}",
            text
        );
        assert!(!text.contains("h1"), "旧值应被替换干净：{}", text);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn update_without_existing_section_fails() {
        let path = temp_conf("upd-miss");
        let _ = fs::remove_file(&path);
        let err = add(
            "x",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(path.clone()),
            true,
            Engine::Mysql,
        )
        .unwrap_err();
        assert!(err.contains("不存在"), "应说明节不存在：{}", err);
        assert!(err.contains("去掉 --update"), "应提示如何新增：{}", err);
        assert!(!path.exists(), "拒绝时不应写出目标文件");
    }

    #[test]
    fn add_rejects_name_existing_in_other_file() {
        let file_a = temp_conf("dup-a");
        let file_b = temp_conf("dup-b");
        let _ = fs::remove_file(&file_a);
        let _ = fs::remove_file(&file_b);
        add(
            "dup",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(file_a.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        // 预检候选源注入文件 A：向文件 B 新增同名节应拒绝并指向 A
        let err = add_with_sources(
            "dup",
            "h2",
            Some(3306),
            "u2",
            None,
            Some("PWD2"),
            "d2",
            false,
            Some(file_b.clone()),
            false,
            Engine::Mysql,
            &[file_a.clone()],
        )
        .unwrap_err();
        assert!(err.contains("已定义于"), "应指出跨文件同名：{}", err);
        assert!(
            err.contains(&file_a.display().to_string()),
            "应指向文件 A 的路径：{}",
            err
        );
        // --update 也一样拒绝：跨文件同名是冲突，不允许静默改到别处
        let err = add_with_sources(
            "dup",
            "h3",
            Some(3306),
            "u3",
            None,
            Some("PWD3"),
            "d3",
            false,
            Some(file_b.clone()),
            true,
            Engine::Mysql,
            &[file_a.clone()],
        )
        .unwrap_err();
        assert!(
            err.contains("已定义于"),
            "update 同样受跨文件预检约束：{}",
            err
        );
        assert!(!file_b.exists(), "被拒绝时不应写出文件 B");
        let _ = fs::remove_file(&file_a);
        let _ = fs::remove_file(&file_b);
    }

    #[test]
    fn locate_existing_section_skips_unparseable_sources() {
        let good = temp_conf("loc-good");
        let bad = temp_conf("loc-bad");
        let _ = fs::remove_file(&good);
        fs::write(&bad, "既无节头也非法的垃圾内容\n").unwrap();
        add(
            "here",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(good.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        // 目标解析失败按不含同名节跳过，候选源命中照常返回
        assert_eq!(
            locate_existing_section("here", &bad, &[good.clone()]).unwrap(),
            Some(good.clone())
        );
        // 全部源都解析失败或不存在时返回 None，不因容错阻断预检
        let nowhere = temp_conf("loc-nowhere");
        let _ = fs::remove_file(&nowhere);
        assert_eq!(
            locate_existing_section("here", &nowhere, &[bad.clone()]).unwrap(),
            None
        );
        let _ = fs::remove_file(&good);
        let _ = fs::remove_file(&bad);
    }

    #[cfg(windows)]
    #[test]
    fn add_writes_encrypted_password() {
        let path = temp_conf("enc");
        let _ = fs::remove_file(&path);
        add(
            "enc1",
            "h",
            Some(3306),
            "u",
            Some("s3cret!"),
            None,
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("password=enc:v1:dpapi:"),
            "落盘应为 DPAPI 密文：{}",
            text
        );
        // '!' 不在 base64 字母表内，此断言不会与密文偶然撞串
        assert!(!text.contains("s3cret!"), "明文不得落盘：{}", text);
        // 回读解密校验：真实解开密文并与原明文比对
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(
            profiles["enc1"].resolved_password("enc1").unwrap(),
            "s3cret!"
        );
        let _ = fs::remove_file(&path);
    }

    /// 钉住回读校验的接线：密码路径必须带回录入明文（交互路径也经此返回），
    /// env 路径必须不带——否则回读真解密比对会漏覆盖某条密码入口。
    #[cfg(windows)]
    #[test]
    fn build_secret_line_returns_plain_for_readback() {
        let (line, plain) = build_secret_line(Some("s3cret!"), None).unwrap();
        assert!(
            line.starts_with("password=enc:v1:dpapi:"),
            "应产出密文凭据行：{}",
            line
        );
        assert_eq!(plain.as_deref(), Some("s3cret!"), "明文应带回供回读比对");
        let (line, plain) = build_secret_line(None, Some("V")).unwrap();
        assert_eq!(line, "password_env=V\n");
        assert!(plain.is_none(), "env 路径无明文可带回");
    }

    #[cfg(not(windows))]
    #[test]
    fn add_with_password_rejected_on_nonwindows() {
        let path = temp_conf("nw");
        let _ = fs::remove_file(&path);
        let err = add(
            "nw",
            "h",
            Some(3306),
            "u",
            Some("p"),
            None,
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap_err();
        // 文案点名的是命令行 flag 的写法 `--password-env`（连字符），不是 INI 键 password_env
        assert!(
            err.contains("--password-env"),
            "报错应引导 --password-env：{}",
            err
        );
        assert!(!path.exists(), "拒绝时不应写出目标文件");
    }

    #[cfg(windows)]
    #[test]
    fn update_reencrypts_in_place() {
        let path = temp_conf("reenc");
        let _ = fs::remove_file(&path);
        // 手写明文旧节，模拟历史明文配置
        fs::write(
            &path,
            "[old]\nhost=h\nuser=u\npassword=old-plain-pwd\ndatabase=d\n",
        )
        .unwrap();
        add(
            "old",
            "h9",
            Some(3306),
            "u9",
            Some("new-plain-pwd"),
            None,
            "d",
            false,
            Some(path.clone()),
            true,
            Engine::Mysql,
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("password=enc:v1:dpapi:"),
            "--update 后应改为密文：{}",
            text
        );
        // 两个明文都含 '-'（不在 base64 字母表内），不会与密文偶然撞串
        assert!(!text.contains("old-plain-pwd"), "旧明文应被替换：{}", text);
        assert!(!text.contains("new-plain-pwd"), "新明文也不得落盘：{}", text);
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(
            profiles["old"].resolved_password("old").unwrap(),
            "new-plain-pwd"
        );
        let _ = fs::remove_file(&path);
    }

    /// 输出面回归钉住：加密密码的明文标记不得在任何用户可见输出中出现——
    /// add 的 Ok 消息、config list（format_profiles）输出、remove 的拒绝/成功/未找到消息、
    /// 坏密文解密失败的报错文案。标记含 '-'（不在 base64 字母表内），不会与密文偶然撞串。
    #[cfg(windows)]
    #[test]
    fn no_output_surface_ever_contains_plaintext_password() {
        const MARKER: &str = "UNIQUE-PWD-xyz";
        let path = temp_conf("nosurf");
        let _ = fs::remove_file(&path);
        let add_msg = add(
            "nosurf",
            "h",
            Some(3306),
            "u",
            Some(MARKER),
            None,
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        assert!(
            !add_msg.contains(MARKER),
            "add 的 Ok 消息不得回显明文：{}",
            add_msg
        );
        let profiles = load_profiles(&path).unwrap();
        let list_text = crate::config::format_profiles(&profiles);
        assert!(
            !list_text.contains(MARKER),
            "config list 输出不得含明文：{}",
            list_text
        );
        let deny_msg = remove("nosurf", Some(path.clone()), false).unwrap_err();
        assert!(
            !deny_msg.contains(MARKER),
            "remove 未确认消息不得含明文：{}",
            deny_msg
        );
        let done_msg = remove("nosurf", Some(path.clone()), true).unwrap();
        assert!(
            !done_msg.contains(MARKER),
            "remove 成功消息不得含明文：{}",
            done_msg
        );
        let missing_msg = remove("nosurf", Some(path.clone()), true).unwrap_err();
        assert!(
            !missing_msg.contains(MARKER),
            "remove 未找到消息不得含明文：{}",
            missing_msg
        );
        // 坏密文场景：手写密文节（AAAA 为合法 base64，DPAPI 解密必失败），
        // 报错文案不得回显密文或其任何片段形态
        fs::write(
            &path,
            format!(
                "[badenc]\nhost=h\nuser=u\npassword={}AAAA\ndatabase=d\n",
                crate::config::ENC_PREFIX
            ),
        )
        .unwrap();
        let profiles = load_profiles(&path).unwrap();
        let err = profiles["badenc"].resolved_password("badenc").unwrap_err();
        assert!(!err.contains("AAAA"), "坏密文报错不得回显密文：{}", err);
        assert!(
            !err.contains(crate::config::ENC_PREFIX),
            "坏密文报错不得回显密文前缀：{}",
            err
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn remove_needs_yes_and_refuses_multi_section_file() {
        let path = temp_conf("rm");
        let _ = fs::remove_file(&path);
        add(
            "solo",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let err = remove("solo", Some(path.clone()), false).unwrap_err();
        assert!(err.contains("--yes"));
        remove("solo", Some(path.clone()), true).unwrap();
        assert!(!path.exists());

        add(
            "a1",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        add(
            "a2",
            "h",
            Some(3306),
            "u",
            None,
            Some("PWD"),
            "d",
            false,
            Some(path.clone()),
            false,
            Engine::Mysql,
        )
        .unwrap();
        let err = remove("a1", Some(path.clone()), true).unwrap_err();
        assert!(err.contains("手动编辑"));
        let _ = fs::remove_file(&path);
    }

    /// 缩进节头是 load_profiles 的合法输入（按 trim 识别），
    /// replace_section 定位下一节边界必须同样容忍缩进，否则 --update 会静默吞掉后续节。
    #[test]
    fn update_keeps_indented_following_section() {
        let path = temp_conf("indent");
        let _ = fs::remove_file(&path);
        fs::write(
            &path,
            "[a]\nhost=h\nuser=u\npassword_env=V\ndatabase=d\n  [b]\nhost=h2\nuser=u2\npassword_env=V2\ndatabase=d2\n",
        )
        .unwrap();
        add(
            "a", "h9", Some(3306), "u9", None, Some("V9"), "d9", false, Some(path.clone()), true,
            Engine::Mysql,
        )
        .unwrap();
        let profiles = load_profiles(&path).unwrap();
        assert!(
            profiles.contains_key("b"),
            "缩进的后续节不得被静默删除：{}",
            fs::read_to_string(&path).unwrap()
        );
        let _ = fs::remove_file(&path);
    }

    /// --password 空串（脚本变量为空的常见事故）必须与交互录入同口径 fail-fast，
    /// 不得把空串加密落盘后由 config test 的 access denied 才暴露。
    #[cfg(windows)]
    #[test]
    fn add_rejects_empty_password() {
        let err = add(
            "empty", "h", Some(3306), "u", Some(""), None, "d", false, Some(temp_conf("empty")), false,
            Engine::Mysql,
        )
        .unwrap_err();
        assert!(err.contains("不能为空"), "应拒绝空密码：{}", err);
    }

    #[test]
    fn add_writes_engine_line_for_oracle_and_refuses_ssl() {
        let path = temp_conf("eng-add");
        let _ = fs::remove_file(&path);
        // 密码走 password_env（引擎无关、全平台可跑）：--password 的 DPAPI 路径仅 Windows 可用
        let msg = add_with_sources("demo", "h", Some(1521), "u", None, Some("PWD_ENV"), "FREEPDB1", false,
            Some(path.clone()), false, Engine::Oracle, &[]).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("database=FREEPDB1\nengine=oracle\n"),
            "database 行后应紧跟独立 engine 行：{}",
            text
        );
        // 回读语义校验：database 值不得被引擎行污染
        let profiles = load_profiles(&path).unwrap();
        assert_eq!(
            profiles["demo"].database, "FREEPDB1",
            "database 值不得被引擎行污染"
        );
        assert!(msg.contains("oracle"), "成功提示应含引擎：{}", msg);
        // mysql 显式 engine 不写行（缺省即 mysql）
        let path2 = temp_conf("eng-add-m");
        add_with_sources("m", "h", Some(3306), "u", None, Some("PWD_ENV"), "d", false,
            Some(path2.clone()), false, Engine::Mysql, &[]).unwrap();
        assert!(!fs::read_to_string(&path2).unwrap().contains("engine="));
        // oracle + ssl 拒绝（双保险先于密码路径，全平台可跑）
        let err = add_with_sources("s", "h", Some(1521), "u", Some("p"), None, "d", true,
            Some(temp_conf("eng-add-s")), false, Engine::Oracle, &[]).unwrap_err();
        assert!(err.contains("ssl"), "应拒绝 oracle+ssl：{}", err);
    }

    /// 终审接缝钉住：--port 未显式传入时写入路径按引擎缺省落 port 行——
    /// 文档宣称 oracle 缺省 1521；若解析层把 mysql 缺省 3306 无条件带下来，在此暴露。
    #[test]
    fn add_port_defaults_follow_engine_when_flag_omitted() {
        let oracle_path = temp_conf("port-ora");
        let _ = fs::remove_file(&oracle_path);
        add_with_sources("ora", "h", None, "u", None, Some("PWD_ENV"), "FREEPDB1", false,
            Some(oracle_path.clone()), false, Engine::Oracle, &[]).unwrap();
        let oracle_profiles = load_profiles(&oracle_path).unwrap();
        assert_eq!(oracle_profiles["ora"].port, 1521, "oracle 缺省端口应为 1521");
        assert!(
            fs::read_to_string(&oracle_path).unwrap().contains("port=1521"),
            "落盘应写 port=1521 而非 3306"
        );
        let mysql_path = temp_conf("port-my");
        let _ = fs::remove_file(&mysql_path);
        add_with_sources("my", "h", None, "u", None, Some("PWD_ENV"), "d", false,
            Some(mysql_path.clone()), false, Engine::Mysql, &[]).unwrap();
        let mysql_profiles = load_profiles(&mysql_path).unwrap();
        assert_eq!(mysql_profiles["my"].port, 3306, "mysql 缺省端口应为 3306");
        // 显式 --port 优先于引擎缺省（oracle 显式 1521 原样落盘）
        let explicit_path = temp_conf("port-explicit");
        let _ = fs::remove_file(&explicit_path);
        add_with_sources("ex", "h", Some(1521), "u", None, Some("PWD_ENV"), "d", false,
            Some(explicit_path.clone()), false, Engine::Oracle, &[]).unwrap();
        let explicit_profiles = load_profiles(&explicit_path).unwrap();
        assert_eq!(explicit_profiles["ex"].port, 1521, "显式端口按传入值");
        let _ = fs::remove_file(&oracle_path);
        let _ = fs::remove_file(&mysql_path);
        let _ = fs::remove_file(&explicit_path);
    }
}
