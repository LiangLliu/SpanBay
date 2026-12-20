/* SpanBay Prototype — Settings › Models & Pricing (Option B In-Place Pages)
   + Unified Searchable Model Picker (Chat / Agent / Subagents / Requests AI / Gateway)
   Bilingual terminology kept in lockstep across zh-CN and en. */

window.PD = window.PD || {};

(() => {
  const { byId, ov, esc } = window.PD;

  const CURRENCIES = ["USD", "CNY", "EUR", "GBP", "JPY"];
  const SYM = { USD: "$", CNY: "¥", EUR: "€", GBP: "£", JPY: "¥" };

  // ── Bilingual I18N ────────────────────────────────────────────────────────
  const T = {
    zh: {
      groupModels: "模型",
      pageTitle: "模型与价格",
      pageSub: "管理目录模型、目录映射与价格覆盖；未设覆盖时默认跟随目录。",
      btnAddCustom: "+ 添加自建目录模型",
      btnSyncNow: "立即同步",
      btnSyncing: "同步中…",
      syncSource: "models.dev",
      syncAutoOn: (d) => `自动同步：每 ${d} 天 ▾`,
      syncAutoOff: "自动同步：关 ▾",
      syncSummary: (cat, custom, unpriced) => `${cat.toLocaleString()} 个目录模型 · ${custom} 个自建 · ${unpriced} 个待定价`,
      syncPopTitle: "目录自动同步",
      syncPopSwitch: "启用自动同步",
      syncPopInterval: "同步间隔",
      syncPopDays: (d) => `${d} 天`,
      syncPopNextOn: (d) => `将在 ${d} 天后自动检查 models.dev 目录更新`,
      syncPopNextOff: "已关闭；可随时点击「立即同步」手动更新",
      syncDoneToast: "已从 models.dev 同步完成（新增 4 · 更新 12 · 无变化 2,132）",
      scopeInUse: "在用",
      scopeUnpriced: "待定价",
      scopeCustom: "自建",
      scopeAll: "全部目录",
      searchPh: "搜索模型名称、ID 或厂商…",
      searchUnpricedPh: "搜索未收录模型 ID 或服务商…",
      allPublishers: "全部厂商",
      allPrices: "全部价格",
      allProviders: "全部服务商",
      priceCatalog: "跟随目录",
      priceOverride: "价格覆盖",
      priceDistributor: "选定分发商",
      pricePerReq: "按次计费",
      priceUnset: "未设价格",
      priceFree: "本地免费",
      colModel: "模型",
      colContext: "上下文 / 输出",
      colPrice: "输入 / 输出（每 1M）",
      colSource: "价格来源",
      badgeInUse: "在用",
      badgeCustom: "自建",
      badgeUnlisted: "未收录",
      badgeOverrides: (n) => `${n} 家覆盖`,
      capReasoning: "推理",
      capTools: "工具",
      capVision: "视觉",
      capCache: "缓存",
      kindChat: "对话",
      kindEmbed: "向量",
      kindImage: "图像",
      footnote: "价格按每百万 token 计（不跨币种换算）；点击任意行查看规格、默认价格策略与各服务商生效价。",
      emptyList: "当前筛选条件下没有匹配的模型。",
      emptyCatalogTitle: "模型目录是空的",
      emptyCatalogSub: "点击「立即同步」下载 models.dev 目录，或添加自建模型。",
      syncErrFailed: "无法连接 models.dev，请检查网络",
      syncNotSynced: "尚未同步",
      btnClearFilters: "清空筛选",
      btnBack: "返回",
      btnDeleteModel: "删除模型",
      cardSpecsTitle: "规格与能力",
      cardSpecsReadonlyNote: "同步自 models.dev（只读）",
      cardSpecsCustomNote: "自建目录模型（可编辑）",
      lblPublisher: "厂商",
      lblModelId: "模型 ID",
      lblDisplayName: "显示名称",
      lblKind: "类型",
      lblContext: "上下文窗口",
      lblMaxOut: "最大输出",
      lblRelease: "发布日期",
      lblCaps: "能力",
      lblSource: "来源",
      btnSaveSpecs: "保存规格",
      cardPolicyTitle: "默认价格策略",
      cardPolicySub: "无单服务商覆盖时生效；生效顺序：服务商覆盖 → 默认价格策略 → 官方/参考目录价",
      modeCatalog: "跟随目录",
      modeDistributor: "选定分发商",
      modeCustom: "自定义单价",
      modePerReq: "按次计费",
      modeNone: "暂不设价",
      lblCurrency: "币种",
      lblInputPrice: "输入 / 1M",
      lblOutputPrice: "输出 / 1M",
      lblCacheRead: "缓存读 / 1M",
      lblCacheWrite: "缓存写 / 1M",
      lblReasoningPrice: "推理输出 / 1M",
      lblPerReqPrice: "单次请求价格",
      btnSavePolicy: "保存价格策略",
      btnResetCatalog: "恢复跟随目录",
      policyCatalogDesc: (p) => `当前跟随目录默认价：${p}（同步更新时自动保持最新）。`,
      policyDistDesc: (name, p) => `已选定分发商「${name}」：${p}。可在下方「目录分发商报价」随时更换。`,
      cardProvidersTitle: "服务商生效与覆盖",
      cardProvidersSub: "展示已启用此模型的各服务商生效价与来源；中转倍率在「服务商 › 配置」维护",
      cardProvidersEmpty: "当前没有已配置的服务商启用此模型。",
      lblEffective: "生效价",
      relayPill: (m, c) => `中转倍率 ×${m}${c ? ` · ${c}` : ""}`,
      btnOverride: "覆写价格",
      btnEditOverride: "编辑覆盖",
      btnClearOverride: "清除覆盖",
      btnSaveOverride: "保存覆盖",
      btnCancel: "取消",
      mappedFrom: (id) => `目录映射自 ${id}`,
      offersTitle: (n) => `目录分发商报价（${n} 家）`,
      offersColDist: "分发商",
      offersColModelId: "分发商模型 ID",
      offersColPrice: "输入 / 输出（每 1M）",
      offersColCache: "缓存 读 / 写",
      btnUseOffer: "选用",
      offerSelected: "已选用",
      unlistedSub: (prov) => `服务商 ${prov} 已启用此模型，但尚未匹配到目录模型。`,
      choiceMapTitle: "关联目录模型（目录映射）",
      choiceMapQ: "这是哪个模型？",
      choiceMapDesc: (prov, id) => `关联后，${prov} 下的 ${id} 将继承所选目录模型的上下文、能力与目录价格。`,
      choiceMapSearchPh: "搜索目录模型名称、ID 或厂商…",
      choiceMapClearChk: "同时清除此前的手动价格",
      choiceMapClearHint: "清除后立即生效所选目录模型的价格策略，避免旧手动覆盖遮挡目录价。",
      btnSaveMapping: "保存目录映射",
      choiceDirectTitle: "直接设价或转为自建目录模型",
      choiceDirectSub: "当目录中尚未收录该模型，或这是私有/内部部署模型时使用。",
      directSegPrice: "仅为当前服务商设价",
      directSegPromote: "转为自建目录模型",
      directPriceNote: (prov, id) => `仅对 ${prov} 下的 ${id} 写入价格覆盖，不新增目录模型。`,
      btnSaveProvPrice: "保存价格覆盖",
      promoteNote: "将该模型登记为自建目录模型，可维护上下文、能力与默认价格，并在多个服务商间复用。",
      btnPromoteGo: "前往创建自建目录模型 →",
      newTitle: "添加自建目录模型",
      newSub: "用于目录未收录的新模型、内部私有模型或本地部署模型。",
      newCardBasic: "基本信息与规格",
      newCardPrice: "默认价格（可选）",
      btnCreateCustom: "保存自建目录模型",
      delModalTitle: "删除自建目录模型？",
      delModalBody: (name) => `将删除自建目录模型「${name}」，同时清理关联的目录映射与价格覆盖。同步自 models.dev 的目录模型不受影响。`,
      delModalConfirm: "确认删除",
      pickerHead: "选择模型",
      pickerSearchPh: "筛选服务商或模型 ID…",
      pickerEmpty: "没有匹配的启用模型",
      pickerKbd: "↑↓ 选择 · ↵ 确认 · Esc 关闭",
      pickerEffort: "推理思考强度",
      pickerWeb: "允许联网搜索与抓取 (Web)",
      pickerWebOn: "已开启 ✓",
      pickerWebOff: "已关闭",
      pickerLastUsed: "上次使用",
      pickerLastUsedSub: "新建对话时跟随最近选择的模型",
      pickerFollowMain: "跟随主模型",
      pickerFollowMainSub: "未单独指定时继承对话主模型",
      barLabel: "模型与价格原型状态",
    },
    en: {
      groupModels: "Models",
      pageTitle: "Models & pricing",
      pageSub: "Manage catalog models, catalog mappings, and price overrides. Unset items follow the catalog.",
      btnAddCustom: "+ New custom model",
      btnSyncNow: "Sync now",
      btnSyncing: "Syncing…",
      syncSource: "models.dev",
      syncAutoOn: (d) => `Auto-sync: every ${d}d ▾`,
      syncAutoOff: "Auto-sync: Off ▾",
      syncSummary: (cat, custom, unpriced) => `${cat.toLocaleString()} catalog · ${custom} custom · ${unpriced} unpriced`,
      syncPopTitle: "Catalog auto-sync",
      syncPopSwitch: "Enable auto-sync",
      syncPopInterval: "Interval",
      syncPopDays: (d) => `${d}d`,
      syncPopNextOn: (d) => `Next check against models.dev in ${d} day(s)`,
      syncPopNextOff: "Off — click Sync now anytime to refresh manually",
      syncDoneToast: "Synced from models.dev (+4 new · 12 updated · 2,132 unchanged)",
      scopeInUse: "In use",
      scopeUnpriced: "Unpriced",
      scopeCustom: "Custom",
      scopeAll: "All catalog",
      searchPh: "Search model name, ID, or publisher…",
      searchUnpricedPh: "Search unlisted model ID or provider…",
      allPublishers: "All publishers",
      allPrices: "All prices",
      allProviders: "All providers",
      priceCatalog: "From catalog",
      priceOverride: "Price override",
      priceDistributor: "Distributor",
      pricePerReq: "Per request",
      priceUnset: "Unpriced",
      priceFree: "Local free",
      colModel: "Model",
      colContext: "Context / Output",
      colPrice: "Input / Output (per 1M)",
      colSource: "Price source",
      badgeInUse: "In use",
      badgeCustom: "Custom",
      badgeUnlisted: "Unlisted",
      badgeOverrides: (n) => `${n} override${n > 1 ? "s" : ""}`,
      capReasoning: "Reasoning",
      capTools: "Tools",
      capVision: "Vision",
      capCache: "Cache",
      kindChat: "Chat",
      kindEmbed: "Embedding",
      kindImage: "Image",
      footnote: "Prices are per 1M tokens (no cross-currency conversion). Click any row for specs, default pricing, and per-provider overrides.",
      emptyList: "No models match the current filters.",
      emptyCatalogTitle: "The model catalog is empty",
      emptyCatalogSub: "Click Sync now to download models.dev, or add a custom model.",
      syncErrFailed: "Could not reach models.dev — check your connection",
      syncNotSynced: "not synced yet",
      btnClearFilters: "Clear filters",
      btnBack: "Back",
      btnDeleteModel: "Delete model",
      cardSpecsTitle: "Specs & capabilities",
      cardSpecsReadonlyNote: "Synced from models.dev (read-only)",
      cardSpecsCustomNote: "Custom catalog model (editable)",
      lblPublisher: "Publisher",
      lblModelId: "Model ID",
      lblDisplayName: "Display name",
      lblKind: "Kind",
      lblContext: "Context window",
      lblMaxOut: "Max output",
      lblRelease: "Release date",
      lblCaps: "Capabilities",
      lblSource: "Source",
      btnSaveSpecs: "Save specs",
      cardPolicyTitle: "Default pricing policy",
      cardPolicySub: "Applies unless overridden per provider: provider override → default policy → catalog price",
      modeCatalog: "From catalog",
      modeDistributor: "Distributor",
      modeCustom: "Price override",
      modePerReq: "Per request",
      modeNone: "No price yet",
      lblCurrency: "Currency",
      lblInputPrice: "Input / 1M",
      lblOutputPrice: "Output / 1M",
      lblCacheRead: "Cache read / 1M",
      lblCacheWrite: "Cache write / 1M",
      lblReasoningPrice: "Reasoning / 1M",
      lblPerReqPrice: "Price per request",
      btnSavePolicy: "Save policy",
      btnResetCatalog: "Reset to From catalog",
      policyCatalogDesc: (p) => `Following catalog default: ${p} (updates automatically on catalog sync).`,
      policyDistDesc: (name, p) => `Selected distributor "${name}": ${p}. Switch anytime in Distributor offers below.`,
      cardProvidersTitle: "Providers & overrides",
      cardProvidersSub: "Effective price per configured provider; relay multipliers are edited in Providers › Config",
      cardProvidersEmpty: "No configured provider currently enables this model.",
      lblEffective: "Effective price",
      relayPill: (m, c) => `Relay ×${m}${c ? ` · ${c}` : ""}`,
      btnOverride: "Override price",
      btnEditOverride: "Edit override",
      btnClearOverride: "Clear override",
      btnSaveOverride: "Save override",
      btnCancel: "Cancel",
      mappedFrom: (id) => `Mapped from ${id}`,
      offersTitle: (n) => `Catalog distributor offers (${n})`,
      offersColDist: "Distributor",
      offersColModelId: "Distributor model ID",
      offersColPrice: "Input / Output (per 1M)",
      offersColCache: "Cache R / W",
      btnUseOffer: "Use this",
      offerSelected: "Selected",
      unlistedSub: (prov) => `Enabled on ${prov}, not yet matched to a catalog model.`,
      choiceMapTitle: "Map to catalog model (Catalog mapping)",
      choiceMapQ: "Which model is this?",
      choiceMapDesc: (prov, id) => `After mapping, ${id} on ${prov} inherits specs, capabilities, and catalog pricing from the selected model.`,
      choiceMapSearchPh: "Search catalog model name, ID, or publisher…",
      choiceMapClearChk: "Also clear previous manual price override",
      choiceMapClearHint: "Lets the mapped catalog price take effect immediately without being shadowed by an older manual price.",
      btnSaveMapping: "Save catalog mapping",
      choiceDirectTitle: "Set price directly or promote to custom model",
      choiceDirectSub: "Use when the model is not in models.dev or is an internal / private deployment.",
      directSegPrice: "Provider price only",
      directSegPromote: "Promote to custom model",
      directPriceNote: (prov, id) => `Writes a price override only for ${id} on ${prov} without creating a catalog model.`,
      btnSaveProvPrice: "Save price override",
      promoteNote: "Register as a custom catalog model with context, capabilities, and reusable default pricing across providers.",
      btnPromoteGo: "Continue to custom model form →",
      newTitle: "New custom catalog model",
      newSub: "For unlisted models, internal deployments, or local weights not in models.dev.",
      newCardBasic: "Identity & specs",
      newCardPrice: "Default price (optional)",
      btnCreateCustom: "Save custom model",
      delModalTitle: "Delete custom model?",
      delModalBody: (name) => `Deletes custom catalog model "${name}" along with its catalog mappings and price overrides. Synced catalog models are unaffected.`,
      delModalConfirm: "Delete",
      pickerHead: "Select model",
      pickerSearchPh: "Filter provider or model ID…",
      pickerEmpty: "No matching enabled models",
      pickerKbd: "↑↓ Navigate · ↵ Select · Esc Close",
      pickerEffort: "Reasoning effort",
      pickerWeb: "Allow web search & fetch",
      pickerWebOn: "Enabled ✓",
      pickerWebOff: "Off",
      pickerLastUsed: "Last used",
      pickerLastUsedSub: "Follow the most recently selected model for new chats",
      pickerFollowMain: "Follow main model",
      pickerFollowMainSub: "Inherit the chat's main model when unset",
      barLabel: "Models & Pricing Prototype State",
    },
  };

  // ── Seed Data ─────────────────────────────────────────────────────────────
  function seedCatalogModels() {
    return [
      {
        key: "deepseek/deepseek-v4-pro",
        modelId: "deepseek-v4-pro",
        name: "DeepSeek V4 Pro",
        publisher: "DeepSeek",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 128000,
        maxOut: 16384,
        releaseDate: "2026-09-12",
        caps: { reasoning: true, tools: true, vision: false, cache: true },
        catalogPrice: { currency: "CNY", input: 2.0, output: 8.0, cacheRead: 0.5, cacheWrite: null, reasoning: 8.0 },
        policy: { mode: "custom", distributor: "DeepSeek", currency: "CNY", input: 2.0, output: 8.0, cacheRead: 0.5, cacheWrite: null, reasoning: 8.0, perReq: null },
        providers: [
          {
            providerId: "deepseek", providerName: "DeepSeek", upstreamId: "deepseek-v4-pro",
            mappedFrom: null, relay: null, isLocalFree: false,
            override: null,
          },
          {
            providerId: "relay-acme-dev", providerName: "relay.acme.dev", upstreamId: "deepseek-v4-pro",
            mappedFrom: null, relay: { mult: 0.5, currency: "CNY", basis: "OpenRouter" }, isLocalFree: false,
            override: { mode: "custom", currency: "CNY", input: 1.0, output: 4.0, cacheRead: 0.25, cacheWrite: null },
          },
        ],
        offers: [
          { distributor: "DeepSeek 官方", modelId: "deepseek-v4-pro", currency: "CNY", input: 2.0, output: 8.0, cacheRead: 0.5, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "deepseek/deepseek-v4-pro", currency: "USD", input: 0.28, output: 1.12, cacheRead: 0.07, cacheWrite: null },
          { distributor: "Together AI", modelId: "deepseek-ai/DeepSeek-V4-Pro", currency: "USD", input: 0.35, output: 1.25, cacheRead: null, cacheWrite: null },
          { distributor: "Fireworks", modelId: "accounts/fireworks/models/deepseek-v4-pro", currency: "USD", input: 0.30, output: 1.20, cacheRead: 0.08, cacheWrite: null },
        ],
      },
      {
        key: "anthropic/claude-sonnet-5-5",
        modelId: "claude-sonnet-5-5",
        name: "Claude Sonnet 5.5",
        publisher: "Anthropic",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 200000,
        maxOut: 64000,
        releaseDate: "2026-08-28",
        caps: { reasoning: true, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75, reasoning: 15.0 },
        policy: { mode: "catalog", distributor: "Anthropic 官方", currency: "USD", input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75, reasoning: 15.0, perReq: null },
        providers: [
          {
            providerId: "anthropic", providerName: "Anthropic", upstreamId: "claude-sonnet-5-5",
            mappedFrom: null, relay: null, isLocalFree: false,
            override: null,
          },
          {
            providerId: "relay-acme-dev", providerName: "relay.acme.dev", upstreamId: "claude-sonnet-5-5",
            mappedFrom: null, relay: { mult: 0.5, currency: "CNY", basis: "OpenRouter" }, isLocalFree: false,
            override: null,
          },
        ],
        offers: [
          { distributor: "Anthropic 官方", modelId: "claude-sonnet-5-5", currency: "USD", input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75, official: true },
          { distributor: "OpenRouter", modelId: "anthropic/claude-sonnet-5.5", currency: "USD", input: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75 },
          { distributor: "Amazon Bedrock", modelId: "anthropic.claude-sonnet-5-5-v1:0", currency: "USD", input: 3.3, output: 16.5, cacheRead: 0.33, cacheWrite: 4.12 },
        ],
      },
      {
        key: "deepseek/deepseek-v4-flash",
        modelId: "deepseek-v4-flash",
        name: "DeepSeek V4 Flash",
        publisher: "DeepSeek",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 128000,
        maxOut: 8192,
        releaseDate: "2026-09-12",
        caps: { reasoning: false, tools: true, vision: false, cache: true },
        catalogPrice: { currency: "CNY", input: 0.5, output: 2.0, cacheRead: 0.1, cacheWrite: null, reasoning: null },
        policy: { mode: "catalog", distributor: "DeepSeek 官方", currency: "CNY", input: 0.5, output: 2.0, cacheRead: 0.1, cacheWrite: null, reasoning: null, perReq: null },
        providers: [
          {
            providerId: "deepseek", providerName: "DeepSeek", upstreamId: "deepseek-v4-flash",
            mappedFrom: null, relay: null, isLocalFree: false, override: null,
          },
        ],
        offers: [
          { distributor: "DeepSeek 官方", modelId: "deepseek-v4-flash", currency: "CNY", input: 0.5, output: 2.0, cacheRead: 0.1, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "deepseek/deepseek-v4-flash", currency: "USD", input: 0.07, output: 0.28, cacheRead: 0.015, cacheWrite: null },
        ],
      },
      {
        key: "moonshotai/kimi-k2.6",
        modelId: "kimi-k2.6",
        name: "Kimi K2.6",
        publisher: "Moonshot",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 256000,
        maxOut: 16384,
        releaseDate: "2026-07-19",
        caps: { reasoning: false, tools: true, vision: false, cache: true },
        catalogPrice: { currency: "CNY", input: 4.0, output: 16.0, cacheRead: 1.0, cacheWrite: null, reasoning: null },
        policy: { mode: "catalog", distributor: "Moonshot 官方", currency: "CNY", input: 4.0, output: 16.0, cacheRead: 1.0, cacheWrite: null, reasoning: null, perReq: null },
        providers: [
          {
            providerId: "moonshot", providerName: "Moonshot", upstreamId: "kimi-k2.6",
            mappedFrom: null, relay: null, isLocalFree: false, override: null,
          },
        ],
        offers: [
          { distributor: "Moonshot 官方", modelId: "kimi-k2.6", currency: "CNY", input: 4.0, output: 16.0, cacheRead: 1.0, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "moonshotai/kimi-k2.6", currency: "USD", input: 0.56, output: 2.24, cacheRead: 0.14, cacheWrite: null },
        ],
      },
      {
        key: "google/gemini-3.2-pro",
        modelId: "gemini-3.2-pro",
        name: "Gemini 3.2 Pro",
        publisher: "Google",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 1000000,
        maxOut: 65536,
        releaseDate: "2026-06-14",
        caps: { reasoning: true, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: null, reasoning: 10.0 },
        policy: { mode: "distributor", distributor: "OpenRouter", currency: "USD", input: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: null, reasoning: 10.0, perReq: null },
        providers: [
          {
            providerId: "relay-acme-dev", providerName: "relay.acme.dev", upstreamId: "gemini-3.2-pro",
            mappedFrom: null, relay: { mult: 0.5, currency: "CNY", basis: "OpenRouter" }, isLocalFree: false, override: null,
          },
        ],
        offers: [
          { distributor: "Google AI Studio", modelId: "gemini-3.2-pro", currency: "USD", input: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "google/gemini-3.2-pro", currency: "USD", input: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: null },
          { distributor: "Vertex AI", modelId: "gemini-3.2-pro-001", currency: "USD", input: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: null },
        ],
      },
      {
        key: "openai/gpt-6.1",
        modelId: "gpt-6.1",
        name: "GPT-6.1",
        publisher: "OpenAI",
        source: "catalog",
        kind: "chat",
        inUse: true,
        context: 256000,
        maxOut: 32768,
        releaseDate: "2026-08-05",
        caps: { reasoning: true, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 2.5, output: 10.0, cacheRead: 0.625, cacheWrite: null, reasoning: 10.0 },
        policy: { mode: "catalog", distributor: "OpenAI 官方", currency: "USD", input: 2.5, output: 10.0, cacheRead: 0.625, cacheWrite: null, reasoning: 10.0, perReq: null },
        providers: [
          {
            providerId: "openai", providerName: "OpenAI", upstreamId: "gpt-6.1",
            mappedFrom: null, relay: null, isLocalFree: false, override: null,
          },
        ],
        offers: [
          { distributor: "OpenAI 官方", modelId: "gpt-6.1", currency: "USD", input: 2.5, output: 10.0, cacheRead: 0.625, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "openai/gpt-6.1", currency: "USD", input: 2.5, output: 10.0, cacheRead: 0.625, cacheWrite: null },
        ],
      },
      {
        key: "user/acme-coder-32b",
        modelId: "acme-coder-32b",
        name: "Acme Coder 32B",
        publisher: "Acme Internal",
        source: "custom",
        kind: "chat",
        inUse: true,
        context: 65536,
        maxOut: 8192,
        releaseDate: null,
        caps: { reasoning: true, tools: true, vision: false, cache: false },
        catalogPrice: null,
        policy: { mode: "custom", distributor: null, currency: "USD", input: 0.4, output: 1.2, cacheRead: null, cacheWrite: null, reasoning: 1.6, perReq: null },
        providers: [
          {
            providerId: "relay-acme-dev", providerName: "relay.acme.dev", upstreamId: "acme-coder-32b",
            mappedFrom: "internal-coder-32b", relay: { mult: 0.5, currency: "CNY", basis: "OpenRouter" }, isLocalFree: false,
            override: null,
          },
        ],
        offers: [],
      },
      {
        key: "user/internal-embed-v3",
        modelId: "internal-embed-v3",
        name: "Internal Embed v3",
        publisher: "Acme Internal",
        source: "custom",
        kind: "embedding",
        inUse: true,
        context: 8192,
        maxOut: null,
        releaseDate: null,
        caps: { reasoning: false, tools: false, vision: false, cache: false },
        catalogPrice: null,
        policy: { mode: "per_req", distributor: null, currency: "USD", input: null, output: null, cacheRead: null, cacheWrite: null, reasoning: null, perReq: 0.0005 },
        providers: [
          {
            providerId: "relay-acme-dev", providerName: "relay.acme.dev", upstreamId: "internal-embed-v3",
            mappedFrom: null, relay: null, isLocalFree: false, override: null,
          },
        ],
        offers: [],
      },
      {
        key: "user/qwen3-coder:30b",
        modelId: "qwen3-coder:30b",
        name: "Qwen3 Coder 30B (本地)",
        publisher: "Ollama",
        source: "custom",
        kind: "chat",
        inUse: true,
        context: 131072,
        maxOut: 16384,
        releaseDate: null,
        caps: { reasoning: false, tools: true, vision: false, cache: false },
        catalogPrice: null,
        policy: { mode: "custom", distributor: null, currency: "USD", input: 0, output: 0, cacheRead: null, cacheWrite: null, reasoning: null, perReq: null },
        providers: [
          {
            providerId: "ollama", providerName: "Ollama (本地)", upstreamId: "qwen3-coder:30b",
            mappedFrom: null, relay: null, isLocalFree: true, override: null,
          },
        ],
        offers: [],
      },
      // Additional synced catalog models (not currently enabled; visible in "All catalog" & mapping candidates)
      {
        key: "google/gemini-4-argon",
        modelId: "gemini-4-argon",
        name: "Gemini 4 Argon",
        publisher: "Google",
        source: "catalog",
        kind: "chat",
        inUse: false,
        context: 1000000,
        maxOut: 65536,
        releaseDate: "2026-11-02",
        caps: { reasoning: true, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 1.5, output: 12.0, cacheRead: 0.38, cacheWrite: null, reasoning: 12.0 },
        policy: { mode: "catalog", distributor: "Google AI Studio", currency: "USD", input: 1.5, output: 12.0, cacheRead: 0.38, cacheWrite: null, reasoning: 12.0, perReq: null },
        providers: [],
        offers: [
          { distributor: "Google AI Studio", modelId: "gemini-4-argon", currency: "USD", input: 1.5, output: 12.0, cacheRead: 0.38, cacheWrite: null, official: true },
          { distributor: "OpenRouter", modelId: "google/gemini-4-argon", currency: "USD", input: 1.5, output: 12.0, cacheRead: 0.38, cacheWrite: null },
        ],
      },
      {
        key: "anthropic/claude-haiku-5-5",
        modelId: "claude-haiku-5-5",
        name: "Claude Haiku 5.5",
        publisher: "Anthropic",
        source: "catalog",
        kind: "chat",
        inUse: false,
        context: 200000,
        maxOut: 32768,
        releaseDate: "2026-09-01",
        caps: { reasoning: false, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 0.8, output: 4.0, cacheRead: 0.08, cacheWrite: 1.0, reasoning: null },
        policy: { mode: "catalog", distributor: "Anthropic 官方", currency: "USD", input: 0.8, output: 4.0, cacheRead: 0.08, cacheWrite: 1.0, reasoning: null, perReq: null },
        providers: [],
        offers: [
          { distributor: "Anthropic 官方", modelId: "claude-haiku-5-5", currency: "USD", input: 0.8, output: 4.0, cacheRead: 0.08, cacheWrite: 1.0, official: true },
        ],
      },
      {
        key: "openai/gpt-6.2",
        modelId: "gpt-6.2",
        name: "GPT-6.2",
        publisher: "OpenAI",
        source: "catalog",
        kind: "chat",
        inUse: false,
        context: 256000,
        maxOut: 32768,
        releaseDate: "2026-10-20",
        caps: { reasoning: true, tools: true, vision: true, cache: true },
        catalogPrice: { currency: "USD", input: 3.0, output: 12.0, cacheRead: 0.75, cacheWrite: null, reasoning: 12.0 },
        policy: { mode: "catalog", distributor: "OpenAI 官方", currency: "USD", input: 3.0, output: 12.0, cacheRead: 0.75, cacheWrite: null, reasoning: 12.0, perReq: null },
        providers: [],
        offers: [
          { distributor: "OpenAI 官方", modelId: "gpt-6.2", currency: "USD", input: 3.0, output: 12.0, cacheRead: 0.75, cacheWrite: null, official: true },
        ],
      },
      {
        key: "moonshotai/kimi-k3.1-pro",
        modelId: "kimi-k3.1-pro",
        name: "Kimi K3.1 Pro",
        publisher: "Moonshot",
        source: "catalog",
        kind: "chat",
        inUse: false,
        context: 256000,
        maxOut: 32768,
        releaseDate: "2026-10-10",
        caps: { reasoning: true, tools: true, vision: false, cache: true },
        catalogPrice: { currency: "CNY", input: 5.0, output: 20.0, cacheRead: 1.25, cacheWrite: null, reasoning: 20.0 },
        policy: { mode: "catalog", distributor: "Moonshot 官方", currency: "CNY", input: 5.0, output: 20.0, cacheRead: 1.25, cacheWrite: null, reasoning: 20.0, perReq: null },
        providers: [],
        offers: [
          { distributor: "Moonshot 官方", modelId: "kimi-k3.1-pro", currency: "CNY", input: 5.0, output: 20.0, cacheRead: 1.25, cacheWrite: null, official: true },
        ],
      },
      {
        key: "deepseek/deepseek-v4.1-flash-1017",
        modelId: "deepseek-v4.1-flash-1017",
        name: "DeepSeek V4.1 Flash 1017",
        publisher: "DeepSeek",
        source: "catalog",
        kind: "chat",
        inUse: false,
        context: 128000,
        maxOut: 16384,
        releaseDate: "2026-10-17",
        caps: { reasoning: false, tools: true, vision: false, cache: true },
        catalogPrice: { currency: "CNY", input: 0.6, output: 2.4, cacheRead: 0.12, cacheWrite: null, reasoning: null },
        policy: { mode: "catalog", distributor: "DeepSeek 官方", currency: "CNY", input: 0.6, output: 2.4, cacheRead: 0.12, cacheWrite: null, reasoning: null, perReq: null },
        providers: [],
        offers: [
          { distributor: "DeepSeek 官方", modelId: "deepseek-v4.1-flash-1017", currency: "CNY", input: 0.6, output: 2.4, cacheRead: 0.12, cacheWrite: null, official: true },
        ],
      },
    ];
  }

  function seedUnlistedModels() {
    return [
      {
        key: "unlisted::relay-acme-dev::gemini-4-neon",
        providerId: "relay-acme-dev",
        providerName: "relay.acme.dev",
        modelId: "gemini-4-neon",
        relay: { mult: 0.5, currency: "CNY" },
        manualPrice: null,
        suggestedKey: "google/gemini-4-argon",
      },
      {
        key: "unlisted::relay-acme-dev::deepseek-v4-exp",
        providerId: "relay-acme-dev",
        providerName: "relay.acme.dev",
        modelId: "deepseek-v4-exp",
        relay: { mult: 0.5, currency: "CNY" },
        manualPrice: { mode: "custom", currency: "CNY", input: 1.2, output: 4.8, cacheRead: 0.3, cacheWrite: null },
        suggestedKey: "deepseek/deepseek-v4.1-flash-1017",
      },
      {
        key: "unlisted::relay-acme-dev::custom/gpt-6-luna-preview",
        providerId: "relay-acme-dev",
        providerName: "relay.acme.dev",
        modelId: "custom/gpt-6-luna-preview",
        relay: { mult: 0.5, currency: "CNY" },
        manualPrice: null,
        suggestedKey: "openai/gpt-6.2",
      },
    ];
  }

  // ── Formatting Helpers ────────────────────────────────────────────────────
  function fmtCtx(n) {
    if (!n) return "—";
    if (n >= 1000000) return `${+(n / 1000000).toFixed(1)}M`;
    if (n >= 1000 && n % 1000 === 0) return `${n / 1000}K`;
    if (n >= 1024 && n % 1024 === 0) return `${n / 1024}K`;
    if (n >= 1000) return `${Math.round(n / 1000)}K`;
    return String(n);
  }
  function fmtAmt(v, curr) {
    if (v === null || v === undefined || v === "") return "—";
    const num = Number(v);
    if (!Number.isFinite(num)) return "—";
    const sym = SYM[curr] || "$";
    if (num === 0) return `${sym}0.00`;
    if (num < 0.01) return `${sym}${num.toFixed(4)}`;
    return `${sym}${num.toFixed(2)}`;
  }
  function fmtPair(p, lang) {
    if (!p) return "—";
    if (p.mode === "per_req" && p.perReq != null) {
      return `${fmtAmt(p.perReq, p.currency)}${lang === "en" ? " / req" : " / 次"}`;
    }
    if (p.input == null && p.output == null) return "—";
    return `${fmtAmt(p.input, p.currency)} / ${fmtAmt(p.output, p.currency)}`;
  }
  function fmtCache(p) {
    if (!p || (p.cacheRead == null && p.cacheWrite == null)) return "";
    return `${fmtAmt(p.cacheRead, p.currency)} / ${fmtAmt(p.cacheWrite, p.currency)}`;
  }
  function effectivePolicyPrice(m) {
    if (m.policy.mode === "catalog") return m.catalogPrice;
    if (m.policy.mode === "distributor") {
      const hit = m.offers.find((o) => o.distributor === m.policy.distributor) || m.offers[0];
      return hit || m.catalogPrice;
    }
    if (m.policy.mode === "per_req") return { mode: "per_req", currency: m.policy.currency, perReq: m.policy.perReq };
    return m.policy;
  }
  function effectiveProviderPrice(m, prov, lang) {
    const tr = T[lang];
    if (prov.isLocalFree) return { text: tr.priceFree, source: tr.priceFree, tone: "ok", hasOverride: false };
    if (prov.override) {
      const txt = prov.override.mode === "per_req"
        ? `${fmtAmt(prov.override.perReq, prov.override.currency)}${lang === "en" ? " / req" : " / 次"}`
        : fmtPair(prov.override, lang);
      return { text: txt, source: tr.priceOverride, tone: "accent", hasOverride: true };
    }
    const base = effectivePolicyPrice(m);
    if (!base) return { text: tr.priceUnset, source: tr.priceUnset, tone: "warn", hasOverride: false };
    if (prov.relay && base.mode !== "per_req" && base.input != null) {
      const curr = prov.relay.currency || base.currency;
      const inp = +(base.input * prov.relay.mult).toFixed(4);
      const out = base.output != null ? +(base.output * prov.relay.mult).toFixed(4) : null;
      return {
        text: `${fmtAmt(inp, curr)} / ${fmtAmt(out, curr)}`,
        source: m.policy.mode === "catalog" ? `${tr.priceCatalog} · ×${prov.relay.mult}` : `${tr.priceOverride} · ×${prov.relay.mult}`,
        tone: "",
        hasOverride: false,
      };
    }
    const src = m.policy.mode === "catalog"
      ? tr.priceCatalog
      : m.policy.mode === "distributor"
        ? `${tr.priceDistributor} (${m.policy.distributor})`
        : m.policy.mode === "per_req"
          ? tr.pricePerReq
          : tr.priceOverride;
    return { text: fmtPair(base, lang), source: src, tone: m.policy.mode === "catalog" ? "" : "accent", hasOverride: false };
  }

  // ── Controller State ──────────────────────────────────────────────────────
  const st = {
    lang: "zh",
    view: "list", // "list" | "detail" | "new"
    scope: "in_use", // "in_use" | "unpriced" | "custom" | "all"
    search: "",
    publisherFilter: "",
    priceFilter: "",
    providerFilter: "",
    selectedKey: "deepseek/deepseek-v4-pro",
    offersOpen: false,
    editingProviderId: null,
    unlistedChoice: "map", // "map" | "direct"
    unlistedDirectTab: "provider_price", // "provider_price" | "promote_custom"
    unlistedSearch: "",
    unlistedPickKey: "google/gemini-4-argon",
    unlistedClearManual: true,
    sync: {
      syncing: false,
      lastSyncZh: "2 小时前",
      lastSyncEn: "2h ago",
      auto: true,
      intervalDays: 7,
      catalogTotal: 2148,
      error: null,
      empty: false,
    },
    models: seedCatalogModels(),
    unlisted: seedUnlistedModels(),
    newDraft: {
      modelId: "",
      name: "",
      publisher: "",
      kind: "chat",
      context: "128000",
      maxOut: "16384",
      caps: { reasoning: false, tools: true, vision: false, cache: false },
      priceMode: "custom", // "none" | "custom" | "per_req"
      currency: "USD",
      input: "",
      output: "",
      cacheRead: "",
      cacheWrite: "",
      reasoning: "",
      perReq: "",
      fromUnlistedKey: null,
    },
    deleteModalKey: null,
  };

  const t = () => T[st.lang] || T.zh;

  function findCatalog(key) {
    return st.models.find((m) => m.key === key) || null;
  }
  function findUnlisted(key) {
    return st.unlisted.find((u) => u.key === key) || null;
  }

  // ── Prototype Review Bar (matches #mcp-bar) ───────────────────────────────
  const REVIEW_STATES = [
    { id: "list", zh: "列表 · 在用（默认）", en: "List · In use (default)", noteZh: "顶部一行同步状态 + 分段范围切换 + 单一搜索与简洁表格", noteEn: "One-line sync bar + scope segmented filter + single unified table" },
    { id: "empty-failed", zh: "列表 · 目录空态与同步失败", en: "List · Empty & sync failed", noteZh: "自动同步失败或目录为空时，显示报错横幅与「立即同步」引导", noteEn: "Shows sync failure banner, Sync now button, and empty-catalog guidance" },
    { id: "unpriced", zh: "列表 · 待定价", en: "List · Unpriced", noteZh: "未收录与待设价格模型统一收拢在同一表格内", noteEn: "Unlisted & unpriced models in the same single table" },
    { id: "custom", zh: "列表 · 自建", en: "List · Custom", noteZh: "用户自建目录模型列表", noteEn: "User-created custom catalog models" },
    { id: "all", zh: "列表 · 全部目录", en: "List · All catalog", noteZh: "models.dev 全量目录（2,148 条）分页浏览", noteEn: "Full models.dev catalog (2,148 models) with pagination" },
    { id: "detail-catalog", zh: "详情 · 目录模型 (DeepSeek V4 Pro)", en: "Detail · Catalog model (DeepSeek V4 Pro)", noteZh: "3 张卡片（只读规格 / 默认价格策略 / 服务商覆盖行内编辑）+ 折叠分发商报价", noteEn: "3 cards (read-only specs / default policy / inline provider override) + collapsible offers" },
    { id: "detail-custom", zh: "详情 · 自建模型 (Acme Coder 32B)", en: "Detail · Custom model (Acme Coder 32B)", noteZh: "可编辑规格与推理单价 + 删除确认弹窗", noteEn: "Editable specs & reasoning price + delete confirmation" },
    { id: "detail-unlisted", zh: "详情 · 未收录模型 (gemini-4-neon)", en: "Detail · Unlisted model (gemini-4-neon)", noteZh: "二选一卡片：目录映射（含清除旧手动价勾选）或直接设价 / 转为自建", noteEn: "Two choice cards: Catalog mapping (with clear-old-manual checkbox) or direct price / promote" },
    { id: "new", zh: "新建 · 添加自建目录模型", en: "New · Custom catalog model form", noteZh: "扁平页内表单，无滑出抽屉", noteEn: "Flat in-page form, no slide-over drawer" },
    { id: "sync-pop", zh: "浮层 · 目录自动同步设置", en: "Popover · Auto-sync settings", noteZh: "1 / 7 / 30 天间隔切换与开关浮层", noteEn: "Auto-sync switch + 1 / 7 / 30 day interval popover" },
  ];

  function currentReviewStateId() {
    if (st.view === "new") return "new";
    if (st.view === "detail") {
      if (findUnlisted(st.selectedKey)) return "detail-unlisted";
      const m = findCatalog(st.selectedKey);
      return m?.source === "custom" ? "detail-custom" : "detail-catalog";
    }
    if (st.sync.empty) return "empty-failed";
    if (st.scope === "unpriced") return "unpriced";
    if (st.scope === "custom") return "custom";
    if (st.scope === "all") return "all";
    return "list";
  }

  function ensureReviewBar() {
    let bar = byId("mp-bar");
    if (!bar) {
      bar = document.createElement("div");
      bar.id = "mp-bar";
      bar.className = "mp-bar";
      bar.hidden = true;
      const stage = byId("stage");
      if (stage?.parentElement) stage.parentElement.insertBefore(bar, stage);
    }
    const activeId = currentReviewStateId();
    const cur = REVIEW_STATES.find((r) => r.id === activeId) || REVIEW_STATES[0];
    const tr = t();
    bar.innerHTML = `
      <span class="proto-label">${esc(tr.barLabel)}</span>
      <select id="mp-state-select" aria-label="${esc(tr.barLabel)}">
        ${REVIEW_STATES.map((r) => `<option value="${r.id}"${r.id === activeId ? " selected" : ""}>${esc(st.lang === "en" ? r.en : r.zh)}</option>`).join("")}
      </select>
      <div class="proto-seg" role="group" aria-label="Language">
        <button type="button" class="${st.lang === "zh" ? "active" : ""}" data-mp-lang="zh">中文</button>
        <button type="button" class="${st.lang === "en" ? "active" : ""}" data-mp-lang="en">English</button>
      </div>
      <span class="mp-bar-note">${esc(st.lang === "en" ? cur.noteEn : cur.noteZh)}</span>`;
  }

  function syncBarsVisibility() {
    const bar = byId("mp-bar");
    const isCatalog = window.PD?.activeSettingsPage === "ai/catalog"
      && document.querySelector('section[data-module="settings"]')?.classList.contains("active");
    const frameless = byId("stage")?.classList.contains("frameless");
    if (bar) bar.hidden = !isCatalog || Boolean(frameless);
  }

  const NAV_LABELS_EN = {
    general: "General", appearance: "Appearance", editor: "Code & Editor", shortcuts: "Shortcuts",
    requests: "Request defaults", network: "Network", mock: "Mock servers", data: "Data & sync",
    "ai/agent": "Defaults", "ai/personalization": "Personalization", "ai/memory": "Project & trust",
    "ai/subagents": "Subagents & roles", "ai/tools": "Tools", "ai/permissions": "Permissions",
    "ai/mcp": "MCP servers", "ai/skills": "Skills",
    "ai/catalog": "Models & pricing", "ai/routing": "Retry & failover",
    advanced: "Advanced", about: "About",
  };
  const GROUP_LABELS_EN = {
    general: "General", workspace: "Requests & Data", agent: "Agent", ai: "Models", system: "System",
  };
  const savedNavZh = {};
  const savedGroupZh = {};

  function syncSettingsChrome() {
    const tr = t();
    const isEn = st.lang === "en";
    if (window.PD?.activeSettingsPage !== "ai/catalog") return;
    document.querySelectorAll("#set-nav-list [data-set-page]").forEach((btn) => {
      const key = btn.dataset.setPage;
      const titleEl = btn.querySelector(".list-row-title");
      if (!titleEl) return;
      if (!(key in savedNavZh)) savedNavZh[key] = titleEl.textContent;
      titleEl.textContent = isEn ? (NAV_LABELS_EN[key] || savedNavZh[key]) : savedNavZh[key];
    });
    document.querySelectorAll("#set-nav-list [data-set-group]").forEach((grp) => {
      const key = grp.dataset.setGroup;
      const sp = grp.querySelector("span");
      if (!sp) return;
      if (!(key in savedGroupZh)) savedGroupZh[key] = sp.textContent;
      sp.textContent = isEn ? (GROUP_LABELS_EN[key] || savedGroupZh[key]) : savedGroupZh[key];
    });
    const crumbGroup = byId("set-crumb-group");
    const crumbPage = byId("set-crumb-page");
    if (crumbGroup) {
      crumbGroup.hidden = false;
      crumbGroup.textContent = `${tr.groupModels} ›`;
    }
    if (crumbPage) {
      if (st.view === "new") {
        crumbPage.textContent = `${tr.pageTitle} › ${tr.newTitle}`;
      } else if (st.view === "detail") {
        const m = findCatalog(st.selectedKey);
        const u = findUnlisted(st.selectedKey);
        const tail = m ? m.name : (u ? u.modelId : "");
        crumbPage.textContent = tail ? `${tr.pageTitle} › ${tail}` : tr.pageTitle;
      } else {
        crumbPage.textContent = tr.pageTitle;
      }
    }
    const searchInp = document.querySelector('.module-view[data-module="settings"] .pane-search input');
    if (searchInp) searchInp.placeholder = isEn ? "Search settings…" : "搜索设置…";
  }

  // ── Render: List Route ────────────────────────────────────────────────────
  function getFilteredRows() {
    const q = st.search.trim().toLowerCase();
    const rows = [];

    if (st.sync.empty) return rows;

    if (st.scope === "unpriced") {
      st.unlisted.forEach((u) => {
        if (st.providerFilter && u.providerName !== st.providerFilter) return;
        if (q && !`${u.modelId} ${u.providerName}`.toLowerCase().includes(q)) return;
        rows.push({ kind: "unlisted", item: u });
      });
      return rows;
    }

    st.models.forEach((m) => {
      if (st.scope === "in_use" && !m.inUse) return;
      if (st.scope === "custom" && m.source !== "custom") return;
      if (st.publisherFilter && m.publisher !== st.publisherFilter) return;
      if (st.priceFilter) {
        const hasOv = m.policy.mode !== "catalog" || m.providers.some((p) => p.override);
        if (st.priceFilter === "catalog" && hasOv) return;
        if (st.priceFilter === "override" && !hasOv) return;
        if (st.priceFilter === "unpriced" && effectivePolicyPrice(m)) return;
      }
      if (q && !`${m.name} ${m.modelId} ${m.key} ${m.publisher}`.toLowerCase().includes(q)) return;
      rows.push({ kind: "catalog", item: m });
    });

    // Surface unpriced/unlisted active provider models at the bottom of "In use" too
    if (st.scope === "in_use" && !st.publisherFilter && (!st.priceFilter || st.priceFilter === "unpriced")) {
      st.unlisted.forEach((u) => {
        if (q && !`${u.modelId} ${u.providerName}`.toLowerCase().includes(q)) return;
        rows.push({ kind: "unlisted", item: u });
      });
    }
    return rows;
  }

  function renderCapsHtml(caps, tr) {
    const out = [];
    if (caps.reasoning) out.push(`<span class="mp-cap-chip">${esc(tr.capReasoning)}</span>`);
    if (caps.tools) out.push(`<span class="mp-cap-chip">${esc(tr.capTools)}</span>`);
    if (caps.vision) out.push(`<span class="mp-cap-chip">${esc(tr.capVision)}</span>`);
    return out.join("");
  }

  function renderListView() {
    const tr = t();
    const inUseCount = st.sync.empty ? 0 : st.models.filter((m) => m.inUse).length + st.unlisted.length;
    const unpricedCount = st.sync.empty ? 0 : st.unlisted.filter((u) => !u.manualPrice).length;
    const unlistedTotal = st.sync.empty ? 0 : st.unlisted.length;
    const customCount = st.sync.empty ? 0 : st.models.filter((m) => m.source === "custom").length;
    const rows = getFilteredRows();

    const syncLabel = st.sync.auto ? tr.syncAutoOn(st.sync.intervalDays) : tr.syncAutoOff;
    const lastSyncText = st.sync.empty ? tr.syncNotSynced : (st.lang === "en" ? st.sync.lastSyncEn : st.sync.lastSyncZh);
    const dotCls = st.sync.syncing ? "dot dot-run" : st.sync.error ? "dot dot-warn" : st.sync.empty ? "dot dot-idle" : "dot dot-ok";

    const filterPills = st.scope === "unpriced"
      ? `<button type="button" id="mp-filter-prov-btn" class="select-pill" data-mp-filter-pop="provider">${esc(st.providerFilter || tr.allProviders)} ▾</button>`
      : st.scope === "custom"
        ? ""
        : `<button type="button" id="mp-filter-pub-btn" class="select-pill" data-mp-filter-pop="publisher">${esc(st.publisherFilter || tr.allPublishers)} ▾</button>
           <button type="button" id="mp-filter-price-btn" class="select-pill" data-mp-filter-pop="price">${esc(
             st.priceFilter === "catalog" ? tr.priceCatalog
               : st.priceFilter === "override" ? tr.priceOverride
                 : st.priceFilter === "unpriced" ? tr.priceUnset
                   : tr.allPrices
           )} ▾</button>`;

    const hasFilter = Boolean(st.search.trim() || st.publisherFilter || st.priceFilter || st.providerFilter);
    const syncErrorText = st.sync.error ? (st.sync.error === "syncErrFailed" ? tr.syncErrFailed : st.sync.error) : null;
    const emptySub = syncErrorText ? `${syncErrorText} — ${tr.emptyCatalogSub}` : tr.emptyCatalogSub;
    const bodyRows = rows.length === 0
      ? (st.sync.empty && !hasFilter
          ? `<tr><td colspan="5"><div class="mp-empty"><strong>${esc(tr.emptyCatalogTitle)}</strong><span>${esc(emptySub)}</span><button type="button" class="btn btn-sm" data-mp-sync-now="1">${esc(tr.btnSyncNow)}</button></div></td></tr>`
          : `<tr><td colspan="5"><div class="mp-empty"><span>${esc(tr.emptyList)}</span><button type="button" class="btn btn-sm" data-mp-clear-filters="1">${esc(tr.btnClearFilters)}</button></div></td></tr>`)
      : rows.map((entry) => {
          if (entry.kind === "unlisted") {
            const u = entry.item;
            const hasManual = Boolean(u.manualPrice);
            const priceCell = hasManual
              ? `<div class="mp-price-main">${esc(fmtPair(u.manualPrice, st.lang))}</div>`
              : `<span class="mono text-faint">—</span>`;
            const srcBadge = hasManual
              ? `<span class="tag tag-accent">${esc(tr.priceOverride)}</span>`
              : `<span class="tag tag-warn">${esc(tr.priceUnset)}</span>`;
            return `
              <tr class="mp-row-link" data-mp-open="${esc(u.key)}">
                <td>
                  <div class="mp-model-cell">
                    <div class="mp-model-top">
                      <span class="mp-model-name mono">${esc(u.modelId)}</span>
                      <span class="tag tag-warn" style="height:17px">${esc(tr.badgeUnlisted)}</span>
                      <span class="mp-model-pub">${esc(u.providerName)}</span>
                    </div>
                  </div>
                </td>
                <td class="mono text-faint">—</td>
                <td class="num">${priceCell}</td>
                <td class="num">${srcBadge}</td>
                <td class="num" style="width:28px"><span class="mp-chevron">›</span></td>
              </tr>`;
          }

          const m = entry.item;
          const eff = effectivePolicyPrice(m);
          const isFree = m.providers.length > 0 && m.providers.every((p) => p.isLocalFree);
          const ovCount = m.providers.filter((p) => p.override).length;
          const cacheTxt = fmtCache(eff);
          const priceHtml = isFree
            ? `<span class="mono text-muted">${fmtAmt(0, "USD")}</span>`
            : eff
              ? `<div class="mp-price-main">${esc(fmtPair(eff, st.lang))}</div>${cacheTxt ? `<div class="mp-price-sub">${esc(tr.capCache)} ${esc(cacheTxt)}</div>` : ""}`
              : `<span class="mono text-faint">—</span>`;

          const srcTag = isFree
            ? `<span class="tag tag-ok">${esc(tr.priceFree)}</span>`
            : m.policy.mode === "catalog"
              ? `<span class="tag">${esc(tr.priceCatalog)}</span>`
              : m.policy.mode === "distributor"
                ? `<span class="tag tag-accent">${esc(m.policy.distributor)}</span>`
                : m.policy.mode === "per_req"
                  ? `<span class="tag tag-accent">${esc(tr.pricePerReq)}</span>`
                  : `<span class="tag tag-accent">${esc(tr.priceOverride)}</span>`;

          return `
            <tr class="mp-row-link" data-mp-open="${esc(m.key)}">
              <td>
                <div class="mp-model-cell">
                  <div class="mp-model-top">
                    <span class="mp-model-name">${esc(m.name)}</span>
                    <span class="mp-model-pub">${esc(m.publisher)}</span>
                    ${m.source === "custom" ? `<span class="tag" style="height:17px">${esc(tr.badgeCustom)}</span>` : ""}
                    ${st.scope === "all" && m.inUse ? `<span class="tag tag-ok" style="height:17px">${esc(tr.badgeInUse)}</span>` : ""}
                    ${ovCount > 0 ? `<span class="tag tag-warn" style="height:17px">${esc(tr.badgeOverrides(ovCount))}</span>` : ""}
                  </div>
                  <div class="mp-model-meta">
                    <span class="mp-model-id">${esc(m.modelId)}</span>
                    ${renderCapsHtml(m.caps, tr)}
                  </div>
                </div>
              </td>
              <td class="mono">${esc(fmtCtx(m.context))} / ${esc(fmtCtx(m.maxOut))}</td>
              <td class="num">${priceHtml}</td>
              <td class="num">${srcTag}</td>
              <td class="num" style="width:28px"><span class="mp-chevron">›</span></td>
            </tr>`;
        }).join("");

    const totalForPg = st.scope === "all" && !st.search && !st.publisherFilter && !st.priceFilter
      ? st.sync.catalogTotal
      : rows.length;
    const totalPages = Math.max(1, Math.ceil(totalForPg / 50));
    const shownEnd = Math.min(totalForPg, 50);
    const pgSummary = st.lang === "en"
      ? (totalForPg ? `Showing 1–${shownEnd} of ${totalForPg.toLocaleString()}` : "0 models")
      : (totalForPg ? `显示第 1–${shownEnd} 条，共 ${totalForPg.toLocaleString()} 条` : "共 0 条");

    return `
      <div class="mp-page">
        <div class="mp-head">
          <div class="mp-head-left">
            <div class="mp-title-row">
              <h2 class="mp-title">${esc(tr.pageTitle)}</h2>
            </div>
            <p class="mp-subtitle">${esc(tr.pageSub)}</p>
          </div>
          <div class="mp-head-right">
            <button type="button" class="btn btn-sm btn-primary" data-mp-nav="new">${esc(tr.btnAddCustom)}</button>
          </div>
        </div>

        <div class="mp-sync-bar">
          <div class="mp-sync-left">
            <span class="${dotCls}"></span>
            <span class="mp-sync-src">${esc(tr.syncSource)}</span>
            <span class="mp-sync-sep">·</span>
            <span>${st.sync.empty ? esc(lastSyncText) : (st.lang === "en" ? `Last synced ${esc(lastSyncText)}` : `上次同步 ${esc(lastSyncText)}`)}</span>
            ${st.sync.empty ? "" : `<span class="mp-sync-sep">·</span><span class="mp-sync-counts">${esc(tr.syncSummary(st.sync.catalogTotal, customCount, unpricedCount))}</span>`}
          </div>
          <div class="mp-sync-right">
            <button type="button" id="mp-sync-pop-btn" class="select-pill" data-mp-sync-pop="1">${esc(syncLabel)}</button>
            <button type="button" class="btn btn-sm" data-mp-sync-now="1" ${st.sync.syncing ? "disabled" : ""}>${esc(st.sync.syncing ? tr.btnSyncing : tr.btnSyncNow)}</button>
          </div>
        </div>
        ${syncErrorText ? `<div class="alert-bar warn"><span class="dot dot-warn"></span><span class="flex-1">${esc(syncErrorText)}</span><button type="button" class="btn btn-sm btn-ghost" data-mp-sync-now="1">${esc(tr.btnSyncNow)}</button></div>` : ""}

        <div class="mp-toolbar">
          <div class="mp-scope-seg" role="tablist" aria-label="Scope">
            <button type="button" role="tab" class="mp-scope-btn${st.scope === "in_use" ? " active" : ""}" data-mp-scope="in_use">
              <span>${esc(tr.scopeInUse)}</span><span class="mp-scope-cnt">${inUseCount}</span>
            </button>
            <button type="button" role="tab" class="mp-scope-btn${st.scope === "unpriced" ? " active" : ""}" data-mp-scope="unpriced">
              <span>${esc(tr.scopeUnpriced)}</span><span class="mp-scope-cnt${unpricedCount > 0 ? " warn" : ""}">${unlistedTotal}</span>
            </button>
            <button type="button" role="tab" class="mp-scope-btn${st.scope === "custom" ? " active" : ""}" data-mp-scope="custom">
              <span>${esc(tr.scopeCustom)}</span><span class="mp-scope-cnt">${customCount}</span>
            </button>
            <button type="button" role="tab" class="mp-scope-btn${st.scope === "all" ? " active" : ""}" data-mp-scope="all">
              <span>${esc(tr.scopeAll)}</span><span class="mp-scope-cnt">${st.sync.catalogTotal.toLocaleString()}</span>
            </button>
          </div>
          <div class="mp-filter-right">
            <div class="input-box sm sunken mp-search-box">
              <input id="mp-search-input" value="${esc(st.search)}" placeholder="${esc(st.scope === "unpriced" ? tr.searchUnpricedPh : tr.searchPh)}" />
            </div>
            ${filterPills}
          </div>
        </div>

        <div class="mp-card">
          <table class="mp-table">
            <thead>
              <tr>
                <th>${esc(tr.colModel)}</th>
                <th style="width:136px">${esc(tr.colContext)}</th>
                <th class="num" style="width:170px">${esc(tr.colPrice)}</th>
                <th class="num" style="width:120px">${esc(tr.colSource)}</th>
                <th style="width:28px"></th>
              </tr>
            </thead>
            <tbody>${bodyRows}</tbody>
          </table>
          <div class="pg-bar" data-pg-bar="mp-models" data-pg-total="${totalForPg}" data-pg-size="50" data-pg-page="1">
            <span class="pg-summary">${esc(pgSummary)}</span>
            <div class="pg-controls">
              <div class="pg-sizes">
                <button type="button" class="active" data-pg-size="50">50/${st.lang === "en" ? "pg" : "页"}</button>
                <button type="button" data-pg-size="100">100/${st.lang === "en" ? "pg" : "页"}</button>
                <button type="button" data-pg-size="200">200/${st.lang === "en" ? "pg" : "页"}</button>
              </div>
              <div class="pg-nav">
                <button type="button" disabled data-pg-btn="first">«</button>
                <button type="button" disabled data-pg-btn="prev">‹</button>
                <span class="pg-page-num">1 / ${totalPages}</span>
                <button type="button" ${totalPages <= 1 ? "disabled" : ""} data-pg-btn="next">›</button>
                <button type="button" ${totalPages <= 1 ? "disabled" : ""} data-pg-btn="last">»</button>
              </div>
            </div>
          </div>
        </div>

        <p class="fs-xs text-faint" style="padding:0 2px">${esc(tr.footnote)}</p>
      </div>`;
  }

  // ── Render: Catalog / Custom Model Detail Route (3 Cards + Offers) ────────
  function renderCatalogDetailView(m) {
    const tr = t();
    const isCustom = m.source === "custom";
    const kindLabel = m.kind === "embedding" ? tr.kindEmbed : m.kind === "image" ? tr.kindImage : tr.kindChat;

    // Card 1: Specs & Capabilities
    const card1Body = isCustom
      ? `
        <div class="mp-form-grid-4">
          <div class="field-col"><span class="field-label">${esc(tr.lblPublisher)}</span><div class="input-box"><input id="mp-ed-pub" value="${esc(m.publisher)}" readonly disabled /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblModelId)}</span><div class="input-box"><input id="mp-ed-id" class="mono" value="${esc(m.modelId)}" readonly disabled /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblDisplayName)}</span><div class="input-box"><input id="mp-ed-name" value="${esc(m.name)}" /></div></div>
          <div class="field-col">
            <span class="field-label">${esc(tr.lblKind)}</span>
            <select id="mp-ed-kind" class="mcp-select">
              <option value="chat"${m.kind === "chat" ? " selected" : ""}>${esc(tr.kindChat)}</option>
              <option value="embedding"${m.kind === "embedding" ? " selected" : ""}>${esc(tr.kindEmbed)}</option>
              <option value="image"${m.kind === "image" ? " selected" : ""}>${esc(tr.kindImage)}</option>
            </select>
          </div>
        </div>
        <div class="mp-form-grid-2">
          <div class="field-col"><span class="field-label">${esc(tr.lblContext)} (tokens)</span><div class="input-box"><input id="mp-ed-ctx" class="mono" value="${esc(m.context || "")}" /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblMaxOut)} (tokens)</span><div class="input-box"><input id="mp-ed-out" class="mono" value="${esc(m.maxOut || "")}" /></div></div>
        </div>
        <div class="row-between" style="flex-wrap:wrap;gap:10px">
          <div class="mp-cap-checks">
            <span class="field-label" style="margin-right:4px">${esc(tr.lblCaps)}:</span>
            <label class="mp-check-lbl"><input type="checkbox" id="mp-ed-cap-reasoning"${m.caps.reasoning ? " checked" : ""} />${esc(tr.capReasoning)}</label>
            <label class="mp-check-lbl"><input type="checkbox" id="mp-ed-cap-tools"${m.caps.tools ? " checked" : ""} />${esc(tr.capTools)}</label>
            <label class="mp-check-lbl"><input type="checkbox" id="mp-ed-cap-vision"${m.caps.vision ? " checked" : ""} />${esc(tr.capVision)}</label>
            <label class="mp-check-lbl"><input type="checkbox" id="mp-ed-cap-cache"${m.caps.cache ? " checked" : ""} />${esc(tr.capCache)}</label>
          </div>
          <button type="button" class="btn btn-sm btn-primary" data-mp-save-specs="1">${esc(tr.btnSaveSpecs)}</button>
        </div>`
      : `
        <div class="mp-spec-grid">
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblPublisher)}</span><span class="mp-spec-val">${esc(m.publisher)}</span></div>
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblModelId)}</span><span class="mp-spec-val mono">${esc(m.modelId)}</span></div>
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblKind)}</span><span class="mp-spec-val">${esc(kindLabel)}</span></div>
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblRelease)}</span><span class="mp-spec-val mono">${esc(m.releaseDate || "—")}</span></div>
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblContext)}</span><span class="mp-spec-val mono">${esc(fmtCtx(m.context))} (${m.context ? m.context.toLocaleString() : "—"})</span></div>
          <div class="mp-spec-item"><span class="mp-spec-lbl">${esc(tr.lblMaxOut)}</span><span class="mp-spec-val mono">${esc(fmtCtx(m.maxOut))} (${m.maxOut ? m.maxOut.toLocaleString() : "—"})</span></div>
          <div class="mp-spec-item" style="grid-column:span 2">
            <span class="mp-spec-lbl">${esc(tr.lblCaps)}</span>
            <div class="row-wrap" style="gap:5px;padding-top:2px">
              ${m.caps.reasoning ? `<span class="tag tag-accent">${esc(tr.capReasoning)}</span>` : ""}
              ${m.caps.tools ? `<span class="tag tag-accent">${esc(tr.capTools)}</span>` : ""}
              ${m.caps.vision ? `<span class="tag tag-accent">${esc(tr.capVision)}</span>` : ""}
              ${m.caps.cache ? `<span class="tag">${esc(tr.capCache)}</span>` : ""}
            </div>
          </div>
        </div>`;

    // Card 2: Default Pricing Policy
    const mode = m.policy.mode;
    const modeButtons = [
      !isCustom ? ["catalog", tr.modeCatalog] : null,
      m.offers.length > 0 ? ["distributor", tr.modeDistributor] : null,
      ["custom", tr.modeCustom],
      ["per_req", tr.modePerReq],
    ].filter(Boolean);

    let policyFields = "";
    if (mode === "catalog") {
      policyFields = `
        <div class="mp-policy-summary">
          <span>${esc(tr.policyCatalogDesc(fmtPair(m.catalogPrice, st.lang)))}</span>
          ${fmtCache(m.catalogPrice) ? `<span class="mono text-muted">${esc(tr.capCache)} ${esc(fmtCache(m.catalogPrice))}</span>` : ""}
        </div>`;
    } else if (mode === "distributor") {
      const selOffer = m.offers.find((o) => o.distributor === m.policy.distributor) || m.offers[0];
      policyFields = `
        <div class="mp-policy-summary">
          <span>${esc(tr.policyDistDesc(selOffer?.distributor || "—", fmtPair(selOffer, st.lang)))}</span>
          <button type="button" class="btn btn-sm btn-ghost" data-mp-toggle-offers="open">${esc(tr.offersTitle(m.offers.length))} ▾</button>
        </div>`;
    } else if (mode === "per_req") {
      policyFields = `
        <div class="mp-form-grid-3">
          <div class="field-col">
            <span class="field-label">${esc(tr.lblCurrency)}</span>
            <select id="mp-pol-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${m.policy.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
          </div>
          <div class="field-col">
            <span class="field-label">${esc(tr.lblPerReqPrice)}</span>
            <div class="input-box"><input id="mp-pol-per-req" class="mono" value="${esc(m.policy.perReq ?? "")}" placeholder="0.0005" /></div>
          </div>
        </div>
        <div class="row-center" style="justify-content:flex-end;gap:8px">
          ${!isCustom ? `<button type="button" class="btn btn-sm btn-ghost" data-mp-policy-mode="catalog">${esc(tr.btnResetCatalog)}</button>` : ""}
          <button type="button" class="btn btn-sm btn-primary" data-mp-save-policy="1">${esc(tr.btnSavePolicy)}</button>
        </div>`;
    } else {
      policyFields = `
        <div class="mp-form-grid-4">
          <div class="field-col">
            <span class="field-label">${esc(tr.lblCurrency)}</span>
            <select id="mp-pol-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${m.policy.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
          </div>
          <div class="field-col"><span class="field-label">${esc(tr.lblInputPrice)}</span><div class="input-box"><input id="mp-pol-inp" class="mono" value="${esc(m.policy.input ?? "")}" placeholder="2.00" /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblOutputPrice)}</span><div class="input-box"><input id="mp-pol-out" class="mono" value="${esc(m.policy.output ?? "")}" placeholder="8.00" /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblReasoningPrice)}</span><div class="input-box"><input id="mp-pol-reason" class="mono" value="${esc(m.policy.reasoning ?? "")}" placeholder="—" /></div></div>
        </div>
        <div class="mp-form-grid-2">
          <div class="field-col"><span class="field-label">${esc(tr.lblCacheRead)}</span><div class="input-box"><input id="mp-pol-cr" class="mono" value="${esc(m.policy.cacheRead ?? "")}" placeholder="—" /></div></div>
          <div class="field-col"><span class="field-label">${esc(tr.lblCacheWrite)}</span><div class="input-box"><input id="mp-pol-cw" class="mono" value="${esc(m.policy.cacheWrite ?? "")}" placeholder="—" /></div></div>
        </div>
        <div class="row-center" style="justify-content:flex-end;gap:8px">
          ${!isCustom ? `<button type="button" class="btn btn-sm btn-ghost" data-mp-policy-mode="catalog">${esc(tr.btnResetCatalog)}</button>` : ""}
          <button type="button" class="btn btn-sm btn-primary" data-mp-save-policy="1">${esc(tr.btnSavePolicy)}</button>
        </div>`;
    }

    // Card 3: Provider Effective Prices & Overrides
    const provBlocks = m.providers.length === 0
      ? `<div class="mp-empty" style="padding:22px 16px">${esc(tr.cardProvidersEmpty)}</div>`
      : `<div class="mp-prov-list">${m.providers.map((p) => {
          const eff = effectiveProviderPrice(m, p, st.lang);
          const isEd = st.editingProviderId === p.providerId;
          const ovVal = p.override || { mode: "custom", currency: m.policy.currency || "USD", input: "", output: "", cacheRead: "", cacheWrite: "", perReq: "" };
          return `
            <div class="mp-prov-block">
              <div class="mp-prov-row">
                <div class="mp-prov-info">
                  <div class="mp-prov-name-line">
                    <b class="text-ink1" style="font-size:13px">${esc(p.providerName)}</b>
                    <span class="mono fs-2xs text-muted">${esc(p.upstreamId)}</span>
                    ${p.mappedFrom ? `<span class="tag" style="height:18px">${esc(tr.mappedFrom(p.mappedFrom))}</span>` : ""}
                    ${p.relay ? `<span class="tag" style="height:18px">${esc(tr.relayPill(p.relay.mult, p.relay.currency))}</span>` : ""}
                  </div>
                  <span class="fs-2xs text-muted">${esc(tr.lblEffective)} · ${esc(eff.source)}</span>
                </div>
                <div class="mp-prov-price-col">
                  <span class="mono fw-600" style="font-size:13px;color:var(--ink-1)">${esc(eff.text)}</span>
                  <span class="tag${eff.tone ? ` tag-${eff.tone}` : ""}">${esc(eff.source)}</span>
                  ${!p.isLocalFree ? `
                    <button type="button" class="btn btn-sm" data-mp-edit-prov="${esc(p.providerId)}">${esc(eff.hasOverride ? tr.btnEditOverride : tr.btnOverride)}</button>
                    ${eff.hasOverride ? `<button type="button" class="btn btn-sm btn-ghost" data-mp-clear-prov="${esc(p.providerId)}">${esc(tr.btnClearOverride)}</button>` : ""}
                  ` : ""}
                </div>
              </div>
              ${isEd ? `
                <div class="mp-inline-editor">
                  <div class="row-between" style="flex-wrap:wrap;gap:8px">
                    <span class="fs-xs fw-600 text-ink1">${esc(p.providerName)} · ${esc(tr.priceOverride)}</span>
                    <div class="seg">
                      <button type="button" class="${ovVal.mode !== "per_req" ? "active" : ""}" data-mp-prov-mode="custom">${esc(tr.modeCustom)}</button>
                      <button type="button" class="${ovVal.mode === "per_req" ? "active" : ""}" data-mp-prov-mode="per_req">${esc(tr.modePerReq)}</button>
                    </div>
                  </div>
                  <div class="mp-form-grid-4">
                    <div class="field-col">
                      <span class="field-label">${esc(tr.lblCurrency)}</span>
                      <select id="mp-po-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${ovVal.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
                    </div>
                    ${ovVal.mode === "per_req" ? `
                      <div class="field-col"><span class="field-label">${esc(tr.lblPerReqPrice)}</span><div class="input-box"><input id="mp-po-req" class="mono" value="${esc(ovVal.perReq ?? "")}" placeholder="0.001" /></div></div>
                    ` : `
                      <div class="field-col"><span class="field-label">${esc(tr.lblInputPrice)}</span><div class="input-box"><input id="mp-po-inp" class="mono" value="${esc(ovVal.input ?? "")}" placeholder="1.00" /></div></div>
                      <div class="field-col"><span class="field-label">${esc(tr.lblOutputPrice)}</span><div class="input-box"><input id="mp-po-out" class="mono" value="${esc(ovVal.output ?? "")}" placeholder="4.00" /></div></div>
                      <div class="field-col"><span class="field-label">${esc(tr.lblCacheRead)}</span><div class="input-box"><input id="mp-po-cr" class="mono" value="${esc(ovVal.cacheRead ?? "")}" placeholder="—" /></div></div>
                    `}
                  </div>
                  <div class="row-center" style="justify-content:flex-end;gap:8px">
                    <button type="button" class="btn btn-sm btn-ghost" data-mp-cancel-prov="1">${esc(tr.btnCancel)}</button>
                    <button type="button" class="btn btn-sm btn-primary" data-mp-save-prov="${esc(p.providerId)}">${esc(tr.btnSaveOverride)}</button>
                  </div>
                </div>` : ""}
            </div>`;
        }).join("")}</div>`;

    // Collapsible Distributor Offers
    const offersSection = m.offers.length > 0
      ? `
        <div class="mp-card">
          <button type="button" class="mp-disclosure-head" data-mp-toggle-offers="toggle" aria-expanded="${st.offersOpen}">
            <span>${st.offersOpen ? "▾" : "▸"} ${esc(tr.offersTitle(m.offers.length))}</span>
            <span class="fs-2xs text-muted">${st.lang === "en" ? "Compare distributor pricing" : "展开查看各分发商参考价"}</span>
          </button>
          ${st.offersOpen ? `
            <div class="mp-disclosure-body">
              <table class="mp-table">
                <thead>
                  <tr>
                    <th>${esc(tr.offersColDist)}</th>
                    <th>${esc(tr.offersColModelId)}</th>
                    <th class="num">${esc(tr.offersColPrice)}</th>
                    <th class="num">${esc(tr.offersColCache)}</th>
                    <th class="num" style="width:92px"></th>
                  </tr>
                </thead>
                <tbody>
                  ${m.offers.map((o) => {
                    const isPicked = m.policy.mode === "distributor" && m.policy.distributor === o.distributor;
                    return `
                      <tr>
                        <td><b>${esc(o.distributor)}</b> ${o.official ? `<span class="tag" style="height:17px">${st.lang === "en" ? "Official" : "官方"}</span>` : ""}</td>
                        <td class="mono text-muted">${esc(o.modelId)}</td>
                        <td class="num mono">${esc(fmtPair(o, st.lang))}</td>
                        <td class="num mono text-muted">${esc(fmtCache(o) || "—")}</td>
                        <td class="num">
                          ${isPicked
                            ? `<span class="tag tag-accent">${esc(tr.offerSelected)}</span>`
                            : `<button type="button" class="btn btn-sm" data-mp-use-offer="${esc(o.distributor)}">${esc(tr.btnUseOffer)}</button>`}
                        </td>
                      </tr>`;
                  }).join("")}
                </tbody>
              </table>
            </div>` : ""}
        </div>`
      : "";

    return `
      <div class="mp-page">
        <div class="mp-head">
          <div class="mp-head-left">
            <button type="button" class="mp-back-btn" data-mp-nav="list">‹ ${esc(tr.btnBack)}</button>
            <div class="mp-title-row">
              <h2 class="mp-title">${esc(m.name)}</h2>
              <span class="tag">${esc(m.publisher)}</span>
              <span class="tag${isCustom ? " tag-accent" : ""}">${esc(isCustom ? tr.badgeCustom : tr.syncSource)}</span>
            </div>
            <p class="mp-subtitle mono">${esc(m.key)}</p>
          </div>
          <div class="mp-head-right">
            ${isCustom ? `<button type="button" class="btn btn-sm btn-danger" data-mp-delete-ask="${esc(m.key)}">${esc(tr.btnDeleteModel)}</button>` : ""}
          </div>
        </div>

        <!-- Card 1: Specs & Capabilities -->
        <div class="mp-card">
          <div class="mp-card-head">
            <span class="mp-card-title">${esc(tr.cardSpecsTitle)}</span>
            <span class="mp-card-sub">${esc(isCustom ? tr.cardSpecsCustomNote : tr.cardSpecsReadonlyNote)}</span>
          </div>
          <div class="mp-card-body">${card1Body}</div>
        </div>

        <!-- Card 2: Default Pricing Policy -->
        <div class="mp-card">
          <div class="mp-card-head">
            <span class="mp-card-title">${esc(tr.cardPolicyTitle)}</span>
            <span class="mp-card-sub">${esc(tr.cardPolicySub)}</span>
          </div>
          <div class="mp-card-body">
            <div class="mp-policy-bar">
              <div class="seg">
                ${modeButtons.map(([id, lbl]) => `<button type="button" class="${mode === id ? "active" : ""}" data-mp-policy-mode="${id}">${esc(lbl)}</button>`).join("")}
              </div>
            </div>
            ${policyFields}
          </div>
        </div>

        <!-- Card 3: Provider Effective Prices & Overrides -->
        <div class="mp-card">
          <div class="mp-card-head">
            <span class="mp-card-title">${esc(tr.cardProvidersTitle)}</span>
            <span class="mp-card-sub">${esc(tr.cardProvidersSub)}</span>
          </div>
          ${provBlocks}
        </div>

        ${offersSection}
      </div>`;
  }

  // ── Render: Unlisted Provider Model Detail Route (Two Choice Cards) ───────
  function renderUnlistedDetailView(u) {
    const tr = t();
    const q = st.unlistedSearch.trim().toLowerCase();
    const rawCandidates = st.models.filter((m) =>
      !q || `${m.name} ${m.key} ${m.modelId} ${m.publisher}`.toLowerCase().includes(q)
    );
    const chosenKey = st.unlistedPickKey || u.suggestedKey || (rawCandidates[0]?.key || "");
    const candidates = [...rawCandidates].sort((a, b) => {
      const sa = a.key === chosenKey ? 0 : a.key === u.suggestedKey ? 1 : 2;
      const sb = b.key === chosenKey ? 0 : b.key === u.suggestedKey ? 1 : 2;
      return sa - sb;
    });
    const mp = u.manualPrice || { mode: "custom", currency: u.relay?.currency || "CNY", input: "", output: "", cacheRead: "", cacheWrite: "", perReq: "" };

    return `
      <div class="mp-page">
        <div class="mp-head">
          <div class="mp-head-left">
            <button type="button" class="mp-back-btn" data-mp-nav="list">‹ ${esc(tr.btnBack)}</button>
            <div class="mp-title-row">
              <h2 class="mp-title mono">${esc(u.modelId)}</h2>
              <span class="tag tag-warn">${esc(tr.badgeUnlisted)} · ${esc(u.providerName)}</span>
              ${u.manualPrice
                ? `<span class="tag tag-accent">${esc(tr.priceOverride)} · ${esc(fmtPair(u.manualPrice, st.lang))}</span>`
                : `<span class="tag tag-warn">${esc(tr.priceUnset)}</span>`}
            </div>
            <p class="mp-subtitle">${esc(tr.unlistedSub(u.providerName))}</p>
          </div>
        </div>

        <div class="mp-choice-stack">
          <!-- Choice Card 1: Catalog Mapping -->
          <div class="mp-choice-card${st.unlistedChoice === "map" ? " is-selected" : ""}">
            <div class="mp-choice-head" data-mp-unlisted-choice="map">
              <div class="row-center" style="gap:10px">
                <span class="mp-choice-radio"></span>
                <div class="col-stack-sm" style="gap:2px">
                  <b class="text-ink1" style="font-size:13.5px">${esc(tr.choiceMapTitle)}</b>
                  <span class="fs-xs text-muted">${esc(tr.choiceMapQ)} ${esc(tr.choiceMapDesc(u.providerName, u.modelId))}</span>
                </div>
              </div>
              <span class="tag tag-accent">${st.lang === "en" ? "Recommended" : "推荐"}</span>
            </div>
            <div class="mp-choice-body">
              <div class="input-box sunken">
                <input id="mp-unlisted-search" value="${esc(st.unlistedSearch)}" placeholder="${esc(tr.choiceMapSearchPh)}" />
              </div>
              <div class="mp-match-list" role="listbox" aria-label="${esc(tr.choiceMapSearchPh)}">
                ${candidates.map((m) => {
                  const active = m.key === chosenKey;
                  const p = effectivePolicyPrice(m);
                  return `
                    <button type="button" class="mp-match-opt${active ? " active" : ""}" data-mp-pick-match="${esc(m.key)}">
                      <div class="mp-match-left">
                        <span class="mp-match-name">${esc(m.name)} <span class="text-faint fs-2xs" style="font-weight:400">${esc(m.publisher)}</span>${m.key === u.suggestedKey ? ` <span class="tag tag-accent" style="height:16px">${st.lang === "en" ? "Suggested" : "建议匹配"}</span>` : ""}</span>
                        <span class="mp-match-key">${esc(m.key)}</span>
                      </div>
                      <div class="mp-match-right">
                        <span>${esc(fmtCtx(m.context))}</span>
                        <span>${esc(fmtPair(p, st.lang))}</span>
                        ${active ? `<span class="mp-picker-check">✓</span>` : ""}
                      </div>
                    </button>`;
                }).join("")}
              </div>
              <div class="row-between" style="flex-wrap:wrap;gap:10px;padding-top:2px">
                <div class="col-stack-sm" style="gap:2px">
                  <label class="mp-check-lbl">
                    <input type="checkbox" id="mp-clear-manual-chk"${st.unlistedClearManual ? " checked" : ""} />
                    <span>${esc(tr.choiceMapClearChk)}</span>
                  </label>
                  <span class="fs-2xs text-muted" style="padding-left:20px">${esc(tr.choiceMapClearHint)}</span>
                </div>
                <button type="button" class="btn btn-sm btn-primary" data-mp-commit-mapping="${esc(u.key)}" ${chosenKey ? "" : "disabled"}>${esc(tr.btnSaveMapping)}</button>
              </div>
            </div>
          </div>

          <!-- Choice Card 2: Set Price Directly or Promote to Custom Model -->
          <div class="mp-choice-card${st.unlistedChoice === "direct" ? " is-selected" : ""}">
            <div class="mp-choice-head" data-mp-unlisted-choice="direct">
              <div class="row-center" style="gap:10px">
                <span class="mp-choice-radio"></span>
                <div class="col-stack-sm" style="gap:2px">
                  <b class="text-ink1" style="font-size:13.5px">${esc(tr.choiceDirectTitle)}</b>
                  <span class="fs-xs text-muted">${esc(tr.choiceDirectSub)}</span>
                </div>
              </div>
            </div>
            <div class="mp-choice-body">
              <div class="seg" style="align-self:flex-start">
                <button type="button" class="${st.unlistedDirectTab === "provider_price" ? "active" : ""}" data-mp-direct-tab="provider_price">${esc(tr.directSegPrice)}</button>
                <button type="button" class="${st.unlistedDirectTab === "promote_custom" ? "active" : ""}" data-mp-direct-tab="promote_custom">${esc(tr.directSegPromote)}</button>
              </div>
              ${st.unlistedDirectTab === "provider_price" ? `
                <span class="fs-xs text-muted">${esc(tr.directPriceNote(u.providerName, u.modelId))}</span>
                <div class="mp-form-grid-4">
                  <div class="field-col">
                    <span class="field-label">${esc(tr.lblCurrency)}</span>
                    <select id="mp-unl-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${mp.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
                  </div>
                  <div class="field-col"><span class="field-label">${esc(tr.lblInputPrice)}</span><div class="input-box"><input id="mp-unl-inp" class="mono" value="${esc(mp.input ?? "")}" placeholder="1.00" /></div></div>
                  <div class="field-col"><span class="field-label">${esc(tr.lblOutputPrice)}</span><div class="input-box"><input id="mp-unl-out" class="mono" value="${esc(mp.output ?? "")}" placeholder="4.00" /></div></div>
                  <div class="field-col"><span class="field-label">${esc(tr.lblReasoningPrice)}</span><div class="input-box"><input id="mp-unl-reason" class="mono" value="${esc(mp.reasoning ?? "")}" placeholder="—" /></div></div>
                </div>
                <div class="mp-form-grid-2">
                  <div class="field-col"><span class="field-label">${esc(tr.lblCacheRead)}</span><div class="input-box"><input id="mp-unl-cr" class="mono" value="${esc(mp.cacheRead ?? "")}" placeholder="—" /></div></div>
                  <div class="field-col"><span class="field-label">${esc(tr.lblCacheWrite)}</span><div class="input-box"><input id="mp-unl-cw" class="mono" value="${esc(mp.cacheWrite ?? "")}" placeholder="—" /></div></div>
                </div>
                <div class="row-center" style="justify-content:flex-end">
                  <button type="button" class="btn btn-sm btn-primary" data-mp-save-unlisted-price="${esc(u.key)}">${esc(tr.btnSaveProvPrice)}</button>
                </div>
              ` : `
                <p class="fs-xs text-muted">${esc(tr.promoteNote)}</p>
                <div class="row-center" style="justify-content:flex-end">
                  <button type="button" class="btn btn-sm btn-primary" data-mp-promote-custom="${esc(u.key)}">${esc(tr.btnPromoteGo)}</button>
                </div>
              `}
            </div>
          </div>
        </div>
      </div>`;
  }

  // ── Render: New Custom Model Flat Form Route ──────────────────────────────
  function renderNewCustomView() {
    const tr = t();
    const d = st.newDraft;
    return `
      <div class="mp-page">
        <div class="mp-head">
          <div class="mp-head-left">
            <button type="button" class="mp-back-btn" data-mp-nav="list">‹ ${esc(tr.btnBack)}</button>
            <h2 class="mp-title">${esc(tr.newTitle)}</h2>
            <p class="mp-subtitle">${esc(tr.newSub)}</p>
          </div>
        </div>

        <div class="mp-card">
          <div class="mp-card-head"><span class="mp-card-title">${esc(tr.newCardBasic)}</span></div>
          <div class="mp-card-body">
            <div class="mp-form-grid-2">
              <div class="field-col">
                <span class="field-label">${esc(tr.lblModelId)} <span class="text-bad">*</span></span>
                <div class="input-box"><input id="mp-new-id" class="mono" value="${esc(d.modelId)}" placeholder="acme-coder-32b" /></div>
              </div>
              <div class="field-col">
                <span class="field-label">${esc(tr.lblDisplayName)}</span>
                <div class="input-box"><input id="mp-new-name" value="${esc(d.name)}" placeholder="Acme Coder 32B" /></div>
              </div>
            </div>
            <div class="mp-form-grid-3">
              <div class="field-col">
                <span class="field-label">${esc(tr.lblPublisher)}</span>
                <div class="input-box"><input id="mp-new-pub" value="${esc(d.publisher)}" placeholder="Acme Internal" /></div>
              </div>
              <div class="field-col">
                <span class="field-label">${esc(tr.lblKind)}</span>
                <select id="mp-new-kind" class="mcp-select">
                  <option value="chat"${d.kind === "chat" ? " selected" : ""}>${esc(tr.kindChat)}</option>
                  <option value="embedding"${d.kind === "embedding" ? " selected" : ""}>${esc(tr.kindEmbed)}</option>
                  <option value="image"${d.kind === "image" ? " selected" : ""}>${esc(tr.kindImage)}</option>
                </select>
              </div>
              <div class="field-col">
                <span class="field-label">${esc(tr.lblContext)} / ${esc(tr.lblMaxOut)}</span>
                <div class="row-center" style="gap:6px">
                  <div class="input-box flex-1"><input id="mp-new-ctx" class="mono" value="${esc(d.context)}" placeholder="128000" /></div>
                  <span class="text-faint">/</span>
                  <div class="input-box flex-1"><input id="mp-new-out" class="mono" value="${esc(d.maxOut)}" placeholder="16384" /></div>
                </div>
              </div>
            </div>
            <div class="mp-cap-checks">
              <span class="field-label" style="margin-right:4px">${esc(tr.lblCaps)}:</span>
              <label class="mp-check-lbl"><input type="checkbox" id="mp-new-cap-r"${d.caps.reasoning ? " checked" : ""} />${esc(tr.capReasoning)}</label>
              <label class="mp-check-lbl"><input type="checkbox" id="mp-new-cap-t"${d.caps.tools ? " checked" : ""} />${esc(tr.capTools)}</label>
              <label class="mp-check-lbl"><input type="checkbox" id="mp-new-cap-v"${d.caps.vision ? " checked" : ""} />${esc(tr.capVision)}</label>
              <label class="mp-check-lbl"><input type="checkbox" id="mp-new-cap-c"${d.caps.cache ? " checked" : ""} />${esc(tr.capCache)}</label>
            </div>
          </div>
        </div>

        <div class="mp-card">
          <div class="mp-card-head"><span class="mp-card-title">${esc(tr.newCardPrice)}</span></div>
          <div class="mp-card-body">
            <div class="seg" style="align-self:flex-start">
              <button type="button" class="${d.priceMode === "none" ? "active" : ""}" data-mp-new-pmode="none">${esc(tr.modeNone)}</button>
              <button type="button" class="${d.priceMode === "custom" ? "active" : ""}" data-mp-new-pmode="custom">${esc(tr.modeCustom)}</button>
              <button type="button" class="${d.priceMode === "per_req" ? "active" : ""}" data-mp-new-pmode="per_req">${esc(tr.modePerReq)}</button>
            </div>
            ${d.priceMode === "custom" ? `
              <div class="mp-form-grid-4">
                <div class="field-col">
                  <span class="field-label">${esc(tr.lblCurrency)}</span>
                  <select id="mp-new-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${d.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
                </div>
                <div class="field-col"><span class="field-label">${esc(tr.lblInputPrice)}</span><div class="input-box"><input id="mp-new-inp" class="mono" value="${esc(d.input)}" placeholder="0.40" /></div></div>
                <div class="field-col"><span class="field-label">${esc(tr.lblOutputPrice)}</span><div class="input-box"><input id="mp-new-pout" class="mono" value="${esc(d.output)}" placeholder="1.20" /></div></div>
                <div class="field-col"><span class="field-label">${esc(tr.lblReasoningPrice)}</span><div class="input-box"><input id="mp-new-reason" class="mono" value="${esc(d.reasoning)}" placeholder="—" /></div></div>
              </div>
              <div class="mp-form-grid-2">
                <div class="field-col"><span class="field-label">${esc(tr.lblCacheRead)}</span><div class="input-box"><input id="mp-new-cr" class="mono" value="${esc(d.cacheRead)}" placeholder="—" /></div></div>
                <div class="field-col"><span class="field-label">${esc(tr.lblCacheWrite)}</span><div class="input-box"><input id="mp-new-cw" class="mono" value="${esc(d.cacheWrite)}" placeholder="—" /></div></div>
              </div>
            ` : d.priceMode === "per_req" ? `
              <div class="mp-form-grid-3">
                <div class="field-col">
                  <span class="field-label">${esc(tr.lblCurrency)}</span>
                  <select id="mp-new-curr" class="mcp-select">${CURRENCIES.map((c) => `<option value="${c}"${d.currency === c ? " selected" : ""}>${c}</option>`).join("")}</select>
                </div>
                <div class="field-col"><span class="field-label">${esc(tr.lblPerReqPrice)}</span><div class="input-box"><input id="mp-new-req" class="mono" value="${esc(d.perReq)}" placeholder="0.0005" /></div></div>
              </div>
            ` : ""}
          </div>
        </div>

        <div class="row-center" style="justify-content:flex-end;gap:8px">
          <button type="button" class="btn" data-mp-nav="list">${esc(tr.btnCancel)}</button>
          <button type="button" class="btn btn-primary" data-mp-create-custom="1">${esc(tr.btnCreateCustom)}</button>
        </div>
      </div>`;
  }

  function renderDeleteModal() {
    if (!st.deleteModalKey) return "";
    const m = findCatalog(st.deleteModalKey);
    if (!m) return "";
    const tr = t();
    return `
      <div class="dialog-scrim" data-mp-del-scrim="1">
        <div class="dialog-box sm danger" role="dialog" aria-modal="true">
          <div class="dialog-head">
            <span class="dialog-title"><span class="dot dot-bad"></span>${esc(tr.delModalTitle)}</span>
            <button type="button" class="btn-icon" data-mp-delete-cancel="1">×</button>
          </div>
          <div class="dialog-body"><p class="fs-xs text-ink2" style="line-height:1.55">${esc(tr.delModalBody(m.name))}</p></div>
          <div class="dialog-foot">
            <button type="button" class="btn" data-mp-delete-cancel="1">${esc(tr.btnCancel)}</button>
            <button type="button" class="btn btn-danger" data-mp-delete-confirm="${esc(m.key)}">${esc(tr.delModalConfirm)}</button>
          </div>
        </div>
      </div>`;
  }

  function renderPageHtml() {
    let body = "";
    if (st.view === "new") {
      body = renderNewCustomView();
    } else if (st.view === "detail") {
      const u = findUnlisted(st.selectedKey);
      if (u) body = renderUnlistedDetailView(u);
      else {
        const m = findCatalog(st.selectedKey) || st.models[0];
        if (m) body = renderCatalogDetailView(m);
        else body = renderListView();
      }
    } else {
      body = renderListView();
    }
    return `${body}${renderDeleteModal()}`;
  }

  function rerender() {
    const dyn = byId("set-page-dynamic");
    if (dyn && window.PD?.activeSettingsPage === "ai/catalog") {
      dyn.innerHTML = renderPageHtml();
    }
    ensureReviewBar();
    syncBarsVisibility();
    syncSettingsChrome();
  }

  // ── Anchored Popovers for Sync Settings & Filters ─────────────────────────
  function openAnchoredBox(anchorEl, id, html, extraClass = "") {
    const root = byId("popover-root");
    if (!root || !anchorEl) return;
    ov()?.closeAllPopovers?.();
    const box = document.createElement("div");
    box.className = `pop-box ${extraClass}`.trim();
    box.dataset.popId = id;
    box.innerHTML = html;
    root.appendChild(box);
    const rect = anchorEl.getBoundingClientRect();
    const bw = box.offsetWidth || 280;
    const bh = box.offsetHeight || 180;
    let left = Math.min(rect.left, window.innerWidth - bw - 12);
    let top = rect.bottom + 6;
    if (top + bh > window.innerHeight - 12) top = Math.max(12, rect.top - bh - 6);
    if (left < 12) left = 12;
    box.style.left = `${left}px`;
    box.style.top = `${top}px`;
  }

  function openSyncPopover(anchorEl) {
    const tr = t();
    const html = `
      <div class="pop-head"><span>${esc(tr.syncPopTitle)}</span><span class="tag">${esc(tr.syncSource)}</span></div>
      <div class="mp-sync-pop-row">
        <span>${esc(tr.syncPopSwitch)}</span>
        <button type="button" class="switch-ui${st.sync.auto ? " on" : ""}" data-mp-sync-toggle="1" aria-pressed="${st.sync.auto}"></button>
      </div>
      <div class="mp-sync-pop-row">
        <span>${esc(tr.syncPopInterval)}</span>
        <div class="seg">
          ${[1, 7, 30].map((d) => `<button type="button" class="${st.sync.intervalDays === d ? "active" : ""}" data-mp-sync-days="${d}">${esc(tr.syncPopDays(d))}</button>`).join("")}
        </div>
      </div>
      <div class="fs-2xs text-muted" style="line-height:1.45">
        ${esc(st.sync.auto ? tr.syncPopNextOn(st.sync.intervalDays) : tr.syncPopNextOff)}
      </div>`;
    openAnchoredBox(anchorEl, "mp-sync-pop", html, "mp-sync-pop");
  }

  function openFilterPopover(kind, anchorEl) {
    const tr = t();
    let html = "";
    if (kind === "publisher") {
      const pubs = Array.from(new Set(st.models.map((m) => m.publisher))).sort();
      html = `
        <div class="pop-head"><span>${esc(tr.lblPublisher)}</span></div>
        <button type="button" class="pop-opt${!st.publisherFilter ? " active" : ""}" data-mp-set-pub=""><span>${esc(tr.allPublishers)}</span>${!st.publisherFilter ? `<span class="ml-auto">✓</span>` : ""}</button>
        ${pubs.map((p) => `<button type="button" class="pop-opt${st.publisherFilter === p ? " active" : ""}" data-mp-set-pub="${esc(p)}"><span>${esc(p)}</span>${st.publisherFilter === p ? `<span class="ml-auto">✓</span>` : ""}</button>`).join("")}`;
    } else if (kind === "price") {
      const opts = [
        ["", tr.allPrices],
        ["catalog", tr.priceCatalog],
        ["override", tr.priceOverride],
        ["unpriced", tr.priceUnset],
      ];
      html = `
        <div class="pop-head"><span>${esc(tr.colSource)}</span></div>
        ${opts.map(([v, lbl]) => `<button type="button" class="pop-opt${st.priceFilter === v ? " active" : ""}" data-mp-set-price="${v}"><span>${esc(lbl)}</span>${st.priceFilter === v ? `<span class="ml-auto">✓</span>` : ""}</button>`).join("")}`;
    } else if (kind === "provider") {
      const provs = Array.from(new Set(st.unlisted.map((u) => u.providerName)));
      html = `
        <div class="pop-head"><span>${st.lang === "en" ? "Provider" : "服务商"}</span></div>
        <button type="button" class="pop-opt${!st.providerFilter ? " active" : ""}" data-mp-set-prov=""><span>${esc(tr.allProviders)}</span>${!st.providerFilter ? `<span class="ml-auto">✓</span>` : ""}</button>
        ${provs.map((p) => `<button type="button" class="pop-opt${st.providerFilter === p ? " active" : ""}" data-mp-set-prov="${esc(p)}"><span>${esc(p)}</span>${st.providerFilter === p ? `<span class="ml-auto">✓</span>` : ""}</button>`).join("")}`;
    }
    if (html) openAnchoredBox(anchorEl, `mp-flt-${kind}`, html);
  }

  function applyState(stateName) {
    st.editingProviderId = null;
    st.offersOpen = false;
    st.deleteModalKey = null;
    st.sync.empty = false;
    st.sync.error = null;
    st.sync.catalogTotal = 2148;
    if (stateName === "empty-failed") {
      st.view = "list";
      st.scope = "in_use";
      st.sync.empty = true;
      st.sync.catalogTotal = 0;
      st.sync.error = "syncErrFailed";
    } else if (stateName === "unpriced") {
      st.view = "list";
      st.scope = "unpriced";
    } else if (stateName === "custom") {
      st.view = "list";
      st.scope = "custom";
    } else if (stateName === "all") {
      st.view = "list";
      st.scope = "all";
    } else if (stateName === "detail" || stateName === "detail-catalog") {
      st.view = "detail";
      st.selectedKey = "deepseek/deepseek-v4-pro";
    } else if (stateName === "detail-custom") {
      st.view = "detail";
      st.selectedKey = "user/acme-coder-32b";
    } else if (stateName === "detail-unlisted") {
      st.view = "detail";
      st.selectedKey = st.unlisted[0]?.key || "unlisted::relay-acme-dev::gemini-4-neon";
      st.unlistedChoice = "map";
      st.unlistedPickKey = "google/gemini-4-argon";
      st.unlistedClearManual = true;
    } else if (stateName === "new") {
      st.view = "new";
    } else if (stateName === "sync-pop") {
      st.view = "list";
      st.scope = "in_use";
      rerender();
      const btn = byId("mp-sync-pop-btn");
      if (btn) openSyncPopover(btn);
      return;
    } else {
      st.view = "list";
      st.scope = "in_use";
    }
    rerender();
  }

  // ── Event Wiring for Models & Pricing Page ────────────────────────────────
  document.addEventListener("change", (e) => {
    if (e.target?.id === "mp-state-select") {
      applyState(e.target.value);
      return;
    }
    if (e.target?.id === "mp-clear-manual-chk") {
      st.unlistedClearManual = Boolean(e.target.checked);
    }
  });

  document.addEventListener("input", (e) => {
    if (e.target?.id === "mp-search-input") {
      st.search = e.target.value;
      const pos = e.target.selectionStart;
      rerender();
      const inp = byId("mp-search-input");
      if (inp) { inp.focus(); inp.setSelectionRange(pos, pos); }
      return;
    }
    if (e.target?.id === "mp-unlisted-search") {
      st.unlistedSearch = e.target.value;
      const pos = e.target.selectionStart;
      rerender();
      const inp = byId("mp-unlisted-search");
      if (inp) { inp.focus(); inp.setSelectionRange(pos, pos); }
    }
  });

  document.addEventListener("click", (e) => {
    const langBtn = e.target.closest("[data-mp-lang]");
    if (langBtn) {
      st.lang = langBtn.dataset.mpLang === "en" ? "en" : "zh";
      window.PD.setLangPref?.(st.lang === "en" ? "en" : "zh-CN");
      rerender();
      return;
    }

    const scopeBtn = e.target.closest("[data-mp-scope]");
    if (scopeBtn) {
      st.scope = scopeBtn.dataset.mpScope;
      st.publisherFilter = "";
      st.priceFilter = "";
      st.providerFilter = "";
      rerender();
      return;
    }

    const navBtn = e.target.closest("[data-mp-nav]");
    if (navBtn) {
      const target = navBtn.dataset.mpNav;
      st.editingProviderId = null;
      if (target === "new") {
        st.newDraft = {
          modelId: "", name: "", publisher: "", kind: "chat",
          context: "128000", maxOut: "16384",
          caps: { reasoning: false, tools: true, vision: false, cache: false },
          priceMode: "custom", currency: "USD", input: "", output: "",
          cacheRead: "", cacheWrite: "", reasoning: "", perReq: "", fromUnlistedKey: null,
        };
        st.view = "new";
      } else {
        st.view = "list";
      }
      rerender();
      return;
    }

    const openRow = e.target.closest("[data-mp-open]");
    if (openRow) {
      st.selectedKey = openRow.dataset.mpOpen;
      st.view = "detail";
      st.editingProviderId = null;
      st.offersOpen = false;
      const u = findUnlisted(st.selectedKey);
      if (u) {
        st.unlistedChoice = "map";
        st.unlistedSearch = "";
        st.unlistedPickKey = u.suggestedKey || "google/gemini-4-argon";
        st.unlistedClearManual = true;
      }
      rerender();
      return;
    }

    if (e.target.closest("[data-mp-clear-filters]")) {
      st.search = "";
      st.publisherFilter = "";
      st.priceFilter = "";
      st.providerFilter = "";
      rerender();
      return;
    }

    const syncPopBtn = e.target.closest("[data-mp-sync-pop]");
    if (syncPopBtn) {
      openSyncPopover(syncPopBtn);
      return;
    }
    if (e.target.closest("[data-mp-sync-toggle]")) {
      st.sync.auto = !st.sync.auto;
      rerender();
      const btn = byId("mp-sync-pop-btn");
      if (btn) openSyncPopover(btn);
      return;
    }
    const syncDaysBtn = e.target.closest("[data-mp-sync-days]");
    if (syncDaysBtn) {
      st.sync.intervalDays = Number(syncDaysBtn.dataset.mpSyncDays) || 7;
      st.sync.auto = true;
      rerender();
      const btn = byId("mp-sync-pop-btn");
      if (btn) openSyncPopover(btn);
      return;
    }
    if (e.target.closest("[data-mp-sync-now]")) {
      st.sync.empty = false;
      st.sync.error = null;
      st.sync.lastSyncZh = "刚刚";
      st.sync.lastSyncEn = "just now";
      st.sync.catalogTotal = 2152;
      rerender();
      ov()?.toast?.(t().syncDoneToast, { tone: "ok" });
      return;
    }

    const fltBtn = e.target.closest("[data-mp-filter-pop]");
    if (fltBtn) {
      openFilterPopover(fltBtn.dataset.mpFilterPop, fltBtn);
      return;
    }
    const setPub = e.target.closest("[data-mp-set-pub]");
    if (setPub) {
      st.publisherFilter = setPub.dataset.mpSetPub || "";
      ov()?.closeAllPopovers?.();
      rerender();
      return;
    }
    const setPrice = e.target.closest("[data-mp-set-price]");
    if (setPrice) {
      st.priceFilter = setPrice.dataset.mpSetPrice || "";
      ov()?.closeAllPopovers?.();
      rerender();
      return;
    }
    const setProv = e.target.closest("[data-mp-set-prov]");
    if (setProv) {
      st.providerFilter = setProv.dataset.mpSetProv || "";
      ov()?.closeAllPopovers?.();
      rerender();
      return;
    }

    // Detail actions: Policy mode & Save
    const polModeBtn = e.target.closest("[data-mp-policy-mode]");
    if (polModeBtn) {
      const m = findCatalog(st.selectedKey);
      if (m) {
        m.policy.mode = polModeBtn.dataset.mpPolicyMode;
        if (m.policy.mode === "distributor" && !m.policy.distributor && m.offers[0]) {
          m.policy.distributor = m.offers[0].distributor;
        }
        rerender();
      }
      return;
    }
    if (e.target.closest("[data-mp-save-policy]")) {
      const m = findCatalog(st.selectedKey);
      if (m) {
        const curr = byId("mp-pol-curr")?.value || m.policy.currency || "USD";
        m.policy.currency = curr;
        if (m.policy.mode === "per_req") {
          m.policy.perReq = Number(byId("mp-pol-per-req")?.value) || 0;
        } else {
          m.policy.input = byId("mp-pol-inp")?.value !== "" ? Number(byId("mp-pol-inp")?.value) : null;
          m.policy.output = byId("mp-pol-out")?.value !== "" ? Number(byId("mp-pol-out")?.value) : null;
          m.policy.cacheRead = byId("mp-pol-cr")?.value !== "" ? Number(byId("mp-pol-cr")?.value) : null;
          m.policy.cacheWrite = byId("mp-pol-cw")?.value !== "" ? Number(byId("mp-pol-cw")?.value) : null;
          m.policy.reasoning = byId("mp-pol-reason")?.value !== "" ? Number(byId("mp-pol-reason")?.value) : null;
        }
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Saved default pricing policy for ${m.name}` : `已保存「${m.name}」默认价格策略`, { tone: "ok" });
      }
      return;
    }
    if (e.target.closest("[data-mp-save-specs]")) {
      const m = findCatalog(st.selectedKey);
      if (m && m.source === "custom") {
        m.name = byId("mp-ed-name")?.value.trim() || m.name;
        m.kind = byId("mp-ed-kind")?.value || m.kind;
        m.context = Number(byId("mp-ed-ctx")?.value) || m.context;
        m.maxOut = Number(byId("mp-ed-out")?.value) || null;
        m.caps = {
          reasoning: Boolean(byId("mp-ed-cap-reasoning")?.checked),
          tools: Boolean(byId("mp-ed-cap-tools")?.checked),
          vision: Boolean(byId("mp-ed-cap-vision")?.checked),
          cache: Boolean(byId("mp-ed-cap-cache")?.checked),
        };
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Saved specs for ${m.name}` : `已保存「${m.name}」规格与能力`, { tone: "ok" });
      }
      return;
    }

    // Provider inline override editor
    const editProv = e.target.closest("[data-mp-edit-prov]");
    if (editProv) {
      const pid = editProv.dataset.mpEditProv;
      st.editingProviderId = st.editingProviderId === pid ? null : pid;
      rerender();
      return;
    }
    if (e.target.closest("[data-mp-cancel-prov]")) {
      st.editingProviderId = null;
      rerender();
      return;
    }
    const provMode = e.target.closest("[data-mp-prov-mode]");
    if (provMode) {
      const m = findCatalog(st.selectedKey);
      const p = m?.providers.find((x) => x.providerId === st.editingProviderId);
      if (p) {
        p.override = p.override || { mode: "custom", currency: m.policy.currency || "USD", input: null, output: null, cacheRead: null, cacheWrite: null, perReq: null };
        p.override.mode = provMode.dataset.mpProvMode;
        rerender();
      }
      return;
    }
    const saveProv = e.target.closest("[data-mp-save-prov]");
    if (saveProv) {
      const m = findCatalog(st.selectedKey);
      const p = m?.providers.find((x) => x.providerId === saveProv.dataset.mpSaveProv);
      if (p) {
        const curr = byId("mp-po-curr")?.value || "USD";
        const isReq = Boolean(byId("mp-po-req"));
        p.override = isReq
          ? { mode: "per_req", currency: curr, perReq: Number(byId("mp-po-req")?.value) || 0 }
          : {
              mode: "custom",
              currency: curr,
              input: Number(byId("mp-po-inp")?.value) || 0,
              output: Number(byId("mp-po-out")?.value) || 0,
              cacheRead: byId("mp-po-cr")?.value !== "" ? Number(byId("mp-po-cr")?.value) : null,
              cacheWrite: null,
            };
        st.editingProviderId = null;
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Saved price override for ${p.providerName}` : `已保存 ${p.providerName} 价格覆盖`, { tone: "ok" });
      }
      return;
    }
    const clearProv = e.target.closest("[data-mp-clear-prov]");
    if (clearProv) {
      const m = findCatalog(st.selectedKey);
      const p = m?.providers.find((x) => x.providerId === clearProv.dataset.mpClearProv);
      if (p) {
        p.override = null;
        st.editingProviderId = null;
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Cleared price override for ${p.providerName}` : `已清除 ${p.providerName} 价格覆盖`);
      }
      return;
    }

    // Collapsible distributor offers
    const offersBtn = e.target.closest("[data-mp-toggle-offers]");
    if (offersBtn) {
      st.offersOpen = offersBtn.dataset.mpToggleOffers === "open" ? true : !st.offersOpen;
      rerender();
      return;
    }
    const useOffer = e.target.closest("[data-mp-use-offer]");
    if (useOffer) {
      const m = findCatalog(st.selectedKey);
      if (m) {
        m.policy.mode = "distributor";
        m.policy.distributor = useOffer.dataset.mpUseOffer;
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Using ${m.policy.distributor} pricing` : `已选用「${m.policy.distributor}」报价`, { tone: "ok" });
      }
      return;
    }

    // Unlisted choice cards
    const unlChoice = e.target.closest("[data-mp-unlisted-choice]");
    if (unlChoice) {
      st.unlistedChoice = unlChoice.dataset.mpUnlistedChoice;
      rerender();
      return;
    }
    const pickMatch = e.target.closest("[data-mp-pick-match]");
    if (pickMatch) {
      st.unlistedChoice = "map";
      st.unlistedPickKey = pickMatch.dataset.mpPickMatch;
      rerender();
      return;
    }
    const directTab = e.target.closest("[data-mp-direct-tab]");
    if (directTab) {
      st.unlistedChoice = "direct";
      st.unlistedDirectTab = directTab.dataset.mpDirectTab;
      rerender();
      return;
    }
    const commitMap = e.target.closest("[data-mp-commit-mapping]");
    if (commitMap) {
      const u = findUnlisted(commitMap.dataset.mpCommitMapping);
      const target = findCatalog(st.unlistedPickKey);
      if (u && target) {
        target.inUse = true;
        target.providers.push({
          providerId: u.providerId,
          providerName: u.providerName,
          upstreamId: u.modelId,
          mappedFrom: u.modelId,
          relay: u.relay || null,
          isLocalFree: false,
          override: st.unlistedClearManual ? null : u.manualPrice,
        });
        st.unlisted = st.unlisted.filter((x) => x.key !== u.key);
        st.selectedKey = target.key;
        st.view = "detail";
        rerender();
        ov()?.toast?.(
          st.lang === "en"
            ? `Mapped ${u.modelId} → ${target.name}${st.unlistedClearManual ? " (manual override cleared)" : ""}`
            : `已将 ${u.modelId} 关联到 ${target.name}${st.unlistedClearManual ? "，并清除旧手动价格" : ""}`,
          { tone: "ok" }
        );
      }
      return;
    }
    const saveUnlPrice = e.target.closest("[data-mp-save-unlisted-price]");
    if (saveUnlPrice) {
      const u = findUnlisted(saveUnlPrice.dataset.mpSaveUnlistedPrice);
      if (u) {
        u.manualPrice = {
          mode: "custom",
          currency: byId("mp-unl-curr")?.value || "CNY",
          input: Number(byId("mp-unl-inp")?.value) || 0,
          output: Number(byId("mp-unl-out")?.value) || 0,
          reasoning: byId("mp-unl-reason")?.value !== "" ? Number(byId("mp-unl-reason")?.value) : null,
          cacheRead: byId("mp-unl-cr")?.value !== "" ? Number(byId("mp-unl-cr")?.value) : null,
          cacheWrite: byId("mp-unl-cw")?.value !== "" ? Number(byId("mp-unl-cw")?.value) : null,
        };
        rerender();
        ov()?.toast?.(st.lang === "en" ? `Saved price override for ${u.modelId}` : `已保存 ${u.modelId} 价格覆盖`, { tone: "ok" });
      }
      return;
    }
    const promoteBtn = e.target.closest("[data-mp-promote-custom]");
    if (promoteBtn) {
      const u = findUnlisted(promoteBtn.dataset.mpPromoteCustom);
      if (u) {
        st.newDraft = {
          modelId: u.modelId,
          name: u.modelId,
          publisher: u.providerName,
          kind: "chat",
          context: "128000",
          maxOut: "16384",
          caps: { reasoning: false, tools: true, vision: false, cache: false },
          priceMode: "custom",
          currency: u.relay?.currency || "CNY",
          input: u.manualPrice?.input ?? "",
          output: u.manualPrice?.output ?? "",
          cacheRead: u.manualPrice?.cacheRead ?? "",
          cacheWrite: "",
          reasoning: "",
          perReq: "",
          fromUnlistedKey: u.key,
        };
        st.view = "new";
        rerender();
      }
      return;
    }

    // New custom model submit
    const newPmode = e.target.closest("[data-mp-new-pmode]");
    if (newPmode) {
      st.newDraft.modelId = byId("mp-new-id")?.value ?? st.newDraft.modelId;
      st.newDraft.name = byId("mp-new-name")?.value ?? st.newDraft.name;
      st.newDraft.publisher = byId("mp-new-pub")?.value ?? st.newDraft.publisher;
      st.newDraft.kind = byId("mp-new-kind")?.value ?? st.newDraft.kind;
      st.newDraft.context = byId("mp-new-ctx")?.value ?? st.newDraft.context;
      st.newDraft.maxOut = byId("mp-new-out")?.value ?? st.newDraft.maxOut;
      st.newDraft.priceMode = newPmode.dataset.mpNewPmode;
      rerender();
      return;
    }
    if (e.target.closest("[data-mp-create-custom]")) {
      const mid = (byId("mp-new-id")?.value || "").trim();
      if (!mid) {
        ov()?.toast?.(st.lang === "en" ? "Model ID is required" : "请填写模型 ID", { tone: "warn" });
        return;
      }
      const name = (byId("mp-new-name")?.value || "").trim() || mid;
      const pub = (byId("mp-new-pub")?.value || "").trim() || (st.lang === "en" ? "Custom" : "自建");
      const key = `user/${mid}`;
      const pmode = st.newDraft.priceMode;
      const curr = byId("mp-new-curr")?.value || "USD";
      const created = {
        key,
        modelId: mid,
        name,
        publisher: pub,
        source: "custom",
        kind: byId("mp-new-kind")?.value || "chat",
        inUse: Boolean(st.newDraft.fromUnlistedKey),
        context: Number(byId("mp-new-ctx")?.value) || null,
        maxOut: Number(byId("mp-new-out")?.value) || null,
        releaseDate: null,
        caps: {
          reasoning: Boolean(byId("mp-new-cap-r")?.checked),
          tools: Boolean(byId("mp-new-cap-t")?.checked),
          vision: Boolean(byId("mp-new-cap-v")?.checked),
          cache: Boolean(byId("mp-new-cap-c")?.checked),
        },
        catalogPrice: null,
        policy: {
          mode: pmode === "none" ? "custom" : pmode,
          distributor: null,
          currency: curr,
          input: pmode === "custom" && byId("mp-new-inp")?.value !== "" ? Number(byId("mp-new-inp")?.value) : null,
          output: pmode === "custom" && byId("mp-new-pout")?.value !== "" ? Number(byId("mp-new-pout")?.value) : null,
          cacheRead: pmode === "custom" && byId("mp-new-cr")?.value !== "" ? Number(byId("mp-new-cr")?.value) : null,
          cacheWrite: pmode === "custom" && byId("mp-new-cw")?.value !== "" ? Number(byId("mp-new-cw")?.value) : null,
          reasoning: pmode === "custom" && byId("mp-new-reason")?.value !== "" ? Number(byId("mp-new-reason")?.value) : null,
          perReq: pmode === "per_req" && byId("mp-new-req")?.value !== "" ? Number(byId("mp-new-req")?.value) : null,
        },
        providers: [],
        offers: [],
      };
      if (st.newDraft.fromUnlistedKey) {
        const u = findUnlisted(st.newDraft.fromUnlistedKey);
        if (u) {
          created.providers.push({
            providerId: u.providerId,
            providerName: u.providerName,
            upstreamId: u.modelId,
            mappedFrom: u.modelId,
            relay: u.relay || null,
            isLocalFree: false,
            override: null,
          });
          st.unlisted = st.unlisted.filter((x) => x.key !== u.key);
        }
      }
      st.models.unshift(created);
      st.selectedKey = created.key;
      st.view = "detail";
      rerender();
      ov()?.toast?.(st.lang === "en" ? `Created custom model ${name}` : `已创建自建目录模型「${name}」`, { tone: "ok" });
      return;
    }

    // Delete custom model confirmation modal
    const delAsk = e.target.closest("[data-mp-delete-ask]");
    if (delAsk) {
      st.deleteModalKey = delAsk.dataset.mpDeleteAsk;
      rerender();
      return;
    }
    if (e.target.closest("[data-mp-delete-cancel]") || e.target.dataset?.mpDelScrim) {
      st.deleteModalKey = null;
      rerender();
      return;
    }
    const delConfirm = e.target.closest("[data-mp-delete-confirm]");
    if (delConfirm) {
      const k = delConfirm.dataset.mpDeleteConfirm;
      const m = findCatalog(k);
      st.models = st.models.filter((x) => x.key !== k);
      st.deleteModalKey = null;
      st.view = "list";
      st.scope = "custom";
      rerender();
      ov()?.toast?.(st.lang === "en" ? `Deleted custom model ${m?.name || k}` : `已删除自建目录模型「${m?.name || k}」`);
    }
  });

  window.PD.ModelsUi = {
    renderPageHtml,
    applyState,
    setLang(lang) {
      st.lang = lang === "en" ? "en" : "zh";
      if (window.PD?.activeSettingsPage === "ai/catalog") rerender();
      else ensureReviewBar();
    },
    applyDeepLink(modelsParam, langParam) {
      if (langParam === "en" || langParam === "zh") st.lang = langParam;
      if (modelsParam) {
        applyState(modelsParam);
      } else if (window.PD?.activeSettingsPage === "ai/catalog") {
        rerender();
      } else {
        syncBarsVisibility();
      }
    },
    onSettingsNavigate() {
      syncBarsVisibility();
      if (window.PD?.activeSettingsPage === "ai/catalog") {
        ensureReviewBar();
        syncSettingsChrome();
      }
    },
  };

  // =========================================================================
  // UNIFIED SEARCHABLE MODEL PICKER
  // Single component shared by Chat, Agent Defaults, Subagents, Requests AI,
  // Gateway Fallback Rules, and Gateway Connect Client sheet.
  // =========================================================================
  const PICKER_GROUPS = [
    {
      provider: "DeepSeek",
      items: [
        { ref: "DeepSeek/deepseek-v4-pro", modelId: "deepseek-v4-pro", ctx: "128K", caps: ["reasoning", "tools"], ttft: "412ms" },
        { ref: "DeepSeek/deepseek-v4-flash", modelId: "deepseek-v4-flash", ctx: "128K", caps: ["tools"], ttft: "233ms" },
      ],
    },
    {
      provider: "Anthropic",
      items: [
        { ref: "Anthropic/claude-sonnet-5-5", modelId: "claude-sonnet-5-5", ctx: "200K", caps: ["reasoning", "vision", "tools"], ttft: "690ms" },
      ],
    },
    {
      provider: "OpenAI",
      items: [
        { ref: "OpenAI/gpt-6.1", modelId: "gpt-6.1", ctx: "256K", caps: ["reasoning", "vision", "tools"], ttft: "540ms" },
      ],
    },
    {
      provider: "Moonshot",
      items: [
        { ref: "Moonshot/kimi-k2.6", modelId: "kimi-k2.6", ctx: "256K", caps: ["tools"], ttft: "520ms" },
      ],
    },
    {
      provider: "relay.acme.dev",
      items: [
        { ref: "relay.acme.dev/gemini-3.2-pro", modelId: "gemini-3.2-pro", ctx: "1M", caps: ["reasoning", "vision", "tools"], ttft: "610ms" },
        { ref: "relay.acme.dev/custom/gpt-6-luna-preview", modelId: "custom/gpt-6-luna-preview", ctx: "128K", caps: ["tools"], ttft: "485ms" },
      ],
    },
    {
      provider: "Ollama (本地)",
      items: [
        { ref: "Ollama/qwen3-coder:30b", modelId: "qwen3-coder:30b", ctx: "128K", caps: ["tools"], ttft: "38ms", localFree: true },
      ],
    },
  ];

  const pickerState = {
    query: "",
    focusIdx: 0,
    activeContext: null,
    activeAnchor: null,
    selectedByCtx: {
      chat: "DeepSeek/deepseek-v4-pro",
      "agent-default": "__last__",
      "agent-fallback": "",
      "role-fast": "__follow__",
      "role-think": "__follow__",
      "role-vision": "__follow__",
      requests: "DeepSeek/deepseek-v4-flash",
      "gateway-rule": "DeepSeek/deepseek-v4-pro",
      "gw-setup": "DeepSeek/deepseek-v4-pro",
      "gw-setup-fast": "",
    },
    chatEffort: "low",
    chatWebOn: true,
  };

  function pickerCapLabel(cap, lang) {
    const tr = T[lang] || T.zh;
    if (cap === "reasoning") return tr.capReasoning;
    if (cap === "tools") return tr.capTools;
    if (cap === "vision") return tr.capVision;
    return cap;
  }

  function pickerContextSpec(ctxKey) {
    const lang = window.PD.lang === "en" ? "en" : "zh";
    const tr = T[lang];
    const special = ctxKey === "agent-default"
      ? [{ ref: "__last__", label: tr.pickerLastUsed, sub: tr.pickerLastUsedSub }]
      : (ctxKey === "role-fast" || ctxKey === "role-think" || ctxKey === "role-vision")
        ? [{ ref: "__follow__", label: tr.pickerFollowMain, sub: tr.pickerFollowMainSub }]
        : ctxKey === "gw-setup-fast"
          ? [{ ref: "", label: lang === "en" ? "Use model above (default)" : "沿用上方模型（默认）", sub: lang === "en" ? "Empty uses the default model above" : "留空则用上面的模型" }]
          : [];
    const hint = ctxKey === "role-vision"
      ? (lang === "en" ? "Vision recommended" : "推荐：视觉能力")
      : ctxKey === "role-think"
        ? (lang === "en" ? "Reasoning recommended" : "推荐：推理能力")
        : (ctxKey === "role-fast" || ctxKey === "gw-setup-fast")
          ? (lang === "en" ? "Low TTFT recommended" : "推荐：低延迟")
          : "TTFT";
    return { special, hint, chatControls: ctxKey === "chat" };
  }

  function filterPickerEntries(ctxKey, query) {
    const q = query.trim().toLowerCase();
    const spec = pickerContextSpec(ctxKey);
    const flat = [];
    const groups = [];

    const specialMatches = spec.special.filter((s) => !q || `${s.label} ${s.sub}`.toLowerCase().includes(q));
    specialMatches.forEach((s) => flat.push({ type: "special", ...s }));

    PICKER_GROUPS.forEach((g) => {
      const items = g.items.filter((it) => {
        if (!q) return true;
        const hay = `${g.provider} ${it.modelId} ${it.ref} ${it.ctx} ${it.caps.join(" ")}`.toLowerCase();
        return hay.includes(q);
      });
      if (items.length) {
        groups.push({ provider: g.provider, items });
        items.forEach((it) => flat.push({ type: "model", provider: g.provider, ...it }));
      }
    });
    return { spec, specialMatches, groups, flat };
  }

  function renderPickerInnerHtml(ctxKey, opts = {}) {
    const lang = window.PD.lang === "en" ? "en" : "zh";
    const tr = T[lang];
    const q = opts.query ?? pickerState.query;
    const selected = opts.selected ?? pickerState.selectedByCtx[ctxKey] ?? "";
    const effort = opts.effort ?? pickerState.chatEffort;
    const webOn = opts.webOn ?? pickerState.chatWebOn;
    const { spec, specialMatches, groups, flat } = filterPickerEntries(ctxKey, q);
    const clampedFocus = flat.length ? Math.max(0, Math.min(pickerState.focusIdx, flat.length - 1)) : -1;
    let idx = 0;

    const specialHtml = specialMatches.map((s) => {
      const isAct = selected === s.ref;
      const isFoc = idx === clampedFocus;
      const myIdx = idx++;
      return `
        <button type="button" class="mp-picker-opt${isAct ? " active" : ""}${isFoc ? " is-focused" : ""}" data-mp-pick-ref="${esc(s.ref)}" data-mp-pick-idx="${myIdx}">
          <div class="mp-picker-opt-main">
            <span class="fw-600 text-ink1" style="font-size:12.5px">${esc(s.label)}</span>
            <span class="mp-picker-meta">${esc(s.sub)}</span>
          </div>
          <div class="mp-picker-right">${isAct ? `<span class="mp-picker-check">✓</span>` : ""}</div>
        </button>`;
    }).join("");

    const groupsHtml = groups.map((g) => `
      <div class="mp-picker-group"><span>${esc(g.provider)}</span><span>${g.items.length}</span></div>
      ${g.items.map((it) => {
        const isAct = selected === it.ref;
        const isFoc = idx === clampedFocus;
        const myIdx = idx++;
        return `
          <button type="button" class="mp-picker-opt${isAct ? " active" : ""}${isFoc ? " is-focused" : ""}" data-mp-pick-ref="${esc(it.ref)}" data-mp-pick-idx="${myIdx}">
            <div class="mp-picker-opt-main">
              <span class="mp-picker-id">${esc(it.modelId)}</span>
              <div class="mp-picker-meta">
                <span class="mono">${esc(it.ctx)}</span>
                ${it.caps.map((c) => `<span class="mp-cap-chip">${esc(pickerCapLabel(c, lang))}</span>`).join("")}
                ${it.localFree ? `<span class="mp-cap-chip">${esc(tr.priceFree)}</span>` : ""}
              </div>
            </div>
            <div class="mp-picker-right">
              <span>${esc(it.ttft)}</span>
              ${isAct ? `<span class="mp-picker-check">✓</span>` : ""}
            </div>
          </button>`;
      }).join("")}`).join("");

    const listBody = flat.length
      ? `${specialHtml}${specialHtml && groupsHtml ? `<div class="pop-sep"></div>` : ""}${groupsHtml}`
      : `<div class="mp-picker-empty">${esc(tr.pickerEmpty)}</div>`;

    const effortOpts = lang === "en"
      ? [["auto", "Auto"], ["low", "Low"], ["med", "Med"], ["high", "High"]]
      : [["auto", "自动"], ["low", "低"], ["med", "中"], ["high", "高"]];

    const chatFoot = spec.chatControls
      ? `
        <div class="mp-picker-foot">
          <div class="row-between fs-xs">
            <span class="text-ink2">${esc(tr.pickerEffort)}</span>
            <div class="seg cs-view-seg">
              ${effortOpts.map(([k, lbl]) => `<button type="button" class="${k === effort ? "active" : ""}" data-mp-chat-effort="${k}" data-mp-chat-effort-lbl="${esc(lbl)}">${esc(lbl)}</button>`).join("")}
            </div>
          </div>
          <div class="row-between fs-xs">
            <span class="text-ink2">${esc(tr.pickerWeb)}</span>
            <button type="button" class="tag${webOn ? " tag-accent" : ""}" data-mp-chat-web="1">${esc(webOn ? tr.pickerWebOn : tr.pickerWebOff)}</button>
          </div>
        </div>`
      : "";

    return `
      <div class="pop-head"><span>${esc(tr.pickerHead)}</span><span class="tag">${esc(spec.hint)}</span></div>
      <div class="mp-picker-search">
        <div class="input-box sm sunken">
          <input class="mp-picker-input" value="${esc(q)}" placeholder="${esc(tr.pickerSearchPh)}" aria-label="${esc(tr.pickerSearchPh)}" />
        </div>
      </div>
      <div class="mp-picker-list" role="listbox">${listBody}</div>
      ${chatFoot}
      <div class="mp-picker-kbd-hint"><span>${esc(tr.pickerKbd)}</span></div>`;
  }

  function refreshPickerBody(box, ctxKey) {
    if (!box) return;
    const inp = box.querySelector(".mp-picker-input");
    const pos = inp ? inp.selectionStart : null;
    const hadFocus = document.activeElement === inp;
    box.innerHTML = renderPickerInnerHtml(ctxKey);
    const nextInp = box.querySelector(".mp-picker-input");
    if (nextInp && hadFocus) {
      nextInp.focus();
      if (pos !== null) nextInp.setSelectionRange(pos, pos);
    }
  }

  function openModelPicker(anchorEl, ctxKey) {
    const root = byId("popover-root");
    if (!root || !anchorEl) return;
    const existing = root.querySelector('.pop-box[data-pop-id="model-picker"]');
    if (existing && pickerState.activeAnchor === anchorEl) {
      ov()?.closeAllPopovers?.();
      pickerState.activeContext = null;
      pickerState.activeAnchor = null;
      return;
    }
    ov()?.closeAllPopovers?.();
    pickerState.query = "";
    pickerState.focusIdx = 0;
    pickerState.activeContext = ctxKey;
    pickerState.activeAnchor = anchorEl;

    const box = document.createElement("div");
    box.className = "pop-box mp-picker";
    box.dataset.popId = "model-picker";
    box.dataset.pickerCtx = ctxKey;
    box.innerHTML = renderPickerInnerHtml(ctxKey);
    root.appendChild(box);

    const rect = anchorEl.getBoundingClientRect();
    const bw = box.offsetWidth || 380;
    const bh = box.offsetHeight || 360;
    let left = Math.min(rect.left, window.innerWidth - bw - 12);
    let top = rect.bottom + 6;
    if (top + bh > window.innerHeight - 12) top = Math.max(12, rect.top - bh - 6);
    if (left < 12) left = 12;
    box.style.left = `${left}px`;
    box.style.top = `${top}px`;
    box.querySelector(".mp-picker-input")?.focus();
  }

  function applyPickerSelection(ctxKey, ref) {
    const lang = window.PD.lang === "en" ? "en" : "zh";
    const tr = T[lang];
    pickerState.selectedByCtx[ctxKey] = ref;

    if (ctxKey === "chat") {
      const modelId = ref.includes("/") ? ref.slice(ref.indexOf("/") + 1) : ref;
      const effMap = lang === "en"
        ? { auto: "Auto", low: "Low", med: "Med", high: "High" }
        : { auto: "自动", low: "低", med: "中", high: "高" };
      const btn = byId("chat-model-label");
      if (btn) btn.textContent = `${modelId} · ${effMap[pickerState.chatEffort] || effMap.low} ▾`;
      document.querySelector(".cs-model-pop")?.remove();
      ov()?.closeAllPopovers?.();
      ov()?.toast?.(lang === "en" ? `Switched chat model to ${ref}` : `已切换对话模型为 ${ref}`);
      return;
    }

    if (ctxKey === "requests") {
      const sep = ref.indexOf("/");
      const prov = sep >= 0 ? ref.slice(0, sep) : ref;
      const mid = sep >= 0 ? ref.slice(sep + 1) : ref;
      const provEl = byId("req-ai-prov-tag");
      const midEl = byId("req-ai-model-id");
      if (provEl) provEl.textContent = prov;
      if (midEl) midEl.textContent = mid;
      ov()?.closeAllPopovers?.();
      ov()?.toast?.(lang === "en" ? `AI Request target: ${ref}` : `已切换 AI 请求模型为 ${ref}`);
      return;
    }

    if (ctxKey === "gw-setup" || ctxKey === "gw-setup-fast") {
      window.PD.onGwSetupModelPick?.(ctxKey, ref);
      ov()?.closeAllPopovers?.();
      const label = ref || (lang === "en" ? "Use model above" : "沿用上方模型");
      ov()?.toast?.(lang === "en" ? `Selected ${label}` : `已选择 ${label}`);
      return;
    }

    if (pickerState.activeAnchor) {
      if (ref === "__last__") {
        pickerState.activeAnchor.textContent = `${tr.pickerLastUsed} ▾`;
      } else if (ref === "__follow__") {
        pickerState.activeAnchor.textContent = `${lang === "en" ? "Follow main (unset)" : "跟随主模型（未设置）"} ▾`;
      } else if (ctxKey === "agent-fallback") {
        pickerState.activeAnchor.textContent = `${ref} ▾`;
      } else {
        pickerState.activeAnchor.textContent = `${ref} ▾`;
      }
    }
    ov()?.closeAllPopovers?.();
    const label = ref === "__last__" ? tr.pickerLastUsed : ref === "__follow__" ? tr.pickerFollowMain : ref;
    ov()?.toast?.(lang === "en" ? `Selected ${label}` : `已选择 ${label}`);
  }

  // Click delegation for [data-model-picker] triggers & picker options
  document.addEventListener("click", (e) => {
    const trigger = e.target.closest("[data-model-picker]");
    if (trigger) {
      e.stopPropagation();
      openModelPicker(trigger, trigger.dataset.modelPicker || "chat");
      return;
    }

    const opt = e.target.closest("[data-mp-pick-ref]");
    if (opt) {
      const box = opt.closest(".mp-picker");
      const ctxKey = box?.dataset.pickerCtx || pickerState.activeContext || "chat";
      applyPickerSelection(ctxKey, opt.dataset.mpPickRef);
      return;
    }

    const effBtn = e.target.closest("[data-mp-chat-effort]");
    if (effBtn) {
      pickerState.chatEffort = effBtn.dataset.mpChatEffort;
      const box = effBtn.closest(".mp-picker");
      const ref = pickerState.selectedByCtx.chat || "DeepSeek/deepseek-v4-pro";
      const modelId = ref.includes("/") ? ref.slice(ref.indexOf("/") + 1) : ref;
      const lbl = byId("chat-model-label");
      if (lbl) lbl.textContent = `${modelId} · ${effBtn.dataset.mpChatEffortLbl} ▾`;
      if (box) refreshPickerBody(box, "chat");
      return;
    }

    const webBtn = e.target.closest("[data-mp-chat-web]");
    if (webBtn) {
      pickerState.chatWebOn = !pickerState.chatWebOn;
      const box = webBtn.closest(".mp-picker");
      if (box) refreshPickerBody(box, "chat");
    }
  });

  document.addEventListener("input", (e) => {
    if (!e.target?.classList?.contains("mp-picker-input")) return;
    const box = e.target.closest(".mp-picker");
    const ctxKey = box?.dataset.pickerCtx || pickerState.activeContext || "chat";
    pickerState.query = e.target.value;
    pickerState.focusIdx = 0;
    refreshPickerBody(box, ctxKey);
  });

  document.addEventListener("keydown", (e) => {
    const box = document.querySelector(".mp-picker");
    if (!box) return;
    const ctxKey = box.dataset.pickerCtx || pickerState.activeContext || "chat";
    const { flat } = filterPickerEntries(ctxKey, pickerState.query);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (flat.length) {
        pickerState.focusIdx = (pickerState.focusIdx + 1) % flat.length;
        refreshPickerBody(box, ctxKey);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (flat.length) {
        pickerState.focusIdx = (pickerState.focusIdx - 1 + flat.length) % flat.length;
        refreshPickerBody(box, ctxKey);
      }
    } else if (e.key === "Enter" && document.activeElement?.classList?.contains("mp-picker-input")) {
      e.preventDefault();
      const target = flat[pickerState.focusIdx];
      if (target) applyPickerSelection(ctxKey, target.ref);
    } else if (e.key === "Escape") {
      box.remove();
      pickerState.activeContext = null;
      pickerState.activeAnchor = null;
    }
  });

  window.PD.ModelPicker = {
    open: openModelPicker,
    renderChatPopoverHtml(effort = "low", webOn = true) {
      pickerState.chatEffort = effort;
      pickerState.chatWebOn = webOn;
      pickerState.query = "";
      pickerState.focusIdx = 0;
      return `<div class="pop-box cs-model-pop mp-picker" data-picker-ctx="chat">${renderPickerInnerHtml("chat", { effort, webOn, query: "" })}</div>`;
    },
    openDeepLink(kind) {
      if (kind === "chat") {
        const btn = byId("chat-model-label");
        if (btn) openModelPicker(btn, "chat");
      } else if (kind === "requests") {
        const el = document.querySelector('#req-ai-view [data-model-picker="requests"]');
        if (el) openModelPicker(el, "requests");
      } else if (kind === "agent") {
        const el = document.querySelector('[data-model-picker="agent-default"]');
        if (el) openModelPicker(el, "agent-default");
      } else if (kind === "subagent") {
        const el = document.querySelector('[data-model-picker="role-vision"]');
        if (el) openModelPicker(el, "role-vision");
      } else if (kind === "gateway") {
        const el = document.querySelector('[data-model-picker="gateway-rule"]');
        if (el) openModelPicker(el, "gateway-rule");
      } else if (kind === "gw-setup") {
        const el = byId("gw-setup-model-btn");
        if (el) openModelPicker(el, "gw-setup");
      }
    },
  };
})();
