# Meoo 秒悟 × Agent2API 提供商插件

把阿里系应用构建 Agent **Meoo（秒悟，meoo.com）** 接入 Agent2API：**网页登录**（桌面内嵌窗口由宿主声明式自动捕获 meoo.com 网页 Cookie，浏览器/手机面板粘贴网页 Cookie，均自动创建个人 `meoo_ak_` API Key，对话与每日签到都可用），或粘贴 `meoo_ak_` API Key + 网页 Cookie / 凭据文本；外置浏览器的**网页设备授权登录**作为仅 API Key 的备用方式。之后在 Agent2API 里直接用 Meoo 的模型与 Agent 对话（按原客户端会话续接）、查看模型与性能档位目录、积分用量，并用网页 Cookie 领取每日登录积分。

- 插件包：`dist/meoo-agent2api-0.1.7-wasm32-unknown-unknown.zip`（258,247 字节）
  SHA256：`a7b651b059b8ce5f8147bdcaf6efd208bc6c63ab402c2df7e9a2c76fcf3783a6`
- 插件 ID：`meoo-agent2api`　provider：`meoo`　版本：**0.1.7**　许可：AGPL-3.0-only　最低主程序：**Agent2API 3.7.6+**（`login.webview-capture.v1`）
  （开发期包 id 为 `agent2api-wasm-meoo`；因 Agent2API 社区收录清单禁止占用官方前缀 `agent2api-wasm-`，发布版改为 `meoo-agent2api`，provider id 不变）
- 形态：Agent2API 标准 **Provider Plugin（Rust → WASM，wasm32-unknown-unknown）**，符合 [官方插件开发文档](https://github.com/aimod-cc/Agent2API/blob/main/docs/plugin-development.md) 与 [Agent2Providers 编写指南](https://github.com/ProvidersPlugin/Agent2Providers/blob/main/docs/writing-provider-plugin.md)
- 上游：`https://meoo.com`（`wasm.json` 只声明这一个源）

## 导入

Agent2API → 插件 → 更多操作 → 从文件安装，选择：
`dist/meoo-agent2api-0.1.7-wasm32-unknown-unknown.zip`

也可用自定义插件源（见下方「发布与收录」）或 GitHub 仓库直装 `agnetmax/meoo-agent2api`。

## 四种登录方式

1. **Meoo 网页登录（推荐，自动保存签到 Cookie）**（methodIndex 0，`type: oauth`，`browserMode: plugin`）
   - **桌面端内嵌窗口（需 Agent2API 3.7.6+）**：插件调 `GET /api/auth/login_url?edition=personal` 取阿里云 SSO 授权地址（`redirect_uri` 固定 `https://meoo.com/aliyunLogin`），内嵌窗口打开它；用户完成登录（阿里云账号密码 / 短信验证码 / 扫码）后，宿主按 `wasm.json` 的 `webview_capture`（`login.webview-capture.v1`，method 0，目标源 `https://meoo.com`，必需 Cookie `oneday_sid` + `login_oneday_ticket`）从真实窗口自动抓取网页 Cookie，并把 capture JSON 交给 `login.callback`；插件用该 Cookie 校验身份、自动创建个人 API Key 并保存 `webCookie`。旧版回调 URL（`/aliyunLogin?code=…&state=…`）兑换 `Set-Cookie` 的路径继续作为手动粘贴回调时的兜底。
   - **浏览器 / 手机面板（外置浏览器）**：宿主打开 `https://meoo.com/`，用户登录后按 F12 复制 meoo.com 的整行 Cookie（含 `oneday_sid` 与 `login_oneday_ticket`）粘贴到「授权码或令牌」手动回调框提交即可；插件同样自动换取 API Key，也可直接用方式 2 只贴 Cookie。
   - 拿到 Cookie 后插件用 `/api/v1/user/me` 校验身份，再复用原网页 `/cli/login` 的两步自动创建个人 API Key：`POST /api/v1/cli/auth/approve` 批准一个新会话 → 轮询 `GET /api/v1/cli/auth/session/<id>` 取回 `meoo_ak_`；
   - 保存的 secret 同时含 `apiKey`（对话）与 `webCookie`（每日签到，含 `oneday_sid` + `login_oneday_ticket`）；
   - 实现要点：`login.start` 阶段宿主不会给普通 Cookie 登录注入 `login` flow，因此本插件不使用 login scope 持久状态，把备注名 / 项目 urlId / SSO state 存进宿主 `session`（`sessions.v1`）；`wasm.json` 声明 `login.webview-capture.v1` 与 `webview_capture`（宿主标记 `min_app_version: 3.7.6`），但不声明 `login.callback.v1`，否则宿主会按交互式 OAuth 回调校验 URL 的 `state`，拒绝阿里云 SSO 原始回跳、capture JSON 与粘贴的整行 Cookie。
2. **Meoo API Key**（methodIndex 1，`type: api` 内联表单）
   - 填 `meoo_ak_` 开头的 API Key；可另填网页 Cookie（`oneday_sid` + `login_oneday_ticket`，每日签到用）与项目 urlId；
   - 在线校验身份 `/open/v1/cli-compat/account/identity` 并自动解析可用项目。
3. **导入凭据文本**（methodIndex 2）
   - 粘贴 `meoo_ak_` API Key、整行 Cookie，或含 `apiKey` / `webCookie` / `projectUrlId` 的 JSON。
4. **Meoo 网页设备授权登录（仅 API Key，无签到 Cookie）**（methodIndex 3，`type: oauth`，外置浏览器备用）
   - 插件 `POST https://meoo.com/api/v1/cli/auth/session` 创建授权会话，浏览器打开 `https://meoo.com/cli/login?session_id=<id>` 登录并确认授权；
   - 授权通过后拿到个人 `meoo_ak_` API Key；该方式只把 API Key 交给插件，浏览器里的网页 Cookie 不会离开浏览器，因此不能自动签到（需要签到时请用方式 1 或方式 2 补充 Cookie）。

> **关于 OAuth 跳转回调登录**：官方 CLI 公开客户端（`@aliyun-meoo/cli`，`meoo_app_tdWl…`，PKCE S256 + 本机回调 `/oauth/callback`）在 Meoo 授权服务器上只被允许申请 `cli.compat` scope，请求 `agent.run` / `agent.read` 会被授权页以「请求包含未授权的 scope」拒绝；只拿 `cli.compat` 换到的令牌调用 Agent OpenAPI 会被 403 拦下，不能用于对话。因此 0.1.2 不暴露该入口（`src/oauth.rs` 的授权 / 换码 / scope 探测 / 刷新代码保留，待 Meoo 给正式 OAuth Client 开放 Agent 权限后可直接启用，或改为可配置 `client_id`）。

## 能力

- **对话**：走官方 Agent OpenAPI —— `POST /open/v1/projects/{project}/agent/runs` 启动/续接 Run，`GET .../agent/runs/{run_id}/events` 订阅具名 SSE，翻译成 OpenAI chat 帧；支持 `run.input_required` → `agent/action-responses`、`run.usage` 去重累计、取消。
- **会话复话**：在宿主会话态（`meoo-runtime`）保存 `conversation_id`，同一会话后续轮次只发最新用户消息并带上它；首轮或会话失效时把完整历史折叠成一条消息新建会话。
- **原客户端指纹**：控制面与 Agent OpenAPI 请求头与官方 CLI 0.5.9 一致 —— `X-Meoo-Client: cli`、`X-Meoo-CLI-Version: 0.5.9`、`X-Meoo-Request-Id: cli_req_<uuid>`、`Authorization: Bearer …`、`OneDay-App-Id: <projectUrlId>`；网页端接口（Cookie 校验、每日登录积分）用 Chrome 136 UA / Referer 指纹。
- **模型与性能档位目录**：`GET /open/v1/agent/capabilities` 全局接口在线刷新（无需项目 ID，建项目前也能查）；按 `models[].availability` 只保留 `available` 模型（`locked` / `unknown` 不展示，旧响应无该字段时兼容保留），支持 `auto`，按 `speed_tier` 展开模型；若上游默认模型不可用，自动把同档位首个可用模型标为默认。
- **积分用量**：`/open/v1/cli-compat/account/points` 与 `entitlement`。
- **每日签到**：用账号绑定的网页 Cookie 调原 Web 前端链路 `GET /api/mc/entitlement/init` 领取每日登录积分，以接口回执确认到账（「Meoo 网页登录」账号自动带 Cookie；API Key 账号需填 Cookie；设备授权备用方式不含 Cookie，无法自动签到）。
- **项目冻结 / 删除自动处理**：启动对话遇到 Meoo `project_frozen` / 项目状态为 `frozen` 或项目已被删除（404 `not_found`）时，自动切换到账号下已有的活跃项目（没有则调用控制面新建 `{name:"AI 服务", type:"create-desktop"}`），把新 `projectUrlId` 写回账号并立即重试本轮对话；登录/解析项目时也会跳过冻结项目，全部冻结时自动新建；只有恢复失败才返回 `meoo_project_frozen` / `meoo_project_not_found`。
- **错误归因**：401 → `meoo_auth`，403 → `meoo_forbidden`（含 scope 不足提示；应用被冻结时识别为 `meoo_project_frozen`），429 → `meoo_rate_limited`（按受限规则冷却并切换账号）；`provider.info` 顶层声明 `error_semantics.relogin_required = [meoo_auth, meoo_identity_changed]`，API Key 失效时宿主会把账号标为需重新登录并跳过查额重试/预热。

## 公开视图（踩坑记录）

宿主对账号 `public` 公开视图有官方键白名单，自定义键（如 `apiKeyTail` / `hasApiKey` / `hasWebCookie` / `projectUrlId` / `loginType` / `openid` / `scope`）会被判「插件公开视图包含受保护内容或字段类型无效」。当前公开视图只用已验证的官方键且全部为标量：
`name`、`uid`、`userId`、`tokenTail`、`hasToken`、`hasCredentials`、`hasAccessToken`、`hasRefreshToken`、`canRefresh`、`desktop`、`available`、`expiresAt`（OAuth 账号才带）。
单测强制断言不得出现白名单外的键与凭据明文。

## 构建

需要 Rust（含 `wasm32-unknown-unknown` 目标）：

```bash
./build.sh
# 或
cargo build --release --target wasm32-unknown-unknown
```

`Cargo.toml` 通过 Git 引用 `https://github.com/ProvidersPlugin/Agent2Providers`（`branch = "main"`）的 `agent2api-wasm-sdk`；`build.sh` 会把 `pack.json`、`wasm.json`、`meoo.wasm`、`assets/` 放到 ZIP 根层级并写出同名 `.sha256`。

单测（host 目标）：`cargo test`（53 项）。0.1.4 起插件最低要求主程序 **3.7.6+**；SDK 仍从 `Agent2Providers` `main` 分支引用（宿主侧新能力不依赖 beta SDK 才能编译）。

## 发布与收录

- **版本 0.1.7**（2026-12-28）：改为每次对话前都从项目列表自动解析当前可用 `projectUrlId`，不再沿用旧账号保存的失效项目 —— 保存的项目仍在列表且未冻结时复用，已删除/冻结则自动选择列表中首个非冻结项目（没有则新建）并写回账号；修正 `account.update` 的 `expect` 必须传当前 `secret`，确保新 `projectUrlId` 真正写回账号。
- **版本 0.1.6**（2026-12-28）：修复项目已被删除/清理后启动 Run 返回 404 `not_found`「资源不存在」被宿主误判为「上游不认识这个模型名」的问题 —— 404 时检查项目列表，若项目缺失则自动切到账号下已有活跃项目（没有则新建）、写回新 `projectUrlId` 并重试本轮对话；无法恢复时改为返回明确的上游错误 `meoo_project_not_found`，不再把 404 透传给宿主做模型名归因；冻结项目同样优先复用已有活跃项目，避免重复建项目。
- **版本 0.1.5**（2026-12-28）：适配 Meoo Agent 协议更新 —— 模型目录切到全局 `GET /open/v1/agent/capabilities`（不再依赖项目 ID，新账号无项目也能刷新），按 `availability` 只暴露 `available` 模型（过滤 `locked` / `unknown`），恢复 `auto` 模型并支持显式传 `model=auto`，默认模型被锁时回退同档位首个可用模型；`X-Meoo-CLI-Version` 升至 `0.5.9`，scope 不足错误提示改为引导 `agent.run` / `agent.read`。同时处理 Meoo 项目冻结：识别 `project_frozen` / 冻结类 403 后自动新建活跃项目（`{name:"AI 服务", type:"create-desktop"}`）、把新 `projectUrlId` 写回账号并重试本轮对话，登录解析项目跳过冻结项目，创建失败才返回 `meoo_project_frozen`。
- **版本 0.1.4**（2026-12-27）：接入 Agent2API 3.7.6+ 开放的声明式内置浏览器抓登录 `login.webview-capture.v1`（桌面端从真实内嵌窗口自动抓取 `oneday_sid` + `login_oneday_ticket`，无需依赖回调 URL 拦截），补充 `provider.info.error_semantics`（`meoo_auth` / `meoo_identity_changed` → `relogin_required`），并在 `pack.json` 声明 `min_app_version: 3.7.6`。
- **版本 0.1.3**（2026-12-22）：将 `capabilities.refresh_uses_account` 修正为 `true`，模型目录按账号/项目刷新，获取模型弹窗正确显示账号来源。
- **版本 0.1.2**（2026-12-20）：修复 0.1.1 网页登录在浏览器/手机面板报「需要宿主桌面内嵌登录窗口」以及桌面端不会自动捕获 Cookie 的问题 —— 改为阿里云 SSO 回调（`/aliyunLogin`）由插件自己换 `Set-Cookie` 网页 Cookie；外置浏览器模式支持粘贴整行 Cookie；移除 `login.callback.v1` 避免宿主拒绝原始回调/Cookie；补 `sessions.v1` 并把登录上下文存入宿主 session（不再依赖 start 阶段不存在的 login flow 状态）。
- **版本 0.1.1**（2026-12-20）：修复网页登录账号无法签到 —— 「Meoo 网页登录」改为宿主内嵌官方登录窗口（`browserMode: plugin` + `sdk::cookie_login`）自动捕获 meoo.com 网页 Cookie，并用 Cookie 自动批准 CLI 授权会话换取 `meoo_ak_` API Key，同一账号同时保存 `apiKey` + `webCookie`；原设备授权登录保留为 methodIndex 3 备用入口。（0.1.2 已修复其依赖宿主硬编码捕获 Cookie 与 external 模式报错的问题。）
- **版本 0.1.0**（2026-12-19 首个公开版本）：网页设备授权登录 / API Key / 凭据文本导入、会话续接、模型目录、积分用量、每日签到。
- **GitHub**：`https://github.com/agnetmax/meoo-agent2api`，最新 Release `v0.1.7` 附 `meoo-agent2api-0.1.7-wasm32-unknown-unknown.zip` 与同名 `.sha256`，仓库 Topics：`agent2api-plugin`（社区自动收录三件套：根目录清单 + 正式 Release 资产 + Topic）。
- **Gitee**：`https://gitee.com/agentmax/meoo-agent2api`，最新 Release `v0.1.7` 托管同一资产。
- **自定义插件源**：Agent2API → 插件 → 插件设置 → 插件源，填
  `https://gitee.com/agentmax/agent2api-plugin-source/raw/master/catalog.json`
  （`catalog.json` 已收录 `meoo-agent2api` 0.1.7）。

## 已验证 / 未验证

- 2026-12-19：网页设备授权登录（`/api/v1/cli/auth/session` → `meoo.com/cli/login` → approved 领取 `meoo_ak_` → 保存账号）已用真实 Meoo 账号实测**登录成功**。
- 设备授权创建会话 / 轮询 pending 的接口形态已实测；OAuth 公开客户端只能批 `cli.compat`、无法调用 Agent OpenAPI 已实测（授权页报错 + 403 探测）。
- 2026-12-28：真实账号 API 级实测 —— 网页 Cookie 校验、CLI 授权会话换个人 API Key、全局 `/open/v1/agent/capabilities`（6 个可用模型含 `auto`）、新建活跃项目（`AI 服务`，`status: active`）及启动 Run + SSE 收到 `OK` 均成功；冻结项目启动 Run 返回 403 `forbidden`，旧项目级 capabilities 返回 403 `project_frozen`；已删除的旧项目 ID 启动 Run 复现 404 `not_found`「资源不存在」，而活跃项目上 `auto` / `qwen3.8-flash` / `MiniMax/MiniMax-M3.1-Flash` 均返回 200，非法模型返回 400 `model 不是当前可选模型`。
- `wasm.json` 的 `verified` 保持 `false`：宿主内完整对话 / 签到 / 模型刷新链路尚未完成真实账号全量验收。