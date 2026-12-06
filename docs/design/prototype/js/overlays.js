/* SpanBay Prototype — Unified Overlay Engine (Dialogs, Wizards, Drawers, Popovers, Toasts) */
window.SpanBayOverlays = (() => {
  const byId = window.PD.byId;
  const dialogRoot = () => byId("dialog-root");
  const drawerRoot = () => byId("drawer-root");
  const popRoot = () => byId("popover-root");
  const toastRoot = () => byId("toast-root");

  const wizardState = {
    sniffStep: 1,
    sniffName: "relay.acme.dev",
    sniffUrl: "https://relay.acme.dev",
    sniffKey: "sk-demo-7f3c",
    sniffKeyVisible: false,
    sniffAdvOpen: false,
    sniffPresetUrl: "https://relay.acme.dev",
    sniffPresetName: "relay.acme.dev",
    connectTool: "claude",
    snippetLang: "curl",
    importTab: "import",
    mockName: undefined,
    mockPort: "3001",
  };
  const rmState = {
    runIdx: 0,
    view: "graph",
    direction: "lr",
    align: "center",
    swimlanes: true,
    zoom: 1,
    selectedId: "root",
    pinned: {},
  };

  function renderRunMonitor() {
    const runs = window.PD?.AGENT_WORKFLOWS || [];
    const model = runs[rmState.runIdx] || runs[0];
    const stage = byId("rm-stage-main");
    const detail = byId("rm-node-detail");
    if (!model || !stage || !detail) return;
    if (!model.nodes.some((n) => n.id === rmState.selectedId)) {
      rmState.selectedId = model.nodes[0]?.id || null;
    }

    const lbl = byId("rm-run-label");
    if (lbl) lbl.textContent = model.runLabel;
    const kpiBox = byId("rm-kpis");
    if (kpiBox) {
      kpiBox.innerHTML = model.kpis
        .map((k) => `<span class="tag ${k.tone === "text-warn" ? "tag-warn" : k.tone === "text-ok" ? "tag-ok" : ""}"><b>${k.label}</b> ${k.val}</span>`)
        .join("");
    }
    const root = byId("rm-canvas-root");
    root?.querySelectorAll("[data-rm-view]").forEach((b) => b.classList.toggle("active", b.dataset.rmView === rmState.view));
    root?.querySelectorAll("[data-rm-dir]").forEach((b) => b.classList.toggle("active", b.dataset.rmDir === rmState.direction));
    const lanesBtn = byId("rm-toggle-lanes");
    if (lanesBtn) lanesBtn.classList.toggle("tag-accent", rmState.swimlanes);
    const alignBtn = byId("rm-toggle-align");
    if (alignBtn) {
      alignBtn.classList.toggle("tag-accent", rmState.align === "center");
      alignBtn.textContent = rmState.align === "center" ? "居中" : "顶对齐";
    }
    const resetBtn = byId("rm-reset-layout");
    if (resetBtn) resetBtn.hidden = Object.keys(rmState.pinned).length === 0;
    const zoomLbl = byId("rm-zoom-lbl");
    if (zoomLbl) zoomLbl.textContent = `${Math.round(rmState.zoom * 100)}%`;

    const pv = window.PD?.ProcessView;
    const opts = {
      instanceId: "rm",
      editable: false,
      onSelect: (id) => { rmState.selectedId = id; renderRunMonitor(); },
      onBlankClick: () => { rmState.selectedId = null; renderRunMonitor(); },
      onMutate: () => renderRunMonitor(),
      onLaneChange: (node, band) => toast(`已将「${node.title}」移入泳道「${band.label}」`),
    };

    if (rmState.view === "changes") {
      stage.innerHTML = `
        <div class="pv-steps-wrap">
          <div class="card-panel">
            <div class="card-panel-head">
              <span><b>crates/spanbay-core/src/llm/router.rs</b></span>
              <span class="mono"><span class="text-ok">+18</span> <span class="text-bad">-4</span></span>
            </div>
            <div class="diff-box" style="margin-top:0">
              <div class="diff-head"><span>@@ -212,7 +212,8 @@ impl Router</span><button type="button" class="btn btn-sm" data-toast="已从编辑前快照撤销 router.rs 改动">撤销此文件改动</button></div>
              <div class="diff-row">  214   match status {</div>
              <div class="diff-row del">- 215     429 | 500..=599 =&gt; breaker.trip(target, Duration::from_secs(60)),</div>
              <div class="diff-row add">+ 215     429 =&gt; honor_retry_after(&amp;headers, MAX_RETRY_WAIT),</div>
              <div class="diff-row add">+ 216     500..=599 =&gt; breaker.record_failure(target, FAILURES_BEFORE_TRIP),</div>
            </div>
          </div>
        </div>`;
    } else if (rmState.view === "steps") {
      pv?.renderSteps(stage, model, rmState, opts);
    } else if (rmState.view === "timeline") {
      pv?.renderTimeline(stage, model, rmState, opts);
    } else {
      pv?.renderGraph(stage, model, rmState, opts);
    }

    const selNode = model.nodes.find((n) => n.id === rmState.selectedId);
    detail.hidden = !selNode || rmState.view === "changes";
    if (selNode) {
      const toneCls = selNode.status === "warn" ? "tag-warn" : selNode.status === "bad" ? "tag-bad" : "tag-ok";
      const laneName = model.lanes?.find((l) => l.id === selNode.lane)?.label || "默认";
      detail.innerHTML = `
        <div class="pane-head">
          <span class="pane-title truncate" style="font-size:13px">${selNode.title}</span>
          <button type="button" class="btn-icon" data-rm-close-detail title="关闭详情">×</button>
        </div>
        <div class="pv-inspector-body">
          <div class="row-between"><span class="tag ${toneCls}">${selNode.metric || "已完成"}</span><span class="tag">泳道：${laneName}</span></div>
          <div class="card-panel">
            <div class="card-panel-head"><span>执行信息</span></div>
            <div class="fs-xs text-muted">模型：<code class="text-ink1">${selNode.model || "—"}</code></div>
            <div class="fs-xs text-muted">统计：<b class="mono text-ink1">${selNode.meta || selNode.metric || "—"}</b></div>
          </div>
          ${window.PD?.renderPayloadBlock ? window.PD.renderPayloadBlock(selNode.log || "无日志", { title: "节点摘要与输出" }) : `<div class="code-box fs-2xs" style="white-space:pre-wrap">${selNode.log || "无日志"}</div>`}
          ${selNode.status === "warn" ? `<button type="button" class="btn btn-sm btn-primary" data-action="close-dialog" data-nav-to="chat">前往对话关卡区审批 →</button>` : ""}
        </div>`;
    }
  }

  function toast(msg, opts = {}) {
    const { tone = "ok", undo } = opts;
    const host = toastRoot();
    if (!host) return;
    const el = document.createElement("div");
    el.className = `toast-item ${tone}`;
    const dot = document.createElement("span");
    dot.className = `dot dot-${tone === "bad" ? "bad" : tone === "warn" ? "warn" : "ok"}`;
    const body = document.createElement("span");
    body.className = "toast-msg";
    body.textContent = String(msg ?? "");
    el.append(dot, body);
    if (undo) {
      const btn = document.createElement("button");
      btn.className = "btn btn-sm";
      btn.textContent = "撤销";
      btn.onclick = () => { undo(); el.remove(); };
      el.appendChild(btn);
    }
    const x = document.createElement("button");
    x.className = "btn-icon";
    x.textContent = "×";
    x.onclick = () => el.remove();
    el.appendChild(x);
    host.appendChild(el);
    setTimeout(() => el.remove(), undo ? 6500 : 3200);
  }

  const closeAllPopovers = () => { const r = popRoot(); if (r) r.innerHTML = ""; };
  const closeDialog = () => {
    const r = dialogRoot();
    if (r) r.innerHTML = "";
    wizardState.mockName = undefined;
    wizardState.mockPort = "3001";
  };
  const closeDrawer = () => { const r = drawerRoot(); if (r) r.innerHTML = ""; };

  function openPopover(id, anchorEl, ctx = {}) {
    closeAllPopovers();
    const root = popRoot();
    const render = window.PD?.POPOVER_TEMPLATES?.[id];
    if (!root || !anchorEl || !render) return;

    const rect = anchorEl.getBoundingClientRect();
    window.PD.envUi = window.PD.envUi || {
      activeProfileId: "corp-vpn",
      quickProxyMode: "system",
      activeEnv: "Staging",
      activeEnvColor: "green",
      flowPinned: false,
      flowEnv: "Staging",
      flowEnvColor: "green",
      qvTab: "all",
      qvTenantResolved: false,
    };
    window.PD.envUi.lastPopId = id;
    window.PD.envUi.lastPopAnchor = anchorEl;
    if (anchorEl.dataset.insertTarget) {
      window.PD.envUi.insertTarget = anchorEl.dataset.insertTarget;
      window.PD.envUi.insertReplace = anchorEl.dataset.insertReplace === "1";
    }
    const box = document.createElement("div");
    box.className = "pop-box";
    if (id === "var-inspect" || id === "global-proxy") box.style.minWidth = "332px";
    box.dataset.popId = id;
    box.innerHTML = render(ctx);
    root.appendChild(box);

    const bw = box.offsetWidth || 270;
    const bh = box.offsetHeight || 220;
    let left = Math.min(rect.left, window.innerWidth - bw - 12);
    let top = rect.bottom + 6;
    if (top + bh > window.innerHeight - 12) top = Math.max(12, rect.top - bh - 6);
    if (left < 12) left = 12;
    box.style.left = `${left}px`;
    box.style.top = `${top}px`;
    if (id === "req-new") {
      box.setAttribute("role", "menu");
      box.style.minWidth = "224px";
      const enabled = () => [...box.querySelectorAll(".pop-opt:not(:disabled)")];
      const setActive = (idx) => {
        const items = enabled();
        if (!items.length) return;
        const next = ((idx % items.length) + items.length) % items.length;
        items.forEach((el, i) => el.classList.toggle("active", i === next));
      };
      setActive(0);
      box.addEventListener("mousemove", (ev) => {
        const opt = ev.target.closest(".pop-opt:not(:disabled)");
        if (!opt) return;
        const idx = enabled().indexOf(opt);
        if (idx >= 0) setActive(idx);
      });
    }
  }

  function syncSniffDialogUi() {
    const missing = !wizardState.sniffName.trim() || !wizardState.sniffUrl.trim();
    const goBtn = byId("sniff-go-btn");
    const unvBtn = byId("sniff-unverified-btn");
    const next3Btn = byId("sniff-next-3-btn");
    if (goBtn) goBtn.disabled = missing;
    if (unvBtn) {
      unvBtn.disabled = missing;
      const disp = wizardState.sniffName.trim() || "未命名服务商";
      unvBtn.dataset.dialogDone = `已添加未验证服务商「${disp}」`;
    }
    if (next3Btn) next3Btn.disabled = !wizardState.sniffName.trim();
    const pill = byId("sniff-origin-pill");
    if (pill) {
      let origin = "";
      try {
        if (wizardState.sniffUrl.trim()) origin = new URL(wizardState.sniffUrl.trim()).origin;
      } catch {
        origin = "";
      }
      pill.textContent = origin ? `Origin: ${origin}` : "";
      pill.hidden = !origin;
    }
  }

  function syncNewMockDialogUi() {
    const nameInp = byId("new-mock-name");
    const portInp = byId("new-mock-port");
    const portBox = byId("new-mock-port-box");
    const portErr = byId("new-mock-port-err");
    const submitBtn = byId("new-mock-submit");
    if (!nameInp || !portInp || !submitBtn) return;
    const isEn = window.PD?.isEnglish?.() === true;
    const nameVal = nameInp.value.trim();
    const portRaw = portInp.value.trim();
    const portNum = /^\d+$/.test(portRaw) ? Number(portRaw) : 0;
    const portOk = Number.isInteger(portNum) && portNum >= 1 && portNum <= 65535;
    const nameOk = nameVal.length > 0;
    if (portBox) portBox.classList.toggle("invalid", !portOk);
    if (portErr) portErr.hidden = portOk;
    submitBtn.disabled = !(nameOk && portOk);
    if (nameOk && portOk) {
      submitBtn.dataset.dialogDone = isEn
        ? `Created mock server "${nameVal}" (127.0.0.1:${portNum})`
        : `已新建 Mock 服务「${nameVal}」(127.0.0.1:${portNum})`;
    }
  }

  function bindConfirmGate(checkboxId, buttonId) {
    const ack = byId(checkboxId);
    const btn = byId(buttonId);
    if (ack && btn) ack.onchange = () => { btn.disabled = !ack.checked; };
  }

  function openDialog(id) {
    closeAllPopovers();
    const cmd = byId("cmd-modal");
    if (cmd) cmd.hidden = true;
    const wire = byId("wire-popover");
    if (wire) wire.hidden = true;

    const spec = window.PD?.renderDialogSpec?.(id, wizardState);
    const root = dialogRoot();
    if (!spec || !root) return;

    const existing = root.querySelector(`.dialog-box[data-dialog-id="${id}"]`);
    const titleHtml = `${spec.tone === "danger" ? `<span class="dot dot-bad"></span>` : spec.tone === "warn" ? `<span class="dot dot-warn"></span>` : ""}${spec.title}`;
    const headInner = spec.subtitle
      ? `<div class="dialog-head-col"><span class="dialog-title">${titleHtml}</span><span class="dialog-sub">${spec.subtitle}</span></div>`
      : `<span class="dialog-title">${titleHtml}</span>`;
    if (existing) {
      existing.className = `dialog-box ${spec.size || ""} ${spec.tone || ""}`;
      const hEl = existing.querySelector(".dialog-head");
      const bEl = existing.querySelector(".dialog-body");
      const fEl = existing.querySelector(".dialog-foot");
      if (hEl) {
        hEl.innerHTML = `${headInner}<button class="btn-icon" data-action="close-dialog" title="关闭 (Esc)">×</button>`;
      }
      if (bEl) bEl.innerHTML = spec.body;
      if (fEl) fEl.innerHTML = spec.foot;
    } else {
      root.innerHTML = `
        <div class="dialog-scrim" data-scrim="dialog">
          <div class="dialog-box ${spec.size || ""} ${spec.tone || ""}" role="dialog" aria-modal="true" data-dialog-id="${id}">
            <div class="dialog-head">
              ${headInner}
              <button class="btn-icon" data-action="close-dialog" title="关闭 (Esc)">×</button>
            </div>
            <div class="dialog-body">${spec.body}</div>
            <div class="dialog-foot">${spec.foot}</div>
          </div>
        </div>`;
    }
    bindConfirmGate("full-access-ack", "full-access-confirm");
    bindConfirmGate("secret-export-ack", "secret-export-confirm");
    if (id === "add-provider") {
      syncSniffDialogUi();
      if (wizardState.sniffStep === 1 && !wizardState.sniffName.trim()) {
        byId("sniff-name")?.focus();
      }
    }
    if (id === "run-monitor") renderRunMonitor();
    if (id === "new-mock") {
      syncNewMockDialogUi();
      const nameInp = byId("new-mock-name");
      if (nameInp) { nameInp.focus(); nameInp.select(); }
    }
    if (id === "new-collection") {
      const inp = byId("new-col-name");
      const btn = byId("new-col-submit");
      if (btn && inp) btn.disabled = !inp.value.trim();
      if (inp) { inp.focus(); inp.select(); }
    }
    if (id === "new-folder") {
      const inp = byId("new-fld-name");
      const btn = byId("new-fld-submit");
      if (btn && inp) btn.disabled = !inp.value.trim();
      if (inp) { inp.focus(); inp.select(); }
    }
    if (id === "save-as") {
      const inp = byId("save-as-name");
      if (inp) { inp.focus(); inp.select(); }
    }
  }

  function openDrawer(id) {
    closeAllPopovers();
    const wire = byId("wire-popover");
    if (wire) wire.hidden = true;
    const root = drawerRoot();
    const spec = window.PD?.DRAWER_SPECS?.[id];
    if (!root || !spec) return;

    root.innerHTML = `
      <div class="drawer-scrim" data-scrim="drawer">
        <div class="drawer-box ${spec.size || ""}" role="dialog" aria-label="${spec.title}">
          <div class="dialog-head">
            <div class="col-stack-sm" style="gap:2px;min-width:0">
              <span class="dialog-title">${spec.title}</span>
              ${spec.subtitle ? `<span class="fs-xs text-muted">${spec.subtitle}</span>` : ""}
            </div>
            <button class="btn-icon" data-action="close-drawer">×</button>
          </div>
          <div class="dialog-body">${spec.body}</div>
          ${spec.foot ? `<div class="dialog-foot">${spec.foot}</div>` : ""}
        </div>
      </div>`;
  }

  document.addEventListener("click", (e) => {
    const scrim = e.target.closest("[data-scrim]");
    if (scrim && e.target === scrim) {
      if (scrim.dataset.scrim === "dialog") closeDialog();
      if (scrim.dataset.scrim === "drawer") closeDrawer();
      return;
    }

    const t = e.target.closest("[data-modal], [data-drawer], [data-popover], [data-action], [data-new-req], [data-dialog-done], [data-dialog-undo], [data-drawer-done], [data-pop-toast], [data-pick-method], [data-pick-env], [data-pick-flow-env], [data-pick-profile], [data-insert-global-ref], [data-qv-tab], [data-qv-define], [data-pick-perm], [data-pick-model], [data-pick-ai-proto], [data-pick-range], [data-pick-which], [data-pick-proxy], [data-pick-basis], [data-pick-curr], [data-pick-unlisted-prov], [data-pick-flow-run], [data-pick-lang], [data-rm-view], [data-rm-dir], [data-rm-toggle], [data-rm-reset], [data-rm-zoom], [data-rm-run-prev], [data-rm-run-next], [data-rm-close-detail], [data-sniff-step], [data-sniff-preset], [data-sniff-toggle-key], [data-sniff-toggle-adv], [data-connect-tool], [data-snippet-lang], [data-import-tab], [data-toast]");
    if (!t) {
      if (!e.target.closest(".pop-box")) closeAllPopovers();
      return;
    }

    if (t.dataset.popover) {
      e.stopPropagation();
      if (
        t.dataset.popover === "req-new" &&
        popRoot()?.querySelector('.pop-box[data-pop-id="req-new"]')
      ) {
        closeAllPopovers();
        return;
      }
      openPopover(t.dataset.popover, t);
      return;
    }
    if (t.dataset.newReq) {
      const kind = t.dataset.newReq;
      closeAllPopovers();
      const tabbar = document.querySelector(".doc-tabbar");
      const plusBtn = tabbar?.querySelector('[data-action="new-req-tab"]');
      if (tabbar && plusBtn) {
        const tab = document.createElement("button");
        tab.type = "button";
        tab.className = "doc-tab active";
        if (kind === "ai") {
          tab.dataset.reqMode = "ai";
          tab.innerHTML = `<span class="tag tag-accent" style="height:17px;padding:0 5px">AI</span> 未命名 AI 请求 <span class="dirty-dot"></span><span class="doc-tab-x">×</span>`;
          document.querySelector('[data-req-mode="ai"][data-req-primary="ai"]')?.click();
        } else if (kind === "graphql") {
          tab.dataset.reqMode = "http";
          tab.innerHTML = `<span class="m-post">POST</span> 未命名 GraphQL <span class="dirty-dot"></span><span class="doc-tab-x">×</span>`;
          document.querySelector('[data-req-mode="http"][data-req-primary="http"]')?.click();
          document.querySelector('[data-tab-group="req-ed"] [data-tab="body"]')?.click();
        } else {
          tab.dataset.reqMode = "http";
          tab.innerHTML = `<span class="m-get">GET</span> 未命名请求 <span class="dirty-dot"></span><span class="doc-tab-x">×</span>`;
          document.querySelector('[data-req-mode="http"][data-req-primary="http"]')?.click();
        }
        tabbar.querySelectorAll(".doc-tab").forEach((el) => el.classList.remove("active"));
        tabbar.insertBefore(tab, plusBtn);
      }
      const label = kind === "ai" ? "AI API 调试" : kind === "graphql" ? "GraphQL 请求" : "HTTP 请求";
      toast(`已新建空白 ${label} 标签页`);
      return;
    }
    if (t.dataset.modal) {
      if (t.dataset.modal === "add-mcp" && window.PD.McpUi) { window.PD.McpUi.openNew("form"); return; }
      if (t.dataset.modal === "mcp-json" && window.PD.McpUi) { window.PD.McpUi.openNew("json"); return; }
      if (t.dataset.modal === "add-provider") {
        wizardState.sniffStep = 1;
        wizardState.sniffKeyVisible = false;
        wizardState.sniffAdvOpen = false;
      }
      if (t.dataset.modal === "import-export") wizardState.importTab = "import";
      if (t.dataset.modal === "new-mock") {
        wizardState.mockName = undefined;
        wizardState.mockPort = "3001";
      }
      if (t.dataset.modal === "run-monitor") {
        if (t.dataset.rmRunIdx !== undefined) rmState.runIdx = Number(t.dataset.rmRunIdx) || 0;
        rmState.view = t.dataset.rmInitialTab || "graph";
        rmState.pinned = {};
      }
      openDialog(t.dataset.modal);
      return;
    }
    if (t.dataset.drawer) { openDrawer(t.dataset.drawer); return; }
    if (t.dataset.sniffStep) {
      const nextStep = Number(t.dataset.sniffStep);
      if (nextStep > 1 && !wizardState.sniffName.trim()) {
        toast("请先输入服务商名称", { tone: "warn" });
        (byId("sniff-name") || byId("sniff-name-step2"))?.focus();
        return;
      }
      if (nextStep === 2 && !wizardState.sniffUrl.trim()) {
        toast("请先输入基础 URL 或选择一个预设", { tone: "warn" });
        byId("sniff-base-url")?.focus();
        return;
      }
      wizardState.sniffStep = nextStep;
      openDialog("add-provider");
      return;
    }
    if (t.dataset.sniffPreset) {
      const url = t.dataset.sniffPreset;
      const pname = t.dataset.sniffPresetName || "";
      const prevPresetName = wizardState.sniffPresetName;
      wizardState.sniffUrl = url;
      wizardState.sniffPresetUrl = url;
      wizardState.sniffPresetName = pname;
      const urlInp = byId("sniff-base-url");
      if (urlInp) urlInp.value = url;
      const curName = wizardState.sniffName.trim();
      if (!curName || curName === prevPresetName) {
        wizardState.sniffName = pname;
        const nameInp = byId("sniff-name");
        if (nameInp) nameInp.value = pname;
      }
      t.parentElement?.querySelectorAll("[data-sniff-preset]").forEach((b) => b.classList.toggle("tag-accent", b === t));
      syncSniffDialogUi();
      return;
    }
    if (t.dataset.sniffToggleKey) {
      wizardState.sniffKeyVisible = !wizardState.sniffKeyVisible;
      const keyInp = byId("sniff-api-key");
      if (keyInp) keyInp.type = wizardState.sniffKeyVisible ? "text" : "password";
      t.textContent = wizardState.sniffKeyVisible ? "隐藏" : "显示";
      t.title = wizardState.sniffKeyVisible ? "隐藏密钥" : "显示密钥";
      return;
    }
    if (t.dataset.sniffToggleAdv) {
      wizardState.sniffAdvOpen = !wizardState.sniffAdvOpen;
      openDialog("add-provider");
      return;
    }
    if (t.dataset.connectTool) { wizardState.connectTool = t.dataset.connectTool; openDialog("connect-client"); return; }
    if (t.dataset.snippetLang) { wizardState.snippetLang = t.dataset.snippetLang; openDialog("code-snippets"); return; }
    if (t.dataset.importTab) { wizardState.importTab = t.dataset.importTab; openDialog("import-export"); return; }

    if (t.dataset.dialogDone) {
      if (t.dataset.resolveGate) {
        const card = byId("chat-gate-card");
        const done = byId("chat-gate-resolved");
        if (card && done) { card.hidden = true; done.hidden = false; }
      }
      if (t.dataset.setFullAccess) {
        const chip = byId("chat-perm-chip");
        if (chip) { chip.className = "tag tag-warn"; chip.textContent = "▲ 完全权限 ▾"; }
      }
      closeDialog();
      toast(t.dataset.dialogDone, { tone: t.dataset.toastTone || "ok" });
      return;
    }
    if (t.dataset.dialogUndo) {
      closeDialog();
      toast(t.dataset.dialogUndo, { tone: "ok", undo: () => toast("已撤销刚才的重置操作") });
      return;
    }
    if (t.dataset.drawerDone) { closeDrawer(); toast(t.dataset.drawerDone); return; }
    if (t.dataset.popToast) { closeAllPopovers(); toast(t.dataset.popToast); return; }
    if (t.dataset.toast) { toast(t.dataset.toast, { tone: t.dataset.toastTone || "ok" }); return; }

    if (t.dataset.pickMethod) {
      const el = byId("req-method-label");
      if (el) { el.className = `m-${t.dataset.pickMethod.toLowerCase()}`; el.textContent = t.dataset.pickMethod; }
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickEnv !== undefined) {
      const envName = t.dataset.pickEnv;
      const envColor = t.dataset.envColor || "slate";
      const ui = (window.PD.envUi = window.PD.envUi || {});
      ui.activeEnv = envName;
      ui.activeEnvColor = envColor;
      const el = byId("req-env-label");
      const dot = byId("req-env-dot");
      if (el) el.textContent = envName || "无环境";
      if (dot) dot.className = `ec-dot ec-${envColor}`;
      if (!ui.flowPinned) {
        ui.flowEnv = envName;
        ui.flowEnvColor = envColor;
        const flLbl = byId("flow-env-label");
        const flDot = byId("flow-env-dot");
        if (flLbl) flLbl.textContent = envName ? `跟随：${envName}` : "跟随：无环境";
        if (flDot) flDot.className = `ec-dot ec-${envColor}`;
      }
      closeAllPopovers();
      toast(envName ? `已切换工作区激活环境为「${envName}」（请求 · 环境 · 流程已同步）` : "已设为无激活环境");
      return;
    }
    if (t.dataset.pickFlowEnv !== undefined) {
      const ui = (window.PD.envUi = window.PD.envUi || {});
      const val = t.dataset.pickFlowEnv;
      const flLbl = byId("flow-env-label");
      const flDot = byId("flow-env-dot");
      if (val === "__follow__") {
        ui.flowPinned = false;
        ui.flowEnv = ui.activeEnv || "";
        ui.flowEnvColor = ui.activeEnvColor || "slate";
        if (flLbl) flLbl.textContent = ui.flowEnv ? `跟随：${ui.flowEnv}` : "跟随：无环境";
        if (flDot) flDot.className = `ec-dot ec-${ui.flowEnvColor}`;
        toast("流程已恢复跟随当前工作区激活环境");
      } else {
        ui.flowPinned = true;
        ui.flowEnv = val;
        ui.flowEnvColor = t.dataset.envColor || "slate";
        if (flLbl) flLbl.textContent = val ? `${val}（已固定）` : "无环境（已固定）";
        if (flDot) flDot.className = `ec-dot ec-${ui.flowEnvColor}`;
        toast(val ? `流程已临时固定使用「${val}」环境` : "流程已固定为无环境");
      }
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickProfile !== undefined) {
      const ui = (window.PD.envUi = window.PD.envUi || {});
      const pid = t.dataset.pickProfile;
      const pname = t.dataset.profileName || "默认";
      const pcolor = t.dataset.profileColor || "slate";
      ui.activeProfileId = pid;
      if (window.PD?.GLOBAL_PROFILES) {
        Object.values(window.PD.GLOBAL_PROFILES).forEach((p) => { p.active = p.id === pid; });
      }
      const btn = byId("tb-proxy-btn");
      const dot = byId("tb-proxy-dot");
      const lbl = byId("tb-proxy-label");
      if (btn) {
        btn.classList.toggle("neutral", !pid);
        btn.title = pid
          ? `全局情景：${pname}（HTTP · 流程 · AI 服务商 · 网关 · MCP）`
          : "全局情景：默认 · 出站：跟随设置 › 网络";
      }
      if (dot) dot.className = `ec-dot ec-${pcolor}`;
      if (lbl) lbl.textContent = pid ? pname : "默认网络";
      closeAllPopovers();
      toast(pid ? `已激活全局情景「${pname}」，全部出站路由已更新` : "已停用全局情景，恢复默认网络设置");
      return;
    }
    if (t.dataset.insertGlobalRef) {
      const ui = window.PD.envUi || {};
      const token = `{{global.${t.dataset.insertGlobalRef}}}`;
      const inp = ui.insertTarget ? byId(ui.insertTarget) : null;
      if (inp) {
        inp.value = ui.insertReplace ? token : `${inp.value}${token}`;
        inp.focus();
      }
      closeAllPopovers();
      toast(`已插入全局引用 ${token}`);
      return;
    }
    if (t.dataset.qvTab) {
      const ui = (window.PD.envUi = window.PD.envUi || {});
      ui.qvTab = t.dataset.qvTab;
      if (ui.lastPopAnchor) openPopover("var-inspect", ui.lastPopAnchor);
      return;
    }
    if (t.dataset.qvDefine) {
      const ui = (window.PD.envUi = window.PD.envUi || {});
      ui.qvTenantResolved = true;
      const btn = byId("req-vars-btn");
      if (btn) btn.innerHTML = "变量 (6)";
      toast(t.dataset.qvDefine === "env" ? "已在当前环境快速定义「tenant_id」" : "已在工作区全局变量快速定义「tenant_id」");
      if (ui.lastPopAnchor) openPopover("var-inspect", ui.lastPopAnchor);
      return;
    }
    if (t.dataset.pickPerm) {
      const chip = byId("chat-perm-chip");
      if (chip) {
        chip.className = t.dataset.permTone ? `tag tag-${t.dataset.permTone}` : "tag";
        chip.textContent = `${t.dataset.pickPerm} ▾`;
      }
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickModel) {
      const el = byId("chat-model-label");
      if (el) el.textContent = `38% · ${t.dataset.pickModel}`;
      closeAllPopovers();
      toast(`已切换模型为 ${t.dataset.pickModel}`);
      return;
    }
    if (t.dataset.pickAiProto) {
      const el = byId("req-ai-proto-label");
      if (el) el.textContent = t.dataset.pickAiProto;
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickRange) {
      const el = byId("usage-range-btn");
      if (el) el.textContent = `时间范围 ${t.dataset.pickRange} ▾`;
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickProxy) {
      const ui = (window.PD.envUi = window.PD.envUi || {});
      const mode = t.dataset.proxyMode || "system";
      ui.quickProxyMode = mode;
      if (!ui.activeProfileId) {
        const lbl = byId("tb-proxy-label");
        const dot = byId("tb-proxy-dot");
        if (lbl) lbl.textContent = mode === "system" ? "默认网络" : t.dataset.pickProxy;
        if (dot) dot.className = `ec-dot ec-${mode === "custom" ? "green" : mode === "direct" ? "amber" : "slate"}`;
      }
      closeAllPopovers();
      toast(`已更新默认出站代理：${t.dataset.pickProxy}`);
      return;
    }
    if (t.dataset.pickWhich) {
      t.closest(".which-list")?.querySelectorAll(".which-opt").forEach((b) => b.classList.toggle("active", b === t));
      toast(`已关联 gemini-4-neon → ${t.dataset.pickWhich}（仅对 relay.acme.dev 生效）`);
      return;
    }
    if (t.dataset.pickUnlistedProv !== undefined) {
      const prov = t.dataset.pickUnlistedProv;
      if (window.PD?.catalogUi) window.PD.catalogUi.unlistedProv = prov;
      const btn = byId("cat-unlisted-prov-btn");
      if (btn) btn.textContent = `${prov || "全部服务商"} ▾`;
      window.PD?.filterUnlistedRows?.();
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickBasis !== undefined) {
      const basis = t.dataset.pickBasis;
      const lbl = t.dataset.basisLabel || (basis || "跟随官方价");
      const btn = byId("prov-pricing-basis-btn");
      if (btn) { btn.dataset.curBasis = basis; btn.textContent = `${lbl} ▾`; }
      const cov = byId("prov-pricing-cov");
      if (cov) {
        cov.textContent = basis
          ? `${lbl} 目录价覆盖 32 / 34 个启用模型，其余按官方价`
          : "34 个启用模型 · 跟随官方目录价";
      }
      const sug = byId("prov-pricing-sug-banner");
      if (sug) sug.hidden = basis === "openrouter";
      const fl = byId("prov-pricing-flash");
      if (fl) { fl.textContent = "已更新目录基准价"; fl.hidden = false; }
      window.PD?.updateProviderPricingFormula?.();
      closeAllPopovers();
      toast(`已将目录基准价切换为「${lbl}」，生效价已重算`);
      return;
    }
    if (t.dataset.pickCurr !== undefined) {
      const curr = t.dataset.pickCurr;
      const lbl = t.dataset.currLabel || (curr || "沿用目录币种");
      const btn = byId("prov-pricing-curr-btn");
      if (btn) { btn.dataset.curCurr = curr; btn.textContent = `${lbl} ▾`; }
      window.PD?.updateProviderPricingFormula?.();
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickFlowRun !== undefined) {
      window.PD?.flowUi?.selectRun?.(Number(t.dataset.pickFlowRun));
      closeAllPopovers();
      return;
    }
    if (t.dataset.pickLang !== undefined) {
      const lang = t.dataset.pickLang;
      if (window.PD?.setLangPref) {
        window.PD.setLangPref(lang);
      } else {
        const lbl = t.dataset.langLabel || "跟随系统";
        window.PD.generalLang = lang;
        const btn = byId("set-lang-btn");
        if (btn) btn.textContent = `${lbl} ▾`;
      }
      closeAllPopovers();
      return;
    }
    if (t.dataset.rmView) { rmState.view = t.dataset.rmView; renderRunMonitor(); return; }
    if (t.dataset.rmDir) { rmState.direction = t.dataset.rmDir; renderRunMonitor(); return; }
    if (t.dataset.rmToggle === "lanes") { rmState.swimlanes = !rmState.swimlanes; renderRunMonitor(); return; }
    if (t.dataset.rmToggle === "align") { rmState.align = rmState.align === "center" ? "top" : "center"; renderRunMonitor(); return; }
    if (t.dataset.rmReset !== undefined) { rmState.pinned = {}; renderRunMonitor(); toast("已恢复自动排版"); return; }
    if (t.dataset.rmZoom) { rmState.zoom = Math.min(1.6, Math.max(0.55, +(rmState.zoom + Number(t.dataset.rmZoom)).toFixed(2))); renderRunMonitor(); return; }
    if (t.dataset.rmRunPrev !== undefined) {
      const n = (window.PD?.AGENT_WORKFLOWS || []).length || 1;
      rmState.runIdx = (rmState.runIdx + n - 1) % n;
      rmState.pinned = {};
      renderRunMonitor();
      return;
    }
    if (t.dataset.rmRunNext !== undefined) {
      const n = (window.PD?.AGENT_WORKFLOWS || []).length || 1;
      rmState.runIdx = (rmState.runIdx + 1) % n;
      rmState.pinned = {};
      renderRunMonitor();
      return;
    }
    if (t.dataset.rmCloseDetail !== undefined) { rmState.selectedId = null; renderRunMonitor(); return; }

    switch (t.dataset.action) {
      case "close-dialog": closeDialog(); break;
      case "close-drawer": closeDrawer(); break;
      case "run-mock-try": {
        const list = byId("mock-traffic-list");
        if (list) {
          const row = document.createElement("div");
          row.className = "mock-hit-row";
          row.dataset.drawer = "mock-hit-detail";
          row.innerHTML = `<span class="mono text-accent">刚刚</span><span class="m-post">POST</span><span class="mono">/refunds</span><span class="status-mark"><span class="dot dot-ok"></span><b class="text-ok">201</b><span class="dot dot-ok" style="margin-left:6px"></span><span>回调 200</span></span><span class="text-muted">试一下测试命中，响应 201</span><span class="mono text-right text-ink2">124 ms</span><div class="prog-track"><div class="prog-fill" style="width:70%"></div></div>`;
          list.prepend(row);
        }
        toast("已发送本地 Mock 测试，命中 201 Created + 回调 200");
        break;
      }
    }
  });

  document.addEventListener("input", (e) => {
    const id = e.target?.id;
    if (id === "sniff-name" || id === "sniff-name-step2") {
      wizardState.sniffName = e.target.value;
      syncSniffDialogUi();
    } else if (id === "sniff-base-url") {
      wizardState.sniffUrl = e.target.value;
      syncSniffDialogUi();
    } else if (id === "sniff-api-key") {
      wizardState.sniffKey = e.target.value;
    } else if (id === "new-mock-name") {
      wizardState.mockName = e.target.value;
      syncNewMockDialogUi();
    } else if (id === "new-mock-port") {
      wizardState.mockPort = e.target.value;
      syncNewMockDialogUi();
    } else if (id === "new-col-name") {
      const btn = byId("new-col-submit");
      if (btn) btn.disabled = !e.target.value.trim();
    } else if (id === "new-fld-name") {
      const btn = byId("new-fld-submit");
      if (btn) btn.disabled = !e.target.value.trim();
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    const topModalOpen = !byId("cmd-modal")?.hidden || !byId("shortcuts-modal")?.hidden;
    const reqNewPop = topModalOpen ? null : popRoot()?.querySelector('.pop-box[data-pop-id="req-new"]');
    if (reqNewPop && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
      const items = [...reqNewPop.querySelectorAll(".pop-opt:not(:disabled)")];
      if (items.length && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        e.preventDefault();
        e.stopImmediatePropagation();
        const cur = Math.max(0, items.findIndex((el) => el.classList.contains("active")));
        const delta = e.key === "ArrowDown" ? 1 : -1;
        const next = ((cur + delta) % items.length + items.length) % items.length;
        items.forEach((el, i) => el.classList.toggle("active", i === next));
        return;
      }
      if (items.length && (e.key === "Enter" || e.key === " ")) {
        e.preventDefault();
        e.stopImmediatePropagation();
        const active = items.find((el) => el.classList.contains("active"));
        if (active) active.click();
        return;
      }
    }
    if (e.key === "Escape" && !topModalOpen) {
      if (dialogRoot()?.innerHTML) { closeDialog(); e.stopImmediatePropagation(); return; }
      if (drawerRoot()?.innerHTML) { closeDrawer(); e.stopImmediatePropagation(); return; }
      if (popRoot()?.innerHTML) {
        const anchor = window.PD?.envUi?.lastPopAnchor;
        closeAllPopovers();
        anchor?.focus?.();
        e.stopImmediatePropagation();
        return;
      }
    }
    if (e.key === "Enter" && !e.isComposing) {
      const submitMap = {
        "new-mock-name": "new-mock-submit",
        "new-mock-port": "new-mock-submit",
        "new-col-name": "new-col-submit",
        "new-fld-name": "new-fld-submit",
      };
      const submitId = submitMap[e.target?.id];
      const submitBtn = submitId ? byId(submitId) : null;
      if (submitBtn && !submitBtn.disabled) {
        e.preventDefault();
        submitBtn.click();
      }
    }
  }, true);

  return { openPopover, openDialog, openDrawer, closeAllPopovers, closeDialog, closeDrawer, toast };
})();
