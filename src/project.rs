//! Meoo 项目（urlId）解析：显式填写 > 身份默认项目 > 唯一项目 > 自动创建。
//!
//! Agent OpenAPI 的路径参数 `project_id` 就是项目 urlId（如 `event-signup-demo`）。
//! 多项目且未指定时必须报错列出来，不能悄悄挑一个。

use agent2api_wasm_sdk::{self as sdk, json, AccountLock, Error, Result, Value};

use crate::{account, client, endpoints};

#[derive(Clone, Debug)]
pub struct Project {
    pub url_id: String,
    pub name: String,
    pub status: String,
}

/// 读取账号下的项目列表（最多 50 个）。
pub fn list(api_key: &str) -> Result<Vec<Project>> {
    let path = format!("{}?page_size=50", endpoints::PROJECTS_PATH);
    let data = client::get_data(api_key, "", "GET", &path, None, "读取项目列表", 30_000)?;
    let rows: &[Value] = if let Some(rows) = data.as_array() {
        rows
    } else if let Some(rows) = data["list"].as_array() {
        rows
    } else if let Some(rows) = data["items"].as_array() {
        rows
    } else if let Some(rows) = data["projects"].as_array() {
        rows
    } else {
        return Err(Error::http(502, "Meoo 项目列表响应格式无法识别"));
    };
    let mut projects = Vec::new();
    for row in rows {
        if !row.is_object() {
            continue;
        }
        let url_id = account::scalar(
            row,
            &["url_id", "urlId", "urlID", "project_url_id", "projectUrlId"],
        );
        if url_id.is_empty() || url_id.len() > 200 || url_id.chars().any(char::is_control) {
            continue;
        }
        let name = account::clean(&account::text(row, &["name", "title"]), 80);
        let status = account::clean(&account::text(row, &["status"]), 32);
        projects.push(Project {
            url_id,
            name,
            status,
        });
        if projects.len() >= 200 {
            break;
        }
    }
    Ok(projects)
}

fn is_frozen(project: &Project) -> bool {
    project.status.eq_ignore_ascii_case("frozen")
}

/// 只在非冻结项目中挑选；冻结项目直接跳过，若没有可用项目则交由 create() 新建。
fn pick_existing(projects: Vec<Project>) -> Result<Option<String>> {
    let active: Vec<Project> = projects.into_iter().filter(|item| !is_frozen(item)).collect();
    if active.len() == 1 {
        return Ok(Some(active[0].url_id.clone()));
    }
    if active.len() > 1 {
        let names = active
            .iter()
            .take(5)
            .map(|item| {
                if item.name.is_empty() {
                    item.url_id.clone()
                } else {
                    format!("{}（{}）", item.name, item.url_id)
                }
            })
            .collect::<Vec<_>>()
            .join("、");
        return Err(Error::http(
            400,
            format!(
                "该 API Key 下有多个可用的 Meoo 项目：{names}；请在登录表单的「项目 urlId」里填写要使用的项目（例如 {}）",
                active[0].url_id
            ),
        ));
    }
    Ok(None)
}

/// 没有可用项目时自动创建（与原 CLI 一致：先带项目名，不行再空对象）。
fn create(api_key: &str) -> Result<String> {
    let mut last_error = String::new();
    let candidates = [
        json!({ "name": "AI 服务", "type": "create-desktop" }),
        json!({ "name": "AI 服务" }),
        json!({}),
    ];
    for body in candidates {
        match client::get_data(
            api_key,
            "",
            "POST",
            endpoints::PROJECTS_PATH,
            Some(&body),
            "自动创建项目",
            30_000,
        ) {
            Ok(data) => {
                let nested = data.get("project").cloned().unwrap_or(Value::Null);
                let mut url_id = account::scalar(
                    &data,
                    &["url_id", "urlId", "urlID", "project_url_id", "projectUrlId"],
                );
                if url_id.is_empty() {
                    url_id = account::scalar(
                        &nested,
                        &["url_id", "urlId", "urlID", "project_url_id", "projectUrlId"],
                    );
                }
                if !url_id.is_empty()
                    && url_id.len() <= 200
                    && !url_id.chars().any(char::is_control)
                {
                    return Ok(url_id);
                }
                // 创建成功但没回 urlId：重新列表确认。
                if let Ok(projects) = list(api_key) {
                    if let Some(found) = pick_existing(projects)? {
                        return Ok(found);
                    }
                }
                last_error = "创建响应没有返回项目 urlId".to_string();
            }
            Err(error) => {
                // 网络/凭据错误不再换 body 重试。
                if matches!(error.status, Some(401 | 403 | 409) | None) {
                    return Err(error);
                }
                last_error = error.message;
            }
        }
    }
    Err(Error::http(
        502,
        format!(
            "当前 API Key 下还没有 Meoo 项目，自动创建项目失败：{last_error}。请先在 meoo.com 创建一个项目后重试"
        ),
    ))
}

fn pick_or_create(api_key: &str) -> Result<String> {
    let projects = list(api_key)?;
    if let Some(found) = pick_existing(projects)? {
        return Ok(found);
    }
    create(api_key)
}

/// 登录时按 显式 > 身份默认 > 唯一项目 > 自动创建 解析项目。
pub fn resolve(api_key: &str, explicit: &str, identity_project: &str) -> Result<String> {
    if !explicit.is_empty() {
        return Ok(explicit.to_string());
    }
    if !identity_project.is_empty() {
        return Ok(identity_project.to_string());
    }
    pick_or_create(api_key)
}

/// 每次对话前都从项目列表解析当前可用项目：保存的 `projectUrlId` 仍在列表中且未冻结时
/// 优先复用它；否则自动取列表中首个非冻结项目，全部不可用时新建并写回账号。
pub fn for_chat(record: &Value, api_key: &str) -> Result<String> {
    let stored = account::scalar(&record["secret"], &["projectUrlId", "project_url_id"]);
    let projects = list(api_key)?;
    if let Some(usable) = find_usable(&projects, &stored) {
        if usable.eq_ignore_ascii_case(&stored) {
            return Ok(usable);
        }
        return persist_project(record, &stored, &usable);
    }
    let created = create(api_key)?;
    persist_project(record, &stored, &created)
}

/// 从当次拉取的项目列表中选出可用项目：保存的项目可用则保留，否则取首个非冻结项目。
fn find_usable(projects: &[Project], stored: &str) -> Option<String> {
    if !stored.is_empty() {
        if let Some(project) = projects
            .iter()
            .find(|item| item.url_id.eq_ignore_ascii_case(stored) && !is_frozen(item))
        {
            return Some(project.url_id.clone());
        }
    }
    first_active_id(projects)
}

fn first_active_id(projects: &[Project]) -> Option<String> {
    projects
        .iter()
        .find(|item| !is_frozen(item) && !item.url_id.is_empty())
        .map(|item| item.url_id.clone())
}

/// 把本次解析出的项目写回账号（比较再写：若并发请求已写入其他可用项目，直接复用）。
fn persist_project(record: &Value, previous: &str, new_id: &str) -> Result<String> {
    let _lock = AccountLock::acquire()?;
    let current = account::current()?;
    if current["id"] != record["id"] || current["identity"] != record["identity"] {
        return Err(Error::http(409, "Meoo 账号已切换，未自动切换项目")
            .with_code("account_changed"));
    }
    let mut secret = current["secret"].clone();
    let stored = account::scalar(&secret, &["projectUrlId", "project_url_id"]);
    if !stored.is_empty() && stored.eq_ignore_ascii_case(new_id) {
        return Ok(stored);
    }
    if !stored.is_empty() && !stored.eq_ignore_ascii_case(previous) {
        return Ok(stored);
    }
    secret["projectUrlId"] = json!(new_id.to_string());
    if secret.get("project_url_id").is_some() {
        secret["project_url_id"] = json!(new_id.to_string());
    }
    // 写回新 projectUrlId；即使宿主暂时拒绝保存也不阻塞本次对话，
    // 下一次对话仍会重新拉取项目列表解析可用项目。
    let _ = sdk::host(
        "account.update",
        json!({
            "expect": current["secret"],
            "secret": secret,
            "public": account::view(&secret),
        }),
    );
    Ok(new_id.to_string())
}

/// 项目列表可成功读取且当前 project_id 已不在列表里（被删除/被清理）视为缺失。
pub fn is_missing(api_key: &str, project_id: &str) -> bool {
    match list(api_key) {
        Ok(projects) => !projects
            .iter()
            .any(|item| item.url_id.eq_ignore_ascii_case(project_id)),
        Err(_) => false,
    }
}

fn frozen_message(projects: &[Project], project_id: &str) -> Option<String> {
    let project = projects
        .iter()
        .find(|item| item.url_id.eq_ignore_ascii_case(project_id))?;
    if !project.status.eq_ignore_ascii_case("frozen") {
        return None;
    }
    let label = if project.name.is_empty() || project.name == project.url_id {
        format!("（{}）", project.url_id)
    } else {
        format!("「{}」（{}）", project.name, project.url_id)
    };
    Some(format!(
        "Meoo 应用{label}已被冻结，当前无法对话。请打开 https://meoo.com 工作台，点击该应用的「解冻」（账号有可用解冻额度时即可恢复），然后重试。此问题不是 API Key 或协议问题，无需重新登录"
    ))
}

/// 对话/API 返回 403 时核对项目是否处于冻结状态（Meoo 免费额度/订阅策略会冻结应用）。
pub fn frozen_notice(api_key: &str, project_id: &str) -> Option<String> {
    let projects = list(api_key).ok()?;
    frozen_message(&projects, project_id)
}

/// 当前项目被冻结或已被删除时，自动切换到账号下已有的活跃项目；没有活跃项目时新建一个，
/// 并把新 `projectUrlId` 持久化写回账号。
///
/// 整个过程在账号锁内完成：并发请求先后触发恢复时，后来者会看到 projectUrlId
/// 已被前一个请求换成可用项目，直接复用它，不会重复建项目。
pub fn recover(record: &Value, bad_project: &str, api_key: &str) -> Result<String> {
    let _lock = AccountLock::acquire()?;
    let current = account::current()?;
    if current["id"] != record["id"] || current["identity"] != record["identity"] {
        return Err(Error::http(409, "Meoo 账号已切换，未自动切换项目")
            .with_code("account_changed"));
    }
    let mut secret = current["secret"].clone();
    let stored = account::scalar(&secret, &["projectUrlId", "project_url_id"]);
    if !stored.is_empty() && !stored.eq_ignore_ascii_case(bad_project) {
        return Ok(stored);
    }

    let projects = list(api_key).unwrap_or_default();
    let mut new_id = first_active_id(&projects).unwrap_or_default();
    let created = new_id.is_empty() || new_id.eq_ignore_ascii_case(bad_project);
    if created {
        new_id = create(api_key).map_err(|error| {
            let status = error.status.unwrap_or(502);
            let mut wrapped = Error::http(
                status,
                format!("Meoo 当前项目不可用，自动新建项目失败：{}", error.message),
            );
            if let Some(code) = error.code {
                wrapped = wrapped.with_code(code);
            }
            wrapped
        })?;
        if let Ok(latest) = list(api_key) {
            if latest
                .iter()
                .find(|item| item.url_id.eq_ignore_ascii_case(&new_id))
                .is_some_and(is_frozen)
            {
                return Err(Error::http(
                    503,
                    "Meoo 自动创建的新项目仍处于冻结状态，请到 meoo.com 工作台解冻项目后再试",
                )
                .with_code("meoo_project_frozen"));
            }
        }
    }

    secret["projectUrlId"] = json!(new_id.clone());
    if secret.get("project_url_id").is_some() {
        secret["project_url_id"] = json!(new_id.clone());
    }
    // 写回失败不阻塞本轮重试；下一次对话会从项目列表重新解析。
    let _ = sdk::host(
        "account.update",
        json!({
            "expect": current["secret"],
            "secret": secret,
            "public": account::view(&secret),
        }),
    );
    Ok(new_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(url_id: &str, name: &str, status: &str) -> Project {
        Project {
            url_id: url_id.to_string(),
            name: name.to_string(),
            status: status.to_string(),
        }
    }

    #[test]
    fn reports_frozen_project() {
        let projects = vec![
            project("active-app", "正常应用", "active"),
            project("frozen-app", "新项目", "FROZEN"),
        ];
        let message = frozen_message(&projects, "frozen-app").expect("应识别冻结项目");
        assert!(message.contains("新项目"));
        assert!(message.contains("frozen-app"));
        assert!(message.contains("解冻"));
        assert!(message.contains("无需重新登录"));
        assert!(frozen_message(&projects, "active-app").is_none());
        assert!(frozen_message(&projects, "missing-app").is_none());
    }

    #[test]
    fn picks_active_projects_and_skips_frozen() {
        let only_active = vec![
            project("old-frozen", "旧项目", "frozen"),
            project("live-app", "可用项目", "active"),
        ];
        assert_eq!(
            pick_existing(only_active).unwrap(),
            Some("live-app".to_string())
        );
        let all_frozen = vec![project("old-frozen", "旧项目", "frozen")];
        assert_eq!(pick_existing(all_frozen).unwrap(), None);
    }

    #[test]
    fn recovery_prefers_existing_active_project() {
        let projects = vec![
            project("deleted-or-frozen", "旧项目", "frozen"),
            project("live-app", "可用项目", "active"),
        ];
        assert_eq!(first_active_id(&projects).as_deref(), Some("live-app"));
        assert_eq!(first_active_id(&[project("frozen", "冻结", "frozen")]), None);
    }

    #[test]
    fn chat_selection_prefers_saved_live_else_first_active() {
        let projects = vec![
            project("live-a", "项目 A", "active"),
            project("saved-live", "当前项目", "active"),
            project("saved-frozen", "冻结项目", "frozen"),
        ];
        assert_eq!(find_usable(&projects, "saved-live").as_deref(), Some("saved-live"));
        assert_eq!(find_usable(&projects, "deleted-old").as_deref(), Some("live-a"));
        assert_eq!(find_usable(&projects, "saved-frozen").as_deref(), Some("live-a"));
        assert_eq!(find_usable(&projects, "").as_deref(), Some("live-a"));
        let all_frozen = vec![project("old", "冻结", "frozen")];
        assert_eq!(find_usable(&all_frozen, "old"), None);
    }

    #[test]
    fn reports_multiple_active_projects() {
        let projects = vec![
            project("live-a", "项目 A", "active"),
            project("frozen-b", "项目 B", "frozen"),
            project("live-c", "项目 C", "active"),
        ];
        let error = pick_existing(projects).unwrap_err();
        assert_eq!(error.status, Some(400));
        let message = error.message;
        assert!(message.contains("live-a"));
        assert!(message.contains("live-c"));
        assert!(!message.contains("frozen-b"));
    }
}
