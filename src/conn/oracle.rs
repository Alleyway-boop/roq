//! Oracle 适配：建连与按列类型的单元格归一（仅供 conn 模块内部使用，对外只见 RoqConn）。

use std::io::Read;
use std::time::Duration;

use oracledb::{Lob, Metadata as OracleMetadata, Row as OracleRow};

use super::CONNECT_TIMEOUT_SECS;
use crate::config::Profile;
use crate::render::CellValue;

/// CLOB 初始容量的钳制上限（64MB）：LOB 报告尺寸不完全可信，虚高值直接预分配会打爆内存，
/// 超出部分交由 read_to_end 按实际内容自然增长。
const CLOB_CAPACITY_HINT_CEILING: usize = 64 << 20;

/// 日期/时间戳固定格式化（不用会话 NLS，保证存档确定）：
/// `YYYY-MM-DD HH:MM:SS`，小数秒保留到纳秒并去尾零（0 视为无小数秒）。
pub(super) fn format_oracle_datetime(
    year: i16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    nanoseconds: Option<u32>,
) -> String {
    let base = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year, month, day, hour, minute, second
    );
    match nanoseconds {
        Some(ns) if ns > 0 => {
            let fraction = format!(".{:09}", ns);
            let fraction = fraction.trim_end_matches('0');
            format!("{}{}", base, fraction)
        }
        _ => base,
    }
}

/// BLOB 占位符：不读内容，仅标注长度（长度未知时用无长度形态）。
pub(super) fn oracle_blob_placeholder(length: Option<usize>) -> String {
    match length {
        Some(n) => format!("<BLOB {} bytes>", n),
        None => "<BLOB>".to_string(),
    }
}

/// 字节的确定性文本化（RAW/LONG RAW 等二进制列的兜底）：大写 hex，与 Oracle 自身 RAW 显示一致。
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect()
}

/// Oracle 建连：host:port/service_name 直连（thin 驱动，无需 Instant Client）。
/// ssl 在 profile 加载时已 fail-closed 拒绝，这里只可能走明文 TCP。
/// 失败文案与 mysql 臂对齐（`[roq] 连接失败：{e}`）。
pub(super) fn oracle_connect(
    profile: &Profile,
    password: &str,
) -> Result<oracledb::Connection, String> {
    let connect_string = format!("{}:{}/{}", profile.host, profile.port, profile.database);
    let config = oracledb::Config::default()
        .set_credentials(&profile.user, password)
        .set_connect_string(&connect_string)
        .map_err(|e| {
            eprintln!("[roq] 连接失败：{}", e);
            e.to_string()
        })?
        .set_transport_connect_timeout(Some(Duration::from_secs(CONNECT_TIMEOUT_SECS)));
    oracledb::connect(config).map_err(|e| {
        eprintln!("[roq] 连接失败：{}", e);
        e.to_string()
    })
}

/// 单元格映射：按列元数据 db_type 分派（NULL 统一经 Option 路径归 [`CellValue::Null`]）。
fn oracle_cell(
    row: &OracleRow,
    index: usize,
    db_type: &'static oracledb::DbType,
) -> Result<CellValue, String> {
    let t = db_type;
    // 二进制大对象不读内容：只取长度做占位（BFILE 同理，内容在服务端文件系统上）
    if t == oracledb::DB_TYPE_BLOB || t == oracledb::DB_TYPE_BFILE {
        return oracle_blob_cell(row, index);
    }
    if t == oracledb::DB_TYPE_CLOB || t == oracledb::DB_TYPE_NCLOB {
        return oracle_clob_cell(row, index);
    }
    // NUMBER 按字符串取出（驱动精确十进制转字符串），保 38 位精度，绝不走 f64
    if t == oracledb::DB_TYPE_NUMBER {
        return oracle_text_cell::<String>(row, index);
    }
    if t == oracledb::DB_TYPE_DATE
        || t == oracledb::DB_TYPE_TIMESTAMP
        || t == oracledb::DB_TYPE_TIMESTAMP_LTZ
        || t == oracledb::DB_TYPE_TIMESTAMP_TZ
    {
        return oracle_datetime_cell(row, index);
    }
    if t == oracledb::DB_TYPE_INTERVAL_DS {
        return oracle_text_cell::<oracledb::OracleIntervalDS>(row, index);
    }
    if t == oracledb::DB_TYPE_INTERVAL_YM {
        return oracle_text_cell::<oracledb::OracleIntervalYM>(row, index);
    }
    // 浮点非 NUMBER（IEEE 754）：有限值归 Num，NaN/Infinity 归 Text（JSON 数字位不容纳）
    if t == oracledb::DB_TYPE_BINARY_FLOAT {
        return oracle_binary_float_cell(row, index);
    }
    if t == oracledb::DB_TYPE_BINARY_DOUBLE {
        return oracle_binary_double_cell(row, index);
    }
    if t == oracledb::DB_TYPE_BOOLEAN {
        return oracle_text_cell::<bool>(row, index);
    }
    if t == oracledb::DB_TYPE_JSON {
        return oracle_json_cell(row, index);
    }
    // 其余（VARCHAR/CHAR/RAW/ROWID/UROWID 等）：先按字符串取；
    // 二进制列（RAW/LONG RAW）驱动不给字符串化，退到字节 hex——最坏信息不丢
    match row.get::<Option<String>>(index) {
        Ok(value) => Ok(value.map(CellValue::Text).unwrap_or(CellValue::Null)),
        Err(string_err) => match row.get::<Option<Vec<u8>>>(index) {
            Ok(bytes) => Ok(bytes
                .map(|b| CellValue::Text(hex_encode(&b)))
                .unwrap_or(CellValue::Null)),
            Err(_) => Err(string_err.to_string()),
        },
    }
}

/// 整行映射为 [`CellValue`] 序列（列顺序 = 元数据顺序）。
pub(super) fn oracle_row_cells(
    row: &OracleRow,
    metas: &[OracleMetadata],
) -> Result<Vec<CellValue>, String> {
    metas
        .iter()
        .enumerate()
        .map(|(index, meta)| oracle_cell(row, index, meta.db_type()))
        .collect()
}

/// 经 Display 字符串化的单元格（NUMBER 走 String 精确转换，INTERVAL/BOOLEAN 走各自 Display）。
fn oracle_text_cell<'a, T>(row: &'a OracleRow, index: usize) -> Result<CellValue, String>
where
    T: oracledb::FromDbValue<'a> + std::fmt::Display,
{
    match row.get::<Option<T>>(index) {
        Ok(value) => Ok(value
            .map(|v| CellValue::Text(v.to_string()))
            .unwrap_or(CellValue::Null)),
        Err(e) => Err(e.to_string()),
    }
}

/// DATE/TIMESTAMP 系列列：固定格式文本（小数秒去尾零，与会话 NLS 无关）。
fn oracle_datetime_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    match row.get::<Option<oracledb::OracleTimestamp>>(index) {
        Ok(value) => Ok(value
            .map(|ts| {
                CellValue::Text(format_oracle_datetime(
                    ts.year(),
                    ts.month(),
                    ts.day(),
                    ts.hour(),
                    ts.minute(),
                    ts.second(),
                    Some(ts.nanoseconds()),
                ))
            })
            .unwrap_or(CellValue::Null)),
        Err(e) => Err(e.to_string()),
    }
}

/// BINARY_FLOAT 列：有限值归 Num（与 mysql 浮点归一一致），NaN/Infinity 归 Text。
fn oracle_binary_float_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    match row.get::<Option<f32>>(index) {
        Ok(Some(v)) if v.is_finite() => Ok(CellValue::Num(v.to_string())),
        Ok(Some(v)) => Ok(CellValue::Text(v.to_string())),
        Ok(None) => Ok(CellValue::Null),
        Err(e) => Err(e.to_string()),
    }
}

/// BINARY_DOUBLE 列：有限值归 Num（与 mysql 浮点归一一致），NaN/Infinity 归 Text。
fn oracle_binary_double_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    match row.get::<Option<f64>>(index) {
        Ok(Some(v)) if v.is_finite() => Ok(CellValue::Num(v.to_string())),
        Ok(Some(v)) => Ok(CellValue::Text(v.to_string())),
        Ok(None) => Ok(CellValue::Null),
        Err(e) => Err(e.to_string()),
    }
}

/// BLOB/BFILE 单元格：只取 Lob 定位器的长度做占位，不读内容（长度取不到就用无长度形态）。
fn oracle_blob_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    match row.get::<Option<Lob>>(index) {
        Ok(lob) => match lob {
            None => Ok(CellValue::Null),
            Some(mut lob) => {
                let length = lob.get_size().ok();
                Ok(CellValue::Text(oracle_blob_placeholder(length)))
            }
        },
        Err(e) => Err(e.to_string()),
    }
}

/// CLOB/NCLOB 单元格：读为文本（驱动的 io::Read 对字符 LOB 已解码为 UTF-8），
/// 全文进入 CellValue::Text，截断交由下游 max-cell/存档限额体系。
fn oracle_clob_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    let lob: Option<Lob> = row.get(index).map_err(|e| e.to_string())?;
    let Some(mut lob) = lob else {
        return Ok(CellValue::Null);
    };
    let size = lob.get_size().map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(size.min(CLOB_CAPACITY_HINT_CEILING));
    lob.read_to_end(&mut bytes)
        .map_err(|e| format!("LOB 读取失败：{}", e))?;
    String::from_utf8(bytes)
        .map(CellValue::Text)
        .map_err(|e| format!("LOB 含非 UTF-8 文本：{}", e))
}

/// JSON 列单元格：驱动未提供 JsonValue 的文本化 API，经 serde_json 归一序列化，
/// 键按字典序输出（serde_json::Map 底座为 BTreeMap），保证存档确定。
fn oracle_json_cell(row: &OracleRow, index: usize) -> Result<CellValue, String> {
    match row.get::<Option<oracledb::JsonValue>>(index) {
        Ok(value) => Ok(value
            .map(|v| CellValue::Text(oracle_json_value(&v).to_string()))
            .unwrap_or(CellValue::Null)),
        Err(e) => Err(e.to_string()),
    }
}

/// [`oracledb::JsonValue`] 递归转 serde_json 值。内嵌 NUMBER 保持字符串形态（精确十进制，
/// 绝不走 f64）；二进制（JsonId/Raw）转大写 hex；Vector 无文本化 API，用占位保结构可读。
fn oracle_json_value(value: &oracledb::JsonValue) -> serde_json::Value {
    use oracledb::JsonValue as J;
    match value {
        J::BinaryDouble(v) => serde_json::json!(v),
        J::BinaryFloat(v) => serde_json::json!(v),
        J::Boolean(v) => serde_json::json!(v),
        J::IntervalDS(v) => serde_json::json!(v.to_string()),
        J::IntervalYM(v) => serde_json::json!(v.to_string()),
        J::JsonArray(items) => {
            serde_json::Value::Array(items.iter().map(oracle_json_value).collect())
        }
        J::JsonId(id) => serde_json::json!(hex_encode(id)),
        J::JsonObject(map) => {
            let mut obj = serde_json::Map::new();
            for (key, item) in map {
                obj.insert(key.clone(), oracle_json_value(item));
            }
            serde_json::Value::Object(obj)
        }
        J::Null => serde_json::Value::Null,
        J::Number(v) => serde_json::json!(v.to_string()),
        J::Raw(bytes) => serde_json::json!(hex_encode(bytes)),
        J::String(v) => serde_json::json!(v),
        J::Timestamp(v) => serde_json::json!(format_oracle_datetime(
            v.year(),
            v.month(),
            v.day(),
            v.hour(),
            v.minute(),
            v.second(),
            Some(v.nanoseconds())
        )),
        J::Vector(_) => serde_json::json!("<VECTOR>"),
    }
}
