# magpie-community/plugins 许可

Jolu 模型入口的部分协议解析逻辑参考或移植自 [magpie-community/plugins](https://github.com/magpie-community/plugins)。Trae 模型目录相关实现位于 `backend/src/gateway/adapter/trae_models.rs`，参考插件的 `batchLists`、`listOf`、`chatModel` 与 `devModel`；对话相关实现位于同目录 `trae_chat.rs`、`trae_stream.rs` 与 `trae.rs`，参考 `chatBody`、`nativeTools`、`conversationID`、`parts`、`tokensOf`、`NativeCalls` 和 SSE 处理。Jolu 另加账号授权绑定、严格失败、取消释放与用量未知值处理，不宣称完整等价移植。以下保留原仓库 MIT 许可；这不代表供应商对第三方客户端兼容性或服务使用权限的承诺。

WorkBuddy 请求兼容实现位于 `backend/src/gateway/adapter/workbuddy_request.rs`，参考 `packages/workbuddy/index.mjs` 的 `FLAGGED`、`unflag`、`systemOn` 与 `asReasoning`，对照版本为 `9bba5fedc2a9aa3aeeaa5571f0052ea1c89dac9c`。仅移植请求文本和基础字段兼容，不包含插件的全部工具转换、重试和系统提示降级策略。

Croli 路线 A 协议实现位于 `backend/src/quota/vendors/croli.rs` 与 `backend/src/gateway/adapter/croli.rs`，参考 MIT 协议开源插件 [MYCF711/magpie-croli](https://github.com/MYCF711/magpie-croli) 及维护版 [qaz139688/magpie-croli](https://github.com/qaz139688/magpie-croli)（v0.1.8）的网关基址、本机登录态换取 `csk_` 网关 Key、Clerk 公共客户端续期与积分查询约定。

小米 MiMo 订阅账号协议实现位于 `backend/src/auth/browser/mimo.rs`、`backend/src/quota/vendors/mimo.rs` 与 `backend/src/gateway/adapter/mimo.rs`，参考 `packages/mimo/index.mjs` 的小米账号长轮询、区域 Cookie 换票、订阅/用量接口与 Token Plan 回退流程。MiniMax Code 订阅账号与每日签到协议实现位于 `backend/src/auth/browser/minimax.rs`、`backend/src/quota/vendors/minimax.rs`、`backend/src/checkin/vendors/minimax.rs` 与 `backend/src/gateway/adapter/minimax.rs`，参考 `packages/minimax/index.mjs` 的 OAuth2 设备码 + PKCE 登录、签名账号接口、M Plan 与积分账本解析、每日签到与 Anthropic Messages 转发约定。

华为云码道（CodeArts Agent）订阅账号、本机客户端只读导入、每日领取签到、额度查询与网关转发协议实现位于 `backend/src/auth/browser/codearts.rs`、`backend/src/auth/browser/codearts_local.rs`、`backend/src/quota/vendors/codearts.rs`、`backend/src/checkin/vendors/codearts.rs`、`backend/src/gateway/adapter/codearts.rs` 与 `backend/src/gateway/adapter/codearts_body.rs`，参考 `packages/codearts/index.mjs` 的华为云 OAuth2（PKCE + ES256 DPoP）、SDK-HMAC-SHA256 签名、本机 CodeArts Agent IDE / Desktop 只读凭据导入、每日免费权益与积分分桶查询、每日领取签到及流式转发约定。

```text
MIT License

Copyright (c) 2026 magpie-community contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
