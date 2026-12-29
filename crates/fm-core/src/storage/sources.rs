// 采集源配置：内置源 + 用户自定义源 + TVBox 配置，全部以数据库为准

use super::{now_ms, with_conn, with_conn_err, SourceRow, TvboxRow};
use crate::models::SourceDef;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAX_NAME_CHARS: usize = 40;

fn normalize_source_url(raw: &str) -> String {
    crate::sources::normalize_api_url(&crate::sources::idn_encode(raw.trim()))
}

fn validate_http_url(url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(url).map_err(|_| "地址格式不正确".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("只支持 http/https 地址".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("缺少主机名".to_string());
    }
    Ok(())
}

pub fn source_list() -> Vec<SourceRow> {
    with_conn(|conn| {
        let mut out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT name, url, kind, builtin, enabled, source_ref FROM sources \
             ORDER BY builtin DESC, created_at ASC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SourceRow {
                name: row.get(0)?,
                url: row.get(1)?,
                kind: row.get(2)?,
                builtin: row.get::<_, i64>(3)? != 0,
                enabled: row.get::<_, i64>(4)? != 0,
                source_ref: row.get(5)?,
            })
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
        Ok(out)
    })
    .unwrap_or_default()
}

/// 新增用户自定义 Apple CMS 采集源
pub fn source_add(name: &str, url: &str) -> Result<SourceRow, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("请输入源名称".to_string());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("源名称不能超过 {MAX_NAME_CHARS} 个字"));
    }
    let url = normalize_source_url(url);
    validate_http_url(&url)?;

    with_conn_err(|conn| {
        let exists: Option<String> = conn
            .query_row("SELECT name FROM sources WHERE url = ?1", [&url], |row| row.get(0))
            .ok();
        if let Some(_existing) = exists {
            return Err("该数据源已存在".to_string());
        }
        conn.execute(
            "INSERT INTO sources (url, name, kind, builtin, enabled, created_at) \
             VALUES (?1, ?2, 'cms', 0, 1, ?3)",
            rusqlite::params![url, name, now_ms()],
        )
        .map_err(|e| format!("添加数据源失败: {e}"))?;
        Ok(SourceRow {
            name: name.to_string(),
            url: url.clone(),
            kind: "cms".to_string(),
            builtin: false,
            enabled: true,
            source_ref: String::new(),
        })
    })
}

pub fn source_remove(url: &str) -> Result<(), String> {
    with_conn_err(|conn| {
        let builtin: i64 = conn
            .query_row("SELECT builtin FROM sources WHERE url = ?1", [url], |row| row.get(0))
            .map_err(|_| "数据源不存在".to_string())?;
        if builtin != 0 {
            return Err("内置源不可删除，可先停用".to_string());
        }
        conn.execute("DELETE FROM sources WHERE url = ?1", [url])
            .map_err(|e| format!("删除数据源失败: {e}"))?;
        Ok(())
    })
}

pub fn source_set_enabled(url: &str, enabled: bool) -> Result<(), String> {
    with_conn_err(|conn| {
        let changed = conn
            .execute(
                "UPDATE sources SET enabled = ?1 WHERE url = ?2",
                rusqlite::params![if enabled { 1 } else { 0 }, url],
            )
            .map_err(|e| format!("更新数据源失败: {e}"))?;
        if changed == 0 {
            return Err("数据源不存在".to_string());
        }
        Ok(())
    })
}

/// 启用中的采集源（内置 + 自定义）
pub fn enabled_sources() -> Vec<SourceDef> {
    with_conn(|conn| {
        let mut out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT name, url FROM sources WHERE enabled = 1 \
             ORDER BY builtin DESC, created_at ASC, name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SourceDef {
                name: row.get(0)?,
                url: row.get(1)?,
            })
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
        Ok(out)
    })
    .unwrap_or_default()
}

// ─── TVBox 配置 ──────────────────────────────────────────────────────────────

/// 本地上传配置文件的大小上限（512KB），配置文本内嵌进 SQLite，避免大文件撑库
const MAX_LOCAL_CONFIG_BYTES: usize = 512 * 1024;

/// 本地配置条目的地址前缀（非 http(s)，仅作库内主键与前端识别标记）
pub const LOCAL_CONFIG_PREFIX: &str = "local://";

/// 判断一条 TVBox 配置是否为本地上传条目
pub fn is_local_tvbox(url: &str) -> bool {
    url.starts_with(LOCAL_CONFIG_PREFIX)
}

pub fn tvbox_list() -> Vec<TvboxRow> {
    with_conn(|conn| {
        let mut out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT url, name, builtin, enabled FROM tvbox_configs \
             ORDER BY builtin DESC, created_at ASC, url ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TvboxRow {
                url: row.get(0)?,
                name: row.get(1)?,
                builtin: row.get::<_, i64>(2)? != 0,
                enabled: row.get::<_, i64>(3)? != 0,
            })
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
        Ok(out)
    })
    .unwrap_or_default()
}

pub fn tvbox_add(url: &str) -> Result<TvboxRow, String> {
    let url = crate::sources::idn_encode(url.trim());
    validate_http_url(&url)?;
    with_conn_err(|conn| {
        let exists: Option<String> = conn
            .query_row(
                "SELECT url FROM tvbox_configs WHERE url = ?1",
                [&url],
                |row| row.get(0),
            )
            .ok();
        if exists.is_some() {
            return Err("该 TVBox 配置已存在".to_string());
        }
        conn.execute(
            "INSERT INTO tvbox_configs (url, name, builtin, enabled, created_at) \
             VALUES (?1, '', 0, 1, ?2)",
            rusqlite::params![url, now_ms()],
        )
        .map_err(|e| format!("添加 TVBox 配置失败: {e}"))?;
        Ok(TvboxRow {
            url: url.clone(),
            name: String::new(),
            builtin: false,
            enabled: true,
        })
    })
}

/// 上传本地 TVBox 配置文件：校验 JSON 可解析且含 type=1 源，文本内嵌入库
///
/// `file_name` 为上传时的文件名（仅作展示名），`content` 为文件文本内容。
pub fn tvbox_add_local(file_name: &str, content: &str) -> Result<TvboxRow, String> {
    let content = content.trim();
    if content.is_empty() {
        return Err("配置文件内容为空".to_string());
    }
    if content.len() > MAX_LOCAL_CONFIG_BYTES {
        return Err("配置文件过大（超过 512KB），请选择更小的配置文件".to_string());
    }
    // 复用与远程配置同一套解析口径：必须能解析出至少一个 type=1 采集源
    let sites = crate::sources::extract_type1(content);
    if sites.is_empty() {
        return Err("配置里没有可用的 type=1 采集源，请检查文件内容".to_string());
    }

    let name = file_name
        .trim()
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or("本地配置")
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .collect::<String>();
    let name = if name.is_empty() { "本地配置".to_string() } else { name };

    // 以内容哈希作主键：同一份内容重复上传不重复入库
    let digest = Sha256::digest(content.as_bytes());
    let hash = &hex::encode(digest)[..16];
    let url = format!("{}{}", LOCAL_CONFIG_PREFIX, hash);

    with_conn_err(|conn| {
        let exists: Option<String> = conn
            .query_row(
                "SELECT url FROM tvbox_configs WHERE url = ?1",
                [&url],
                |row| row.get(0),
            )
            .ok();
        if exists.is_some() {
            return Err("该本地配置已存在".to_string());
        }
        conn.execute(
            "INSERT INTO tvbox_configs (url, name, data, builtin, enabled, created_at) \
             VALUES (?1, ?2, ?3, 0, 1, ?4)",
            rusqlite::params![url, name, content, now_ms()],
        )
        .map_err(|e| format!("添加本地配置失败: {e}"))?;
        Ok(TvboxRow {
            url: url.clone(),
            name,
            builtin: false,
            enabled: true,
        })
    })
}

pub fn tvbox_remove(url: &str) -> Result<(), String> {
    with_conn_err(|conn| {
        let builtin: i64 = conn
            .query_row(
                "SELECT builtin FROM tvbox_configs WHERE url = ?1",
                [url],
                |row| row.get(0),
            )
            .map_err(|_| "配置不存在".to_string())?;
        if builtin != 0 {
            return Err("内置配置不可删除，可先停用".to_string());
        }
        conn.execute("DELETE FROM tvbox_configs WHERE url = ?1", [url])
            .map_err(|e| format!("删除配置失败: {e}"))?;
        Ok(())
    })
}

pub fn tvbox_set_enabled(url: &str, enabled: bool) -> Result<(), String> {
    with_conn_err(|conn| {
        let changed = conn
            .execute(
                "UPDATE tvbox_configs SET enabled = ?1 WHERE url = ?2",
                rusqlite::params![if enabled { 1 } else { 0 }, url],
            )
            .map_err(|e| format!("更新配置失败: {e}"))?;
        if changed == 0 {
            return Err("配置不存在".to_string());
        }
        Ok(())
    })
}

/// 把某 TVBox 配置解析出的 type=1 源落库为派生源，与手动源统一在采集源列表展示、巡检。
///
/// 以本次清单为准重建：清单里已不存在的旧派生源删除；已存在的源保留其启用状态，
/// 不覆盖手动添加的同名接口（kind 保持 cms）。
pub fn upsert_tvbox_sources(
    config_url: &str,
    sites: &[SourceDef],
) -> Result<(), String> {
    with_conn_err(|conn| {
        let mut seen: HashSet<String> = HashSet::new();
        let mut rows: Vec<(String, String)> = Vec::new();
        for site in sites {
            let url = normalize_source_url(&site.url);
            if url.is_empty() {
                continue;
            }
            seen.insert(url.clone());
            let name = site.name.trim().to_string();
            let name = if name.is_empty() { "未知源".to_string() } else { name };
            rows.push((url, name));
        }

        // 清理本配置下、本次清单里已不存在的旧派生源
        let old: Vec<String> = conn
            .prepare("SELECT url FROM sources WHERE kind = 'tvbox' AND source_ref = ?1")
            .map_err(|e| format!("查询派生源失败: {e}"))?
            .query_map([config_url], |r| r.get::<_, String>(0))
            .map_err(|e| format!("读取派生源失败: {e}"))?
            .flatten()
            .collect();
        for old_url in old {
            if !seen.contains(&old_url) {
                conn.execute("DELETE FROM sources WHERE url = ?1", [&old_url])
                    .map_err(|e| format!("清理失效派生源失败: {e}"))?;
            }
        }

        for (url, name) in rows {
            let existing = conn
                .query_row(
                    "SELECT enabled, kind FROM sources WHERE url = ?1",
                    [&url],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                )
                .ok();
            match existing {
                Some((enabled, kind)) => {
                    // 手动添加的 cms 源不被派生记录覆盖
                    if kind == "cms" {
                        continue;
                    }
                    conn.execute(
                        "UPDATE sources SET name = ?2, kind = 'tvbox', source_ref = ?3 WHERE url = ?1",
                        rusqlite::params![url, name, config_url],
                    )
                    .map_err(|e| format!("更新派生源失败: {e}"))?;
                    let _ = enabled;
                }
                None => {
                    conn.execute(
                        "INSERT INTO sources (url, name, kind, builtin, enabled, source_ref, created_at) \
                         VALUES (?1, ?2, 'tvbox', 0, 1, ?3, ?4)",
                        rusqlite::params![url, name, config_url, now_ms()],
                    )
                    .map_err(|e| format!("插入派生源失败: {e}"))?;
                }
            }
        }
        Ok(())
    })
}

/// 删除某 TVBox 配置派生出来的全部源（配置被删除时联动）
pub fn remove_tvbox_sources(config_url: &str) -> Result<(), String> {
    with_conn_err(|conn| {
        conn.execute(
            "DELETE FROM sources WHERE kind = 'tvbox' AND source_ref = ?1",
            [config_url],
        )
        .map_err(|e| format!("清理派生源失败: {e}"))?;
        Ok(())
    })
}

/// 联动停用/启用某 TVBox 配置派生的全部源
pub fn set_tvbox_sources_enabled(config_url: &str, enabled: bool) -> Result<(), String> {
    with_conn_err(|conn| {
        conn.execute(
            "UPDATE sources SET enabled = ?1 WHERE kind = 'tvbox' AND source_ref = ?2",
            rusqlite::params![if enabled { 1 } else { 0 }, config_url],
        )
        .map_err(|e| format!("更新派生源状态失败: {e}"))?;
        Ok(())
    })
}

/// 启用中的 TVBox 配置条目：`(地址, 内嵌文本)`
///
/// 远程条目文本为 `None`（运行时按 URL 拉取）；本地上传条目文本为 `Some`，
/// 收集源时直接解析内嵌文本，不再发起 HTTP 请求。
pub fn enabled_tvbox_entries() -> Vec<(String, Option<String>)> {
    with_conn(|conn| {
        let mut out = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT url, data FROM tvbox_configs WHERE enabled = 1 \
             ORDER BY builtin DESC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let url: String = row.get(0)?;
            let data: String = row.get(1)?;
            let data = if data.is_empty() { None } else { Some(data) };
            Ok((url, data))
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
        Ok(out)
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_sources_and_tvbox_configs() {
        crate::storage::init(None).unwrap();
        let url = "https://custom.example.com/api.php/provide/vod/?ac=list";
        let row = source_add("自定义源", url).unwrap();
        assert_eq!(row.url, "https://custom.example.com/api.php/provide/vod");
        assert!(!row.builtin);
        assert!(source_list().iter().any(|s| s.url == row.url));
        assert!(source_add("重复", url).is_err());
        assert!(source_add("坏地址", "ftp://x").is_err());
        assert!(source_add("非法", "not a url").is_err());

        // 内置源可停用但不可删除
        let builtin_url = crate::sources::BUILTIN_SOURCES[0].1;
        assert!(source_remove(builtin_url).is_err());
        source_set_enabled(builtin_url, false).unwrap();
        assert!(!enabled_sources().iter().any(|s| s.url == builtin_url));
        source_set_enabled(builtin_url, true).unwrap();
        assert!(enabled_sources().iter().any(|s| s.url == builtin_url));

        // 自定义源可删除
        source_set_enabled(&row.url, false).unwrap();
        source_remove(&row.url).unwrap();
        assert!(!source_list().iter().any(|s| s.url == row.url));

        let cfg = "https://tvbox.example.com/config.json";
        tvbox_add(cfg).unwrap();
        assert!(tvbox_add(cfg).is_err());
        assert!(enabled_tvbox_entries().iter().any(|(u, _)| u == cfg));
        tvbox_set_enabled(cfg, false).unwrap();
        assert!(!enabled_tvbox_entries().iter().any(|(u, _)| u == cfg));
        tvbox_remove(cfg).unwrap();

        // 本地上传配置：可解析出 type=1 源，文本内嵌入库；重复上传去重
        let local = r#"{
            "sites": [
                {"name": "本地好源", "type": 1, "api": "https://local.example.com/api.php/provide/vod"}
            ]
        }"#;
        let row = tvbox_add_local("我的配置.json", local).unwrap();
        assert!(is_local_tvbox(&row.url));
        assert_eq!(row.name, "我的配置.json");
        assert!(tvbox_add_local("我的配置.json", local).is_err());
        let entries = enabled_tvbox_entries();
        let (_, text) = entries.iter().find(|(u, _)| u == &row.url).unwrap();
        assert!(text.is_some());
        tvbox_set_enabled(&row.url, false).unwrap();
        assert!(!enabled_tvbox_entries().iter().any(|(u, _)| u == &row.url));
        tvbox_set_enabled(&row.url, true).unwrap();
        tvbox_remove(&row.url).unwrap();

        // 坏内容：解析不出 type=1 源应拒绝
        assert!(tvbox_add_local("坏配置.json", "not a json").is_err());
        assert!(tvbox_add_local("空配置.json", "").is_err());
    }
}
