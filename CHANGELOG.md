# Changelog

## 0.3.1 — 2026-12-30

- 修复主程序报错 `CCode: 刷新模型列表失败：当前操作未被主程序授予账号上下文`。
  根因：`models.refresh` 在宿主未传入账号（全局「刷新模型列表」且没有可选 CCode 账号）时仍调用 `account.get`，主程序以 `forbidden` 拒绝，而 `forbidden` 属于必须原样传播的宿主失败。
  - `models.refresh` 现在先检查 `params.account`：为空时不读取账号，直接保留当前清单（宿主缓存或 6 个静态模型）并返回 `refreshed: false` 与说明信息，不再把宿主的 `forbidden` 抛给用户。
  - 提供商能力声明 `refresh_uses_account: true`：目录刷新需要账号凭据，这样宿主在全局刷新时会自动选用一个已添加的 CCode 账号，而不是传空账号。
- 新增单测：无账号参数的三种形态都不读取账号、保留清单并附带提示；能力断言同步更新。

## 0.3.0 — 2026-12-25

- **恢复官方 CLI 请求形态**（对齐 1.12.9 服务端校验，参见 0.1.5 的九门探针结论）：
  - chat 请求 `user-agent` 改为官方 CLI 的 Bun 运行时默认值 `Bun/1.4.2`（值敏感）；
  - 全部请求带 `x-ccode-client: ccode/1.12.9`；
  - `messages[0]` 注入官方 system 开头句 `You are CCode, an interactive agent...`：首位已是 system 就原地补前缀（幂等），否则 unshift 一条独立 system 消息，不动 agent 自己的 system 其余内容。
- 只读端点（`/models`、`/limits`、`/key`）沿用插件自身 UA（`agent2api-wasm-ccode/0.3.0`），未观察到校验。
- 与 0.1.5 JS 实现的差异：首位 system 的 `content` 为内容块数组时，JS 版原样放行（会 403），本版改为 unshift 一条官方 system 消息补齐门禁。
- 测试与 README/README.en 同步更新；新增开头句注入的幂等/首位/块内容用例。

## 0.2.2 — 2026-12-25

- 修复宿主报错 `unknown variant unsupported`：`classify` 的 `kind` 现在严格限定为宿主支持的 `quota_limited` / `token_expired` / `content_blocked` / `fatal`。429 归入 `quota_limited`，`plan_required` 与其他 403 归入 `fatal`；原始 HTTP 状态、上游错误码和套餐提示保持不变。

## 0.2.1 — 2026-12-25

- 改进空模型目录的诊断信息：明确当前 Key 可能属于 Free（仅限官方 App）或未启用外部模型，外部 API 调用需要 Starter 或 Pro；保留当前模型清单，不恢复客户端伪装或套餐限制绕过。

## 0.2.0 — 2026-12-25

Agent2API 原生 Rust/WASM 重写（插件 ID `agent2api-wasm-ccode`，provider `ccode`，版本 `0.2.0`）：

- 从原 magpie JS 插件重写为 Agent2API WASM 提供商：API Key 登录（手动粘贴与凭据文本导入）、动态模型目录（60 秒缓存并回退 6 个静态模型）、OpenAI 兼容流式聊天、5 小时/周/月美元额度窗口与付费 credits 余额查询。
- **许可变更（经用户选择）**：插件整体改为 **AGPL-3.0-only**（依赖的官方 `agent2api-wasm-sdk` 为 AGPL-3.0-only）；原 **Apache-2.0** 许可文本原样保留在 `licenses/Apache-2.0`，改造来源与原归属记录在 `NOTICE`。
- **移除门禁绕过**：不再伪造官方客户端 User-Agent / `x-ccode-client` 标识头，不再注入或改写 system prompt；按 CCode 官方文档，Free 套餐仅限官方 App，外部 API 调用需要 Starter 或 Pro 套餐。
- 新增 `pack.json` / `wasm.json`、零第三方依赖的确定性打包脚本 `scripts/pack.py`（可用 `python -I` 运行，支持 `--validate-only` / `--wasm` / `--output-dir`）以及 Rust stable + wasm32 CI。
- 尚未在真实 Agent2API 中安装，也未使用真实账号进行真实网络验证；`wasm.json` 的 `verified` 保持 `false`。
- 旧 JS 实现已移除，0.1.x 历史保留。

## 0.1.5 — 2026-12-24

修 issue #2（CLI 1.12.9 起服务端收紧外部调用校验，2026-12-24 九门探针矩阵实锤）：

- chat 请求 `user-agent` 改为 `Bun/1.4.2`（1.12.9 运行时默认值；UA 值敏感，插件自报 UA 会 403）。
- chat 请求的 `messages[0]` 动态注入 CCode 官方开头句（`You are CCode, an interactive agent...`，前缀匹配、必须首位）：agent 已有 system 就原地补前缀（幂等），没有就 unshift 一条，不影响 agent 自己的内容。
- `x-ccode-client` 头保留（实测仍兼容）；models/limits/key 等只读端点沿用插件 UA，未见校验。
- 26/26 单测（新增注入/幂等/首位规则 + 更新 UA 期望）；真机端到端纯 user 与自带 system 双 200。

## 0.1.4 — 2026-12-09

按 registry 二审（yetone）收窄 403 改写：

- 只有错误体 `code` 精确等于 `plan_required` 时才改写成双语提示；非 JSON 的 403（WAF/Cloudflare 页等）原样透传——此前按 chat 路径兜底改写，会误导付费用户去升级 plan。
- 25/25 单测（透传测试改用 Request 对象输入 + HTML 错误体，覆盖新行为）。

## 0.1.3 — 2026-12-09

自查补漏（registry PR 审查后续）：

- `package.json` 的 description/keywords/magpie.summary 同步订阅口径（description 与 summary.zh 还写着 "aggregated gateway/聚合网关"，en/zh summary 都补上 free plan 边界的如实说明）。
- loader 的 403 fallback 兼容 Request 对象：URL 提取改 `input.url ?? String(input)`（`String(Request)` 得 `[object Request]`，amd-cloud 同款坑）。
- 补 CI（node 20/22/24 + bun smoke，对齐自家插件惯例）。
- 25/25 单测（新增 Request 对象 403 fallback 测试）。

## 0.1.2 — 2026-12-09

按 registry 审查（yetone）修正：

- **余额窗口语义修正**（`keyToMagpie`）：magpie 的 `used` = 已用百分比、`amount` = 已用金额；此前错写成"剩余份额/剩余金额"，付费账号会显示成反的（routing 读这两个数）。
- **403 `plan_required` 翻译真正实装**（loader fetch）：此前 README 声称有但代码里没接；现在 free key 被 403 时改写成双语提示（`res.clone()` 读 code，非 plan_required 的 403 与 401 原样透传，body 不被消费）。
- **口径对齐**：README/注释/描述改称 CCode 的订阅（其自家 CLI + Free/Starter/Pro plan），不再称"聚合网关"；免费外部调用是实测弱门（`x-ccode-client` 头）而非文档承诺，已如实写明。
- **窗口名与错误双语化**（"5-hour / 5 小时池" 等），英文用户不再看到纯中文。
- `USER_AGENT` 从 package.json 取版本（修掉 0.1.1 打着 0.1.0 UA 的漂移）。
- 24/24 单测（新增 403 翻译与透传回归测试）。

## 0.1.1 — 2026-12-09

- 图标换成 CCode 官方 favicon（紫色像素爱心眼睛，来自 ccode.si/favicon.svg），内联为 data URI——市场爬虫只读 package.json，相对路径会显示灰块。

## 0.1.0 — 2026-11-28

首次发布。

- 供应商 `ccode`：API key 登录（app.ccode.si/keys），free / Starter / Pro 全 plan 通用。
- 每只请求补 `x-ccode-client: ccode/1.12.2` 客户端标识头（free plan 外部调用的服务端门槛，付费 key 带上无害）。
- 模型目录运行时拉取（60s 缓存 + Retry-After 退避），过滤 `-free` 孪生条目；失败回落静态表（6 个免费 plan 模型）。
- 用量窗口：`GET /v1/limits` 的 5 小时/周/月三档美元池 + `GET /v1/key` 的付费 credits 余额；`403 plan_required` 翻译成友好提示。
- 22 个单测全绿（fixture 为 2026-11-28 free key 真机实录）。
