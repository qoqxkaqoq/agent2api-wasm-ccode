# Agent2API CCode Provider

[English](README.en.md)

把 [CCode](https://ccode.si)（ccode.si）订阅接入 [Agent2API](https://github.com/aimod-cc/Agent2API) 的原生 Rust/WASM 供应商插件。

- **插件 ID**：`agent2api-wasm-ccode`
- **提供商**：`ccode`
- **版本**：`0.3.0`
- **入口**：`wasm32-unknown-unknown` → `ccode.wasm`

> **验证状态**：本仓库已完成实现与本地打包校验，但**尚未在真实 Agent2API 中安装，也未使用真实 CCode 账号进行真实网络验证**。`wasm.json` 中的 `verified` 保持 `false`。

## 功能

- **API Key 登录**：在 [app.ccode.si/keys](https://app.ccode.si/keys) 创建 `sk-` 开头的 API Key，在 Agent2API 的 CCode 供应商中粘贴登录；也支持从凭据文本导入。
- **动态模型目录**：通过 `GET https://api.ccode.si/v1/models` 拉取模型（60 秒缓存），过滤 `-free` 孪生条目；拉取失败时回退到内置的 6 个静态模型（GLM 5.3 / GLM 5.3 Flash / Kimi K3.1 Pro / DeepSeek V4.1 Flash / Qwen 4 Max / Qwen 3.8 Max）。
- **流式聊天**：通过 `POST https://api.ccode.si/v1/chat/completions` 转发 OpenAI 兼容的 SSE 流式对话，保留调用方的 messages、工具与思考参数。
- **额度查询**：通过 `GET /v1/limits` 读取 5 小时 / 周 / 月美元额度窗口，通过 `GET /v1/key` 读取付费套餐 credits 余额。

## 套餐与客户端身份

按 CCode 官方文档，**Free 套餐仅限在 CCode 官方 App 内使用**；从外部工具调用 API 需要 **Starter 或 Pro** 套餐。

本插件的 chat 请求**按官方 CLI 的身份发送**（1.12.9 起服务端校验，缺一可能返回 `403 plan_required`）：

- `user-agent: Bun/1.4.2`（官方 CLI 的 Bun 运行时默认值，值敏感）
- `x-ccode-client: ccode/1.12.9`（客户端标识头）
- `messages[0]` 注入官方 system 开头句 `You are CCode, an interactive agent...`：首位已是 system 就原地补前缀（幂等），否则 unshift 一条独立的 system 消息；agent 自己的 system 内容其余部分不动。

只读端点（`/models`、`/limits`、`/key`）沿用插件自身的 `agent2api-wasm-ccode/<version>` UA，并同样带上 `x-ccode-client`。

使用仍需遵守 CCode 的服务条款；Free Key 被拒时插件如实返回 `403 plan_required`。

## 安装

先按下方“构建”生成 ZIP，然后在 Agent2API 中：

1. 打开 **插件 → 更多操作 → 从文件安装**。
2. 选择本地 ZIP：`dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip`。
3. 核对安装前显示的来源 `https://api.ccode.si` 与权限列表，确认安装。

本说明不表示插件已在本机安装或已通过真实网络验证。

## 构建

需要 Rust stable、`wasm32-unknown-unknown` target 与 Python 3.11+（打包脚本使用标准库 `tomllib`）。

```bash
rustup target add wasm32-unknown-unknown
cargo test --locked
cargo build --release --target wasm32-unknown-unknown --locked
python -I scripts/pack.py
```

产物：

- `target/wasm32-unknown-unknown/release/agent2api_wasm_ccode.wasm`
- `dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip`
- `dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip.sha256`

仅校验清单、资源与许可（无需已构建的 wasm）：

```bash
python -I scripts/pack.py --validate-only
```

也可显式指定 wasm 与输出目录：

```bash
python -I scripts/pack.py --wasm path/to/ccode.wasm --output-dir dist
```

## 权限与网络白名单

`wasm.json` 声明最小权限：

- **网络来源**：仅 `https://api.ccode.si`（精确 origin，无通配符、无路径）。
- **能力**：`http.v1`、`resources.v1`、`http.timeout.v1`、`accounts.cas.v1`、`accounts.identity.v1`、`clock.v1`、`catalog.v1`、`chat.stream.v1`、`login.forms.v1`、`errors.v1`。
- **资源**：`memory_mib: 128`、`concurrency: 4`、`verified: false`。
- **未申请**：`desktop.*`、`settings.*`、`random.*`、`locks.*`、`state.*` 等权限。

## 许可

- 本插件整体按 **AGPL-3.0-only** 发布，完整文本见 `LICENSE`。
- 原 `magpie-ccode` 代码为 **Apache-2.0**，原许可文本原样保留在 `licenses/Apache-2.0`。
- 改造来源、原归属与官方 SDK 信息见 `NOTICE`：`agent2api-wasm-sdk` 来自 [ProvidersPlugin/Agent2Providers](https://github.com/ProvidersPlugin/Agent2Providers)，固定 revision `06f39dd8b81ffddc7bb4892c68c6e7eda00cdd4e`，许可为 **AGPL-3.0-only**。
