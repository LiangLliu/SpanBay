/* SpanBay Interactive Prototype — Core State, Event Delegation & URL Router */
(() => {
  const byId = window.PD.byId;
  const root = document.documentElement;
  const appWin = byId("app-window");
  const stage = byId("stage");
  const protoBar = byId("proto-bar");
  const wirePop = byId("wire-popover");
  const cmdModal = byId("cmd-modal");
  const cmdInput = byId("cmd-input");

  const ov = window.PD.ov;
  const { SETTINGS_PAGES, MOCK_BRANCHES, SSE_FRAMES, FLOW_STEPS, ENV_EXTRA_VIEWS, buildSubtabs } = window.PD;

  const state = {
    module: "requests", reqMode: "http", provView: "relay",
    envName: "Staging", envTab: "vars", envDirty: false, pendingEnvNav: null,
    selectedProfileId: "corp-vpn", envEditMode: "table",
    usageView: "overview", usageScope: "全部服务商", setPage: "appearance",
    palette: "ming", accent: "follow", customAccentHex: null, syntaxTheme: "catppuccin",
    mode: "light", density: "comfortable", platform: "macos", rail: false, frameless: false,
    prevModule: "requests", navBack: [], navForward: [], zoom: 100,
  };

  const PALETTE_NAMES = { qin: "秦 · 玄墨", han: "汉 · 简朱", tang: "唐 · 鎏金", song: "宋 · 天青", ming: "明 · 青花" };
  const normalizePalette = (id) => {
    if (id === "qin" || id === "graphite") return "qin";
    if (id === "han" || id === "cinnabar") return "han";
    if (id === "tang" || id === "amber") return "tang";
    if (id === "song" || id === "sage" || id === "emerald" || id === "celadon") return "song";
    return "ming";
  };
  // Exact Rust parity with crates/spanbay-desktop/src/theme/accent.rs
  const ACCENT_PRESETS = [
    { id: "indigo", c: 0.195, h: 264.0 },
    { id: "ocean", c: 0.170, h: 236.0 },
    { id: "teal", c: 0.140, h: 192.0 },
    { id: "emerald", c: 0.155, h: 156.0 },
    { id: "amber", c: 0.155, h: 62.0 },
    { id: "coral", c: 0.175, h: 32.0 },
    { id: "rose", c: 0.185, h: 358.0 },
    { id: "violet", c: 0.195, h: 294.0 },
  ];
  const ACCENT_PRESET_MAP = Object.fromEntries(ACCENT_PRESETS.map((p) => [p.id, p]));
  const NATIVE_PALETTE_HEX = {
    light: {
      qin:  { accent: "#14181A", surface: [245, 247, 248], overlay: [252, 253, 254] },
      han:  { accent: "#A71C3A", surface: [250, 244, 243], overlay: [255, 252, 252] },
      tang: { accent: "#834E02", surface: [249, 245, 238], overlay: [254, 253, 250] },
      song: { accent: "#006B66", surface: [240, 248, 247], overlay: [251, 253, 253] },
      ming: { accent: "#2052D2", surface: [243, 246, 251], overlay: [251, 253, 255] },
    },
    dark: {
      qin:  { accent: "#DEE2E5", surface: [29, 32, 34], overlay: [43, 46, 49] },
      han:  { accent: "#C3374E", surface: [45, 29, 29], overlay: [60, 43, 43] },
      tang: { accent: "#995E01", surface: [41, 32, 20], overlay: [56, 46, 33] },
      song: { accent: "#107C77", surface: [19, 38, 36], overlay: [33, 52, 51] },
      ming: { accent: "#3265E0", surface: [25, 34, 47], overlay: [39, 49, 62] },
    },
  };

  const toGam = (v) => (v <= 0.0031308 ? 12.92 * v : 1.055 * Math.pow(v, 1 / 2.4) - 0.055);
  const fromGam = (v) => (v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4));
  const oklchToLinear = (l, c, h) => {
    const rad = (h * Math.PI) / 180;
    const a = c * Math.cos(rad);
    const b = c * Math.sin(rad);
    const l_ = Math.pow(l + 0.3963377774 * a + 0.2158037573 * b, 3);
    const m_ = Math.pow(l - 0.1055613458 * a - 0.0638541728 * b, 3);
    const s_ = Math.pow(l - 0.0894841775 * a - 1.291485548 * b, 3);
    return [
      4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
      -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
      -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
    ];
  };
  const oklchToRgb = (l, c, h) => {
    let curC = c;
    const toU8 = (lin) => lin.map((v) => Math.round(Math.min(1, Math.max(0, toGam(v))) * 255));
    for (let i = 0; i < 60; i++) {
      const lin = oklchToLinear(l, curC, h);
      if (lin.every((v) => v >= -1e-4 && v <= 1 + 1e-4)) return toU8(lin);
      curC *= 0.95;
    }
    return toU8(oklchToLinear(l, 0, h));
  };
  const rgbToOklch = ([r, g, b]) => {
    const lr = fromGam(r / 255), lg = fromGam(g / 255), lb = fromGam(b / 255);
    const l_ = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
    const m_ = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
    const s_ = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
    const l = 0.2104542553 * l_ + 0.793617785 * m_ - 0.0040720468 * s_;
    const a = 1.9779984951 * l_ - 2.428592205 * m_ + 0.4505937099 * s_;
    const b_ = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.808675766 * s_;
    return [l, Math.hypot(a, b_), ((Math.atan2(b_, a) * 180) / Math.PI + 360) % 360];
  };
  const rgbToHex = ([r, g, b]) => `#${[r, g, b].map((x) => x.toString(16).padStart(2, "0")).join("").toUpperCase()}`;
  const hexToRgb = (hex) => {
    const h = hex.replace(/^#/, "");
    return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
  };
  const wcagContrast = (a, b) => {
    const lum = ([r, g, bl]) => 0.2126 * fromGam(r / 255) + 0.7152 * fromGam(g / 255) + 0.0722 * fromGam(bl / 255);
    const la = lum(a), lb = lum(b);
    return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
  };
  const tuneL = (startL, c, h, bgs, minRatio, lighten) => {
    let l = startL;
    for (let i = 0; i < 48; i++) {
      const cand = oklchToRgb(l, c, h);
      if (bgs.every((bg) => wcagContrast(cand, bg) >= minRatio)) return cand;
      l = lighten ? Math.min(0.97, l + 0.014) : Math.max(0.16, l - 0.014);
    }
    return oklchToRgb(l, c, h);
  };
  const presetSwatchHex = (preset, isDark) => rgbToHex(oklchToRgb(isDark ? 0.66 : 0.52, preset.c, preset.h));
  const synthesizeAccentRamp = (seedC, hue, isDark, surfRgb, overlayRgb) => {
    const white = [255, 255, 255];
    if (isDark) {
      const cMain = Math.min(seedC, 0.195);
      const accent = tuneL(0.56, cMain, hue, [white], 4.5, false);
      const [accL] = rgbToOklch(accent);
      const hover = oklchToRgb(Math.max(0.28, accL - 0.055), cMain * 0.94, hue);
      const mark = tuneL(0.745, Math.min(cMain * 0.80, 0.155), hue, [overlayRgb], 4.5, true);
      const soft = oklchToRgb(0.305, Math.min(cMain * 0.36, 0.068), hue);
      const ink = tuneL(0.835, Math.min(cMain * 0.58, 0.115), hue, [surfRgb, overlayRgb, soft], 4.5, true);
      const [surfL] = rgbToOklch(surfRgb);
      const selRow = oklchToRgb(Math.min(0.42, surfL + 0.064), Math.min(cMain * 0.16, 0.028), hue);
      const bubble = oklchToRgb(Math.min(0.40, surfL + 0.038), Math.min(cMain * 0.16, 0.028), hue);
      return {
        accent: rgbToHex(accent), hover: rgbToHex(hover), mark: rgbToHex(mark),
        ink: rgbToHex(ink), soft: rgbToHex(soft),
        line: `rgb(${ink[0]} ${ink[1]} ${ink[2]} / 0.44)`,
        onAccent: "#ffffff", selectedRow: rgbToHex(selRow), bubbleUser: rgbToHex(bubble),
        focusRing: `rgb(${mark[0]} ${mark[1]} ${mark[2]} / 0.42)`,
      };
    }
    const cMain = Math.min(seedC, 0.205);
    const accent = tuneL(0.51, cMain, hue, [white], 4.5, false);
    const [accL] = rgbToOklch(accent);
    const hover = oklchToRgb(Math.max(0.26, accL - 0.055), cMain * 0.94, hue);
    const mark = tuneL(Math.min(0.60, accL + 0.02), cMain * 0.92, hue, [surfRgb], 4.5, false);
    const soft = oklchToRgb(0.942, Math.min(cMain * 0.15, 0.028), hue);
    const ink = tuneL(0.46, Math.min(cMain * 0.92, 0.185), hue, [surfRgb, soft], 4.5, false);
    const selRow = oklchToRgb(0.944, Math.min(cMain * 0.10, 0.018), hue);
    const bubble = oklchToRgb(0.946, Math.min(cMain * 0.08, 0.015), hue);
    return {
      accent: rgbToHex(accent), hover: rgbToHex(hover), mark: rgbToHex(mark),
      ink: rgbToHex(ink), soft: rgbToHex(soft),
      line: `rgb(${accent[0]} ${accent[1]} ${accent[2]} / 0.36)`,
      onAccent: "#ffffff", selectedRow: rgbToHex(selRow), bubbleUser: rgbToHex(bubble),
      focusRing: `rgb(${mark[0]} ${mark[1]} ${mark[2]} / 0.35)`,
    };
  };

  const SYNTAX_SCHEMES = {
    catppuccin: {
      name: "Catppuccin",
      light: { pair: "Latte", key: "#1E66F5", str: "#2B7A2C", num: "#BD4D0C", kw: "#7C3AED", com: "#6C6F85", fn: "#0F766E" },
      dark: { pair: "Mocha", key: "#89B4FA", str: "#A6E3A1", num: "#FAB387", kw: "#CBA6F7", com: "#9399B2", fn: "#89DCEB" },
    },
    rose_pine: {
      name: "Rosé Pine",
      light: { pair: "Dawn", key: "#286983", str: "#A35D12", num: "#B44C6B", kw: "#6D5494", com: "#797593", fn: "#9E5049" },
      dark: { pair: "Moon", key: "#9CCFD8", str: "#F6C177", num: "#EB6F92", kw: "#C4A7E7", com: "#908CAA", fn: "#EA9A97" },
    },
    tokyo_night: {
      name: "Tokyo Night",
      light: { pair: "Day", key: "#2E5EC9", str: "#38701D", num: "#A85700", kw: "#7847BD", com: "#6E7494", fn: "#006A83" },
      dark: { pair: "Storm", key: "#7AA2F7", str: "#9ECE6A", num: "#FF9E64", kw: "#BB9AF7", com: "#828FB8", fn: "#7DCFFF" },
    },
    github: {
      name: "GitHub Clean",
      light: { pair: "Light", key: "#0550AE", str: "#0A3069", num: "#0550AE", kw: "#CF222E", com: "#57606A", fn: "#7A42D8" },
      dark: { pair: "Dark Dimmed", key: "#6CB6FF", str: "#96D0FF", num: "#79C0FF", kw: "#F47067", com: "#8B949E", fn: "#DCBDFB" },
    },
    one_pro: {
      name: "One Pro",
      light: { pair: "One Light", key: "#BC382E", str: "#367A37", num: "#8F6100", kw: "#97279B", com: "#696C77", fn: "#3264D6" },
      dark: { pair: "One Dark Pro", key: "#E06C75", str: "#98C379", num: "#D19A66", kw: "#C678DD", com: "#848B98", fn: "#61AFEF" },
    },
    follow_palette: { name: "跟随应用色板", follow: true },
  };

  const TAB_TARGETS = {
    "req-ed": "req-ed-body", "req-resp": "req-resp-body", "ai-ed": "ai-ed-body", "ai-resp": "ai-resp-body",
    "mock-main": "mock-tab-body", "hist-resp": "hist-resp-body", "chat-det": "chat-det-body",
    "gw-main": "gw-tab-body", "prov-detail": "prov-detail-body", "usage-dim": "usage-dim-body",
  };
  const DEFAULT_TAB_HTML = {};
  Object.entries(TAB_TARGETS).forEach(([g, id]) => { const el = byId(id); if (el) DEFAULT_TAB_HTML[g] = el.innerHTML; });
  const SUBTAB_CONTENT = buildSubtabs(DEFAULT_TAB_HTML);

  const ENV_META = {
    Local: { color: "slate", badge: "默认基准", cls: "tag", meta: "无变量覆盖 · 继承工作区全局变量" },
    Staging: { color: "green", badge: "● 当前生效", cls: "tag tag-ok", meta: "10 个变量（2 个机密 · 1 项本机覆盖）" },
    Production: { color: "red", badge: "▲ 发送前确认", cls: "tag tag-warn", meta: "8 个变量（3 个机密 · 环境代理已设）" },
  };

  function setSubTab(group, tab) {
    const bar = document.querySelector(`[data-tab-group="${group}"]`);
    if (bar) bar.querySelectorAll("[data-tab]").forEach((b) => b.classList.toggle("active", b.dataset.tab === tab));
    if (group === "gw-main" && tab !== "setup") window.PD.onLeaveGwSetup?.();
    const target = byId(TAB_TARGETS[group]);
    const render = SUBTAB_CONTENT[group]?.[tab];
    if (target && render) target.innerHTML = render();
  }
  window.PD.setSubTab = setSubTab;

  let swapFrame = 0;
  function suppressTransitionsForSwap() {
    root.dataset.noTransition = "";
    if (swapFrame !== 0) cancelAnimationFrame(swapFrame);
    swapFrame = requestAnimationFrame(() => {
      swapFrame = requestAnimationFrame(() => {
        swapFrame = 0;
        delete root.dataset.noTransition;
      });
    });
  }

  const ACCENT_INLINE_KEYS = [
    "--accent", "--accent-hover", "--accent-mark", "--accent-ink", "--accent-soft",
    "--accent-line", "--on-accent", "--bg-selected-soft", "--bg-bubble-user", "--focus-ring",
  ];

  function applyTheme() {
    state.palette = normalizePalette(state.palette);
    const effective = state.mode === "system"
      ? (window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light")
      : state.mode;
    const isDark = effective === "dark";
    const nextPalette = state.palette === "ming" ? undefined : state.palette;
    if (root.dataset.mode !== effective || root.dataset.palette !== nextPalette) {
      suppressTransitionsForSwap();
    }
    root.dataset.mode = effective;
    if (nextPalette === undefined) delete root.dataset.palette; else root.dataset.palette = nextPalette;
    if (state.density === "compact") root.dataset.density = "compact"; else delete root.dataset.density;

    document.querySelectorAll("[data-set-palette]").forEach((el) => el.classList.toggle("active", el.dataset.setPalette === state.palette));
    document.querySelectorAll("[data-set-mode]").forEach((el) => {
      el.classList.toggle("active", el.dataset.setMode === (el.closest(".proto-seg") ? effective : state.mode));
    });
    document.querySelectorAll("[data-set-density]").forEach((el) => el.classList.toggle("active", el.dataset.setDensity === state.density));
    document.querySelectorAll("[data-set-accent]").forEach((el) => {
      el.classList.toggle("active", el.dataset.setAccent === state.accent);
      const preset = ACCENT_PRESET_MAP[el.dataset.setAccent];
      if (preset) el.style.setProperty("--sw", presetSwatchHex(preset, isDark));
    });
    document.querySelectorAll("[data-set-syntax]").forEach((el) => el.classList.toggle("active", el.dataset.setSyntax === state.syntaxTheme));

    const baseInfo = NATIVE_PALETTE_HEX[effective][state.palette] || NATIVE_PALETTE_HEX[effective].ming;
    let activeAccentHex = baseInfo.accent;
    let activeAccentInkHex = null;
    if (state.accent !== "follow") {
      let seed = null;
      if (state.accent === "custom" && state.customAccentHex) {
        const [, c, h] = rgbToOklch(hexToRgb(state.customAccentHex));
        seed = { c: Math.max(0, Math.min(0.21, c)), h };
      } else if (ACCENT_PRESET_MAP[state.accent]) {
        seed = ACCENT_PRESET_MAP[state.accent];
      }
      if (seed) {
        const ramp = synthesizeAccentRamp(seed.c, seed.h, isDark, baseInfo.surface, baseInfo.overlay);
        root.style.setProperty("--accent", ramp.accent);
        root.style.setProperty("--accent-hover", ramp.hover);
        root.style.setProperty("--accent-mark", ramp.mark);
        root.style.setProperty("--accent-ink", ramp.ink);
        root.style.setProperty("--accent-soft", ramp.soft);
        root.style.setProperty("--accent-line", ramp.line);
        root.style.setProperty("--on-accent", ramp.onAccent);
        root.style.setProperty("--bg-selected-soft", ramp.selectedRow);
        root.style.setProperty("--bg-bubble-user", ramp.bubbleUser);
        root.style.setProperty("--focus-ring", ramp.focusRing);
        activeAccentHex = ramp.accent;
        activeAccentInkHex = ramp.ink;
      } else {
        ACCENT_INLINE_KEYS.forEach((k) => root.style.removeProperty(k));
      }
    } else {
      ACCENT_INLINE_KEYS.forEach((k) => root.style.removeProperty(k));
    }

    const hexInp = byId("accent-custom-input");
    const displayHex = state.accent === "custom" && state.customAccentHex ? state.customAccentHex.toUpperCase() : activeAccentHex;
    if (hexInp && document.activeElement !== hexInp) hexInp.value = displayHex;
    const activeHexLbl = byId("accent-active-hex");
    if (activeHexLbl) activeHexLbl.textContent = activeAccentHex;
    const palLbl = byId("palette-active-label");
    if (palLbl) palLbl.textContent = PALETTE_NAMES[state.palette] || state.palette;
    const themeButton = byId("tb-theme-btn");
    if (themeButton) {
      const isEn = window.PD?.isEnglish?.() === true;
      themeButton.title = isEn
        ? (isDark ? "Switch to light" : "Switch to dark")
        : (isDark ? "切换到浅色" : "切换到深色");
      themeButton.setAttribute("aria-label", themeButton.title);
    }
    byId("tb-theme-moon")?.toggleAttribute("hidden", isDark);
    byId("tb-theme-sun")?.toggleAttribute("hidden", !isDark);

    const syn = SYNTAX_SCHEMES[state.syntaxTheme] || SYNTAX_SCHEMES.catppuccin;
    const badge = byId("syntax-active-badge");
    if (syn.follow) {
      ["--tk-key", "--tk-str", "--tk-num", "--tk-kw", "--tk-com", "--tk-fn"].forEach((k) => root.style.removeProperty(k));
      if (activeAccentInkHex) root.style.setProperty("--tk-key", activeAccentInkHex);
      if (badge) badge.textContent = `${syn.name} · ${isDark ? "OKLCH Dark" : "OKLCH Light"}`;
    } else {
      const v = isDark ? syn.dark : syn.light;
      root.style.setProperty("--tk-key", v.key);
      root.style.setProperty("--tk-str", v.str);
      root.style.setProperty("--tk-num", v.num);
      root.style.setProperty("--tk-kw", v.kw);
      root.style.setProperty("--tk-com", v.com);
      root.style.setProperty("--tk-fn", v.fn);
      if (badge) badge.textContent = `${syn.name} · ${v.pair}`;
    }

  }

  window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener("change", () => {
    if (state.mode === "system") applyTheme();
  });

  function setModule(id, opts = {}) {
    if (!id) return;
    if (id !== state.module) {
      if (id === "settings" && state.module !== "settings") {
        state.prevModule = state.module;
      }
      if (!opts.skipHistory) {
        state.navBack.push(state.module);
        if (state.navBack.length > 24) state.navBack.shift();
        state.navForward = [];
      }
    }
    state.module = id;
    document.querySelectorAll(".module-view").forEach((v) => v.classList.toggle("active", v.dataset.module === id));
    document.querySelectorAll(".nav-item[data-nav-to]").forEach((btn) => btn.classList.toggle("active", btn.dataset.navTo === id));
    if (wirePop) wirePop.hidden = true;
    ov()?.closeAllPopovers();
    window.PD.McpUi?.onSettingsNavigate?.();
    window.PD.ModelsUi?.onSettingsNavigate?.();
  }
  function leaveSettings() {
    if (state.module === "settings") setModule(state.prevModule || "requests");
  }
  function navigateBack() {
    if (state.module === "settings") { leaveSettings(); return; }
    const prev = state.navBack.pop();
    if (!prev) { ov()?.toast("已是导航历史的第一页"); return; }
    state.navForward.push(state.module);
    setModule(prev, { skipHistory: true });
    ov()?.toast(`已返回「${prev}」`);
  }
  function navigateForward() {
    const next = state.navForward.pop();
    if (!next) { ov()?.toast("已是导航历史的最后一页"); return; }
    state.navBack.push(state.module);
    setModule(next, { skipHistory: true });
    ov()?.toast(`已前进至「${next}」`);
  }

  const SET_PAGE_ALIASES = {
    agent: "ai/agent",
    personalization: "ai/personalization",
    memory: "ai/memory",
    subagents: "ai/subagents",
    tools: "ai/tools",
    permissions: "ai/permissions",
    mcp: "ai/mcp",
    skills: "ai/skills",
    routing: "ai/routing",
    catalog: "ai/catalog",
    usage: "data",
    "ai/usage": "data",
  };

  function setSettingsPage(pageId) {
    window.PD.settingsFieldsLeave?.();
    const mapped = SET_PAGE_ALIASES[pageId] || pageId;
    const def = SETTINGS_PAGES[mapped] ? mapped : "appearance";
    state.setPage = def;
    window.PD.activeSettingsPage = def;
    const info = SETTINGS_PAGES[def];
    const appEl = byId("set-page-appearance");
    const edEl = byId("set-page-editor");
    const dynEl = byId("set-page-dynamic");
    const crumbGroup = byId("set-crumb-group");
    if (crumbGroup) {
      const same = info.group === info.title;
      crumbGroup.hidden = same;
      crumbGroup.textContent = same ? "" : `${info.group} ›`;
    }
    if (byId("set-crumb-page")) byId("set-crumb-page").textContent = info.title;
    if (byId("set-changed-btn")) byId("set-changed-btn").hidden = !info.changed;
    document.querySelectorAll("#set-nav-list [data-set-page]").forEach((b) => b.classList.toggle("selected", b.dataset.setPage === def));
    const isStatic = def === "appearance" || def === "editor";
    if (appEl) appEl.hidden = def !== "appearance";
    if (edEl) edEl.hidden = def !== "editor";
    if (dynEl) {
      dynEl.hidden = isStatic;
      if (!isStatic) {
        const sub = info.sub || "更改即时自动保存；仅标注「仅这台电脑」的项目不会随同步文件夹导出。";
        const hero = (def === "about" || def === "ai/mcp" || def === "ai/catalog") ? "" : `<div class="set-page-hero"><h2 class="set-page-title">${info.title}</h2><p class="set-page-sub">${sub}</p></div>`;
        dynEl.innerHTML = `${hero}${info.html()}`;
        if (def === "shortcuts") window.PD?.Shortcuts?.renderSettingsInto?.(byId("sc-settings-root"));
      }
    }
    window.PD.McpUi?.onSettingsNavigate?.();
    window.PD.ModelsUi?.onSettingsNavigate?.();
  }
  window.PD.setSettingsPage = setSettingsPage;

  // In-flight sends turn the button into a secondary "停止 …" with the stop icon (stop buttons
  // name their object); returns true while the send is still running or was just stopped.
  function inflight(btn, stopLabel, stoppedMsg, done) {
    if (btn.dataset.done) return false;
    const restore = () => {
      btn.innerHTML = btn.dataset.label;
      btn.className = btn.dataset.cls;
      delete btn.dataset.inflight;
    };
    if (btn.dataset.inflight) {
      clearTimeout(Number(btn.dataset.inflight));
      restore();
      ov()?.toast(stoppedMsg, { tone: "warn" });
      return true;
    }
    btn.dataset.label = btn.innerHTML;
    btn.dataset.cls = btn.className;
    btn.innerHTML = `${PD.ico("stop")} ${stopLabel}`;
    btn.className = btn.className.replace("btn-primary", "").trim();
    btn.dataset.inflight = String(setTimeout(() => { restore(); done(); }, 1200));
    return true;
  }

  function setReqMode(mode, clickedEl) {
    state.reqMode = mode;
    window.PD.reqMode = mode;
    const bodyTab = document.querySelector('[data-tab-group="req-ed"] [data-tab="body"].active');
    if (bodyTab) setSubTab("req-ed", "body");
    // GraphQL is an HTTP request with a structured body: it shares the HTTP editor.
    if (byId("req-http-view")) byId("req-http-view").hidden = mode === "ai";
    if (byId("req-ai-view")) byId("req-ai-view").hidden = mode !== "ai";
    const clickedTab = clickedEl?.classList?.contains("doc-tab") ? clickedEl : null;
    document.querySelectorAll("[data-req-mode]").forEach((el) => {
      const isTab = el.classList.contains("doc-tab");
      const on = isTab && clickedTab ? el === clickedTab : el.dataset.reqPrimary === mode;
      el.classList.toggle("active", on);
      el.classList.toggle("selected", on);
    });
    if (wirePop) wirePop.hidden = true;
  }

  function setProvView(view, clickedEl) {
    state.provView = view;
    if (byId("prov-relay-view")) byId("prov-relay-view").hidden = false;
    document.querySelectorAll("[data-prov-view]").forEach((el) => {
      const on = clickedEl ? el === clickedEl : el.dataset.provPrimary === "relay";
      el.classList.toggle("selected", on);
    });
  }

  function markEnvDirty(dirty) {
    state.envDirty = !!dirty;
    if (byId("env-dirty-dot")) byId("env-dirty-dot").hidden = !state.envDirty;
  }

  function guardEnvTransition(fn) {
    if (state.envDirty) {
      state.pendingEnvNav = fn;
      ov()?.openDialog("unsaved-env-guard");
      return;
    }
    fn();
  }

  function setEnvPick(name) {
    state.envName = ENV_META[name] ? name : "Staging";
    const info = ENV_META[state.envName];
    if (byId("env-work-title")) byId("env-work-title").textContent = state.envName;
    if (byId("env-work-dot")) { byId("env-work-dot").hidden = false; byId("env-work-dot").className = `ec-dot ec-${info.color}`; }
    if (byId("env-color-picker")) byId("env-color-picker").hidden = false;
    if (byId("env-detail-seg")) byId("env-detail-seg").hidden = false;
    if (byId("env-work-badge")) { byId("env-work-badge").className = info.cls; byId("env-work-badge").textContent = info.badge; }
    if (byId("env-work-meta")) byId("env-work-meta").textContent = info.meta;
    document.querySelectorAll('#env-color-picker [data-env-color]').forEach((b) => b.classList.toggle("active", b.dataset.envColor === info.color));
    setEnvTab(state.envName === "Production" ? "protect" : "vars");
  }

  function setProfilePick(profileId) {
    state.selectedProfileId = profileId || "corp-vpn";
    const prof = window.PD?.GLOBAL_PROFILES?.[state.selectedProfileId];
    if (byId("env-work-title")) byId("env-work-title").textContent = prof ? `全局情景 · ${prof.name}` : "全局情景";
    if (byId("env-work-dot")) { byId("env-work-dot").hidden = false; byId("env-work-dot").className = `ec-dot ec-${prof?.color || "teal"}`; }
    if (byId("env-color-picker")) byId("env-color-picker").hidden = false;
    if (byId("env-detail-seg")) byId("env-detail-seg").hidden = true;
    if (byId("env-work-badge")) {
      byId("env-work-badge").className = prof?.active ? "tag tag-ok" : "tag";
      byId("env-work-badge").textContent = prof?.active ? "● 全应用生效" : "未激活";
    }
    if (byId("env-work-meta")) byId("env-work-meta").textContent = prof ? `${prof.proxyUrl || "继承网络设置"} · ${prof.overrides.length} 项覆盖` : "";
    setEnvTab("global-profiles");
  }

  function setEnvTab(tab) {
    state.envTab = tab;
    const isStandalone = ["global-profiles", "global-vault", "globals", "cookies", "certs"].includes(tab);
    if (byId("env-detail-seg")) byId("env-detail-seg").hidden = isStandalone;
    if (isStandalone && tab !== "global-profiles") {
      const titles = { "global-vault": "全局变量库（Global Vault）", globals: "工作区全局变量", cookies: "工作区 Cookie", certs: "工作区 TLS 证书" };
      if (byId("env-work-title")) byId("env-work-title").textContent = titles[tab] || tab;
      if (byId("env-work-dot")) byId("env-work-dot").hidden = true;
      if (byId("env-color-picker")) byId("env-color-picker").hidden = true;
      if (byId("env-work-badge")) { byId("env-work-badge").className = "tag"; byId("env-work-badge").textContent = tab === "global-vault" ? "跨工作区" : "当前工作区"; }
      if (byId("env-work-meta")) byId("env-work-meta").textContent = "";
    }
    if (byId("env-vars-view")) byId("env-vars-view").hidden = tab !== "vars";
    if (byId("env-compare-view")) byId("env-compare-view").hidden = tab !== "compare";
    const extraEl = byId("env-extra-view");
    if (extraEl) {
      const render = ENV_EXTRA_VIEWS[tab];
      extraEl.hidden = !render;
      if (render) extraEl.innerHTML = tab === "global-profiles" ? render(state.selectedProfileId) : render();
    }
    document.querySelectorAll(".work-actions [data-env-tab]").forEach((el) => el.classList.toggle("active", el.dataset.envTab === tab));
  }

  function setUsageView(view, titleText) {
    state.usageView = view;
    if (byId("usage-overview-view")) byId("usage-overview-view").hidden = view !== "overview";
    if (byId("usage-calls-view")) byId("usage-calls-view").hidden = view !== "calls";
    if (byId("usage-title")) byId("usage-title").textContent = titleText || state.usageScope;
    document.querySelectorAll("#usage-view-tabs [data-usage-view]").forEach((b) => b.classList.toggle("active", b.dataset.usageView === view));
  }

  function setUsageScope(scope, clickedRow) {
    state.usageScope = scope || "全部服务商";
    if (byId("usage-title")) byId("usage-title").textContent = state.usageScope;
    document.querySelectorAll('[data-module="usage"] .pane [data-usage-scope]').forEach((r) => {
      r.classList.toggle("selected", clickedRow ? r === clickedRow : r.dataset.usageScope === state.usageScope);
    });
  }

  function selectMockBranch(code, btnEl) {
    const spec = MOCK_BRANCHES[code];
    if (!spec) return;
    document.querySelectorAll("[data-mock-branch]").forEach((b) => b.classList.toggle("selected", b === btnEl));
    if (byId("mock-branch-title")) byId("mock-branch-title").textContent = spec.title;
    if (byId("mock-branch-status")) byId("mock-branch-status").value = spec.status;
    if (byId("mock-branch-delay")) byId("mock-branch-delay").value = spec.delay;
    if (byId("mock-branch-expr")) byId("mock-branch-expr").innerHTML = spec.ruleExpr;
    if (byId("mock-branch-headers")) byId("mock-branch-headers").textContent = spec.headers;
    if (byId("mock-branch-bucket")) byId("mock-branch-bucket").innerHTML = spec.bucketAction;
    if (byId("mock-branch-body")) byId("mock-branch-body").innerHTML = spec.body;
  }

  // ── Unified PayloadBlock Renderer (mirrors ui/payload_viewer.rs) ─────────
  const esc = window.PD.esc;
  function renderPayloadBlock(raw, opts = {}) {
    const text = String(raw ?? "");
    const trimmed = text.trim();
    let fmt = opts.format || "Text";
    let display = text;
    if (!opts.format && (trimmed.startsWith("{") || trimmed.startsWith("["))) {
      try {
        display = JSON.stringify(JSON.parse(trimmed), null, 2);
        fmt = "JSON";
      } catch (_) {}
    } else if (!opts.format && trimmed.startsWith("<?xml")) {
      fmt = "XML";
    } else if (!opts.format && /^<!doctype html|^<html/i.test(trimmed)) {
      fmt = "HTML";
    }
    const highlightJson = (s) => {
      const re = /("(\\u[a-zA-Z0-9]{4}|\\[^u]|[^\\"])*"(\s*:)?|\b(true|false|null)\b|-?\d+(?:\.\d*)?(?:[eE][+-]?\d+)?)/g;
      let out = "", last = 0, m;
      while ((m = re.exec(s)) !== null) {
        if (m.index > last) out += esc(s.slice(last, m.index));
        const tok = m[0];
        const cls = tok.startsWith('"') ? (tok.endsWith(":") ? "tk-key" : "tk-str") : /^(true|false|null)$/.test(tok) ? "tk-kw" : "tk-num";
        out += `<span class="${cls}">${esc(tok)}</span>`;
        last = re.lastIndex;
      }
      return out + esc(s.slice(last));
    };
    const bodyHtml = fmt === "JSON" ? highlightJson(display) : esc(display);
    const lines = display ? display.split("\n").length : 0;
    const size = text.length < 1024 ? `${text.length} B` : `${(text.length / 1024).toFixed(1)} KB`;
    const toneCls = fmt === "Text" ? "" : " tag-accent";
    return `
      <div class="plv-box">
        <div class="plv-head">
          <div class="plv-head-left">
            ${opts.title ? `<b class="text-ink1">${esc(opts.title)}</b>` : ""}
            <span class="tag${toneCls}" style="height:17px;padding:0 5px">${esc(fmt)}</span>
            <span>${lines}行 · ${size}</span>
          </div>
          <div class="plv-head-right">
            <button type="button" class="btn btn-sm btn-ghost" data-toast="已复制 ${esc(fmt)} 内容到剪贴板">复制</button>
          </div>
        </div>
        <div class="plv-body wrap">${bodyHtml}</div>
      </div>`;
  }
  window.PD.renderPayloadBlock = renderPayloadBlock;

  // ── Unified ProcessView Flows Controller ──────────────────────────────────
  const flowUi = {
    presetId: "ecommerce",
    model: window.PD.clonePreset?.("ecommerce"),
    runIdx: 0,
    running: false,
    view: "graph",
    direction: "lr",
    align: "center",
    swimlanes: true,
    dataFlow: true,
    zoom: 1,
    selectedId: "route",
    inspTab: "topology",
    pinned: {},
    seq: 1,
    getRuns() { return this.model?.runs || []; },
    getRunIndex() { return this.runIdx; },
    selectRun(idx) {
      const runs = this.getRuns();
      if (!runs.length) return;
      this.runIdx = ((idx % runs.length) + runs.length) % runs.length;
      renderFlowsWorkbench();
      ov()?.toast(`已切换回放：${runs[this.runIdx].label}`);
    },
  };
  window.PD.flowUi = flowUi;

  function loadFlowPreset(presetId) {
    flowUi.presetId = presetId;
    flowUi.model = window.PD.clonePreset(presetId);
    flowUi.runIdx = 0;
    flowUi.running = false;
    flowUi.pinned = {};
    flowUi.zoom = 1;
    const dl = flowUi.model.defaultLayout || {};
    flowUi.direction = dl.direction || "lr";
    flowUi.align = dl.align || "center";
    flowUi.swimlanes = Boolean(dl.swimlanes);
    flowUi.dataFlow = dl.dataFlow !== false;
    const failed = flowUi.model.nodes.find((n) => n.status === "bad");
    const cond = flowUi.model.nodes.find((n) => n.kind === "condition");
    flowUi.selectedId = (failed || cond || flowUi.model.nodes[0])?.id || null;
    flowUi.inspTab = failed ? "result" : cond ? "topology" : "config";
    renderFlowsWorkbench();
  }

  function renderFlowInspector() {
    const aside = byId("flow-inspector");
    const body = byId("flow-insp-body");
    const titleEl = byId("flow-insp-title");
    if (!aside || !body || !flowUi.model) return;
    const node = flowUi.model.nodes.find((n) => n.id === flowUi.selectedId);
    aside.hidden = !node;
    if (!node) return;

    if (titleEl) titleEl.textContent = node.title;
    byId("flow-insp-tabs")?.querySelectorAll("[data-flow-insp-tab]").forEach((b) => {
      b.classList.toggle("active", b.dataset.flowInspTab === flowUi.inspTab);
    });

    const laneName = flowUi.model.lanes?.find((l) => l.id === node.lane)?.label || "默认泳道";
    if (flowUi.inspTab === "topology") {
      const deps = (node.dependsOn || [])
        .map((id) => flowUi.model.nodes.find((x) => x.id === id)?.title || id);
      const branchesHtml = node.kind === "condition" && node.branches?.length
        ? `<div class="card-panel">
            <div class="card-panel-head"><span>条件分支出口（按顺序求值）</span><span class="tag tag-accent">${node.branches.length} 条</span></div>
            ${node.branches.map((br) => `
              <div class="list-row" style="background:${br.matched ? "var(--ok-soft)" : "var(--bg-surface)"};border-color:${br.matched ? "var(--ok-border)" : "var(--border-subtle)"}">
                <div class="list-row-col">
                  <span class="list-row-title">${esc(br.label)}</span>
                  <span class="mono fs-2xs text-muted">${esc(br.expr)} → ${esc(br.targets.join(", "))}</span>
                </div>
                <span class="tag ${br.matched ? "tag-ok" : ""}">${br.matched ? "命中" : "跳过"}</span>
              </div>`).join("")}
          </div>`
        : "";
      const laneChips = (flowUi.model.lanes || [])
        .map((l) => `<button type="button" class="tag${l.id === node.lane ? " tag-accent" : ""}" data-flow-set-lane="${esc(l.id)}">${esc(l.label)}</button>`)
        .join("");
      body.innerHTML = `
        <div class="card-panel">
          <div class="card-panel-head"><span>步骤类型与泳道归属</span><span class="tag">${node.kind === "condition" ? "条件分支" : node.kind === "join" ? "并行汇合" : "HTTP 请求"}</span></div>
          <div class="row-wrap">${laneChips}</div>
          <span class="fs-2xs text-muted">提示：也可直接在画布中跨泳道拖拽卡片自动改归属。</span>
        </div>
        <div class="card-panel">
          <div class="card-panel-head"><span>上游依赖 (depends_on)</span><span class="tag">${deps.length} 个</span></div>
          <div class="row-wrap">${deps.length ? deps.map((d) => `<span class="tag">${esc(d)}</span>`).join("") : `<span class="text-muted">入口步骤（无上游依赖）</span>`}</div>
        </div>
        ${branchesHtml}`;
    } else if (flowUi.inspTab === "result") {
      const toneCls = node.status === "ok" ? "tag-ok" : node.status === "bad" ? "tag-bad" : node.status === "skipped" ? "" : "tag-accent";
      body.innerHTML = `
        <div class="card-panel">
          <div class="card-panel-head"><span>执行状态与耗时</span><span class="tag ${toneCls}">${esc(node.metric || node.status)}</span></div>
          <div class="fs-xs text-muted">起始偏移：<b class="mono text-ink1">+${node.startMs || 0} ms</b> · 持续 <b class="mono text-ink1">${node.durationMs || 0} ms</b></div>
          ${node.assert ? `<div class="fs-2xs ${node.status === "bad" ? "text-bad" : "text-ink2"}">断言：${esc(node.assert)}</div>` : ""}
        </div>
        <div class="card-panel">
          <div class="card-panel-head"><span>响应快照（统一 PayloadViewer）</span><button type="button" class="text-accent" data-nav-to="history">查看历史 ↗</button></div>
          ${renderPayloadBlock(node.body || "// 控制步骤（无 HTTP 响应体）")}
        </div>`;
    } else {
      const methodCls = node.method ? `m-${String(node.method).toLowerCase().replace(/[^a-z0-9-]/g, "")}` : "";
      body.innerHTML = `
        <div class="card-panel">
          <div class="card-panel-head"><span>请求与归属</span><span class="tag">${esc(laneName)}</span></div>
          <div>${node.method ? `<span class="${methodCls}">${esc(node.method)}</span> ` : ""}<code class="text-ink1">${esc(node.subtitle || "—")}</code></div>
          ${node.retry ? `<div class="fs-2xs text-muted">重试与超时：${esc(node.retry)}</div>` : ""}
        </div>
        <div class="card-panel">
          <div class="card-panel-head"><span>提取变量 (Extract)</span><span class="tag">JSONPath</span></div>
          <div class="mono fs-2xs text-ink2">${esc(node.extract || "—（无提取变量）")}</div>
        </div>
        <div class="card-panel">
          <div class="card-panel-head"><span>步骤断言</span></div>
          <div class="fs-2xs text-ink2">${esc(node.assert || "—")}</div>
        </div>`;
    }
  }

  function renderFlowsWorkbench() {
    const model = flowUi.model;
    const host = byId("flow-stage-main");
    if (!model || !host || !window.PD.ProcessView) return;

    const titleEl = byId("flow-work-title");
    if (titleEl) titleEl.textContent = model.name;
    const stEl = byId("flow-work-status");
    if (stEl) {
      stEl.textContent = flowUi.running ? "运行中…" : model.statusText;
      stEl.className = `tag ${flowUi.running ? "tag-accent" : model.statusTone === "bad" ? "tag-bad" : "tag-ok"}`;
    }
    const runBtn = byId("flow-run-btn");
    if (runBtn) {
      // Stop is a secondary action that names its object; Run is the one primary.
      runBtn.innerHTML = flowUi.running ? `${PD.ico("stop")} 停止流程` : `${PD.ico("play")} 运行流程`;
      runBtn.className = `btn btn-sm ${flowUi.running ? "" : "btn-primary"}`;
    }
    const runs = flowUi.getRuns();
    const curRun = runs[flowUi.runIdx];
    const histLbl = byId("flow-hist-label");
    if (histLbl && curRun) histLbl.textContent = `${curRun.label} ▾`;

    byId("flow-view-seg")?.querySelectorAll("[data-flow-view]").forEach((b) => b.classList.toggle("active", b.dataset.flowView === flowUi.view));
    byId("flow-dir-seg")?.querySelectorAll("[data-flow-dir]").forEach((b) => b.classList.toggle("active", b.dataset.flowDir === flowUi.direction));
    byId("flow-toggle-lanes")?.classList.toggle("tag-accent", flowUi.swimlanes);
    const alignBtn = byId("flow-toggle-align");
    if (alignBtn) {
      alignBtn.classList.toggle("tag-accent", flowUi.align === "center");
      alignBtn.textContent = flowUi.align === "center" ? "居中" : "顶对齐";
    }
    byId("flow-toggle-data")?.classList.toggle("tag-accent", flowUi.dataFlow);
    const resetBtn = byId("flow-reset-layout");
    if (resetBtn) resetBtn.hidden = Object.keys(flowUi.pinned).length === 0;
    const zoomLbl = byId("flow-zoom-lbl");
    if (zoomLbl) zoomLbl.textContent = `${Math.round(flowUi.zoom * 100)}%`;

    const opts = {
      instanceId: "flow",
      editable: true,
      onSelect: (id) => { flowUi.selectedId = id; renderFlowsWorkbench(); },
      onBlankClick: () => { flowUi.selectedId = null; renderFlowsWorkbench(); },
      onMutate: () => renderFlowsWorkbench(),
      onLaneChange: (node, band) => ov()?.toast(`已将「${node.title}」移动到泳道「${band.label}」`),
      onInsertOnEdge: (fromId, toId) => {
        const idx = flowUi.seq++;
        const newId = `inserted_${idx}`;
        const fromNode = model.nodes.find((n) => n.id === fromId);
        const toNode = model.nodes.find((n) => n.id === toId);
        model.nodes.push({
          id: newId, order: model.nodes.length, kind: "request", lane: fromNode?.lane || model.lanes[0]?.id,
          method: "GET", title: `校验步骤 #${idx}`, subtitle: "/api/check/state", metric: "等待", status: "idle",
          startMs: (fromNode?.startMs || 0) + (fromNode?.durationMs || 80), durationMs: 60,
          pills: [{ text: "在线插入", tone: "accent" }], extract: "—", assert: "status == 200",
          retry: "不重试", dependsOn: [fromId], body: "// 新增内联检查步骤",
        });
        const edgeIdx = model.edges.findIndex((e) => e.layer !== "data" && e.from === fromId && e.to === toId);
        if (edgeIdx >= 0) {
          const old = model.edges[edgeIdx];
          model.edges.splice(edgeIdx, 1,
            { from: fromId, to: newId, layer: "control", tone: "idle", label: old.label },
            { from: newId, to: toId, layer: "control", tone: "idle" }
          );
        }
        if (toNode && Array.isArray(toNode.dependsOn)) {
          toNode.dependsOn = toNode.dependsOn.map((d) => (d === fromId ? newId : d));
        }
        flowUi.selectedId = newId;
        flowUi.inspTab = "config";
        renderFlowsWorkbench();
        ov()?.toast(`已在「${fromNode?.title || fromId} → ${toNode?.title || toId}」中间插入步骤`);
      },
    };

    if (flowUi.view === "steps") window.PD.ProcessView.renderSteps(host, model, flowUi, opts);
    else if (flowUi.view === "timeline") window.PD.ProcessView.renderTimeline(host, model, flowUi, opts);
    else window.PD.ProcessView.renderGraph(host, model, flowUi, opts);
    renderFlowInspector();
  }

  const toggleRail = () => {
    state.rail = !state.rail;
    appWin.classList.toggle("rail", state.rail);
    const btn = document.querySelector('[data-action="toggle-rail"]');
    if (btn) btn.setAttribute("aria-expanded", String(!state.rail));
  };
  const togglePanel = (id, force) => { const el = byId(id); if (el) el.hidden = force !== undefined ? !force : !el.hidden; };

  function filterCmdItems(q) {
    const raw = q.trim();
    const cmdOnly = raw.startsWith(">");
    const term = (cmdOnly ? raw.slice(1) : raw).trim().toLowerCase();
    let first = true;
    document.querySelectorAll("#cmd-list [data-cmd-group]").forEach((g) => {
      g.hidden = cmdOnly && g.dataset.cmdGroup !== "command";
    });
    document.querySelectorAll("#cmd-list .palette-item").forEach((item) => {
      const kindOk = !cmdOnly || item.dataset.cmdKind === "command";
      const hit = kindOk && (!term || item.textContent.toLowerCase().includes(term));
      item.hidden = !hit;
      item.classList.toggle("active", hit && first);
      if (hit) first = false;
    });
  }

  function moveCmdSelection(delta) {
    const items = [...document.querySelectorAll("#cmd-list .palette-item:not([hidden])")];
    if (!items.length) return;
    const cur = items.findIndex((i) => i.classList.contains("active"));
    const next = cur < 0 ? 0 : (cur + delta + items.length) % items.length;
    items.forEach((it, idx) => it.classList.toggle("active", idx === next));
    items[next].scrollIntoView({ block: "nearest" });
  }

  function toggleCmd(open, prefix = "") {
    const show = open ?? cmdModal.hidden;
    if (show) ov()?.closeAllPopovers();
    cmdModal.hidden = !show;
    if (show && cmdInput) {
      cmdInput.value = prefix;
      filterCmdItems(prefix);
      setTimeout(() => { cmdInput.focus(); cmdInput.setSelectionRange(prefix.length, prefix.length); }, 10);
    }
  }

  if (cmdInput) {
    cmdInput.addEventListener("input", () => filterCmdItems(cmdInput.value));
    cmdInput.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "ArrowDown" || (e.ctrlKey && !e.metaKey && e.key.toLowerCase() === "n")) {
        e.preventDefault(); moveCmdSelection(1); return;
      }
      if (e.key === "ArrowUp" || (e.ctrlKey && !e.metaKey && e.key.toLowerCase() === "p")) {
        e.preventDefault(); moveCmdSelection(-1); return;
      }
      if (e.key === "Enter") {
        const hit = document.querySelector("#cmd-list .palette-item.active:not([hidden])")
          || document.querySelector("#cmd-list .palette-item:not([hidden])");
        if (hit) { e.preventDefault(); hit.click(); }
      }
    });
  }

  byId("set-search-input")?.addEventListener("input", (e) => {
    const q = e.target.value.trim().toLowerCase();
    document.querySelectorAll("#set-nav-list [data-set-page]").forEach((btn) => {
      const id = btn.dataset.setPage;
      const info = SETTINGS_PAGES[id];
      btn.hidden = Boolean(q && !id.includes(q) && !info.title.toLowerCase().includes(q) && !info.group.toLowerCase().includes(q));
    });
  });

  const catalogUi = { savedMult: "0.5", savedCurr: "CNY" };

  function updateProviderPricingFormula() {
    const basisBtn = byId("prov-pricing-basis-btn");
    const currBtn = byId("prov-pricing-curr-btn");
    const multEl = byId("prov-relay-mult");
    const formulaEl = byId("prov-pricing-formula");
    if (!basisBtn || !currBtn || !multEl || !formulaEl) return;
    const basis = basisBtn.dataset.curBasis || "";
    const basisName = basis ? basisBtn.textContent.replace(/\s*▾$/, "") : "";
    const curr = currBtn.dataset.curCurr || "";
    const multRaw = multEl.value.trim();
    const multNum = multRaw === "" ? (curr ? 1 : null) : Number(multRaw);
    const multValid = multNum !== null && Number.isFinite(multNum) && multNum > 0 && multNum <= 1000;
    const currLabel = curr || "目录原币种";
    if (basisName && multValid) {
      formulaEl.textContent = `计费规则：${basisName} 目录价 × ${multNum}（按 ${currLabel} 结算）· 单模型单独定价优先`;
    } else if (!basisName && multValid) {
      formulaEl.textContent = `计费规则：官方目录价 × ${multNum}（按 ${currLabel} 结算）· 单模型单独定价优先`;
    } else if (basisName) {
      formulaEl.textContent = `计费规则：${basisName} 目录价 · 单模型单独定价优先`;
    } else {
      formulaEl.textContent = "计费规则：官方目录价 · 单模型单独定价优先";
    }
    const dirty = multRaw !== catalogUi.savedMult || curr !== catalogUi.savedCurr;
    if (byId("prov-relay-apply")) byId("prov-relay-apply").hidden = !dirty;
    if (byId("prov-relay-reset")) byId("prov-relay-reset").hidden = !dirty;
  }

  window.PD.catalogUi = catalogUi;
  window.PD.updateProviderPricingFormula = updateProviderPricingFormula;

  document.addEventListener("input", (e) => {
    if (e.target?.id === "prov-relay-mult") { updateProviderPricingFormula(); return; }
    const sel = e.target?.dataset?.filterRows;
    if (sel) {
      const q = e.target.value.trim().toLowerCase();
      document.querySelectorAll(sel).forEach((el) => { el.hidden = Boolean(q && !el.textContent.toLowerCase().includes(q)); });
      return;
    }
    if (e.target?.id === "resp-jsonpath-input") {
      const q = e.target.value.trim().toLowerCase();
      let count = 0;
      document.querySelectorAll("#req-resp-code .code-line").forEach((ln) => {
        const show = !q || q.startsWith("$") || ln.textContent.toLowerCase().includes(q);
        ln.hidden = !show;
        if (show) count++;
      });
      const badge = byId("resp-filter-count");
      if (badge) badge.textContent = q.startsWith("$.data[0]") ? "命中 1 项 (inv_01J9X3K2P8)" : q.startsWith("$.next_cursor") ? `"inv_01J9X0M4R2"` : `${count} 行`;
    }
  });

  byId("slider-ui-fs")?.addEventListener("input", (e) => {
    const v = e.target.value;
    if (byId("val-ui-fs")) byId("val-ui-fs").textContent = `${v} px`;
    if (byId("sample-ui-row")) byId("sample-ui-row").style.fontSize = `${v}px`;
  });

  // ── Unified Code & Editor Studio (14 Formats + All Live Settings) ─────────
  const editorStudio = {
    format: "json",
    readonly: false,
    fontFamily: "",
    fontSize: 12,
    lineHeight: 150,
    tabSize: 2,
    indentStyle: "spaces",
    softWrap: true,
    lineNumbers: true,
    indentGuides: true,
    codeFolding: true,
    highlightActiveLine: true,
    showWhitespace: false,
    autoClose: true,
    smartIndent: true,
    scrollBeyond: true,
    activeLine: 3,
  };

  const EDITOR_SAMPLES = {
    json: {
      label: "JSON",
      foldLines: [1, 5],
      lines: [
        "{",
        '  "service": "spanbay-gateway",',
        '  "status": "healthy",',
        '  "latency_ms": 42,',
        '  "model": {',
        '    "id": "gpt-4.1-mini",',
        '    "stream": true,',
        '    "note": "Long response description to verify soft wrap vs horizontal scroll across workbench response viewers."',
        "  }",
        "}",
      ],
    },
    xml: {
      label: "XML",
      foldLines: [2, 5],
      lines: [
        '<?xml version="1.0" encoding="UTF-8"?>',
        '<invoice id="inv_9f2a" currency="USD">',
        "  <!-- Generated by billing webhook -->",
        "  <status>open</status>",
        '  <items count="2">',
        '    <item sku="sb-pro" price="42.00">SpanBay Desktop API Workbench &amp; Local AI Gateway</item>',
        "  </items>",
        "</invoice>",
      ],
    },
    html: {
      label: "HTML",
      foldLines: [2, 3],
      lines: [
        "<!doctype html>",
        '<html lang="zh-CN">',
        "  <body>",
        '    <section class="status-card" data-state="ok">',
        "      <h2>200 OK · Upstream Healthy</h2>",
        "      <p>Zero-rewrite response preview with synchronized OKLCH syntax highlighting.</p>",
        "    </section>",
        "  </body>",
        "</html>",
      ],
    },
    yaml: {
      label: "YAML",
      foldLines: [2, 6],
      lines: [
        "# SpanBay local AI gateway route configuration",
        "gateway:",
        "  port: 4141",
        "  require_token: true",
        "  failover_status: [429, 502, 503, 504]",
        "  upstreams:",
        '    - name: "primary-openai"',
        '      base_url: "https://api.openai.com/v1/chat/completions?stream=true&timeout_ms=30000"',
        "      timeout_s: 30",
      ],
    },
    toml: {
      label: "TOML",
      foldLines: [1, 6],
      lines: [
        "[workspace.package]",
        'edition = "2024"',
        'version = "0.1.0"',
        "",
        "# Editor & viewer preferences",
        "[editor]",
        "tab_size = 2",
        'indent_style = "spaces"',
        "soft_wrap = true",
      ],
    },
    javascript: {
      label: "JavaScript",
      foldLines: [2, 4],
      lines: [
        "// Post-response test script (pm.test)",
        'pm.test("returns open invoices with cursor", () => {',
        "  const body = pm.response.json();",
        "  if (body.items.length > 0) {",
        "    pm.environment.set(\"last_invoice_id\", body.items[0].id);",
        "  }",
        "  pm.expect(pm.response.code).to.eql(200);",
        "});",
      ],
    },
    typescript: {
      label: "TypeScript",
      foldLines: [1, 6],
      lines: [
        "export interface RouteHealth {",
        "  readonly route: string;",
        "  latencyMs: number;",
        "  ok: boolean;",
        "}",
        "export async function probeRoute(url: string): Promise<RouteHealth> {",
        '  const started = performance.now();',
        "  const res = await fetch(url, { method: \"HEAD\" });",
        "  return { route: url, latencyMs: Math.round(performance.now() - started), ok: res.ok };",
        "}",
      ],
    },
    rust: {
      label: "Rust",
      foldLines: [2, 4],
      lines: [
        "// Pure-Rust local gateway route resolver",
        "pub fn resolve_timeout_ms(custom: Option<u64>, global_default: u64) -> u64 {",
        "  match custom {",
        "    Some(ms) if ms > 0 => ms.min(3_600_000),",
        "    _ => global_default,",
        "  }",
        "}",
      ],
    },
    python: {
      label: "Python",
      foldLines: [2, 4],
      lines: [
        "# Stream chat completion chunks from local gateway",
        "async def stream_reply(client, prompt: str, max_tokens: int = 1024):",
        "  payload = {\"model\": \"gpt-4.1-mini\", \"stream\": True, \"max_tokens\": max_tokens}",
        "  async with client.stream(\"POST\", \"http://127.0.0.1:4141/v1/responses\", json=payload) as resp:",
        "    async for line in resp.aiter_lines():",
        "      if line.startswith(\"data: \"):",
        "        yield line[6:]",
      ],
    },
    sql: {
      label: "SQL",
      foldLines: [2],
      lines: [
        "-- Aggregate gateway token usage over the past 7 days",
        "SELECT provider_id, model_id, COUNT(*) AS calls, SUM(input_tokens + output_tokens) AS total_tokens",
        "FROM llm_usage_logs",
        "WHERE created_at_ms >= strftime('%s', 'now', '-7 days') * 1000",
        "  AND status_code BETWEEN 200 AND 299",
        "GROUP BY provider_id, model_id",
        "ORDER BY total_tokens DESC LIMIT 20;",
      ],
    },
    bash: {
      label: "Shell / Bash",
      foldLines: [2],
      lines: [
        "# Replay request against local SpanBay gateway",
        'curl -sS -X POST "http://127.0.0.1:4141/v1/chat/completions" \\',
        '  -H "Authorization: Bearer ${SPANBAY_TOKEN}" \\',
        '  -H "Content-Type: application/json" \\',
        '  -d \'{"model":"gpt-4.1-mini","messages":[{"role":"user","content":"ping"}]}\'',
      ],
    },
    graphql: {
      label: "GraphQL",
      foldLines: [2, 3],
      lines: [
        "# Fetch billing invoices with pagination cursor",
        "query ListInvoices($status: InvoiceStatus = OPEN, $limit: Int = 20) {",
        "  invoices(status: $status, first: $limit) {",
        "    edges { node { id totalCents currency paidAt } }",
        "    pageInfo { hasNextPage endCursor }",
        "  }",
        "}",
      ],
    },
    css: {
      label: "CSS",
      foldLines: [2],
      lines: [
        "/* Synchronized OKLCH code surface chrome */",
        ".code-surface {",
        "  border: 1px solid var(--border-strong);",
        "  border-radius: 8px;",
        "  background: var(--bg-surface);",
        "  font-family: var(--font-mono);",
        "}",
      ],
    },
    diff: {
      label: "Diff",
      foldLines: [3],
      lines: [
        "--- a/crates/spanbay-executor/src/route.rs",
        "+++ b/crates/spanbay-executor/src/route.rs",
        "@@ -14,5 +14,6 @@ pub fn resolve_route(req: &Request) -> Target {",
        "-  let timeout_ms = 30_000;",
        "+  let timeout_ms = 15_000;",
        "+  let retries = 2;",
        "   Target::new(req.host(), timeout_ms, retries)",
        " }",
      ],
    },
  };

  function escHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }

  function highlightProtoLine(line, fmt) {
    if (fmt === "diff") {
      if (line.startsWith("+") && !line.startsWith("+++")) return `<span style="color:var(--diff-add)">${escHtml(line)}</span>`;
      if (line.startsWith("-") && !line.startsWith("---")) return `<span style="color:var(--diff-del)">${escHtml(line)}</span>`;
      if (line.startsWith("@@")) return `<span class="tk-kw">${escHtml(line)}</span>`;
      if (line.startsWith("---") || line.startsWith("+++")) return `<span class="tk-com">${escHtml(line)}</span>`;
    }
    const trimmed = line.trimStart();
    if (trimmed.startsWith("//") || trimmed.startsWith("#") || trimmed.startsWith("--") || trimmed.startsWith("/*") || trimmed.startsWith("<!--")) {
      return `<span class="tk-com">${escHtml(line)}</span>`;
    }
    let out = escHtml(line);
    out = out.replace(/(&quot;|")([^"\\]*(\\.[^"\\]*)*)(")/g, '<span class="tk-str">$1$2$4</span>');
    out = out.replace(/(<span class="tk-str">"[^"]+"<\/span>)(\s*:)/g, (_, s, colon) => s.replace("tk-str", "tk-key") + colon);
    out = out.replace(/\b(true|false|null|None|Some|pub|fn|let|const|async|await|return|export|interface|if|match|SELECT|FROM|WHERE|AND|BETWEEN|GROUP|BY|ORDER|DESC|LIMIT|AS|query|def|with|for|in|yield)\b/g, '<span class="tk-kw">$1</span>');
    out = out.replace(/\b(\d+(?:[._]\d+)?)\b/g, '<span class="tk-num">$1</span>');
    return out;
  }

  function renderUnifiedCodePreview() {
    const box = byId("editor-unified-preview");
    if (!box) return;
    const sample = EDITOR_SAMPLES[editorStudio.format] || EDITOR_SAMPLES.json;
    const lh = (editorStudio.lineHeight / 100).toFixed(2);
    const fontLabel = editorStudio.fontFamily || "系统默认";
    const indentLbl = editorStudio.indentStyle === "tabs" ? `Tab (${editorStudio.tabSize})` : `${editorStudio.tabSize} 空格`;

    box.style.fontSize = `${editorStudio.fontSize}px`;
    box.style.lineHeight = lh;
    box.style.fontFamily = editorStudio.fontFamily ? `"${editorStudio.fontFamily}", var(--font-mono)` : "";
    box.classList.toggle("wrap", editorStudio.softWrap);
    box.classList.toggle("nowrap", !editorStudio.softWrap);
    box.classList.toggle("no-ln", !editorStudio.lineNumbers);
    box.classList.toggle("no-guides", !editorStudio.indentGuides);
    box.classList.toggle("no-fold", !editorStudio.codeFolding);

    if (byId("editor-meta-badge")) {
      byId("editor-meta-badge").textContent = `${fontLabel} · ${editorStudio.fontSize} px · ${lh}× · ${indentLbl}`;
    }
    if (byId("editor-st-cursor")) {
      byId("editor-st-cursor").textContent = `Ln ${editorStudio.activeLine}, Col 5 · ${editorStudio.readonly ? "只读预览" : "可编辑测试"}`;
    }
    if (byId("editor-st-right")) {
      const indMode = editorStudio.indentStyle === "tabs" ? `Tab: ${editorStudio.tabSize}` : `空格: ${editorStudio.tabSize}`;
      byId("editor-st-right").textContent = `${sample.label} · ${indMode} · 自动换行: ${editorStudio.softWrap ? "开" : "关"} · 14 种语法`;
    }
    if (byId("val-mono-fs")) byId("val-mono-fs").textContent = `${editorStudio.fontSize} px`;
    if (byId("val-line-height")) byId("val-line-height").textContent = `${lh}×`;
    if (byId("val-tab-size")) byId("val-tab-size").textContent = indentLbl;

    const unitSpaces = " ".repeat(editorStudio.tabSize);
    const htmlLines = sample.lines.map((rawLine, idx) => {
      const ln = idx + 1;
      const m = rawLine.match(/^( +)/);
      const levels = m ? Math.floor(m[1].length / 2) : 0;
      const bodyRaw = m ? rawLine.slice(levels * 2) : rawLine;
      let indentHtml = "";
      for (let i = 0; i < levels; i++) {
        if (editorStudio.indentStyle === "tabs") {
          const vis = editorStudio.showWhitespace ? `→${" ".repeat(Math.max(0, editorStudio.tabSize - 1))}` : unitSpaces;
          indentHtml += `<span class="cs-indent-guide${editorStudio.showWhitespace ? " cs-ws" : ""}">${vis}</span>`;
        } else {
          const vis = editorStudio.showWhitespace ? "·".repeat(editorStudio.tabSize) : unitSpaces;
          indentHtml += `<span class="cs-indent-guide${editorStudio.showWhitespace ? " cs-ws" : ""}">${vis}</span>`;
        }
      }
      const isFold = sample.foldLines.includes(ln);
      const isActive = editorStudio.highlightActiveLine && ln === editorStudio.activeLine;
      const codeHtml = highlightProtoLine(bodyRaw, editorStudio.format);
      const editAttr = editorStudio.readonly ? "" : ' contenteditable="true" spellcheck="false"';
      return `<div class="cs-line${isActive ? " active-line" : ""}" data-cs-line="${ln}"><span class="cs-gutter">${ln}</span><span class="cs-fold">${isFold ? "▾" : ""}</span><span class="cs-line-code"${editAttr}>${indentHtml}${codeHtml}</span></div>`;
    });
    box.innerHTML = `<div class="cs-lines">${htmlLines.join("")}</div>`;

    document.querySelectorAll("#editor-fmt-quick [data-ed-fmt]").forEach((b) => {
      b.classList.toggle("active", b.dataset.edFmt === editorStudio.format);
    });
    const fmtSel = byId("editor-fmt-select");
    if (fmtSel && fmtSel.value !== editorStudio.format) fmtSel.value = editorStudio.format;
    document.querySelectorAll("#editor-mode-seg [data-ed-mode]").forEach((b) => {
      b.classList.toggle("active", b.dataset.edMode === (editorStudio.readonly ? "readonly" : "edit"));
    });
  }

  byId("select-mono-font")?.addEventListener("change", (e) => {
    editorStudio.fontFamily = e.target.value || "";
    renderUnifiedCodePreview();
  });
  byId("slider-mono-fs")?.addEventListener("input", (e) => {
    editorStudio.fontSize = Math.max(10, Math.min(24, Number(e.target.value) || 12));
    renderUnifiedCodePreview();
  });
  byId("slider-line-height")?.addEventListener("input", (e) => {
    editorStudio.lineHeight = Math.max(120, Math.min(200, Number(e.target.value) || 150));
    renderUnifiedCodePreview();
  });
  byId("slider-tab-size")?.addEventListener("input", (e) => {
    editorStudio.tabSize = Math.max(1, Math.min(8, Number(e.target.value) || 2));
    renderUnifiedCodePreview();
  });
  byId("editor-fmt-select")?.addEventListener("change", (e) => {
    editorStudio.format = e.target.value || "json";
    editorStudio.activeLine = 3;
    renderUnifiedCodePreview();
  });
  byId("editor-reset-sample")?.addEventListener("click", () => {
    editorStudio.activeLine = 3;
    renderUnifiedCodePreview();
    ov()?.toast("已重置当前预览示例");
  });
  document.addEventListener("click", (e) => {
    const fmtBtn = e.target.closest("[data-ed-fmt]");
    if (fmtBtn) {
      editorStudio.format = fmtBtn.dataset.edFmt;
      editorStudio.activeLine = 3;
      renderUnifiedCodePreview();
      return;
    }
    const modeBtn = e.target.closest("[data-ed-mode]");
    if (modeBtn) {
      editorStudio.readonly = modeBtn.dataset.edMode === "readonly";
      renderUnifiedCodePreview();
      return;
    }
    const indBtn = e.target.closest("[data-ed-indent]");
    if (indBtn) {
      editorStudio.indentStyle = indBtn.dataset.edIndent;
      document.querySelectorAll("[data-ed-indent]").forEach((b) => b.classList.toggle("active", b === indBtn));
      renderUnifiedCodePreview();
      return;
    }
    const optBtn = e.target.closest("[data-ed-opt]");
    if (optBtn) {
      const key = optBtn.dataset.edOpt;
      editorStudio[key] = !editorStudio[key];
      optBtn.classList.toggle("on", editorStudio[key]);
      optBtn.setAttribute("aria-pressed", String(editorStudio[key]));
      renderUnifiedCodePreview();
      return;
    }
    const csLine = e.target.closest(".cs-line[data-cs-line]");
    if (csLine) {
      editorStudio.activeLine = Number(csLine.dataset.csLine) || 1;
      document.querySelectorAll("#editor-unified-preview .cs-line").forEach((el) => {
        el.classList.toggle("active-line", editorStudio.highlightActiveLine && Number(el.dataset.csLine) === editorStudio.activeLine);
      });
      if (byId("editor-st-cursor")) {
        byId("editor-st-cursor").textContent = `Ln ${editorStudio.activeLine}, Col 5 · ${editorStudio.readonly ? "只读预览" : "可编辑测试"}`;
      }
    }
  });

  // ── Main Click Delegation ─────────────────────────────────────────────────
  document.addEventListener("click", (e) => {
    const chk = e.target.closest(".kv-table .check-box");
    if (chk) {
      const on = chk.classList.toggle("checked");
      chk.textContent = on ? "✓" : "";
      chk.closest("tr")?.classList.toggle("kv-off", !on);
      return;
    }

    const pill = e.target.closest("[data-pill-pick]");
    if (pill) {
      pill.closest("[data-pill-group]")?.querySelectorAll("[data-pill-pick]").forEach((p) => p.classList.toggle("tag-accent", p === pill));
      return;
    }

    const folderToggle = e.target.closest("[data-toggle-folder]");
    if (folderToggle && !e.target.closest("button")) {
      const fid = folderToggle.dataset.toggleFolder;
      const body = document.querySelector(`[data-folder-body="${fid}"]`);
      if (body) {
        body.hidden = !body.hidden;
        folderToggle.innerHTML = folderToggle.innerHTML.replace(body.hidden ? "▾" : "▸", body.hidden ? "▸" : "▾");
      }
      return;
    }

    const listRow = e.target.closest("[data-select-list] .list-row");
    if (listRow) listRow.closest("[data-select-list]").querySelectorAll(".list-row").forEach((r) => r.classList.toggle("selected", r === listRow));

    const frameChip = e.target.closest("[data-sse-frame]");
    if (frameChip) {
      document.querySelectorAll("[data-sse-frame]").forEach((c) => c.classList.toggle("active", c === frameChip));
      const f = SSE_FRAMES[frameChip.dataset.sseFrame];
      if (f && byId("ai-frame-inspector")) byId("ai-frame-inspector").innerHTML = `<span class="text-accent fw-600">${f.meta}</span><code class="truncate">${f.data}</code>`;
      return;
    }

    const jpChip = e.target.closest("[data-jsonpath-pick]");
    if (jpChip) {
      const inp = byId("resp-jsonpath-input");
      if (inp) { inp.value = jpChip.dataset.jsonpathPick; inp.dispatchEvent(new Event("input", { bubbles: true })); }
      return;
    }

    const mockBranch = e.target.closest("[data-mock-branch]");
    if (mockBranch) { selectMockBranch(mockBranch.dataset.mockBranch, mockBranch); return; }

    const flowPreset = e.target.closest("[data-flow-preset]");
    if (flowPreset) { loadFlowPreset(flowPreset.dataset.flowPreset); return; }

    const flowView = e.target.closest("[data-flow-view]");
    if (flowView) { flowUi.view = flowView.dataset.flowView; renderFlowsWorkbench(); return; }

    const flowDir = e.target.closest("[data-flow-dir]");
    if (flowDir) { flowUi.direction = flowDir.dataset.flowDir; renderFlowsWorkbench(); return; }

    const flowZoom = e.target.closest("[data-flow-zoom]");
    if (flowZoom) {
      flowUi.zoom = Math.min(1.6, Math.max(0.55, +(flowUi.zoom + Number(flowZoom.dataset.flowZoom)).toFixed(2)));
      renderFlowsWorkbench();
      return;
    }

    const flowInspTab = e.target.closest("[data-flow-insp-tab]");
    if (flowInspTab) { flowUi.inspTab = flowInspTab.dataset.flowInspTab; renderFlowInspector(); return; }

    const flowSetLane = e.target.closest("[data-flow-set-lane]");
    if (flowSetLane && flowUi.model) {
      const n = flowUi.model.nodes.find((x) => x.id === flowUi.selectedId);
      if (n) { n.lane = flowSetLane.dataset.flowSetLane; renderFlowsWorkbench(); }
      return;
    }

    const flowAdd = e.target.closest("[data-flow-add]");
    if (flowAdd && flowUi.model) {
      const kind = flowAdd.dataset.flowAdd;
      const idx = flowUi.seq++;
      const newId = `node_${idx}`;
      const tail = flowUi.model.nodes[flowUi.model.nodes.length - 1];
      const base = {
        id: newId, order: flowUi.model.nodes.length, lane: tail?.lane || flowUi.model.lanes[0]?.id,
        status: "idle", startMs: (tail?.startMs || 0) + 120, durationMs: 60, dependsOn: tail ? [tail.id] : [],
      };
      if (kind === "condition") {
        flowUi.model.nodes.push({ ...base, kind: "condition", title: `条件路由 #${idx}`, subtitle: "待配置分支规则", metric: "路由", branches: [{ label: "默认分支", expr: "true", targets: [], matched: false }] });
      } else if (kind === "join") {
        flowUi.model.nodes.push({ ...base, kind: "join", title: `并发汇合 #${idx}`, subtitle: "等待上游并行步骤", metric: "屏障" });
      } else {
        flowUi.model.nodes.push({ ...base, kind: "request", method: kind === "saved" ? "GET" : "POST", title: kind === "saved" ? `引用请求 #${idx}` : `内联步骤 #${idx}`, subtitle: kind === "saved" ? "/api/orders/{{order_id}}" : "/api/custom/step", metric: "等待", extract: "—", assert: "status == 200", retry: "不重试", body: "// 尚未运行" });
      }
      if (tail) flowUi.model.edges.push({ from: tail.id, to: newId, layer: "control", tone: "idle" });
      flowUi.selectedId = newId;
      flowUi.inspTab = kind === "condition" || kind === "join" ? "topology" : "config";
      renderFlowsWorkbench();
      ov()?.toast(`已添加步骤「${flowUi.model.nodes[flowUi.model.nodes.length - 1].title}」`);
      return;
    }


    const pgCtrl = e.target.closest("[data-pg-btn], [data-pg-size]");
    if (pgCtrl) {
      const bar = pgCtrl.closest("[data-pg-bar]");
      if (bar) {
        const total = Number(bar.dataset.pgTotal || 0);
        let size = Number(bar.dataset.pgSize || 50);
        let page = Number(bar.dataset.pgPage || 1);
        if (pgCtrl.dataset.pgSize) {
          size = Number(pgCtrl.dataset.pgSize);
          page = 1;
          bar.querySelectorAll("[data-pg-size]").forEach((b) => b.classList.toggle("active", b === pgCtrl));
        } else {
          const pages = Math.max(1, Math.ceil(total / size));
          const act = pgCtrl.dataset.pgBtn;
          if (act === "first") page = 1;
          else if (act === "prev") page = Math.max(1, page - 1);
          else if (act === "next") page = Math.min(pages, page + 1);
          else if (act === "last") page = pages;
        }
        const pages = Math.max(1, Math.ceil(total / size));
        page = Math.min(page, pages);
        bar.dataset.pgSize = String(size);
        bar.dataset.pgPage = String(page);
        const start = total ? (page - 1) * size + 1 : 0;
        const end = Math.min(total, page * size);
        const sumEl = bar.querySelector(".pg-summary");
        if (sumEl) sumEl.textContent = `显示第 ${start}–${end} 条，共 ${total.toLocaleString()} 条`;
        const numEl = bar.querySelector(".pg-page-num");
        if (numEl) numEl.textContent = `${page} / ${pages}`;
        const f = bar.querySelector('[data-pg-btn="first"]');
        const pr = bar.querySelector('[data-pg-btn="prev"]');
        const nx = bar.querySelector('[data-pg-btn="next"]');
        const ls = bar.querySelector('[data-pg-btn="last"]');
        if (f) f.disabled = page <= 1;
        if (pr) pr.disabled = page <= 1;
        if (nx) nx.disabled = page >= pages;
        if (ls) ls.disabled = page >= pages;
      }
      return;
    }

    const t = e.target.closest("button, td[data-action], tr[data-usage-view], [data-nav-to], [data-req-mode], [data-prov-view], [data-env-tab], [data-env-pick], [data-profile-pick], [data-env-color], [data-env-edit-mode], [data-usage-view], [data-usage-scope], [data-tab-jump], [data-tab], [data-mock-server], [data-set-page], [data-set-palette], [data-set-accent], [data-set-syntax], [data-set-mode], [data-set-density], [data-set-platform], [data-action]");
    if (!t) { if (wirePop && !wirePop.hidden && !e.target.closest("#wire-popover")) wirePop.hidden = true; return; }

    // Restorable deletes never confirm: the toast names the object and offers Undo.
    // Not restorable (a running server, unsaved changes) asks first; a running flow must be stopped.
    if (t.dataset.deleteConfirm) { ov()?.openDialog(t.dataset.deleteConfirm); return; }
    if (t.dataset.deleteGuard === "flow" && flowUi.running) {
      const msg = window.PD.isEnglish()
        ? '"E-commerce checkout E2E" is running; stop the flow before deleting it'
        : "「电商下单支付全链路」正在运行，先停止流程再删除";
      ov()?.toast(msg, { tone: "warn" });
      return;
    }
    if (t.dataset.deleteUndo) {
      if (t.closest(".dialog-box")) ov()?.closeDialog();
      const what = t.dataset.deleteUndo;
      const sp = /^[A-Za-z0-9]/.test(what) ? " " : ""; // CJK–Latin spacing
      ov()?.toast(`已删除${sp}${what}`, { tone: "warn", undo: () => ov()?.toast(`已恢复${sp}${what}`) });
      return;
    }

    if (t.dataset.navTo) {
      setModule(t.dataset.navTo);
      if (t.dataset.subView === "ai" || t.dataset.subView === "http") setReqMode(t.dataset.subView);
      if (t.dataset.subView === "relay" || t.dataset.subView === "gateway") setProvView(t.dataset.subView);
      if (t.dataset.setPage) setSettingsPage(t.dataset.setPage);
      if (t.dataset.modelsState) window.PD.ModelsUi?.applyState?.(t.dataset.modelsState);
      if (t.dataset.envTab) {
        if (t.dataset.envTab === "global-profiles") setProfilePick(state.selectedProfileId);
        else setEnvTab(t.dataset.envTab);
      }
      if (t.dataset.tabJump) { const [g, tb] = t.dataset.tabJump.split(":"); if (g && tb) setSubTab(g, tb); }
      // "Ask agent": the response rides along as a context chip, never as composer text.
      if (t.dataset.askAgent) window.PD.ChatFlow?.askAgent?.(t.dataset.askAgent);
      if (!cmdModal.hidden) toggleCmd(false);
      ov()?.closeDrawer();
      ov()?.closeAllPopovers?.();
      return;
    }
    if (t.dataset.tabJump) { const [g, tb] = t.dataset.tabJump.split(":"); if (g && tb) setSubTab(g, tb); return; }
    if (t.dataset.tab) { const g = t.closest("[data-tab-group]")?.dataset.tabGroup; if (g) setSubTab(g, t.dataset.tab); return; }

    if (t.dataset.mockServer) {
      document.querySelectorAll("[data-mock-server]").forEach((s) => s.classList.toggle("active", s === t));
      if (byId("mock-srv-title")) byId("mock-srv-title").textContent = t.dataset.mockServer;
      const urlEl = byId("mock-srv-url");
      if (urlEl) { const u = `http://127.0.0.1:${t.dataset.mockPort}/v1`; urlEl.textContent = u; urlEl.dataset.toast = `已复制 Mock 地址 ${u}`; }
      ov()?.toast(`已切换至 Mock 服务「${t.dataset.mockServer} (:${t.dataset.mockPort})」`);
      return;
    }

    if (t.dataset.cbToggleAdv) {
      window.PD.routingCbAdvOpen = !window.PD.routingCbAdvOpen;
      setSettingsPage("ai/routing");
      return;
    }
    if (t.dataset.setPage) { setSettingsPage(t.dataset.setPage); return; }
    if (t.dataset.reqMode) { setReqMode(t.dataset.reqMode, t); return; }
    if (t.dataset.provView) { setProvView(t.dataset.provView, t); return; }
    if (t.dataset.envPick) {
      const target = t.dataset.envPick;
      guardEnvTransition(() => setEnvPick(target));
      return;
    }
    if (t.dataset.profilePick) {
      const target = t.dataset.profilePick;
      guardEnvTransition(() => setProfilePick(target));
      return;
    }
    if (t.dataset.envTab) {
      const target = t.dataset.envTab;
      guardEnvTransition(() => {
        if (target === "global-profiles") setProfilePick(state.selectedProfileId);
        else setEnvTab(target);
      });
      return;
    }
    if (t.dataset.envColor) {
      const col = t.dataset.envColor;
      if (ENV_META[state.envName]) ENV_META[state.envName].color = col;
      if (byId("env-work-dot")) byId("env-work-dot").className = `ec-dot ec-${col}`;
      document.querySelectorAll("[data-env-color]").forEach((b) => b.classList.toggle("active", b.dataset.envColor === col));
      markEnvDirty(true);
      ov()?.toast(`已更改标识色点（⌘S 保存）`);
      return;
    }
    if (t.dataset.envEditMode) {
      state.envEditMode = t.dataset.envEditMode;
      if (byId("env-table-box")) byId("env-table-box").hidden = state.envEditMode !== "table";
      if (byId("env-dotenv-box")) byId("env-dotenv-box").hidden = state.envEditMode !== "dotenv";
      document.querySelectorAll("#env-edit-mode-seg [data-env-edit-mode]").forEach((b) => b.classList.toggle("active", b.dataset.envEditMode === state.envEditMode));
      return;
    }
    if (t.dataset.usageScope) { setUsageScope(t.dataset.usageScope, t); return; }
    if (t.dataset.usageView) {
      const label = t.tagName === "TR"
        ? `${state.usageScope} · ${t.querySelector("td")?.textContent?.trim() || ""}`
        : undefined;
      setUsageView(t.dataset.usageView, label);
      return;
    }
    if (t.dataset.setPalette) { state.palette = t.dataset.setPalette; applyTheme(); return; }
    if (t.dataset.setAccent) { state.accent = t.dataset.setAccent; applyTheme(); return; }
    if (t.dataset.setSyntax) { state.syntaxTheme = t.dataset.setSyntax; applyTheme(); return; }
    if (t.dataset.setMode) { state.mode = t.dataset.setMode; applyTheme(); return; }
    if (t.dataset.setDensity) { state.density = t.dataset.setDensity; applyTheme(); return; }
    if (t.dataset.setPlatform) {
      state.platform = t.dataset.setPlatform;
      if (appWin) appWin.dataset.platform = state.platform;
      document.querySelectorAll("[data-set-platform]").forEach((el) => el.classList.toggle("active", el.dataset.setPlatform === state.platform));
      window.PD?.Shortcuts?.syncAllHints?.();
      return;
    }
    if (t.dataset.closeCmd === "1" && !cmdModal.hidden) toggleCmd(false);

    switch (t.dataset.action) {
      case "toggle-rail": toggleRail(); break;
      case "toggle-mode-quick":
        state.mode = root.dataset.mode === "dark" ? "light" : "dark";
        applyTheme();
        break;
      case "reset-theme-band":
        state.mode = "system";
        state.palette = "ming";
        state.accent = "follow";
        state.customAccentHex = null;
        applyTheme();
        ov()?.toast("已恢复主题与配色默认值（代码配色、字号与布局保持不变）", { tone: "ok" });
        break;
      case "apply-custom-accent": {
        const raw = (byId("accent-custom-input")?.value || "").trim();
        if (/^#?([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.test(raw)) {
          let hex = raw.replace(/^#/, "");
          if (hex.length === 3) hex = hex.split("").map((ch) => ch + ch).join("");
          state.accent = "custom";
          state.customAccentHex = `#${hex.toUpperCase()}`;
          applyTheme();
          ov()?.toast(`已应用自定义主题色 ${state.customAccentHex}`, { tone: "ok" });
        } else {
          ov()?.toast("请输入有效的十六进制色值，例如 #3B82F6", { tone: "warn" });
        }
        break;
      }
      case "open-cmd": toggleCmd(true); break;
      case "close-cmd": toggleCmd(false); break;
      case "leave-settings": leaveSettings(); break;
      case "new-req-tab":
        ov()?.toast(`已新建空白 HTTP GET 标签页 (${window.PD?.Shortcuts?.displayKey("req.new_tab") || "⌘T"})`);
        break;
      case "save-req":
        ov()?.toast(`已保存请求「List invoices」(${window.PD?.Shortcuts?.displayKey("edit.save") || "⌘S"})`, { tone: "ok" });
        break;
      case "toggle-wrap-code": {
        const on = t.classList.toggle("tag-accent");
        const target = byId(t.dataset.wrapTarget);
        if (target) target.style.whiteSpace = on ? "pre-wrap" : "pre";
        break;
      }
      case "toggle-console": togglePanel("console-drawer"); break;
      case "close-flow-inspector": flowUi.selectedId = null; renderFlowsWorkbench(); break;
      case "flow-toggle-lanes": flowUi.swimlanes = !flowUi.swimlanes; renderFlowsWorkbench(); break;
      case "flow-toggle-align": flowUi.align = flowUi.align === "center" ? "top" : "center"; renderFlowsWorkbench(); break;
      case "flow-toggle-data": flowUi.dataFlow = !flowUi.dataFlow; renderFlowsWorkbench(); break;
      case "flow-reset-layout": flowUi.pinned = {}; renderFlowsWorkbench(); ov()?.toast("已重置为自动排版"); break;
      case "flow-hist-prev": flowUi.selectRun(flowUi.runIdx - 1); break;
      case "flow-hist-next": flowUi.selectRun(flowUi.runIdx + 1); break;
      case "toggle-flow-run":
        flowUi.running = !flowUi.running;
        renderFlowsWorkbench();
        ov()?.toast(flowUi.running ? `正在运行流程「${flowUi.model?.name}」（并行波次自动调度）…` : `已停止流程「${flowUi.model?.name}」`, { tone: flowUi.running ? "ok" : "warn" });
        break;
      case "add-env-var": {
        const kEl = byId("new-env-key"); const vEl = byId("new-env-val"); const lEl = byId("new-env-local"); const tbody = byId("env-vars-tbody");
        const k = kEl?.value.trim() || "custom_header"; const v = vEl?.value.trim() || "demo-value"; const lv = lEl?.value.trim() || "";
        if (tbody) {
          const tr = document.createElement("tr");
          const tdChk = document.createElement("td");
          tdChk.className = "text-center";
          const chk = document.createElement("span");
          chk.className = "check-box checked";
          chk.textContent = "✓";
          tdChk.appendChild(chk);

          const tdKey = document.createElement("td");
          tdKey.className = "mono";
          tdKey.textContent = k;

          const tdVal = document.createElement("td");
          tdVal.className = "mono inline-edit-cell";
          tdVal.dataset.action = "inline-edit-cell";
          tdVal.textContent = v;

          const tdLocal = document.createElement("td");
          if (lv) {
            tdLocal.className = "mono row-center";
            tdLocal.style.gap = "5px";
            const badge = document.createElement("span");
            badge.className = "tag tag-accent";
            badge.style.height = "17px";
            badge.textContent = "本机";
            const valSpan = document.createElement("span");
            valSpan.className = "flex-1";
            valSpan.textContent = lv;
            const resetBtn = document.createElement("button");
            resetBtn.className = "btn-icon";
            resetBtn.style.width = "18px";
            resetBtn.style.height = "18px";
            resetBtn.dataset.action = "reset-local-override";
            resetBtn.title = "清除本机覆盖";
            resetBtn.textContent = "↺";
            tdLocal.append(badge, valSpan, resetBtn);
          } else {
            tdLocal.className = "text-faint";
            tdLocal.textContent = "—";
          }

          const tdNote = document.createElement("td");
          tdNote.className = "text-muted";
          tdNote.textContent = "新增";

          tr.append(tdChk, tdKey, tdVal, tdLocal, tdNote);
          tbody.insertBefore(tr, tbody.lastElementChild);
        }
        if (kEl) kEl.value = ""; if (vEl) vEl.value = ""; if (lEl) lEl.value = "";
        markEnvDirty(true);
        ov()?.toast(`已向 ${state.envName} 草稿添加变量「${k}」（⌘S 保存）`);
        break;
      }
      case "inline-edit-cell": {
        if (t.querySelector("input")) break;
        const cur = t.classList.contains("kv-ph") ? "" : t.textContent.trim();
        t.classList.remove("kv-ph");
        const box = document.createElement("div");
        box.className = "input-box sm";
        const inp = document.createElement("input");
        inp.value = cur;
        box.appendChild(inp);
        t.replaceChildren(box);
        inp.focus();
        inp.select();
        let settled = false;
        const commit = () => {
          if (settled) return;
          settled = true;
          const next = inp.value.trim();
          t.textContent = next || "未填写（引用时提示未解析）";
          if (!next) t.classList.add("kv-ph");
          if (next !== cur) markEnvDirty(true);
        };
        inp.addEventListener("blur", commit, { once: true });
        inp.addEventListener("keydown", (ev) => {
          if (ev.key === "Enter") inp.blur();
          if (ev.key === "Escape") {
            settled = true;
            t.textContent = cur || "未填写（引用时提示未解析）";
            if (!cur) t.classList.add("kv-ph");
          }
        });
        break;
      }
      case "reset-local-override": {
        const td = t.closest("td");
        if (td) { td.className = "text-faint"; td.textContent = "—"; }
        markEnvDirty(true);
        ov()?.toast("已清除该变量的本机覆盖（local_value）");
        break;
      }
      case "toggle-dotenv-secret": {
        const on = t.classList.toggle("tag-accent");
        const key = t.textContent.replace(/^[✓\s]+/, "");
        t.textContent = on ? `✓ ${key}` : key;
        break;
      }
      case "apply-dotenv": {
        state.envEditMode = "table";
        if (byId("env-table-box")) byId("env-table-box").hidden = false;
        if (byId("env-dotenv-box")) byId("env-dotenv-box").hidden = true;
        document.querySelectorAll("#env-edit-mode-seg [data-env-edit-mode]").forEach((b) => b.classList.toggle("active", b.dataset.envEditMode === "table"));
        markEnvDirty(true);
        ov()?.toast("已应用批量 .env 到草稿（保留已有机密与本机覆盖，按 ⌘S 保存）");
        break;
      }
      case "save-env-draft": {
        markEnvDirty(false);
        ov()?.toast(`已保存「${byId("env-work-title")?.textContent || state.envName}」并刷新全部关联模块`);
        break;
      }
      case "env-guard-save": {
        markEnvDirty(false);
        ov()?.closeDialog();
        const nextFn = state.pendingEnvNav;
        state.pendingEnvNav = null;
        nextFn?.();
        ov()?.toast("已保存更改并切换");
        break;
      }
      case "env-guard-discard": {
        markEnvDirty(false);
        ov()?.closeDialog();
        const nextFn = state.pendingEnvNav;
        state.pendingEnvNav = null;
        nextFn?.();
        ov()?.toast("已放弃未保存更改", { tone: "warn" });
        break;
      }
      case "toggle-wire": {
        if (!wirePop) break;
        const show = wirePop.hidden;
        wirePop.hidden = !show;
        if (show) {
          const r = t.getBoundingClientRect();
          wirePop.style.left = `${Math.min(Math.max(12, r.left), window.innerWidth - 332)}px`;
          wirePop.style.right = "auto";
          wirePop.style.top = `${Math.min(r.bottom + 6, window.innerHeight - 170)}px`;
        }
        break;
      }
      case "send-ai":
        inflight(t, "停止 AI 请求", "已停止 AI 请求 · 已收到的 3 帧保留", () => ov()?.toast("已收到流式响应（首 token 延迟 228 ms，共 7 帧）"));
        break;
      case "send-http": {
        if (inflight(t, "停止请求", "已停止请求 · 已收到的响应头与部分正文保留", () => { t.dataset.done = "1"; t.click(); })) break;
        delete t.dataset.done;
        const ms = 148 + Math.floor(Math.random() * 56);
        if (byId("req-resp-ms")) byId("req-resp-ms").textContent = `${ms} ms`;
        if (byId("req-resp-age")) byId("req-resp-age").textContent = "刚刚";
        const body = document.querySelector("#console-drawer .console-body");
        if (body) {
          const line = document.createElement("div");
          line.className = "console-row";
          const ts = document.createElement("span");
          ts.className = "text-faint";
          ts.textContent = new Date().toTimeString().slice(0, 8);
          const tagEl = document.createElement("span");
          tagEl.className = "tag tag-ok";
          tagEl.style.height = "17px";
          tagEl.textContent = "HTTP";
          const msgEl = document.createElement("span");
          msgEl.textContent = `GET https://billing.staging.acme.dev/invoices?status=open&limit=25 → 200 OK (${ms} ms)`;
          line.append(ts, tagEl, msgEl);
          body.prepend(line);
        }
        ov()?.toast(`请求成功 · 200 OK (${ms} ms · 4.2 KB)`);
        break;
      }
      case "add-ai-msg": {
        const list = byId("ai-ed-body");
        if (list) {
          const card = document.createElement("div");
          card.className = "ai-msg-card";
          card.innerHTML = `<span class="tag tag-accent">user ▾</span><span class="mono" style="font-size:12.5px">Follow-up message…</span><span class="text-faint">⋮</span>`;
          list.insertBefore(card, list.lastElementChild);
        }
        ov()?.toast("已添加一条对话消息");
        break;
      }
      case "toggle-web-pill": {
        const on = t.classList.toggle("tag-accent");
        t.textContent = on ? "联网 ×" : "联网（已关）";
        ov()?.toast(on ? "已开启智能体联网搜索" : "已关闭智能体联网搜索");
        break;
      }
      case "chat-jump-bottom": {
        const scroller = byId("chat-thread-scroll");
        if (scroller) scroller.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
        const btn = byId("chat-jump-btn");
        if (btn) btn.hidden = true;
        break;
      }
      case "send-chat": {
        const inp = byId("chat-composer-input");
        const val = inp?.value.trim();
        if (val && window.PD.ChatFlow?.isWelcome?.()) { window.PD.ChatFlow.startNewChat(val); break; }
        if (inp) inp.value = "";
        ov()?.toast(val ? `已加入待发队列：「${val.slice(0, 24)}${val.length > 24 ? "…" : ""}」` : "已将后续消息加入待发队列");
        break;
      }
      case "toggle-frameless":
        state.frameless = !state.frameless;
        stage.classList.toggle("frameless", state.frameless);
        protoBar.hidden = state.frameless;
        window.PD.McpUi?.onSettingsNavigate?.();
        window.PD.ModelsUi?.onSettingsNavigate?.();
        break;
      case "toggle-switch":
        t.classList.toggle("on");
        t.setAttribute("aria-pressed", String(t.classList.contains("on")));
        break;
      case "seg-pick":
        t.parentElement?.querySelectorAll("button").forEach((b) => b.classList.toggle("active", b === t));
        if (t.dataset.routingRetry !== undefined) {
          window.PD.routingRetryPreset = t.dataset.routingRetry;
          const row = byId("routing-retry-custom-row");
          if (row) row.hidden = t.dataset.routingRetry !== "custom";
        }
        if (t.dataset.cbPreset !== undefined) {
          window.PD.routingCbPreset = t.dataset.cbPreset;
          if (t.dataset.cbPreset === "custom") window.PD.routingCbAdvOpen = true;
          setSettingsPage("ai/routing");
        }
        if (t.dataset.usageCapture) {
          window.PD.usageCaptureMode = t.dataset.usageCapture;
          const warn = byId("usage-capture-all-warn");
          if (warn) warn.hidden = t.dataset.usageCapture !== "all";
        }
        break;
      case "approve-gate":
      case "deny-gate": {
        const approve = t.dataset.action === "approve-gate";
        const card = byId("chat-gate-card"); const done = byId("chat-gate-resolved"); const txt = byId("chat-gate-resolved-text");
        if (txt) txt.textContent = approve ? "已批准执行命令，智能体继续运行中…" : "已拒绝本次命令执行，智能体在等待你的进一步指令";
        if (done) {
          done.style.background = approve ? "var(--ok-soft)" : "var(--warn-soft)";
          done.style.borderColor = approve ? "var(--ok-border)" : "var(--warn-border)";
          done.style.color = approve ? "var(--ok)" : "var(--warn)";
        }
        if (card && done) { card.hidden = true; done.hidden = false; }
        ov()?.toast(approve ? "已批准执行 cargo clippy，继续运行中…" : "已拒绝执行命令", { tone: approve ? "ok" : "warn" });
        break;
      }
      case "reset-gate":
        if (byId("chat-gate-card")) byId("chat-gate-card").hidden = false;
        if (byId("chat-gate-resolved")) byId("chat-gate-resolved").hidden = true;
        break;
      case "toggle-reason": {
        const body = byId("reason-body");
        const lbl = byId("reason-toggle-lbl");
        if (body) {
          body.hidden = !body.hidden;
          if (lbl) lbl.textContent = body.hidden ? "展开 ▸" : "收起 ▾";
        }
        break;
      }
      case "toggle-agent-limits": {
        const body = byId("agent-limits-body");
        const lbl = byId("agent-limits-toggle-lbl");
        const arrow = byId("agent-limits-arrow");
        if (body) {
          body.hidden = !body.hidden;
          if (lbl) lbl.textContent = body.hidden ? "展开配置" : "收起";
          if (arrow) arrow.textContent = body.hidden ? "▸" : "▾";
        }
        break;
      }
      case "apply-relay-pricing": {
        catalogUi.savedMult = (byId("prov-relay-mult")?.value || "").trim();
        catalogUi.savedCurr = byId("prov-pricing-curr-btn")?.dataset.curCurr || "";
        updateProviderPricingFormula();
        const fl = byId("prov-pricing-flash");
        if (fl) { fl.textContent = "已保存倍率与币种"; fl.hidden = false; }
        ov()?.toast("已保存服务商中转倍率与币种，模型列表生效价已同步更新");
        break;
      }
      case "reset-relay-pricing": {
        if (byId("prov-relay-mult")) byId("prov-relay-mult").value = catalogUi.savedMult;
        const cb = byId("prov-pricing-curr-btn");
        if (cb) { cb.dataset.curCurr = catalogUi.savedCurr; cb.textContent = `${catalogUi.savedCurr || "沿用目录币种"} ▾`; }
        updateProviderPricingFormula();
        break;
      }
    }
  });

  cmdModal?.addEventListener("click", (e) => { if (e.target === cmdModal) toggleCmd(false); });
  byId("chat-thread-scroll")?.addEventListener("scroll", (e) => {
    const el = e.currentTarget;
    const jump = byId("chat-jump-btn");
    if (!jump) return;
    const dist = el.scrollHeight - el.scrollTop - el.clientHeight;
    jump.hidden = dist <= 40;
  });

  // Strictly matches crates/spanbay-desktop/src/state/shell.rs sidebar order (#1–#9; Usage #10 unbound by default)
  const MODULE_ORDER = ["requests", "mock", "flows", "history", "environments", "chat", "runs", "providers", "gateway"];
  const sc = () => window.PD?.Shortcuts;
  const inEditable = (target) => Boolean(target?.closest?.("input, textarea, select, [contenteditable='true']"));
  const hasModalOverlay = () =>
    !cmdModal.hidden ||
    Boolean(sc()?.isCheatsheetOpen?.()) ||
    Boolean(byId("dialog-root")?.innerHTML) ||
    Boolean(byId("drawer-root")?.innerHTML);

  function focusModuleSearch() {
    const sel = {
      requests: 'section[data-module="requests"] .pane-search input',
      mock: 'section[data-module="mock"] .pane-search input',
      flows: 'section[data-module="flows"] .pane-search input',
      history: 'section[data-module="history"] .pane-search input',
      environments: 'section[data-module="environments"] .kv-wrap input',
      chat: 'section[data-module="chat"] .pane-search input',
      settings: "#set-search-input",
    }[state.module];
    const inp = sel ? document.querySelector(sel) : null;
    if (inp) { inp.focus(); inp.select?.(); return true; }
    return false;
  }

  document.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (sc()?.isRecording?.()) return;

    const isMac = state.platform === "macos";
    const mod = isMac ? (e.metaKey || e.ctrlKey) : e.ctrlKey; // browser fallback allows Ctrl on Mac preview too
    const key = e.key.toLowerCase();

    // ── Always-available global toggles (except while Key Recorder is active) ──
    if (mod && !e.shiftKey && !e.altKey && key === "k") { e.preventDefault(); toggleCmd(); return; }
    if (mod && e.shiftKey && !e.altKey && key === "p") { e.preventDefault(); toggleCmd(true, ">"); return; }
    if (mod && !e.shiftKey && !e.altKey && e.key === "/") { e.preventDefault(); sc()?.toggleCheatsheet?.(); return; }
    if (mod && !e.shiftKey && !e.altKey && e.key === ",") {
      e.preventDefault();
      if (state.module === "settings") leaveSettings();
      else setModule("settings");
      return;
    }

    // ── Esc strict peel stack ──
    if (e.key === "Escape") {
      if (sc()?.isCheatsheetOpen?.()) { sc().toggleCheatsheet(false); return; }
      if (!cmdModal.hidden) { toggleCmd(false); return; }
      if (wirePop && !wirePop.hidden) { wirePop.hidden = true; return; }
      if (state.module === "settings" && !hasModalOverlay()) { leaveSettings(); return; }
      if (state.frameless) { state.frameless = false; stage.classList.remove("frameless"); protoBar.hidden = false; window.PD.McpUi?.onSettingsNavigate?.(); window.PD.ModelsUi?.onSettingsNavigate?.(); }
      return;
    }

    // Pause module & navigation shortcuts while a modal overlay is open
    if (hasModalOverlay()) return;

    // ── Navigation & Shell ──
    if (mod && !e.shiftKey && !e.altKey && key === "b") { e.preventDefault(); toggleRail(); return; }
    if (mod && !e.shiftKey && !e.altKey && /^[1-9]$/.test(e.key)) {
      e.preventDefault();
      const target = MODULE_ORDER[Number(e.key) - 1];
      if (target) setModule(target);
      return;
    }
    if ((isMac && mod && !e.shiftKey && e.key === "[") || (!isMac && e.altKey && e.key === "ArrowLeft")) {
      e.preventDefault(); navigateBack(); return;
    }
    if ((isMac && mod && !e.shiftKey && e.key === "]") || (!isMac && e.altKey && e.key === "ArrowRight")) {
      e.preventDefault(); navigateForward(); return;
    }
    if (mod && !e.altKey && (e.key === "=" || e.key === "+")) {
      e.preventDefault(); state.zoom = Math.min(130, state.zoom + 10);
      ov()?.toast(`界面缩放 ${state.zoom}% (${sc()?.displayKey("app.zoom_in")})`); return;
    }
    if (mod && !e.altKey && e.key === "-") {
      e.preventDefault(); state.zoom = Math.max(80, state.zoom - 10);
      ov()?.toast(`界面缩放 ${state.zoom}% (${sc()?.displayKey("app.zoom_out")})`); return;
    }
    if (mod && !e.altKey && e.key === "0") {
      e.preventDefault(); state.zoom = 100;
      ov()?.toast(`已重置界面缩放 100% (${sc()?.displayKey("app.zoom_reset")})`); return;
    }

    // ── Unified Verbs ──
    if (mod && !e.shiftKey && !e.altKey && key === "f") {
      if (focusModuleSearch()) { e.preventDefault(); return; }
    }
    if (mod && !e.shiftKey && !e.altKey && key === "s") {
      e.preventDefault();
      if (state.module === "environments") {
        markEnvDirty(false);
        ov()?.toast(`已保存「${byId("env-work-title")?.textContent || state.envName}」(${sc()?.displayKey("edit.save")})`, { tone: "ok" });
      } else if (state.module === "requests") {
        ov()?.toast(`已保存请求「List invoices」(${sc()?.displayKey("edit.save")})`, { tone: "ok" });
      } else {
        ov()?.toast(`当前配置已保存 (${sc()?.displayKey("edit.save")})`, { tone: "ok" });
      }
      return;
    }
    if (mod && !e.shiftKey && !e.altKey && key === "n") {
      e.preventDefault();
      if (state.module === "requests") {
        const existing = document.querySelector('#popover-root .pop-box[data-pop-id="req-new"]');
        if (existing) {
          const anchor = window.PD?.envUi?.lastPopAnchor;
          ov()?.closeAllPopovers();
          anchor?.focus?.();
        } else {
          ov()?.openPopover("req-new", byId("req-new-btn"));
        }
      } else {
        const modalMap = { mock: "new-mock", flows: "new-flow", environments: "new-env", providers: "add-provider" };
        if (modalMap[state.module]) ov()?.openDialog(modalMap[state.module]);
        else if (state.module === "chat") ov()?.toast(`已新建对话 (${sc()?.displayKey("edit.new")})`);
        else ov()?.toast(`新建对象 (${sc()?.displayKey("edit.new")})`);
      }
      return;
    }
    if (mod && !e.shiftKey && !e.altKey && key === ".") {
      if (["requests", "flows", "chat"].includes(state.module)) {
        e.preventDefault();
        ov()?.toast(`已停止当前运行 (${sc()?.displayKey("run.stop")})`, { tone: "warn" });
        return;
      }
    }
    if (mod && !e.shiftKey && !e.altKey && key === "d" && !inEditable(e.target)) {
      if (["requests", "mock", "flows", "environments"].includes(state.module)) {
        e.preventDefault();
        ov()?.toast(`已复制当前选中条目 (${sc()?.displayKey("edit.duplicate")})`);
        return;
      }
    }
    if (e.key === "F2" && !inEditable(e.target)) {
      e.preventDefault();
      ov()?.toast("已进入就地重命名 (F2)");
      return;
    }

    // ── Module-scoped Run / Primary Execution (⌘↵) — never swallows Chat Composer ──
    if (mod && !e.shiftKey && !e.altKey && e.key === "Enter" && state.module !== "chat") {
      if (state.module === "requests") {
        e.preventDefault();
        document.querySelector('[data-action="send-http"]')?.click();
        return;
      }
      if (state.module === "flows") {
        e.preventDefault();
        document.querySelector('[data-action="toggle-flow-run"]')?.click();
        return;
      }
    }

    // ── Requests-scoped Shortcuts ──
    if (state.module === "requests") {
      if (mod && !e.shiftKey && !e.altKey && key === "t") { e.preventDefault(); ov()?.toast(`已新建空白请求标签页 (${sc()?.displayKey("req.new_tab")})`); return; }
      if (mod && !e.shiftKey && !e.altKey && key === "w") { e.preventDefault(); ov()?.toast(`已关闭当前请求标签页 (${sc()?.displayKey("req.close_tab")})`); return; }
      if (mod && !e.shiftKey && !e.altKey && key === "l") { e.preventDefault(); byId("req-url-bar")?.focus(); ov()?.toast(`已聚焦 URL 地址栏 (${sc()?.displayKey("req.focus_url")})`); return; }
      if (mod && !e.shiftKey && !e.altKey && key === "j") { e.preventDefault(); togglePanel("console-drawer"); return; }
      if (mod && e.shiftKey && !e.altKey && key === "c") { e.preventDefault(); ov()?.toast(`已复制脱敏 cURL 到剪贴板 (${sc()?.displayKey("req.copy_curl")})`, { tone: "ok" }); return; }
      if (mod && e.shiftKey && !e.altKey && key === "s") { e.preventDefault(); ov()?.openDialog("save-as"); return; }
    }

    // ── Chat-scoped Shortcuts (handled when Chat is active) ──
    if (state.module === "chat") {
      if (mod && !e.shiftKey && !e.altKey && key === "l") { e.preventDefault(); byId("chat-composer-input")?.focus(); return; }
      if (mod && e.shiftKey && !e.altKey && key === "a") { e.preventDefault(); ov()?.openDialog("run-monitor"); return; }
      if (mod && e.shiftKey && !e.altKey && key === "o") {
        e.preventDefault();
        const chip = byId("chat-perm-chip");
        if (chip) {
          const modes = ["自动批准只读 ▾", "每次询问 ▾", "计划模式 ▾"];
          const idx = Math.max(0, modes.indexOf(chip.textContent.trim()));
          chip.textContent = modes[(idx + 1) % modes.length];
          ov()?.toast(`执行模式：${chip.textContent.replace(" ▾", "")} (${sc()?.displayKey("chat.cycle_mode")})`);
        }
        return;
      }
    }
  });

  // ── URL Query Params for Direct Preview & Automated Visual QA ─────────────
  const q = new URLSearchParams(location.search);
  ["palette", "mode", "accent", "syntax", "density", "platform", "module", "req", "prov", "env", "usage", "set"].forEach((k) => {
    const v = q.get(k);
    if (!v) return;
    if (k === "req") state.reqMode = v;
    else if (k === "prov") state.provView = v;
    else if (k === "env") state.envTab = v;
    else if (k === "usage") state.usageView = v;
    else if (k === "set") state.setPage = v;
    else if (k === "syntax") state.syntaxTheme = v;
    else if (k === "palette") state.palette = normalizePalette(v);
    else if (k === "accent") {
      if (/^#?[0-9a-fA-F]{6}$/.test(v)) {
        state.accent = "custom";
        state.customAccentHex = v.startsWith("#") ? v.toUpperCase() : `#${v.toUpperCase()}`;
      } else {
        state.accent = v;
      }
    } else state[k] = v;
  });
  window.PD.isEnglish = () => window.PD.lang === "en";
  window.PD.setLangPref = (pref, opts = {}) => {
    const normalized = pref === "en" || pref === "zh-CN" ? pref : "system";
    const eff = normalized === "en" ? "en" : "zh";
    window.PD.generalLang = normalized;
    window.PD.lang = eff;
    if (window.PD.CS) window.PD.CS.lang = eff;
    const btn = byId("set-lang-btn");
    if (btn) {
      const lbl = normalized === "en" ? "English" : normalized === "zh-CN" ? "中文" : (eff === "en" ? "Follow system" : "跟随系统");
      btn.textContent = `${lbl} ▾`;
    }
    const setupTabBtn = document.querySelector('[data-tab-group="gw-main"] [data-tab="setup"]');
    if (setupTabBtn) setupTabBtn.textContent = eff === "en" ? "Client setup" : "接入指南";
    const cmdSetupTitle = byId("cmd-setup-title");
    if (cmdSetupTitle) cmdSetupTitle.textContent = eff === "en" ? "Local gateway client setup…" : "本地网关接入指南…";
    applyTheme();
    window.PD.syncGwHeader?.();
    if (!opts.skipSync) {
      window.PD.ModelsUi?.setLang?.(eff);
      window.PD.Board?.syncLang();
      window.PD?.Shortcuts?.syncAllHints?.();
      const openDlg = document.querySelector("#dialog-root .dialog-box[data-dialog-id]");
      if (openDlg?.dataset?.dialogId) ov()?.openDialog?.(openDlg.dataset.dialogId);
      const activeGw = document.querySelector('[data-tab-group="gw-main"] .tab-btn.active')?.dataset.tab;
      if (activeGw === "setup" || activeGw === "clients") setSubTab("gw-main", activeGw);
    }
  };
  window.PD.setLangPref(q.get("lang") === "en" ? "en" : (window.PD.generalLang || "system"), { skipSync: true });
  if (q.get("rail") === "1") { state.rail = true; appWin.classList.add("rail"); }
  if (q.get("frameless") === "1") { state.frameless = true; stage.classList.add("frameless"); protoBar.hidden = true; }

  if (appWin) appWin.dataset.platform = state.platform;
  document.querySelectorAll("[data-set-platform]").forEach((el) => el.classList.toggle("active", el.dataset.setPlatform === state.platform));
  applyTheme();
  setModule(state.module, { skipHistory: true });
  setReqMode(state.reqMode);
  setProvView(state.provView);
  setEnvTab(state.envTab);
  setUsageView(state.usageView);
  setSettingsPage(state.setPage);
  renderUnifiedCodePreview();
  window.PD.McpUi?.applyDeepLink?.(q.get("mcp"), q.get("lang"));
  window.PD.ModelsUi?.applyDeepLink?.(q.get("models"), q.get("lang"));
  renderFlowsWorkbench();
  window.PD?.Shortcuts?.syncAllHints?.();

  if (q.get("tab")) { const [g, tb] = q.get("tab").split(":"); if (g && tb) setSubTab(g, tb); }
  if (q.get("console") === "1") togglePanel("console-drawer", true);
  if (q.get("details") === "1") togglePanel("chat-details-panel", true);
  if (q.get("modal")) ov()?.openDialog(q.get("modal"));
  if (q.get("drawer")) ov()?.openDrawer(q.get("drawer"));
  if (q.get("popover")) {
    const pId = q.get("popover");
    const anchor = document.querySelector(`[data-popover="${pId}"]`);
    if (anchor) ov()?.openPopover?.(pId, anchor);
  }
  if (q.get("picker")) window.PD.ModelPicker?.openDeepLink?.(q.get("picker"));
  const ovParam = q.get("overlay");
  if (ovParam === "shortcuts") window.PD?.Shortcuts?.toggleCheatsheet?.(true);
  else if (ovParam === "palette") toggleCmd(true);
  else if (ovParam === "command-palette") toggleCmd(true, ">");
})();
