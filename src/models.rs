//! Meoo Agent 模型目录：来自全局 `/open/v1/agent/capabilities`。
//!
//! 新协议无需项目 ID，返回公开模型列表、`availability` 可用状态、性能档位和默认值；
//! 模型 `availability` 为 `locked` / `unknown` 时不可直接选用，只保留 `available`
//! （旧响应没有该字段时全部保留以保持兼容）。目录把可用模型展开成 `模型id@档位`
//! 的可选行：请求时拆回 `model` + `speed_tier` 发给 Agent Run，支持 `auto`。

use agent2api_wasm_sdk::{self as sdk, json, Result, Value};

use crate::{account, client, endpoints};

pub fn empty() -> Value {
    json!({ "models": [], "meta": { "remote": false, "refreshed_at": 0 } })
}

pub fn list(params: &Value) -> Result<Value> {
    if params["account"].as_str().unwrap_or("").is_empty() {
        return Ok(empty());
    }
    let value = sdk::catalog::cached()?;
    Ok(if value["models"].is_array() && value["meta"].is_object() {
        value
    } else {
        empty()
    })
}

pub fn refresh(params: &Value) -> Result<Value> {
    if params["account"].as_str().unwrap_or("").is_empty() {
        // 主程序会为每个账号单独调度；尚未加号不是上游失败。
        return Ok(sdk::catalog::unchanged(0));
    }
    let record = account::prepare()?;
    let secret = &record["secret"];
    let api_key = account::bearer(secret)?;
    // 全局能力接口不需要项目 ID，新账号还没有项目也能先拿到模型目录。
    let data = match client::get_data(
        &api_key,
        "",
        "GET",
        endpoints::CAPABILITIES_PATH,
        None,
        "读取 Agent 模型目录",
        30_000,
    ) {
        Ok(data) => data,
        Err(error) if matches!(error.status, Some(401)) || error.code.as_deref() == Some("account_changed") => {
            return Err(error)
        }
        Err(error) => return Ok(sdk::catalog::failed(&error.message)),
    };
    account::ensure_current(&record)?;
    match parse_catalog(&data) {
        Ok(models) if !models.is_empty() => Ok(sdk::catalog::refreshed(models)),
        Ok(_) => Ok(sdk::catalog::failed(
            "Meoo Agent 能力接口没有返回可用模型（当前账号的模型权益可能均不可用，稍后刷新或检查套餐）",
        )),
        Err(message) => Ok(sdk::catalog::failed(&message)),
    }
}

fn clean_id(raw: &str) -> String {
    let id = raw.trim();
    if id.is_empty() || id.len() > 200 || id.chars().any(char::is_control) {
        return String::new();
    }
    id.to_string()
}

fn tier_label(id: &str) -> String {
    match id {
        "fast" => "快速".to_string(),
        "standard" => "标准".to_string(),
        "deep" => "深度".to_string(),
        other => other.to_string(),
    }
}

/// 新协议只有 `availability=available` 的模型可直接选用；旧响应无该字段时保留兼容。
fn model_available(row: &Value) -> bool {
    let availability = row
        .get("availability")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    availability.is_empty() || availability.eq_ignore_ascii_case("available")
}

/// 解析 capabilities 响应为目录条目。
pub fn parse_catalog(data: &Value) -> std::result::Result<Vec<Value>, String> {
    let root = if data["models"].is_array() {
        data
    } else if data["data"]["models"].is_array() {
        &data["data"]
    } else {
        return Err("Meoo Agent 能力响应缺少 models 数组".to_string());
    };
    let models = root["models"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let mut tiers: Vec<(String, String)> = Vec::new();
    for row in root["speed_tiers"].as_array().into_iter().flatten() {
        let id = clean_id(row["id"].as_str().unwrap_or(""));
        if id.is_empty() || id.len() > 32 {
            continue;
        }
        let name = account::clean(row["name"].as_str().unwrap_or(""), 40);
        let name = if name.is_empty() { tier_label(&id) } else { name };
        if !tiers.iter().any(|(existing, _)| existing == &id) {
            tiers.push((id, name));
        }
        if tiers.len() >= 8 {
            break;
        }
    }
    if tiers.is_empty() {
        tiers = vec![
            ("fast".to_string(), "快速".to_string()),
            ("standard".to_string(), "标准".to_string()),
            ("deep".to_string(), "深度".to_string()),
        ];
    }

    let default_model = root["defaults"]["model"].as_str().unwrap_or("").trim().to_string();
    let default_tier = root["defaults"]["speed_tier"]
        .as_str()
        .unwrap_or("standard")
        .trim()
        .to_string();

    let mut catalog = Vec::new();
    let mut default_marked = false;
    for row in models {
        if !model_available(&row) {
            continue;
        }
        let model_id = clean_id(row["id"].as_str().unwrap_or(""));
        if model_id.is_empty() {
            continue;
        }
        let raw_name = account::clean(row["name"].as_str().unwrap_or(""), 100);
        let model_name = if raw_name.is_empty() { model_id.clone() } else { raw_name };
        for (tier_id, tier_name) in &tiers {
            let mut entry = json!({
                "id": format!("{model_id}@{tier_id}"),
                "name": format!("{model_name} · {tier_name}"),
                "kind": "chat",
                "supportsToolCall": false,
                "supportsReasoning": false,
                "supportsImages": false,
                "upstreamKey": model_id,
                "speedTier": tier_id,
            });
            if model_id == default_model && tier_id == &default_tier {
                entry["isDefault"] = json!(true);
                default_marked = true;
            }
            catalog.push(entry);
            if catalog.len() >= 1024 {
                break;
            }
        }
        if catalog.len() >= 1024 {
            break;
        }
    }
    // 上游默认模型可能已 locked/下线；此时显式把同档位的首个可用模型设为默认，
    // 避免宿主省略 model 又落回不可用的上游默认值。
    if !default_marked {
        if let Some(index) = catalog
            .iter()
            .position(|entry| entry["speedTier"].as_str() == Some(default_tier.as_str()))
        {
            catalog[index]["isDefault"] = json!(true);
        } else if let Some(first) = catalog.first_mut() {
            first["isDefault"] = json!(true);
        }
    }
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_available_models_includes_auto_and_skips_locked() {
        let data = json!({
            "object": "agent_capabilities",
            "models": [
                { "id": "qwen3.7-plus", "name": "Qwen 3.7 Plus", "availability": "available" },
                { "id": "auto", "name": "Auto", "availability": "available" },
                { "id": "locked-model", "name": "Locked", "availability": "locked" },
                { "id": "unknown-model", "name": "Unknown", "availability": "unknown" }
            ],
            "speed_tiers": [
                { "id": "fast", "name": "快速" },
                { "id": "standard", "name": "标准" },
                { "id": "deep", "name": "深度" }
            ],
            "defaults": { "model": "auto", "speed_tier": "standard" }
        });
        let catalog = parse_catalog(&data).unwrap();
        let ids: Vec<&str> = catalog
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "qwen3.7-plus@fast",
                "qwen3.7-plus@standard",
                "qwen3.7-plus@deep",
                "auto@fast",
                "auto@standard",
                "auto@deep"
            ]
        );
        assert!(catalog.iter().all(|row| row["id"] != "locked-model@standard"));
        assert!(catalog.iter().all(|row| row["id"] != "unknown-model@standard"));
        let defaults: Vec<&Value> = catalog
            .iter()
            .filter(|row| row["isDefault"] == json!(true))
            .collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0]["id"], "auto@standard");
        assert_eq!(defaults[0]["upstreamKey"], "auto");
    }

    #[test]
    fn marks_default_available_model_when_configured_default_is_locked() {
        let data = json!({
            "models": [
                { "id": "paid", "name": "Paid", "availability": "locked" },
                { "id": "free", "name": "Free", "availability": "available" }
            ],
            "defaults": { "model": "paid", "speed_tier": "standard" }
        });
        let catalog = parse_catalog(&data).unwrap();
        assert_eq!(catalog.len(), 3);
        assert_eq!(catalog[2]["id"], "free@deep");
        let defaults: Vec<&Value> = catalog
            .iter()
            .filter(|row| row["isDefault"] == json!(true))
            .collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0]["id"], "free@standard");
    }

    #[test]
    fn keeps_legacy_models_without_availability() {
        let data = json!({
            "models": [
                { "id": "m1", "name": "M1" },
                { "id": "auto", "name": "Auto" }
            ],
            "defaults": { "model": "m1", "speed_tier": "standard" }
        });
        let catalog = parse_catalog(&data).unwrap();
        assert_eq!(catalog.len(), 6);
        assert!(catalog.iter().any(|row| row["id"] == "auto@fast"));
        let default = catalog
            .iter()
            .find(|row| row["isDefault"] == json!(true))
            .unwrap();
        assert_eq!(default["id"], "m1@standard");
    }

    #[test]
    fn returns_empty_when_all_models_are_unavailable() {
        let data = json!({
            "models": [
                { "id": "m1", "name": "M1", "availability": "locked" },
                { "id": "m2", "name": "M2", "availability": "unknown" }
            ]
        });
        assert!(parse_catalog(&data).unwrap().is_empty());
    }

    #[test]
    fn rejects_missing_models() {
        assert!(parse_catalog(&json!({ "object": "x" })).is_err());
    }
}