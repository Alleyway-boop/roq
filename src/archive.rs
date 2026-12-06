//! 查询结果全文存档（TSV，项目目录优先）：与审计日志分离，各管一件事。

use std::env;
use std::fs;
use std::path::PathBuf;

use crate::audit::now_local;
use crate::config::{default_config_base, home_dir};
use crate::render::{like_slug, table_slug};

/// 查询结果全文存档：<当前项目>\.roq\results\YYYYMMDD\HHMMSS-毫秒-<表名>-<profile>.tsv
/// 文件头为 "# " 元信息块（时间/库/行数上限/SQL），TSV 体从首个非 # 行开始；
/// 单元格不截断（终端展示才截断）。当前目录是家目录或不可写时退回 ~/.roq/results/。
/// 返回路径；失败返回 None（仅影响存档，不影响查询结果输出）。
pub fn save_result(
    profile: &str,
    sql: &str,
    db: &str,
    max_rows: usize,
    lines: &[String],
) -> Option<String> {
    let day = chrono::Local::now().format("%Y%m%d").to_string();
    let stamp = chrono::Local::now().format("%H%M%S-%3f").to_string();
    // 候选目录：项目目录优先，工具目录兜底。
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = env::current_dir() {
        let is_home = home_dir().map(|h| h == cwd).unwrap_or(false);
        if !is_home {
            candidates.push(cwd.join(".roq").join("results"));
        }
    }
    if let Ok(base) = default_config_base() {
        candidates.push(base.join("results"));
    }
    for root in candidates {
        let dir = root.join(&day);
        if fs::create_dir_all(&dir).is_err() {
            continue;
        }
        let slug = table_slug(sql)
            .or_else(|| like_slug(sql))
            .unwrap_or_else(|| "query".to_string());
        let path = dir.join(format!("{}-{}-{}.tsv", stamp, slug, profile));
        let mut body = String::new();
        body.push_str(&format!("# 时间: {}\n", now_local()));
        body.push_str(&format!("# 库: {}（profile={}）\n", db, profile));
        body.push_str(&format!("# 行数上限: {}\n", max_rows));
        body.push_str(&format!("# SQL: {}\n", sql.replace('\n', " ")));
        body.push_str(&lines.join("\n"));
        if fs::write(&path, format!("{}\n", body)).is_ok() {
            return Some(path.display().to_string());
        }
    }
    None
}

