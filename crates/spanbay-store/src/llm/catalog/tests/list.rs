//! The paged list, its filters and default prices, and the user's own models.

use super::*;
use crate::write;
use spanbay_base::error::AppError;

/// The sample catalog synced plus the user's own `mine/m-1`.
fn listed_conn() -> Connection {
    let c = conn();
    write(&c, |tx| apply_sync(tx, &sample_records(), 1, 1)).unwrap();
    write(&c, |tx| save_user_model(tx, user_model("mine", "m-1"), 5)).unwrap();
    c
}

/// `beta/beta-own` is served by one of the user's providers.
fn used() -> HashMap<String, u32> {
    HashMap::from([("beta/beta-own".to_owned(), 1)])
}

fn query(
    c: &Connection,
    used: &HashMap<String, u32>,
    edit: &dyn Fn(&mut ModelCatalogQuery),
) -> ModelCatalogPage {
    let mut q = ModelCatalogQuery::default();
    edit(&mut q);
    list_page(c, &q, used).unwrap()
}

#[test]
fn the_default_list_holds_lab_user_and_in_use_models() {
    let c = listed_conn();
    let used = used();
    assert_eq!(
        list_page(&c, &ModelCatalogQuery::default(), &NONE_IN_USE)
            .unwrap()
            .total,
        9
    );
    let dist = list_page(
        &c,
        &ModelCatalogQuery {
            distributor_entries: Some(true),
            ..Default::default()
        },
        &NONE_IN_USE,
    )
    .unwrap();
    assert_eq!(ids(&dist), ["beta/beta-own"]);
    let in_use = list_page(
        &c,
        &ModelCatalogQuery {
            in_use: Some(true),
            ..Default::default()
        },
        &used,
    )
    .unwrap();
    assert_eq!(
        (ids(&in_use), in_use.rows[0].in_use),
        (vec!["beta/beta-own".to_owned()], Some(1))
    );

    let all = list_page(&c, &ModelCatalogQuery::default(), &used).unwrap();
    assert_eq!(
        ids(&all),
        [
            "alpha/alpha-nocost",
            "alpha/alpha-pro",
            "alpha/alpha-tiered",
            "alpha/alpha-free",
            "beta/beta-own",
            "alpha/alpha-old",
            "alpha/alpha-embed",
            "alpha/alpha-weird",
            "alpha/alpha-bare",
            "mine/m-1",
        ]
    );
    assert_eq!(
        (all.rows[1].model_key.as_str(), all.rows[1].provider_count),
        ("alpha/alpha-pro", 2)
    );
    assert_eq!(all.rows[9].model_key, "user:mine/m-1");
}

#[test]
fn the_list_filters_by_search_family_kind_source_and_model() {
    let c = listed_conn();
    let used = used();
    let query = |edit: &dyn Fn(&mut ModelCatalogQuery)| query(&c, &used, edit);
    assert_eq!(
        ids(&query(&|q| q.search = Some("  ALPHA pro ".into()))),
        ["alpha/alpha-pro"]
    );
    assert_eq!(
        ids(&query(&|q| q.search = Some("hub".into()))),
        ["alpha/alpha-pro", "beta/beta-own"]
    );
    // LIKE wildcards in the search match literally.
    assert_eq!(query(&|q| q.search = Some("%".into())).total, 0);
    assert_eq!(
        ids(&query(&|q| q.family = Some("beta".into()))),
        ["alpha/alpha-pro", "beta/beta-own"]
    );
    assert_eq!(query(&|q| q.kind = Some(CatalogKind::Embedding)).total, 1);
    assert_eq!(query(&|q| q.source = Some(CatalogSource::User)).total, 1);
    // A model's offers ignore the other filters.
    assert_eq!(
        ids(&query(&|q| {
            q.model_key = Some("alpha/alpha-pro".into());
            q.publisher = Some("nobody".into());
        })),
        ["alpha/alpha-pro", "beta/alpha-pro"]
    );
}

#[test]
fn the_list_pages_and_clamps_the_page_size() {
    let c = listed_conn();
    let used = used();
    let query = |edit: &dyn Fn(&mut ModelCatalogQuery)| query(&c, &used, edit);
    let paged = query(&|q| {
        q.offset = Some(8);
        q.limit = Some(5);
    });
    assert_eq!(
        (ids(&paged), paged.total, paged.families.len()),
        (
            vec!["alpha/alpha-bare".to_owned(), "mine/m-1".to_owned()],
            10,
            0
        )
    );
    // Past-the-end offset still reports accurate total via fallback count.
    let past_end = query(&|q| {
        q.offset = Some(50);
        q.limit = Some(5);
    });
    assert_eq!((past_end.rows.len(), past_end.total), (0, 10));
    assert_eq!(list_catalog_families(&c).unwrap().len(), 3);
    assert_eq!(query(&|q| q.limit = Some(0)).rows.len(), 1);
    assert_eq!(query(&|q| q.limit = Some(100_000)).rows.len(), 10);
}

#[test]
fn the_mode_filters_follow_the_global_pricing_row() {
    let c = listed_conn();
    let used = used();
    c.execute_batch(
        "INSERT INTO model_pricing (provider_id, model_id, mode, per_call, currency, updated_at_ms)
             VALUES ('', 'alpha-pro', 'fixed', 0.05, 'CNY', 9);
         INSERT INTO model_pricing (provider_id, model_id, mode, input_per_mtok, output_per_mtok, updated_at_ms)
             VALUES ('p1', 'alpha-pro', 'custom', 1, 2, 9), ('p2', 'alpha-pro', 'dynamic', NULL, NULL, 9),
                    ('', 'beta-own', 'custom', 4, 5, 9);",
    )
    .unwrap();
    write(&c, regroup).unwrap();
    let page = list_page(&c, &ModelCatalogQuery::default(), &used).unwrap();
    let pro = page
        .rows
        .iter()
        .find(|r| r.model_id == "alpha-pro")
        .unwrap();
    assert_eq!(
        (
            pro.pricing.mode,
            pro.pricing.per_call,
            pro.pricing.currency.as_str(),
            pro.provider_overrides
        ),
        (PricingMode::Fixed, Some(0.05), "CNY", 2)
    );
    let query = |edit: &dyn Fn(&mut ModelCatalogQuery)| query(&c, &used, edit);
    assert_eq!(
        ids(&query(&|q| q.mode = Some(PricingFilter::Fixed))),
        ["alpha/alpha-pro"]
    );
    assert_eq!(
        ids(&query(&|q| q.mode = Some(PricingFilter::Custom))),
        ["beta/beta-own"]
    );
    assert_eq!(query(&|q| q.mode = Some(PricingFilter::Dynamic)).total, 8);
    assert_eq!(
        ids(&query(&|q| q.mode = Some(PricingFilter::None))),
        [
            "alpha/alpha-nocost",
            "alpha/alpha-weird",
            "alpha/alpha-bare"
        ]
    );
}

#[test]
fn listed_rows_carry_their_default_catalog_price() {
    let c = conn();
    write(&c, |tx| {
        apply_sync(
            tx,
            &[
                // The publisher's own priced offer: official.
                record("own", "priced"),
                // Only distributors of `lab/resold` price it: reference.
                ModelRecord {
                    canonical_id: "lab/resold".into(),
                    ..record("relay-a", "resold")
                },
                ModelRecord {
                    canonical_id: "lab/resold".into(),
                    ..record("relay-b", "resold")
                },
                // No offer has a price.
                ModelRecord {
                    input_per_mtok: None,
                    ..record("bare", "unpriced")
                },
            ],
            1,
            1,
        )
    })
    .unwrap();
    for (family, key, basis) in [
        ("own", "own/priced", DefaultBasis::Official),
        ("relay-a", "lab/resold", DefaultBasis::Reference),
        ("bare", "bare/unpriced", DefaultBasis::None),
    ] {
        let page = query(&c, &NONE_IN_USE, &|q| q.family = Some(family.into()));
        let listed = page.rows.iter().find(|r| r.model_key == key).unwrap();
        let single = model_row(&c, key, 0, None).unwrap().unwrap();
        for row in [listed, &single] {
            assert_eq!(row.price_basis, Some(basis), "{key}");
            let referenced = basis == DefaultBasis::Reference;
            assert_eq!(
                row.basis_family.is_some(),
                basis != DefaultBasis::None,
                "{key}"
            );
            assert_eq!(!row.reference_from.is_empty(), referenced, "{key}");
        }
    }
    assert_eq!(model_row(&c, "nobody/none", 0, None).unwrap(), None);
}

#[test]
fn a_user_model_save_replaces_its_row_and_takes_the_family_name() {
    let c = listed_conn();
    let saved = write(&c, |tx| {
        save_user_model(tx, user_model(" mine ", "m-1"), 77)
    })
    .unwrap();
    assert_eq!(
        (saved.family.as_str(), saved.currency.as_str(), saved.source),
        ("mine", "USD", CatalogSource::User)
    );
    let mut again = user_model("mine", "m-1");
    again.name = String::new();
    again.input_per_mtok = None;
    let replaced = write(&c, |tx| save_user_model(tx, again, 78)).unwrap();
    assert_eq!(
        (replaced.name.as_str(), replaced.input_per_mtok),
        ("m-1", None)
    );
    assert_eq!(
        write(&c, |tx| save_user_model(
            tx,
            user_model("alpha", "alpha-custom"),
            79
        ))
        .unwrap()
        .family_name,
        "Alpha Labs"
    );
}

#[test]
fn a_user_model_save_rejects_a_synced_owner_and_a_bad_input() {
    let c = listed_conn();
    assert!(matches!(
        write(&c, |tx| save_user_model(
            tx,
            user_model("alpha", "alpha-pro"),
            80
        ))
        .map_err(AppError::from),
        Err(AppError::Conflict { .. })
    ));
    let mut bad = user_model("mine", "bad");
    bad.input_per_mtok = Some(-1.0);
    assert!(matches!(
        write(&c, |tx| save_user_model(tx, bad, 81)).map_err(AppError::from),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn a_conflicting_user_model_save_changes_nothing() {
    let c = listed_conn();
    c.execute(
        "INSERT INTO model_pricing (provider_id, model_id, mode, input_per_mtok, output_per_mtok, updated_at_ms)
         VALUES ('', 'alpha-pro', 'custom', 7, 8, 1)",
        [],
    )
    .unwrap();
    write(&c, regroup).unwrap();
    let (catalog, pricing) = (
        table_rows(&c, "model_catalog"),
        table_rows(&c, "model_pricing"),
    );
    assert!(matches!(
        write(&c, |tx| save_user_model(
            tx,
            user_model("alpha", "alpha-pro"),
            80
        ))
        .map_err(AppError::from),
        Err(AppError::Conflict { .. })
    ));
    assert_eq!(table_rows(&c, "model_catalog"), catalog);
    assert_eq!(table_rows(&c, "model_pricing"), pricing);
}

#[test]
fn deleting_removes_only_a_user_model() {
    let c = listed_conn();
    assert!(!write(&c, |tx| delete_user_model(tx, "alpha", "alpha-pro")).unwrap());
    assert!(write(&c, |tx| delete_user_model(tx, "mine", "m-1")).unwrap());
    assert!(!write(&c, |tx| delete_user_model(tx, "mine", "m-1")).unwrap());
    assert_eq!(lookup_record(&c, "m-1").unwrap(), None);
}

#[test]
fn deleting_user_model_cleans_associated_pricing_and_aliases_without_touching_synced() {
    use crate::llm::store::{list_pricing, save_alias, save_pricing};
    use spanbay_model::model_catalog::{ModelAlias, ModelPricing, ResolveMatch};

    let c = listed_conn();
    let user_key = "user:mine/m-1";
    // Global override on the user model, alias from a provider model to it, provider override on
    // that aliased id, plus an unrelated global override on a synced model.
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                mode: PricingMode::Custom,
                input_per_mtok: Some(1.0),
                output_per_mtok: Some(2.0),
                ..ModelPricing::dynamic("", user_key)
            },
            10,
        )
    })
    .unwrap();
    write(&c, |tx| {
        save_alias(
            tx,
            ModelAlias {
                provider_id: "p1".into(),
                model_id: "relay-m1".into(),
                model_key: user_key.into(),
                updated_at_ms: 0,
            },
            11,
        )
    })
    .unwrap();
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                mode: PricingMode::Custom,
                input_per_mtok: Some(3.0),
                output_per_mtok: Some(6.0),
                ..ModelPricing::dynamic("p1", "relay-m1")
            },
            12,
        )
    })
    .unwrap();
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                mode: PricingMode::Custom,
                input_per_mtok: Some(9.0),
                output_per_mtok: Some(18.0),
                ..ModelPricing::dynamic("", "alpha/alpha-pro")
            },
            13,
        )
    })
    .unwrap();

    assert!(write(&c, |tx| delete_user_model(tx, "mine", "m-1")).unwrap());
    assert_eq!(lookup_record(&c, "m-1").unwrap(), None);
    // Alias is gone: provider model resolves back to unlisted instead of a dead `user:` key.
    let resolved = resolve(&c, Some("p1"), "relay-m1").unwrap();
    assert_eq!(
        (resolved.model_key.as_str(), resolved.matched),
        ("id:relay-m1", ResolveMatch::None)
    );
    // Both global and provider-scoped pricing rows for the deleted user model are gone;
    // the synced model's pricing stays untouched.
    let remaining = list_pricing(&c, None).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(
        (
            remaining[0].provider_id.as_str(),
            remaining[0].model_id.as_str()
        ),
        ("", "alpha/alpha-pro")
    );
}

#[test]
fn listed_and_single_rows_stamp_selected_dynamic_catalog_family_with_fallback() {
    use crate::llm::store::save_pricing;
    use spanbay_model::model_catalog::ModelPricing;

    let c = conn();
    write(&c, |tx| {
        apply_sync(
            tx,
            &[
                ModelRecord {
                    input_per_mtok: Some(3.0),
                    output_per_mtok: Some(15.0),
                    cache_read_per_mtok: Some(0.30),
                    cache_write_per_mtok: Some(3.75),
                    ..record("anthropic", "claude-sonnet-4-5")
                },
                ModelRecord {
                    canonical_id: "anthropic/claude-sonnet-4-5".into(),
                    input_per_mtok: Some(3.3),
                    output_per_mtok: Some(16.5),
                    cache_read_per_mtok: Some(0.33),
                    cache_write_per_mtok: None,
                    ..record("openrouter", "anthropic/claude-sonnet-4.5")
                },
            ],
            1,
            1,
        )
    })
    .unwrap();

    let key = "anthropic/claude-sonnet-4-5";
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                catalog_family: Some("openrouter".into()),
                ..ModelPricing::dynamic("", key)
            },
            10,
        )
    })
    .unwrap();

    let page = list_page(&c, &ModelCatalogQuery::default(), &NONE_IN_USE).unwrap();
    let listed = page.rows.iter().find(|r| r.model_key == key).unwrap();
    let single = model_row(&c, key, 0, None).unwrap().unwrap();
    for row in [listed, &single] {
        assert_eq!(row.input_per_mtok, Some(3.3));
        assert_eq!(row.output_per_mtok, Some(16.5));
        assert_eq!(row.cache_read_per_mtok, Some(0.33));
        assert_eq!(row.cache_write_per_mtok, None);
        assert_eq!(row.basis_family.as_deref(), Some("openrouter"));
        assert_eq!(row.basis_family_name.as_deref(), Some("OPENROUTER"));
    }

    // When the chosen distributor no longer lists the model, fall back to the default offer.
    write(&c, |tx| {
        save_pricing(
            tx,
            ModelPricing {
                catalog_family: Some("retired-distributor".into()),
                ..ModelPricing::dynamic("", key)
            },
            11,
        )
    })
    .unwrap();
    let page_fb = list_page(&c, &ModelCatalogQuery::default(), &NONE_IN_USE).unwrap();
    let listed_fb = page_fb.rows.iter().find(|r| r.model_key == key).unwrap();
    let single_fb = model_row(&c, key, 0, None).unwrap().unwrap();
    for row in [listed_fb, &single_fb] {
        assert_eq!(row.input_per_mtok, Some(3.0));
        assert_eq!(row.output_per_mtok, Some(15.0));
        assert_eq!(row.cache_write_per_mtok, Some(3.75));
        assert_eq!(row.price_basis, Some(DefaultBasis::Official));
        assert_eq!(row.basis_family.as_deref(), Some("anthropic"));
    }
}

#[test]
fn batch_offers_match_per_row_offers_of_for_every_key() {
    let c = listed_conn();
    let page = list_page(&c, &ModelCatalogQuery::default(), &used()).unwrap();
    let keys: Vec<&str> = page.rows.iter().map(|r| r.model_key.as_str()).collect();
    assert!(keys.len() >= 10);
    assert!(offers_of_many(&c, &[]).unwrap().is_empty());

    let batched = offers_of_many(&c, &keys).unwrap();
    for key in &keys {
        let single = offers_of(&c, key).unwrap();
        assert_eq!(
            batched.get(*key),
            Some(&single),
            "offers_of_many diverged from offers_of for {key}"
        );
    }
}
