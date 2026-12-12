/* SpanBay Prototype — read states of the list modules (design §6).
 * The "数据状态" control in the prototype bar sets `html[data-ls]`; every list module then shows:
 *   loading  — first read running: nothing in the list or the workspace (no "0 items").
 *   error    — first read failed: workspace placeholder with what/why, Retry and Copy details.
 *   empty    — read succeeded, nothing there: one sentence and the next step.
 *   filtered — no match for the filter: the query restated and "清除筛选".
 *   stale    — a refresh failed over data still shown: "数据可能已过期 · 重试" banner, data kept.
 * Blocks are generated here so the module markup stays the happy path. */
window.PD = window.PD || {};

(() => {
  const MODULES = {
    mock: {
      noun: "Mock 服务",
      error: "无法读取 Mock 服务",
      empty: "还没有 Mock 服务",
      emptyHint: "在本机回环地址上运行带路由、数据桶与回调的 HTTP 服务。",
      actions: [["primary", "新建 Mock 服务", "new-mock"], ["", "导入…", "import-mock"]],
      filter: "Billing",
    },
    flows: {
      noun: "流程",
      error: "无法读取流程",
      empty: "还没有流程",
      emptyHint: "把已保存的请求串成多步流程，带变量提取、断言与分支。",
      actions: [["primary", "新建流程", "new-flow"]],
      filter: "支付",
    },
    history: {
      noun: "历史",
      error: "无法读取历史",
      empty: "工作区还没有记录",
      emptyHint: "请求、流程、集合运行、Mock 服务与智能体发出的请求会自动记录在这里。",
      actions: [],
      filter: "/refunds · 仅失败",
    },
    environments: {
      noun: "环境",
      error: "无法读取环境",
      empty: "还没有环境",
      emptyHint: "用环境区分本地、测试与生产的基础 URL 和凭据。",
      actions: [["primary", "新建环境", "new-env"]],
      filter: "prod",
    },
  };
  const DETAIL = "database is locked (SQLITE_BUSY) · spanbay.db";
  const toast = (msg, tone) => window.SpanBayOverlays?.toast(msg, tone ? { tone } : undefined);

  const block = (state, inner, extraClass = "") =>
    `<div class="ls-block ${extraClass}" data-ls-show="${state}">${inner}</div>`;
  const btns = (list) =>
    list.map(([tone, label, act]) => `<button class="btn btn-sm ${tone ? `btn-${tone}` : ""}" data-ls-act="${act}">${label}</button>`).join("");

  function inject(id, m) {
    const section = document.querySelector(`section[data-module="${id}"]`);
    const pane = section?.querySelector(".pane");
    const work = section?.querySelector(".work");
    if (!pane || !work) return;
    pane.classList.add("ls-host", "ls-list");
    work.classList.add("ls-host", "ls-work");
    const head = pane.querySelector(".pane-head");
    const listBlocks =
      block("stale", `<div class="ls-banner"><i data-ico="alert"></i><span class="flex-1">数据可能已过期 · ${DETAIL}</span><button class="btn btn-sm" data-ls-act="retry">重试</button></div>`, "ls-keep") +
      block("empty", `<div class="ls-inline"><b>${m.empty}</b><span>${m.emptyHint}</span></div>`) +
      block("filtered", `<div class="ls-inline"><b>没有匹配「${m.filter}」的${m.noun}</b><button class="btn btn-sm btn-ghost" data-ls-act="clear-filter">清除筛选</button></div>`);
    (head || pane).insertAdjacentHTML(head ? "afterend" : "afterbegin", listBlocks);
    work.insertAdjacentHTML(
      "afterbegin",
      block("error", `<div class="ls-center"><span class="ls-well"><i data-ico="alert" class="icon"></i></span><b>${m.error}</b><span class="mono ls-detail">${DETAIL}</span><span class="text-muted">数据仍在磁盘上；关闭占用数据库的其他 SpanBay 进程后重试。</span><div class="row-center" style="gap:8px"><button class="btn btn-sm btn-primary" data-ls-act="retry"><i data-ico="refresh"></i> 重试</button><button class="btn btn-sm btn-ghost" data-ls-act="copy">复制技术细节</button></div></div>`) +
      block("empty", `<div class="ls-center"><b>${m.empty}</b><span class="text-muted">${m.emptyHint}</span>${m.actions.length ? `<div class="row-center" style="gap:8px">${btns(m.actions)}</div>` : ""}</div>`),
    );
  }

  function setState(state) {
    document.documentElement.dataset.ls = state;
    document.querySelectorAll("[data-ls-set]").forEach((b) => b.classList.toggle("active", b.dataset.lsSet === state));
  }

  function init() {
    Object.entries(MODULES).forEach(([id, m]) => inject(id, m));
    PD.swapIcons?.();
    setState("ok");
    document.addEventListener("click", (e) => {
      const set = e.target.closest("[data-ls-set]");
      if (set) { setState(set.dataset.lsSet); return; }
      const act = e.target.closest("[data-ls-act]");
      if (!act) return;
      const a = act.dataset.lsAct;
      if (a === "retry") { setState("ok"); toast("已重新读取"); }
      else if (a === "copy") toast("已复制技术细节");
      else if (a === "clear-filter") { setState("ok"); toast("已清除筛选"); }
      else toast(`演示：${act.textContent.trim()}`);
    });
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
