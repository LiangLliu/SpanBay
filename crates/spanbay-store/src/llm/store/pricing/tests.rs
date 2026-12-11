use rusqlite::Connection;
use spanbay_base::error::AppError;
use spanbay_llm_domain::llm::providers::Provider;
use spanbay_llm_domain::llm::usage::{CostUsage, PriceSource, cost, request_cost};
use spanbay_model::model_catalog::{ModelAlias, PriceBasisKind};
use spanbay_model::wire::AuthStyle;

use super::*;
use crate::llm::store::save_provider;
use crate::llm::store::test_support::connection;
use crate::llm::store::tests::provider;
use crate::write;

fn catalog_row(c: &Connection, family: &str, id: &str, input: Option<f64>, output: Option<f64>) {
    c.execute(
        "INSERT INTO model_catalog (family, model_id, input_per_mtok, output_per_mtok, source) \
         VALUES (?1, ?2, ?3, ?4, 'models.dev')",
        params![family, id, input, output],
    )
    .unwrap();
    write(c, crate::llm::catalog::regroup).unwrap();
}

fn pricing(provider: &str, model: &str, mode: PricingMode) -> ModelPricing {
    ModelPricing {
        mode,
        ..ModelPricing::dynamic(provider, model)
    }
}

fn custom(provider: &str, model: &str, input: f64) -> ModelPricing {
    ModelPricing {
        input_per_mtok: Some(input),
        output_per_mtok: Some(input * 2.0),
        ..pricing(provider, model, PricingMode::Custom)
    }
}

fn fixed(provider: &str, model: &str, per_call: f64) -> ModelPricing {
    ModelPricing {
        per_call: Some(per_call),
        ..pricing(provider, model, PricingMode::Fixed)
    }
}

fn price(c: &Connection, provider: &str, model: &str) -> Option<Price> {
    effective_price(c, provider, model).unwrap()
}

#[test]
fn a_global_dynamic_save_deletes_the_row_and_a_provider_dynamic_row_stays() {
    let c = connection();
    write(&c, |tx| save_pricing(tx, custom("", "m1", 1.0), 5)).unwrap();
    assert_eq!(list_pricing(&c, Some("m1")).unwrap().len(), 1);
    let back = write(&c, |tx| {
        save_pricing(tx, pricing("", "m1", PricingMode::Dynamic), 9)
    })
    .unwrap();
    assert_eq!((back.mode, back.updated_at_ms), (PricingMode::Dynamic, 9));
    assert!(list_pricing(&c, Some("m1")).unwrap().is_empty());
    let kept = write(&c, |tx| {
        save_pricing(tx, pricing("p1", "m1", PricingMode::Dynamic), 9)
    })
    .unwrap();
    assert_eq!(kept.provider_id, "p1");
    assert_eq!(list_pricing(&c, None).unwrap().len(), 1);
    assert!(write(&c, |tx| delete_pricing(tx, "p1", "m1")).unwrap());
    assert!(!write(&c, |tx| delete_pricing(tx, "p1", "m1")).unwrap());
}

#[test]
fn pricing_lists_by_model_and_validates_per_mode() {
    let c = connection();
    write(&c, |tx| save_pricing(tx, fixed("p1", "m1", 0.02), 1)).unwrap();
    write(&c, |tx| save_pricing(tx, custom("p1", "m2", 1.0), 1)).unwrap();
    assert_eq!(list_pricing(&c, Some("m2")).unwrap().len(), 1);
    assert_eq!(list_pricing(&c, None).unwrap().len(), 2);
    for bad in [
        pricing("p1", "m1", PricingMode::Fixed),
        pricing("p1", "m1", PricingMode::Custom),
        fixed("p1", "m1", -1.0),
        ModelPricing {
            currency: "x".into(),
            ..fixed("p1", "m1", 1.0)
        },
    ] {
        assert!(matches!(
            write(&c, |tx| save_pricing(tx, bad, 1)).map_err(AppError::from),
            Err(AppError::Validation { .. })
        ));
    }
}

#[test]
fn the_effective_price_walks_provider_then_global_then_catalog_then_none() {
    let c = connection();
    catalog_row(&c, "deepseek", "deepseek-chat", Some(0.27), Some(1.1));
    // ④ none: no row anywhere, and a catalog row without a full price.
    assert_eq!(price(&c, "p1", "unknown-model"), None);
    catalog_row(&c, "x", "half-priced", Some(1.0), None);
    assert_eq!(price(&c, "p1", "half-priced"), None);

    // ③ the catalog.
    let catalog = price(&c, "p1", "deepseek-chat").unwrap();
    assert_eq!(
        (
            catalog.input_per_mtok,
            catalog.source,
            catalog.currency.as_str()
        ),
        (0.27, PriceSource::Catalog, "USD")
    );

    // ② a global row applies to every provider.
    write(&c, |tx| {
        save_pricing(tx, custom("", "deepseek-chat", 3.0), 1)
    })
    .unwrap();
    for provider in ["p1", "p2"] {
        let global = price(&c, provider, "deepseek-chat").unwrap();
        assert_eq!(
            (global.input_per_mtok, global.source),
            (3.0, PriceSource::Override)
        );
    }

    // ① the provider's own row wins over the global one, for that provider only.
    write(&c, |tx| {
        save_pricing(tx, custom("p1", "deepseek-chat", 1.0), 1)
    })
    .unwrap();
    assert_eq!(
        price(&c, "p1", "deepseek-chat").unwrap().input_per_mtok,
        1.0
    );
    assert_eq!(
        price(&c, "p2", "deepseek-chat").unwrap().input_per_mtok,
        3.0
    );

    // An explicit dynamic row opts that provider out of the global override: catalog again.
    write(&c, |tx| {
        save_pricing(tx, pricing("p2", "deepseek-chat", PricingMode::Dynamic), 1)
    })
    .unwrap();
    let opted_out = price(&c, "p2", "deepseek-chat").unwrap();
    assert_eq!(
        (opted_out.input_per_mtok, opted_out.source),
        (0.27, PriceSource::Catalog)
    );
    // ... and a global row prices a model with no catalog row at all.
    write(&c, |tx| save_pricing(tx, custom("", "local-model", 0.0), 1)).unwrap();
    assert!(price(&c, "p1", "local-model").is_some());
}

#[test]
fn the_catalog_lookup_forms_apply_to_the_resolver() {
    let c = connection();
    catalog_row(&c, "anthropic", "claude-sonnet-4-5", Some(3.0), Some(15.0));
    let dated = price(&c, "p1", "Claude-Sonnet-4-5-20250929").unwrap();
    assert_eq!(
        (dated.input_per_mtok, dated.source),
        (3.0, PriceSource::Catalog)
    );
}

#[test]
fn a_fixed_price_is_per_call_and_needs_no_token_counts() {
    let c = connection();
    catalog_row(&c, "openai", "gpt-4o", Some(2.5), Some(10.0));
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                currency: "cny".into(),
                ..fixed("relay", "gpt-4o", 0.02)
            },
            1,
        )
    })
    .unwrap();
    let fixed = price(&c, "relay", "gpt-4o").unwrap();
    assert_eq!(
        (fixed.source, fixed.per_call, fixed.currency.as_str()),
        (PriceSource::Fixed, Some(0.02), "CNY")
    );
    let usage = CostUsage {
        input_tokens: 1_000_000,
        output_tokens: 1_000_000,
        ..CostUsage::default()
    };
    let paid = cost(&usage, &fixed);
    assert_eq!(
        (paid.micro, paid.estimated, paid.currency.as_str()),
        (20_000, false, "CNY")
    );
    // Known without counts, only for a successful request.
    assert_eq!(request_cost(None, &fixed, true).unwrap().micro, 20_000);
    assert_eq!(request_cost(None, &fixed, false).unwrap().micro, 0);
    // The other providers keep the catalog price.
    assert_eq!(
        price(&c, "other", "gpt-4o").unwrap().source,
        PriceSource::Catalog
    );
}

#[test]
fn a_corrupt_row_is_skipped_and_the_walk_continues() {
    let c = connection();
    catalog_row(&c, "f", "m1", Some(1.0), Some(2.0));
    c.execute_batch(
        "INSERT INTO model_pricing (provider_id, model_id, mode, input_per_mtok, output_per_mtok, updated_at_ms) \
             VALUES ('p1', 'm1', 'custom', -5, 1, 0); \
         INSERT INTO model_pricing (provider_id, model_id, mode, updated_at_ms) \
             VALUES ('', 'm1', 'fixed', 0);",
    )
    .unwrap();
    let resolved = price(&c, "p1", "m1").unwrap();
    assert_eq!(resolved.source, PriceSource::Catalog);
    // A corrupt global row under a healthy provider row changes nothing for that provider.
    write(&c, |tx| save_pricing(tx, custom("p1", "m1", 4.0), 1)).unwrap();
    assert_eq!(price(&c, "p1", "m1").unwrap().source, PriceSource::Override);
}

/// A catalog row with a display name and a models.dev canonical id, then the grouping.
fn offer_row(c: &Connection, family: &str, id: &str, canonical: &str, prices: (f64, f64)) {
    c.execute(
        "INSERT INTO model_catalog (family, family_name, model_id, canonical_id, input_per_mtok, \
             output_per_mtok, source) VALUES (?1, upper(?1), ?2, ?3, ?4, ?5, 'models.dev')",
        params![family, id, canonical, prices.0, prices.1],
    )
    .unwrap();
    write(c, crate::llm::catalog::regroup).unwrap();
}

/// Claude Sonnet 4.5 as its publisher and two distributors list it.
fn sonnet(c: &Connection) {
    offer_row(c, "anthropic", "claude-sonnet-4-5", "", (3.0, 15.0));
    offer_row(c, "anthropic", "claude-haiku-4-5", "", (1.0, 5.0));
    offer_row(
        c,
        "aimlapi",
        "anthropic/claude-sonnet-4.5",
        "anthropic/claude-sonnet-4-5",
        (3.174, 15.87),
    );
    offer_row(
        c,
        "openrouter",
        "anthropic/claude-sonnet-4.5",
        "anthropic/claude-sonnet-4-5",
        (3.3, 16.5),
    );
}

fn priced(c: &Connection, provider: &str, model: &str) -> Priced {
    effective_priced(c, provider, model).unwrap().unwrap()
}

#[test]
fn a_distributors_id_bills_at_the_official_price() {
    let c = connection();
    sonnet(&c);
    let got = priced(&c, "p1", "anthropic/claude-sonnet-4.5");
    assert_eq!(
        (got.price.input_per_mtok, got.basis.kind),
        (3.0, PriceBasisKind::Official)
    );
    assert_eq!(got.basis.family.as_deref(), Some("anthropic"));
}

#[test]
fn the_precedence_end_to_end() {
    let c = connection();
    sonnet(&c);
    let id = "anthropic/claude-sonnet-4.5";
    // Provider basis: p1 follows OpenRouter's catalog prices; p2 does not.
    write(&c, |tx| {
        save_provider_pricing(tx, "p1", Some("openrouter"), 1)
    })
    .unwrap();
    let basis = priced(&c, "p1", id);
    assert_eq!(
        (basis.price.input_per_mtok, basis.basis.kind),
        (3.3, PriceBasisKind::Provider)
    );
    assert_eq!(priced(&c, "p2", id).price.input_per_mtok, 3.0);
    // OpenRouter does not list Haiku: official, marked as a fallback.
    let haiku = priced(&c, "p1", "claude-haiku-4-5");
    assert_eq!(
        (haiku.basis.kind, haiku.basis.fallback),
        (PriceBasisKind::Official, true)
    );
    // A model row saved under the publisher's id prices every id of the model, below the basis.
    write(&c, |tx| {
        save_pricing(tx, custom("", "claude-sonnet-4-5", 9.0), 2)
    })
    .unwrap();
    assert_eq!(priced(&c, "p2", id).basis.kind, PriceBasisKind::Model);
    assert_eq!(priced(&c, "p2", id).price.input_per_mtok, 9.0);
    assert_eq!(priced(&c, "p1", id).basis.kind, PriceBasisKind::Provider);
    // A model save under another id of the same model replaces that row.
    write(&c, |tx| {
        save_pricing(tx, custom("", "anthropic/claude-sonnet-4-5", 8.0), 3)
    })
    .unwrap();
    assert_eq!(
        list_pricing(&c, Some("anthropic/claude-sonnet-4-5"))
            .unwrap()
            .len(),
        1
    );
    // The provider's row of the model wins over everything: here, another distributor's offer.
    let follow = ModelPricing {
        catalog_family: Some("aimlapi".into()),
        ..pricing("p2", id, PricingMode::Dynamic)
    };
    write(&c, |tx| save_pricing(tx, follow, 4)).unwrap();
    let row = priced(&c, "p2", id);
    assert_eq!(
        (row.price.input_per_mtok, row.basis.kind),
        (3.174, PriceBasisKind::ProviderModel)
    );
    // A global dynamic save removes the model rows of every id.
    write(&c, |tx| {
        save_pricing(
            tx,
            pricing("", "claude-sonnet-4-5", PricingMode::Dynamic),
            5,
        )
    })
    .unwrap();
    assert!(
        list_pricing(&c, None)
            .unwrap()
            .iter()
            .all(|p| !p.provider_id.is_empty())
    );
    // Back to official.
    write(&c, |tx| save_provider_pricing(tx, "p1", None, 6)).unwrap();
    assert_eq!(priced(&c, "p1", id).basis.kind, PriceBasisKind::Official);
    assert!(matches!(
        write(&c, |tx| save_provider_pricing(tx, "p1", Some("nobody"), 7)).map_err(AppError::from),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn an_alias_moves_an_unlisted_id_and_its_rows_to_the_model() {
    let c = connection();
    sonnet(&c);
    assert_eq!(effective_priced(&c, "relay", "sonnet-fast").unwrap(), None);
    write(&c, |tx| {
        save_pricing(tx, custom("relay", "sonnet-fast", 2.0), 1)
    })
    .unwrap();
    assert_eq!(rows_keys(&c), ["relay|sonnet-fast|id:sonnet-fast"]);
    let alias = ModelAlias {
        provider_id: "relay".into(),
        model_id: "sonnet-fast".into(),
        model_key: "anthropic/claude-sonnet-4-5".into(),
        updated_at_ms: 0,
    };
    write(&c, |tx| save_alias(tx, alias.clone(), 9)).unwrap();
    assert_eq!(
        rows_keys(&c),
        ["relay|sonnet-fast|anthropic/claude-sonnet-4-5"]
    );
    write(&c, |tx| delete_pricing(tx, "relay", "sonnet-fast")).unwrap();
    assert_eq!(
        priced(&c, "relay", "sonnet-fast").basis.kind,
        PriceBasisKind::Official
    );
    // Another provider's same id is not aliased.
    assert_eq!(effective_priced(&c, "other", "sonnet-fast").unwrap(), None);
    assert!(matches!(
        write(&c, |tx| save_alias(
            tx,
            ModelAlias {
                model_key: "id:x".into(),
                ..alias.clone()
            },
            1
        ))
        .map_err(AppError::from),
        Err(AppError::Validation { .. })
    ));
    assert!(write(&c, |tx| delete_alias(tx, "relay", "sonnet-fast")).unwrap());
    assert_eq!(effective_priced(&c, "relay", "sonnet-fast").unwrap(), None);
}

fn rows_keys(c: &Connection) -> Vec<String> {
    let mut statement = c
        .prepare("SELECT provider_id || '|' || model_id || '|' || model_key FROM model_pricing")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn rows_without_a_model_key_still_apply_and_regroup_keys_them() {
    let c = connection();
    sonnet(&c);
    c.execute_batch(
        "INSERT INTO model_pricing (provider_id, model_id, mode, input_per_mtok, output_per_mtok, \
             currency, updated_at_ms) VALUES ('', 'claude-sonnet-4-5', 'custom', 5, 6, 'USD', 1);",
    )
    .unwrap();
    assert_eq!(
        priced(&c, "p", "claude-sonnet-4-5").price.input_per_mtok,
        5.0
    );
    let snapshot = load_price_book_snapshot(&c).unwrap();
    assert_eq!(snapshot.pricing.len(), 1);
    assert_eq!(snapshot.pricing[0].model_key, "");
    assert_eq!(snapshot.pricing[0].pricing.model_id, "claude-sonnet-4-5");
    write(&c, crate::llm::catalog::regroup).unwrap();
    assert_eq!(
        rows_keys(&c),
        ["|claude-sonnet-4-5|anthropic/claude-sonnet-4-5"]
    );
    assert_eq!(
        priced(&c, "p", "anthropic/claude-sonnet-4.5")
            .price
            .input_per_mtok,
        5.0
    );
}

#[test]
fn the_price_resolution_has_three_states() {
    let c = connection();
    sonnet(&c);
    write(&c, |tx| save_provider(tx, &provider("paid"), 1)).unwrap();
    let local = Provider {
        base_url: "http://127.0.0.1:11434".into(),
        auth: AuthStyle::None,
        ..provider("local")
    };
    write(&c, |tx| save_provider(tx, &local, 1)).unwrap();
    let resolve = |provider: &str, model: &str| resolve_price(&c, provider, model).unwrap();
    assert!(matches!(
        resolve("paid", "claude-sonnet-4-5"),
        PriceResolution::Known(price) if price.input_per_mtok == 3.0
    ));
    assert_eq!(resolve("local", "llama3"), PriceResolution::Free);
    assert_eq!(
        resolve("paid", "llama3"),
        PriceResolution::Unknown(UnknownReason::NotInCatalog)
    );
    catalog_row(&c, "x", "priceless", None, None);
    assert_eq!(
        resolve("paid", "priceless"),
        PriceResolution::Unknown(UnknownReason::CatalogWithoutPrice)
    );
}
