//! Curated, domain-authentic multi-format preview specimens for all 14 highlighted languages in
//! `Settings › Code & Editor`.
//!
//! Each sample uses canonical 2-space indentation so [`sample_for`] can dynamically re-indent
//! leading indentation levels with the user's active `tab_size` and `indent_style` (Spaces vs
//! Tabs), while including comments, strings, numbers, keywords, nested blocks (for indent guides
//! & folding), and a long line (to exercise word wrap vs horizontal scrolling).

use super::language::CodeLanguage;

/// Returns a live preview snippet for `lang` re-indented with `indent_unit` (`"  "`, `"    "`,
/// `"\t"`, etc.).
#[must_use]
pub fn sample_for(lang: CodeLanguage, indent_unit: &str) -> String {
    let raw = raw_sample(lang);
    if matches!(lang, CodeLanguage::Diff) || indent_unit == "  " || indent_unit.is_empty() {
        return raw.to_owned();
    }
    reindent_two_space(raw, indent_unit)
}

fn reindent_two_space(raw: &str, indent_unit: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 64);
    for (idx, line) in raw.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
        let levels = leading_spaces / 2;
        let rem = leading_spaces % 2;
        for _ in 0..levels {
            out.push_str(indent_unit);
        }
        for _ in 0..rem {
            out.push(' ');
        }
        out.push_str(&line[leading_spaces..]);
    }
    out
}

const fn raw_sample(lang: CodeLanguage) -> &'static str {
    match lang {
        CodeLanguage::Json => SAMPLE_JSON,
        CodeLanguage::Xml => SAMPLE_XML,
        CodeLanguage::Html => SAMPLE_HTML,
        CodeLanguage::Yaml => SAMPLE_YAML,
        CodeLanguage::Toml => SAMPLE_TOML,
        CodeLanguage::JavaScript => SAMPLE_JAVASCRIPT,
        CodeLanguage::TypeScript => SAMPLE_TYPESCRIPT,
        CodeLanguage::Rust => SAMPLE_RUST,
        CodeLanguage::Python => SAMPLE_PYTHON,
        CodeLanguage::Sql => SAMPLE_SQL,
        CodeLanguage::Bash => SAMPLE_BASH,
        CodeLanguage::GraphQl => SAMPLE_GRAPHQL,
        CodeLanguage::Css => SAMPLE_CSS,
        CodeLanguage::Markdown => SAMPLE_MARKDOWN,
        CodeLanguage::Diff => SAMPLE_DIFF,
        CodeLanguage::Plain => SAMPLE_PLAIN,
    }
}

const SAMPLE_JSON: &str = r#"{
  "service": "spanbay-gateway",
  "status": "healthy",
  "latency_ms": 42,
  "stream": true,
  "model": {
    "id": "gpt-4.1-mini",
    "max_tokens": 8192,
    "cached": false,
    "note": "Long response description to verify word wrap versus horizontal scrolling across all workbench viewers."
  },
  "headers": ["x-request-id", "x-ratelimit-remaining"]
}"#;

const SAMPLE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<invoice id="inv_9f2a" currency="USD">
  <!-- Webhook payload from billing service -->
  <status>open</status>
  <items count="2">
    <item sku="sb-pro" qty="1" cents="4200">SpanBay Desktop API Workbench &amp; Local AI Gateway License</item>
    <item sku="sb-sync" qty="1" cents="0">Local Folder Sync</item>
  </items>
</invoice>"#;

const SAMPLE_HTML: &str = r#"<!doctype html>
<html lang="en">
  <body>
    <section class="status-card" data-state="ok">
      <h2>200 OK · Upstream Healthy</h2>
      <p>Zero-rewrite HTML response preview with synchronized OKLCH eye-care syntax highlighting.</p>
    </section>
  </body>
</html>"#;

const SAMPLE_YAML: &str = r#"# SpanBay local AI gateway route configuration
gateway:
  port: 4141
  require_token: true
  failover_status: [429, 502, 503, 504]
  upstreams:
    - name: "primary-openai"
      base_url: "https://api.openai.com/v1/chat/completions?stream=true&timeout_ms=30000"
      timeout_s: 30"#;

const SAMPLE_TOML: &str = r#"[workspace.package]
edition = "2024"
version = "0.1.0"

# Global code & editor preferences
[editor]
tab_size = 2
indent_style = "spaces"
soft_wrap = true
line_height_percent = 150"#;

const SAMPLE_JAVASCRIPT: &str = r#"// Post-response assertion script (pm.test)
pm.test("returns open invoices with pagination cursor", () => {
  const body = pm.response.json();
  if (Array.isArray(body.items) && body.items.length > 0) {
    pm.environment.set("last_invoice_id", body.items[0].id);
  }
  pm.expect(pm.response.code).to.eql(200);
});"#;

const SAMPLE_TYPESCRIPT: &str = r#"export interface RouteHealth {
  readonly route: string;
  latencyMs: number;
  ok: boolean;
}

export async function probeRoute(url: string): Promise<RouteHealth> {
  const started = performance.now();
  const res = await fetch(url, { method: "HEAD", headers: { "x-probe": "spanbay-health-check" } });
  return { route: url, latencyMs: Math.round(performance.now() - started), ok: res.ok };
}"#;

const SAMPLE_RUST: &str = r#"// Pure-Rust local gateway timeout resolver
pub fn resolve_timeout_ms(custom: Option<u64>, global_default: u64) -> u64 {
  match custom {
    Some(ms) if ms > 0 => ms.min(3_600_000),
    _ => global_default,
  }
}

#[derive(Debug, Clone)]
pub struct RouteTarget {
  pub host: String,
  pub retries: u8,
}"#;

const SAMPLE_PYTHON: &str = r#"# Stream chat completion chunks from the local SpanBay gateway
async def stream_reply(client, prompt: str, max_tokens: int = 1024):
  payload = {"model": "gpt-4.1-mini", "stream": True, "max_tokens": max_tokens}
  async with client.stream("POST", "http://127.0.0.1:4141/v1/responses", json=payload) as resp:
    async for line in resp.aiter_lines():
      if line.startswith("data: "):
        yield line[6:]"#;

const SAMPLE_SQL: &str = r#"-- Aggregate gateway token usage over the past 7 days
SELECT provider_id, model_id, COUNT(*) AS calls, SUM(input_tokens + output_tokens) AS total_tokens
FROM llm_usage_logs
WHERE created_at_ms >= strftime('%s', 'now', '-7 days') * 1000
  AND status_code BETWEEN 200 AND 299
GROUP BY provider_id, model_id
ORDER BY total_tokens DESC
LIMIT 20;"#;

const SAMPLE_BASH: &str = r#"# Replay request against the local SpanBay gateway
SPANBAY_URL="http://127.0.0.1:4141/v1/chat/completions"
curl -sS -X POST "${SPANBAY_URL}" \
  -H "Authorization: Bearer ${SPANBAY_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{"model":"gpt-4.1-mini","stream":true,"messages":[{"role":"user","content":"ping"}]}'"#;

const SAMPLE_GRAPHQL: &str = r#"# Fetch billing invoices with cursor pagination
query ListInvoices($status: InvoiceStatus = OPEN, $limit: Int = 20) {
  invoices(status: $status, first: $limit) {
    edges {
      node { id totalCents currency paidAt }
    }
    pageInfo { hasNextPage endCursor }
  }
}"#;

const SAMPLE_CSS: &str = r#"/* Synchronized OKLCH code surface chrome */
.code-surface {
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-surface);
  font-family: var(--font-mono);
  line-height: 1.5;
}"#;

const SAMPLE_MARKDOWN: &str = r#"# SpanBay Local API Workbench

- Supports **14+ Tree-sitter grammars** synchronized with OKLCH eye-care palettes.
- Configure `tab_size`, `indent_style`, `soft_wrap`, and `line_numbers` globally."#;

const SAMPLE_DIFF: &str = r#"--- a/crates/spanbay-executor/src/route.rs
+++ b/crates/spanbay-executor/src/route.rs
@@ -14,5 +14,6 @@ pub fn resolve_route(req: &Request) -> Target {
-    let timeout_ms = 30_000;
+    let timeout_ms = 15_000;
+    let retries = 2;
     Target::new(req.host(), timeout_ms, retries)
 }"#;

const SAMPLE_PLAIN: &str =
    "2026-12-03 19:00:00 [INFO] spanbay::gateway listening on 127.0.0.1:4141";
