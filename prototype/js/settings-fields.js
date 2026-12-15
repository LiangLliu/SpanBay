/* SpanBay Prototype — settings field writes (commit on blur / Enter).
 * Numbers and the proxy URL are written on blur / Enter: a valid value is saved with a toast; an
 * invalid one stays in the field with the error under it and is not written. Leaving the page puts
 * every invalid field back to its saved value and says so in a warning toast. */
window.PD = window.PD || {};

(() => {
  const toast = (msg, tone) => window.SpanBayOverlays?.toast(msg, tone ? { tone } : undefined);
  const PROXY = /^(https?|socks5h?):\/\/[^\s/:]+(:\d{1,5})?\/?$/i;

  const fieldOf = (input) => {
    const set = input.closest(".set-body");
    if (!set || !input.closest(".input-box")) return null;
    if (input.placeholder?.startsWith("http://127.0.0.1")) return "proxy";
    if (input.classList.contains("text-right")) return "number";
    return null;
  };
  const labelOf = (input) => input.closest(".set-row")?.querySelector(".set-row-title, .set-row-label, b")?.textContent?.trim() || "设置";
  const errorFor = (kind, value) => {
    if (kind === "number") return /^\d[\d,]*$/.test(value.trim()) ? "" : "请输入整数（可用千分位逗号）";
    if (kind === "proxy") return value.trim() === "" || PROXY.test(value.trim()) ? "" : "代理 URL 需以 http://、https://、socks5:// 或 socks5h:// 开头，例如 http://127.0.0.1:7890";
    return "";
  };
  const showError = (input, msg) => {
    const box = input.closest(".input-box");
    // The error goes under the whole control (input + its buttons), not beside it.
    const anchor = box.parentElement.classList.contains("row-center") ? box.parentElement : box;
    let err = anchor.nextElementSibling?.classList.contains("field-err") ? anchor.nextElementSibling : null;
    box.classList.toggle("invalid", Boolean(msg));
    input.setAttribute("aria-invalid", msg ? "true" : "false");
    if (!msg) { err?.remove(); return; }
    if (!err) {
      err = document.createElement("div");
      err.className = "field-err";
      err.setAttribute("role", "alert");
      anchor.insertAdjacentElement("afterend", err);
    }
    err.textContent = msg;
  };

  document.addEventListener("focusin", (e) => {
    const input = e.target;
    if (input.tagName === "INPUT" && fieldOf(input) && input.dataset.saved === undefined) input.dataset.saved = input.value;
  });
  const commit = (input) => {
    const kind = fieldOf(input);
    if (!kind || input.dataset.saved === undefined || input.value === input.dataset.saved) return;
    const msg = errorFor(kind, input.value);
    showError(input, msg);
    if (msg) return;
    input.dataset.saved = input.value;
    toast(`已保存「${labelOf(input)}」`);
  };
  document.addEventListener("focusout", (e) => { if (e.target.tagName === "INPUT") commit(e.target); });
  document.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target.tagName === "INPUT") commit(e.target); });

  /** Called before the settings page changes: reverts invalid fields and warns. */
  PD.settingsFieldsLeave = () => {
    const bad = [...document.querySelectorAll(".set-body .input-box.invalid input")];
    if (!bad.length) return;
    bad.forEach((input) => { input.value = input.dataset.saved ?? ""; showError(input, ""); });
    toast(`已还原 ${bad.length} 项无效的设置（未写入）：${bad.map(labelOf).join("、")}`, "warn");
  };
})();
