//! Meoo（秒悟）提供商插件（`meoo-agent2api`）。
//!
//! ── 上游是什么 ────────────────────────────────────────────────
//! Meoo 是阿里系的应用构建 Agent。官方 OpenAPI（`https://meoo.com/open/v1`）用
//! API Key（`meoo_ak_`）操作项目里的 Agent：`POST .../agent/runs` 启动/续接一次
//! Run，`GET .../agent/runs/{run_id}/events` 订阅具名 SSE 事件流；全局
//! `GET /open/v1/agent/capabilities` 提供模型与性能档位目录；控制面
//! `/open/v1/cli-compat/...` 提供身份、项目、积分与每日登录权益。
//!
//! ── 能力 ─────────────────────────────────────────────────────
//! ```text
//!   有：对话（流式 / Agent 运行）、模型与性能档位目录（在线刷新）、积分用量、
//!       每日登录积分签到、会话续接（conversation_id 复话）
//!   无：凭证续期（API Key 长期有效，失效只能重新生成）、领取类活动、图片生成
//! ```
//!
//! ── 为什么 `stateful = true` ──────────────────────────────────
//! 上游是「启动 Run → 订阅具名 SSE 事件 → 必要时回复 Action」的多步协议，
//! 且要把 `message.delta` / `message.snapshot` / `run.usage` 翻成 OpenAI chat 帧。
//! 网关的无状态转发只认 OpenAI SSE，因此整条链路收在 `chat.rs` 里。
//!
//! ── 复话与指纹 ────────────────────────────────────────────────
//! - 原客户端每轮只发新消息 + 会话标识续接（Web 是 taskId，OpenAPI 是 conversation_id）。
//!   本插件在宿主会话态里保存 `conversation_id`：同一会话后续轮次只发最新用户消息
//!   并带上它；首轮或会话失效时把完整历史折叠成一条消息新建会话。
//! - 控制面 / Agent OpenAPI 请求头与官方 CLI（@aliyun-meoo/cli 0.5.9）一致：
//!   `X-Meoo-Client: cli`、`X-Meoo-CLI-Version`、`X-Meoo-Request-Id: cli_req_<uuid>`、
//!   `OneDay-App-Id: <projectUrlId>`；启动 Run 带 `Idempotency-Key`。
//! - 每日签到走原 Web 前端链路 `GET /api/mc/entitlement/init`：网页 Cookie
//!   （`oneday_sid` + `login_oneday_ticket`）+ Chrome UA / Referer 指纹。

mod account;
mod chat;
mod checkin;
mod client;
mod device;
mod endpoints;
mod errors;
mod login;
mod models;
mod oauth;
mod project;
mod usage;
mod weblogin;

use agent2api_wasm_sdk::{self as sdk, json, Error, Result, Value};

pub const PROVIDER_ID: &str = endpoints::PROVIDER_ID;
sdk::export_provider!(handle);

fn metadata() -> Value {
    use sdk::error_rules::{attach, class, rule};
    let meta = json!({
        "id": PROVIDER_ID,
        "label": "Meoo 秒悟",
        "order": 36,
        "capabilities": {
            "chat": true,
            "stateful": true,
            "refresh": false,
            "model_refresh": true,
            "usage": true,
            "checkin": true,
            "claims": false,
            "web_login": true,
            "sse_model_rewrite": false,
            "sse_strip_newline_chunks": false,
            "anonymous_default_session": false,
            "system_proxy_when_unset": false,
            "refresh_uses_account": true,
            "supports_default_model": false,
            "env_credentials": false
        },
        "login_methods": [
            {
                "kind": "browser",
                "button": "网页登录",
                "hint": "在桌面内嵌官方窗口完成 Meoo 登录（支持手机号验证码 / 扫码），自动保存网页 Cookie 与 API Key。"
            },
            {
                "kind": "token",
                "label": "Meoo API Key（meoo_ak_）",
                "placeholder": "粘贴 meoo_ak_ 开头的 API Key",
                "extra_fields": [
                    {
                        "key": "webCookie",
                        "label": "网页 Cookie（可选，每日签到用）",
                        "placeholder": "oneday_sid=…; login_oneday_ticket=…（meoo.com 请求头里的整行 Cookie）",
                        "optional": true,
                        "multiline": true
                    },
                    {
                        "key": "projectUrlId",
                        "label": "项目 urlId（可选，多项目时指定）",
                        "placeholder": "如 my-app-url；不填则用身份默认项目或唯一项目",
                        "optional": true,
                        "multiline": false
                    }
                ]
            }
        ],
        "account_features": {
            "usage": true,
            "credit_detail": true,
            "identifier": ["userId", "uid"],
            "expiry": ["expiresAt"],
            "long_lived": false
        },
        "checkin": {
            "description": "每日登录积分：用账号绑定的 meoo.com 网页 Cookie 调用官方登录发放接口领取，以接口回执确认到账",
            "modes": ["checkin"],
            "daily": true
        },
        "refusal_finishes": [],
        "refusal_markers": [],
        "default_models": []
    });
    let mut meta = attach(
        meta,
        vec![class("auth", &[401], &["meoo_auth"])],
        vec![
            rule(
                "meoo_rate_limit",
                "请求限流（429）",
                "Meoo 触发限流时按上游恢复时间冷却当前账号，并切换其他可用账号。",
                "rate_limit",
                &[429],
                "meoo_rate_limited",
                "switch_account",
                "upstream",
                60,
                true,
                900,
                "auto",
            ),
            rule(
                "meoo_quota",
                "额度或权限不足",
                "Meoo 积分不足或 Key 无权访问项目/Agent 时按账号冷却并切换其他账号。",
                "quota",
                &[403],
                "meoo_forbidden",
                "switch_account",
                "upstream",
                300,
                true,
                3600,
                "account",
            ),
        ],
    );
    meta["error_semantics"] = json!([
        { "semantic": "relogin_required", "codes": ["meoo_auth", "meoo_identity_changed"] }
    ]);
    meta
}

fn auth_methods() -> Value {
    json!({ "methods": [
        {
            "methodIndex": 0,
            "type": "oauth",
            "label": "Meoo 网页登录（内嵌自动保存签到 Cookie）",
            "instructions": "在桌面内嵌官方登录窗口完成 Meoo 登录（阿里云账号密码 / 手机号短信验证码 / 扫码），登录成功后宿主自动捕获 meoo.com 网页 Cookie（oneday_sid + login_oneday_ticket）并创建个人 API Key，对话与每日签到都能直接用；浏览器 / 手机面板请改用「导入凭据文本」粘贴网页 Cookie 或「Meoo API Key」。",
            "prompts": [
                { "key": "name", "type": "text", "label": "备注名", "optional": true },
                { "key": "projectUrlId", "type": "text", "label": "项目 urlId（可选，多项目时指定）", "optional": true }
            ],
            "localOnly": false,
            "browserMode": "plugin",
            "embeddedOnly": true,
            "desktopOnly": true,
            "manualCallback": false,
            "callbackInput": "url",
            "validatesCallback": true
        },
        {
            "methodIndex": 1,
            "type": "api",
            "label": "Meoo API Key",
            "instructions": "在 meoo.com → 设置 → API 密钥 创建并复制 meoo_ak_ 开头的 API Key；每日签到还需要同一个账号的网页 Cookie：浏览器登录 meoo.com 后打开 F12 → Network → 点任意 meoo.com 请求 → 复制 Request Headers 里的整行 Cookie（含 oneday_sid 与 login_oneday_ticket）填入「网页 Cookie」；或用「Meoo 网页登录」自动保存。多项目时请填写要使用的项目 urlId。",
            "prompts": [
                { "key": "apiKey", "type": "text", "label": "API Key", "secret": true },
                { "key": "webCookie", "type": "text", "label": "网页 Cookie（签到用，已用网页登录可留空）", "secret": true, "optional": true },
                { "key": "projectUrlId", "type": "text", "label": "项目 urlId（可选，多项目时指定）", "optional": true },
                { "key": "name", "type": "text", "label": "备注名", "optional": true }
            ]
        },
        {
            "methodIndex": 2,
            "type": "api",
            "label": "导入凭据文本",
            "instructions": "选择或粘贴 Meoo 凭据文本即可导入账号：meoo_ak_ 开头的 API Key、meoo.com 的整行网页 Cookie（含 oneday_sid 与 login_oneday_ticket，仅贴 Cookie 会自动创建个人 API Key，无需另填 Key），或含 apiKey / webCookie / projectUrlId 的 JSON。",
            "prompts": [
                { "key": "credentialJson", "type": "text", "label": "凭据文本", "secret": true }
            ]
        }
    ] })
}

fn is_error_response(params: &Value) -> bool {
    if errors::status_of(params) >= 400 {
        return true;
    }
    let body = &params["body"];
    if body.is_null() {
        return false;
    }
    if body["success"] == false {
        return true;
    }
    if body
        .get("error")
        .is_some_and(|error| !error.is_null() && error != &Value::Bool(false))
    {
        return true;
    }
    body.get("errCode")
        .and_then(Value::as_str)
        .map(|code| !code.is_empty())
        .unwrap_or(false)
}

fn handle(method: &str, params: Value) -> Result<Value> {
    match method {
        "init" => Ok(json!([metadata()])),
        "provider.info" => Ok(metadata()),
        "ping" => Ok(json!(true)),
        "admin.action" if params["action"] == "auth.methods" => Ok(auth_methods()),
        "admin.action" if params["action"] == "quota.sources" => {
            let payload = &params["payload"];
            let report = payload.get("report").unwrap_or(payload);
            Ok(usage::sources(report))
        }
        "account.normalize" => account::normalize(&params),
        "account.view" => Ok(account::view(&params["secret"])),
        "account.identity" => Ok(json!(account::identity(&params["secret"]))),
        "token.ensure" => Ok(json!(oauth::ensure_bearer(&params, false)?)),
        "token.refresh" => Ok(json!(oauth::ensure_bearer(&params, true)?)),
        "token.expiring" => Ok(json!(oauth::expiring(&params))),
        "login.start" => login::start(&params),
        "login.callback" => login::callback(&params),
        "login.poll" => login::poll(&params),
        "login.cancel" => login::cancel(&params),
        "models.list" => models::list(&params),
        "models.refresh" => models::refresh(&params),
        "usage.query" => usage::query(),
        "checkin.claim" => checkin::claim(),
        "conversation" => {
            let mut params = params;
            chat::forward(&mut params)?;
            Ok(Value::Null)
        }
        "classify" => Ok(errors::classify(errors::status_of(&params), &params["body"])),
        "is_error_response" => Ok(json!(is_error_response(&params))),
        "error.policy" => Ok(Value::Null),
        "retry.decision" => Ok(json!({ "action": "default" })),
        "retry_advice" => Ok(Value::Null),
        "refusal_markers" => Ok(json!({ "finishes": [], "markers": [] })),
        "cooldown_models" => Ok(json!({ "models": [] })),
        "reasoning_patch" => Ok(json!({
            "action": "skip",
            "reason": "Meoo Agent 由上游决定思考行为，请求按原样透传，不按模型名猜档位"
        })),
        "images.capabilities" => Ok(json!({ "generation": false, "editing": false })),
        _ => Err(Error::unsupported()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_stateful_chat_checkin_and_web_login() {
        let meta = metadata();
        assert_eq!(meta["id"], "meoo");
        assert_eq!(meta["capabilities"]["chat"], true);
        assert_eq!(meta["capabilities"]["stateful"], true);
        assert_eq!(meta["capabilities"]["checkin"], true);
        assert_eq!(meta["capabilities"]["web_login"], true);
        assert_eq!(meta["capabilities"]["refresh"], false);
        assert_eq!(meta["capabilities"]["model_refresh"], true);
        assert_eq!(meta["capabilities"]["refresh_uses_account"], true);
        assert_eq!(meta["error_semantics"][0]["semantic"], "relogin_required");
        assert!(meta["error_semantics"][0]["codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|code| code == "meoo_auth"));
        assert_eq!(meta["login_methods"][0]["kind"], "browser");
        assert!(meta["login_methods"][0]["hint"]
            .as_str()
            .unwrap()
            .contains("验证码"));
        assert_eq!(meta["checkin"]["daily"], true);
        let methods = auth_methods();
        let rows = methods["methods"].as_array().unwrap();
        // 0 = 内嵌浏览器网页登录（自动捕获 Cookie）；1 = API Key（可带 Cookie）；
        // 2 = 凭据文本导入。
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["type"], "oauth");
        assert_eq!(rows[0]["methodIndex"], 0);
        assert_eq!(rows[0]["browserMode"], "plugin");
        assert_eq!(rows[0]["embeddedOnly"], true);
        assert_eq!(rows[0]["desktopOnly"], true);
        assert_eq!(rows[0]["manualCallback"], false);
        assert_eq!(rows[0]["callbackInput"], "url");
        assert_eq!(rows[0]["validatesCallback"], true);
        assert!(rows[0]["label"].as_str().unwrap().contains("网页登录"));
        assert_eq!(rows[1]["type"], "api");
        assert_eq!(rows[1]["methodIndex"], 1);
        assert_eq!(rows[2]["type"], "api");
        assert_eq!(rows[2]["methodIndex"], 2);
    }

    #[test]
    fn detects_error_response_body() {
        assert!(is_error_response(&json!({ "status": 429, "body": {} })));
        assert!(is_error_response(&json!({ "status": 200, "body": { "success": false } })));
        assert!(is_error_response(&json!({ "status": 200, "body": { "errCode": "NEED_LOGIN" } })));
        assert!(!is_error_response(&json!({ "status": 200, "body": { "run_id": "run_1" } })));
    }
}