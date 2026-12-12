/* SpanBay Interactive Prototype — Unified ProcessView Datasets (HTTP Flows & Agent Workflows) */
window.PD = window.PD || {};

(() => {
  const HTTP_LEGEND = [
    { label: "DNS", color: "var(--ph-dns)" },
    { label: "TCP/TLS", color: "var(--ph-tls)" },
    { label: "TTFB", color: "var(--ph-wait)" },
    { label: "Body", color: "var(--ph-recv)" },
  ];

  const AGENT_LEGEND = [
    { label: "推理思考", color: "var(--accent-mark)" },
    { label: "工具执行", color: "var(--ok)" },
    { label: "等待审批", color: "var(--warn)" },
  ];

  const httpPhases = (dns, tls, ttfb, body) => [
    { label: "DNS", ms: dns, color: "var(--ph-dns)" },
    { label: "TCP/TLS", ms: tls, color: "var(--ph-tls)" },
    { label: "TTFB", ms: ttfb, color: "var(--ph-wait)" },
    { label: "Body", ms: body, color: "var(--ph-recv)" },
  ];

  const clone = (v) => JSON.parse(JSON.stringify(v));

  const FLOW_PRESETS = {
    ecommerce: {
      id: "ecommerce",
      name: "电商下单支付全链路",
      statusText: "● 全部通过",
      statusTone: "ok",
      defaultLayout: { direction: "lr", align: "center", swimlanes: true, dataFlow: true },
      totalMs: 1420,
      phaseLegend: HTTP_LEGEND,
      runs: [
        { id: "#12", label: "#12 全部通过 · 1.42s", time: "刚刚", status: "ok", summary: "9 通过 · 1 跳过 · 0 失败" },
        { id: "#11", label: "#11 全部通过 · 1.58s", time: "18 分钟前", status: "ok", summary: "9 通过 · 1 跳过 · 0 失败" },
        { id: "#10", label: "#10 支付超时 · 3.12s", time: "昨天 21:14", status: "bad", summary: "5 通过 · 1 失败 · 4 未运行" },
      ],
      lanes: [
        { id: "user", label: "用户中心" },
        { id: "catalog", label: "商品服务" },
        { id: "order", label: "订单交易" },
        { id: "pay", label: "支付履约" },
      ],
      nodes: [
        {
          id: "register", order: 0, kind: "request", lane: "user", method: "POST",
          title: "注册", subtitle: "/api/users/register", metric: "201 · 138 ms", status: "ok",
          startMs: 0, durationMs: 138, phases: httpPhases(12, 24, 86, 16),
          pills: [{ text: "→ user_id", tone: "accent" }],
          extract: "user_id ← $.data.id (u_98241)", assert: "status == 201 && $.data.id 存在（2/2 通过）",
          retry: "不重试 · 超时 5000 ms", dependsOn: [],
          body: `{"code":0,"data":{"id":"u_98241","tier":"vip","created":true}}`,
        },
        {
          id: "login", order: 1, kind: "request", lane: "user", method: "POST",
          title: "登录", subtitle: "/api/auth/login", metric: "200 · 116 ms", status: "ok",
          startMs: 142, durationMs: 116, phases: httpPhases(6, 18, 78, 14),
          pills: [{ text: "→ token (机密)", tone: "warn" }],
          extract: "token ← $.access_token（机密，后续自动脱敏）", assert: "status == 200 && $.access_token 存在",
          retry: "重试 1 次 · 间隔 300 ms", dependsOn: ["register"],
          body: `{"access_token":"••••••9kQ","expires_in":3600,"tier":"vip"}`,
        },
        {
          id: "browse", order: 2, kind: "request", lane: "catalog", method: "GET",
          title: "浏览商品", subtitle: "/api/catalog/items?hot=1", metric: "200 · 154 ms", status: "ok",
          startMs: 262, durationMs: 154, phases: httpPhases(8, 20, 94, 32),
          pills: [{ text: "→ sku_id", tone: "accent" }, { text: "→ amount" }],
          extract: "sku_id ← $.items[0].sku · amount ← $.items[0].price (299)", assert: "status == 200 && $.items.length > 0",
          retry: "不重试", dependsOn: ["login"],
          body: `{"items":[{"sku":"SKU-PRO-88","title":"机械键盘","price":299,"stock":42}]}`,
        },
        {
          id: "order", order: 3, kind: "request", lane: "order", method: "POST",
          title: "下单", subtitle: "/api/orders · {{sku_id}}", metric: "201 · 182 ms", status: "ok",
          startMs: 420, durationMs: 182, phases: httpPhases(5, 16, 141, 20),
          pills: [{ text: "← {{token}}" }, { text: "→ order_id", tone: "accent" }],
          extract: "order_id ← $.order_id (ord_20261127_881)", assert: "status == 201 && $.total == {{amount}}",
          retry: "不重试 · 幂等键已附带", dependsOn: ["browse"],
          body: `{"order_id":"ord_20261127_881","sku":"SKU-PRO-88","total":299,"status":"pending_pay"}`,
        },
        {
          id: "route", order: 4, kind: "condition", lane: "order",
          title: "金额与会员路由", subtitle: "2 条出口 · 命中：标准支付", metric: "2 ms", status: "ok",
          startMs: 604, durationMs: 12,
          pills: [{ text: "命中：amount ≥ 100", tone: "ok" }],
          branches: [
            { label: "标准支付（并行锁库+支付）", expr: "{{amount}} >= 100", targets: ["lock_stock", "pay"], matched: true },
            { label: "免单直通（0 元体验单）", expr: "{{amount}} == 0", targets: ["free_pass"], matched: false },
          ],
          dependsOn: ["order"],
        },
        {
          id: "lock_stock", order: 5, kind: "request", lane: "catalog", method: "POST",
          title: "并行 · 锁定库存", subtitle: "/api/inventory/lock", metric: "200 · 164 ms", status: "ok",
          startMs: 620, durationMs: 164, phases: httpPhases(4, 14, 126, 20),
          pills: [{ text: "并行波次", tone: "accent" }, { text: "← {{order_id}}" }],
          extract: "lock_id ← $.lock_id (lk_7710)", assert: "status == 200 && $.locked == true",
          retry: "重试 2 次（429/5xx）", dependsOn: ["route"],
          body: `{"lock_id":"lk_7710","order_id":"ord_20261127_881","locked":true}`,
        },
        {
          id: "pay", order: 6, kind: "request", lane: "pay", method: "POST",
          title: "并行 · 支付", subtitle: "/api/payments/charge", metric: "200 · 288 ms", status: "ok",
          startMs: 620, durationMs: 288, phases: httpPhases(9, 26, 224, 29),
          pills: [{ text: "并行波次", tone: "accent" }, { text: "→ payment_id", tone: "accent" }],
          extract: "payment_id ← $.payment_id (pay_01J9X)", assert: "status == 200 && $.paid == true",
          retry: "重试 1 次（网络超时）", dependsOn: ["route"],
          body: `{"payment_id":"pay_01J9X","order_id":"ord_20261127_881","paid":true,"amount":299}`,
        },
        {
          id: "free_pass", order: 7, kind: "request", lane: "order", method: "POST",
          title: "免单直通确认", subtitle: "/api/orders/free-pass", metric: "已跳过", status: "skipped",
          startMs: 620, durationMs: 0,
          pills: [{ text: "分支未命中" }],
          extract: "—", assert: "status == 200",
          retry: "不重试", dependsOn: ["route"],
          body: `// 条件分支「免单直通」未命中，引擎自动跳过此分支。`,
        },
        {
          id: "join_pay", order: 8, kind: "join", lane: "order",
          title: "并发汇合点", subtitle: "等待 2 路并行全部完成", metric: "屏障 · 0 ms", status: "ok",
          startMs: 912, durationMs: 12,
          pills: [{ text: "2/2 到达 · 按序合并变量", tone: "ok" }],
          dependsOn: ["lock_stock", "pay"],
        },
        {
          id: "order_done", order: 9, kind: "request", lane: "order", method: "POST",
          title: "订单完成", subtitle: "/api/orders/{{order_id}}/confirm", metric: "200 · 148 ms", status: "ok",
          startMs: 928, durationMs: 148, phases: httpPhases(4, 12, 114, 18),
          pills: [{ text: "← {{order_id}}" }, { text: "← {{payment_id}}" }],
          extract: "—", assert: "status == 200 && $.status == \"confirmed\"",
          retry: "不重试", dependsOn: ["join_pay"],
          body: `{"order_id":"ord_20261127_881","status":"confirmed","payment_id":"pay_01J9X"}`,
        },
        {
          id: "ship", order: 10, kind: "request", lane: "pay", method: "POST",
          title: "发货完成", subtitle: "/api/fulfillment/ship", metric: "200 · 172 ms", status: "ok",
          startMs: 1080, durationMs: 172, phases: httpPhases(6, 18, 128, 20),
          pills: [{ text: "→ tracking_no", tone: "accent" }],
          extract: "tracking_no ← $.tracking_no (SF1992014)", assert: "status == 200 && $.shipped == true",
          retry: "重试 1 次", dependsOn: ["order_done"],
          body: `{"order_id":"ord_20261127_881","shipped":true,"tracking_no":"SF1992014"}`,
        },
        {
          id: "settle", order: 11, kind: "request", lane: "pay", method: "POST",
          title: "交易完成", subtitle: "/api/orders/{{order_id}}/settle", metric: "200 · 156 ms", status: "ok",
          startMs: 1258, durationMs: 156, phases: httpPhases(5, 14, 118, 19),
          pills: [{ text: "断言 3/3 ✓", tone: "ok" }],
          extract: "—", assert: "status == 200 && $.status == \"completed\" && $.settled == true",
          retry: "不重试", dependsOn: ["ship"],
          body: `{"order_id":"ord_20261127_881","status":"completed","settled":true,"tracking_no":"SF1992014"}`,
        },
      ],
      edges: [
        { from: "register", to: "login", layer: "control", tone: "ok" },
        { from: "login", to: "browse", layer: "control", tone: "ok" },
        { from: "browse", to: "order", layer: "control", tone: "ok" },
        { from: "order", to: "route", layer: "control", tone: "ok" },
        { from: "route", to: "lock_stock", layer: "control", tone: "ok", label: "amount ≥ 100" },
        { from: "route", to: "pay", layer: "control", tone: "ok", label: "并行支付" },
        { from: "route", to: "free_pass", layer: "control", tone: "skipped", label: "免单体验" },
        { from: "lock_stock", to: "join_pay", layer: "control", tone: "ok" },
        { from: "pay", to: "join_pay", layer: "control", tone: "ok" },
        { from: "join_pay", to: "order_done", layer: "control", tone: "ok" },
        { from: "order_done", to: "ship", layer: "control", tone: "ok" },
        { from: "ship", to: "settle", layer: "control", tone: "ok" },
        // Layered DataFlow edges (visible on node focus or toggle)
        { from: "login", to: "order", layer: "data", label: "{{token}}" },
        { from: "login", to: "pay", layer: "data", label: "{{token}}" },
        { from: "order", to: "pay", layer: "data", label: "{{order_id}}" },
        { from: "order", to: "order_done", layer: "data", label: "{{order_id}}" },
        { from: "pay", to: "order_done", layer: "data", label: "{{payment_id}}" },
        { from: "order", to: "settle", layer: "data", label: "{{order_id}}" },
      ],
    },

    linear8: {
      id: "linear8",
      name: "线性注册到交易（8 步折行）",
      statusText: "● 全部通过",
      statusTone: "ok",
      defaultLayout: { direction: "serpentine", align: "center", swimlanes: false, dataFlow: true },
      totalMs: 1180,
      phaseLegend: HTTP_LEGEND,
      runs: [
        { id: "#8", label: "#8 全部通过 · 1.18s", time: "5 分钟前", status: "ok", summary: "8 通过 · 0 失败" },
        { id: "#7", label: "#7 全部通过 · 1.24s", time: "昨天", status: "ok", summary: "8 通过 · 0 失败" },
      ],
      lanes: [
        { id: "user", label: "用户中心" },
        { id: "trade", label: "交易链路" },
      ],
      nodes: [
        { id: "s1", order: 0, kind: "request", lane: "user", method: "POST", title: "1. 注册", subtitle: "/users/register", metric: "201 · 130 ms", status: "ok", startMs: 0, durationMs: 130, phases: httpPhases(10, 20, 82, 18), pills: [{ text: "→ user_id", tone: "accent" }], extract: "user_id ← $.id", assert: "status == 201", retry: "不重试", dependsOn: [], body: `{"id":"u_101"}` },
        { id: "s2", order: 1, kind: "request", lane: "user", method: "POST", title: "2. 登录", subtitle: "/auth/login", metric: "200 · 112 ms", status: "ok", startMs: 134, durationMs: 112, phases: httpPhases(6, 16, 76, 14), pills: [{ text: "→ token (机密)", tone: "warn" }], extract: "token ← $.token", assert: "status == 200", retry: "不重试", dependsOn: ["s1"], body: `{"token":"••••"}` },
        { id: "s3", order: 2, kind: "request", lane: "trade", method: "GET", title: "3. 浏览商品", subtitle: "/catalog/items", metric: "200 · 148 ms", status: "ok", startMs: 250, durationMs: 148, phases: httpPhases(6, 18, 96, 28), pills: [{ text: "→ sku_id", tone: "accent" }], extract: "sku_id ← $.items[0].sku", assert: "status == 200", retry: "不重试", dependsOn: ["s2"], body: `{"items":[{"sku":"SKU-01"}]}` },
        { id: "s4", order: 3, kind: "request", lane: "trade", method: "POST", title: "4. 下单", subtitle: "/orders", metric: "201 · 174 ms", status: "ok", startMs: 402, durationMs: 174, phases: httpPhases(5, 16, 132, 21), pills: [{ text: "→ order_id", tone: "accent" }], extract: "order_id ← $.order_id", assert: "status == 201", retry: "不重试", dependsOn: ["s3"], body: `{"order_id":"ord_881"}` },
        { id: "s5", order: 4, kind: "request", lane: "trade", method: "POST", title: "5. 支付", subtitle: "/payments/charge", metric: "200 · 214 ms", status: "ok", startMs: 580, durationMs: 214, phases: httpPhases(8, 22, 160, 24), pills: [{ text: "← {{order_id}}" }], extract: "payment_id ← $.id", assert: "status == 200", retry: "重试 1 次", dependsOn: ["s4"], body: `{"id":"pay_01","paid":true}` },
        { id: "s6", order: 5, kind: "request", lane: "trade", method: "POST", title: "6. 订单完成", subtitle: "/orders/{{order_id}}/confirm", metric: "200 · 122 ms", status: "ok", startMs: 798, durationMs: 122, phases: httpPhases(4, 12, 92, 14), pills: [{ text: "断言 2/2 ✓", tone: "ok" }], extract: "—", assert: "status == 200", retry: "不重试", dependsOn: ["s5"], body: `{"status":"confirmed"}` },
        { id: "s7", order: 6, kind: "request", lane: "trade", method: "POST", title: "7. 发货完成", subtitle: "/fulfillment/ship", metric: "200 · 140 ms", status: "ok", startMs: 924, durationMs: 140, phases: httpPhases(5, 14, 104, 17), pills: [{ text: "→ tracking_no", tone: "accent" }], extract: "tracking_no ← $.no", assert: "status == 200", retry: "不重试", dependsOn: ["s6"], body: `{"no":"SF1992"}` },
        { id: "s8", order: 7, kind: "request", lane: "trade", method: "POST", title: "8. 交易完成", subtitle: "/orders/{{order_id}}/settle", metric: "200 · 110 ms", status: "ok", startMs: 1068, durationMs: 110, phases: httpPhases(4, 12, 80, 14), pills: [{ text: "终态通过", tone: "ok" }], extract: "—", assert: "$.status == \"completed\"", retry: "不重试", dependsOn: ["s7"], body: `{"status":"completed"}` },
      ],
      edges: [
        { from: "s1", to: "s2", layer: "control", tone: "ok" },
        { from: "s2", to: "s3", layer: "control", tone: "ok" },
        { from: "s3", to: "s4", layer: "control", tone: "ok" },
        { from: "s4", to: "s5", layer: "control", tone: "ok" },
        { from: "s5", to: "s6", layer: "control", tone: "ok" },
        { from: "s6", to: "s7", layer: "control", tone: "ok" },
        { from: "s7", to: "s8", layer: "control", tone: "ok" },
        { from: "s2", to: "s4", layer: "data", label: "{{token}}" },
        { from: "s4", to: "s8", layer: "data", label: "{{order_id}}" },
      ],
    },

    billing: {
      id: "billing",
      name: "Create invoice then refund",
      statusText: "◆ 1 项断言未通过",
      statusTone: "bad",
      defaultLayout: { direction: "lr", align: "center", swimlanes: false, dataFlow: true },
      totalMs: 846,
      phaseLegend: HTTP_LEGEND,
      runs: [
        { id: "#5", label: "#5 断言失败 · 846ms", time: "2 分钟前", status: "bad", summary: "2 通过 · 1 失败" },
      ],
      lanes: [{ id: "billing", label: "Billing API" }],
      nodes: [
        { id: "b1", order: 0, kind: "request", lane: "billing", method: "POST", title: "Login", subtitle: "/auth/token", metric: "200 · 118 ms", status: "ok", startMs: 0, durationMs: 118, phases: httpPhases(8, 16, 80, 14), pills: [{ text: "→ token", tone: "warn" }], extract: "token ← $.access_token", assert: "status == 200", retry: "重试 1 次", dependsOn: [], body: `{"access_token":"••••"}` },
        { id: "b2", order: 1, kind: "request", lane: "billing", method: "POST", title: "Create invoice", subtitle: "/invoices", metric: "201 · 212 ms", status: "ok", startMs: 122, durationMs: 212, phases: httpPhases(6, 18, 168, 20), pills: [{ text: "→ invoice_id", tone: "accent" }], extract: "invoice_id ← $.id", assert: "status == 201", retry: "不重试", dependsOn: ["b1"], body: `{"id":"inv_01J9X3K2P8","amount":12400}` },
        { id: "b3", order: 2, kind: "request", lane: "billing", method: "POST", title: "Refund invoice", subtitle: "/refunds · {{invoice_id}}", metric: "202 · 断言失败", status: "bad", startMs: 338, durationMs: 508, phases: httpPhases(8, 20, 452, 28), pills: [{ text: "status == 200 失败", tone: "bad" }], extract: "refund_id ← $.refund_id", assert: "status == 200（实际收到 202 Accepted）", retry: "断言失败不重试", dependsOn: ["b2"], body: `{"refund_id":"re_01J9X7Q2W1","status":"pending_settlement"}` },
      ],
      edges: [
        { from: "b1", to: "b2", layer: "control", tone: "ok" },
        { from: "b2", to: "b3", layer: "control", tone: "bad" },
        { from: "b2", to: "b3", layer: "data", label: "{{invoice_id}}" },
      ],
    },
  };

  window.PD.FLOW_PRESETS = FLOW_PRESETS;
  window.PD.clonePreset = (id) => clone(FLOW_PRESETS[id] || FLOW_PRESETS.ecommerce);
})();
