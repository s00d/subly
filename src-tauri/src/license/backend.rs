// Without a store (GitHub desktop builds) only `AlwaysPro` is used; the store paths compile on store targets.
#![cfg_attr(not(store_iap), allow(dead_code, unused_variables))]


//! Store access for Subly Pro. `Plugin` talks to Play Billing / StoreKit through tauri-plugin-iap;
//! `AlwaysPro` serves builds that are not sold through a store; `Fake` is the test double.

use serde::Serialize;

use super::catalog::{self, Plan, Store};
use super::resolve::{OwnedItem, StoreAnswer};
use crate::errors::AppResult;

/// Play `ReplacementMode` values used for plan changes.
pub const REPLACE_WITH_TIME_PRORATION: i32 = 1;
pub const REPLACE_DEFERRED: i32 = 5;

/// One buyable plan, priced by the store.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProOffer {
    pub plan: Plan,
    pub product_id: String,
    /// Localized price of the regular period ("$6.99").
    pub formatted_price: String,
    /// ISO-8601 billing period of the regular price (`P1M`, `P1Y`); `None` for lifetime.
    pub billing_period: Option<String>,
    /// Free trial length when the user is eligible.
    pub trial_days: Option<u32>,
    /// Play offer token to pass to the purchase (trial offer when eligible, else the base plan).
    #[serde(skip)]
    pub offer_token: Option<String>,
}

/// What to buy.
#[derive(Debug, Clone, PartialEq)]
pub struct PurchaseTarget {
    pub plan: Plan,
    pub product_id: String,
    pub product_type: &'static str,
    pub offer_token: Option<String>,
    /// Owned subscription product being replaced (plan change).
    pub replace: Option<String>,
    pub replacement_mode: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PurchaseOutcome {
    Purchased(OwnedItem),
    Pending,
    Cancelled,
}

pub enum Backend {
    /// Unused in store builds, which always sell through the store.
    #[cfg_attr(store_iap, allow(dead_code))]
    AlwaysPro,
    #[cfg(store_iap)]
    Plugin(tauri::AppHandle),
    #[cfg(test)]
    Fake(std::sync::Arc<std::sync::Mutex<fake::FakeStore>>),
}

impl Backend {
    pub fn is_store(&self) -> bool {
        !matches!(self, Backend::AlwaysPro)
    }

    pub async fn status(&self) -> AppResult<StoreAnswer> {
        match self {
            Backend::AlwaysPro => Ok(StoreAnswer::default()),
            #[cfg(store_iap)]
            Backend::Plugin(app) => plugin::status(app).await,
            #[cfg(test)]
            Backend::Fake(f) => f.lock().unwrap().status(),
        }
    }

    pub async fn restore(&self) -> AppResult<StoreAnswer> {
        match self {
            Backend::AlwaysPro => Ok(StoreAnswer::default()),
            #[cfg(store_iap)]
            Backend::Plugin(app) => plugin::restore(app).await,
            #[cfg(test)]
            Backend::Fake(f) => f.lock().unwrap().status(),
        }
    }

    pub async fn purchase(&self, target: &PurchaseTarget) -> AppResult<PurchaseOutcome> {
        match self {
            Backend::AlwaysPro => Err("purchases are not available in this build".into()),
            #[cfg(store_iap)]
            Backend::Plugin(app) => plugin::purchase(app, target).await,
            #[cfg(test)]
            Backend::Fake(f) => f.lock().unwrap().purchase(target),
        }
    }

    pub async fn acknowledge(&self, token: &str) -> AppResult<()> {
        match self {
            Backend::AlwaysPro => Ok(()),
            #[cfg(store_iap)]
            Backend::Plugin(app) => plugin::acknowledge(app, token).await,
            #[cfg(test)]
            Backend::Fake(f) => {
                f.lock().unwrap().acknowledged.push(token.to_string());
                Ok(())
            }
        }
    }

    /// Paid-app buyer check (`legacy::probe`): `Ok(None)` when this platform has none.
    pub async fn legacy_probe(&self) -> AppResult<Option<bool>> {
        match self {
            Backend::AlwaysPro => Ok(None),
            #[cfg(store_iap)]
            Backend::Plugin(_) => super::legacy::probe().await,
            #[cfg(test)]
            Backend::Fake(f) => {
                let f = f.lock().unwrap();
                if f.offline {
                    return Err("Billing client not ready".into());
                }
                Ok(f.legacy)
            }
        }
    }

    pub async fn products(&self) -> AppResult<Vec<ProOffer>> {
        match self {
            Backend::AlwaysPro => Ok(Vec::new()),
            #[cfg(store_iap)]
            Backend::Plugin(app) => plugin::products(app).await,
            #[cfg(test)]
            Backend::Fake(f) => Ok(f.lock().unwrap().offers.clone()),
        }
    }
}

/// Store error text that means the user closed the purchase sheet.
pub fn is_cancel_message(msg: &str) -> bool {
    msg.to_ascii_lowercase().contains("cancel")
}

/// Store error text that means the purchase waits for payment (StoreKit rejects with this).
pub fn is_pending_message(msg: &str) -> bool {
    msg.to_ascii_lowercase().contains("pending")
}

/// Pick store offers for each plan from raw product data (Play base plans / offers, StoreKit intro offers).
pub fn offers_from_products(store: Store, products: &[RawProduct]) -> Vec<ProOffer> {
    let mut out = Vec::new();
    for p in products {
        if p.product_id == store.lifetime_product_id() {
            if let Some(price) = &p.formatted_price {
                out.push(ProOffer {
                    plan: Plan::Lifetime,
                    product_id: p.product_id.clone(),
                    formatted_price: price.clone(),
                    billing_period: None,
                    trial_days: None,
                    offer_token: None,
                });
            }
            continue;
        }
        let plans: Vec<Plan> = match store {
            Store::Play => vec![Plan::Monthly, Plan::Yearly],
            Store::AppStore => store.plan_of_subscription_product(&p.product_id).into_iter().collect(),
        };
        for plan in plans {
            let base_id = catalog::play_base_plan(plan);
            let candidates: Vec<&RawOffer> = p
                .offers
                .iter()
                .filter(|o| store == Store::AppStore || Some(o.base_plan_id.as_str()) == base_id)
                .collect();
            // Base offer: no offer id (StoreKit sends ""), regular phase = its last, paid phase.
            let paid_last = |o: &&&RawOffer| o.phases.last().is_some_and(|ph| ph.price_amount_micros > 0);
            let base = candidates
                .iter()
                .filter(paid_last)
                .find(|o| o.offer_id.as_deref().map_or(true, str::is_empty))
                .or_else(|| candidates.iter().find(paid_last));
            let Some(regular) = base.and_then(|o| o.phases.last()) else {
                continue;
            };
            let trial = candidates.iter().find_map(|o| {
                o.phases
                    .iter()
                    .find(|ph| ph.price_amount_micros == 0)
                    .and_then(|ph| catalog::iso_period_days(&ph.billing_period))
                    .map(|days| (days, *o))
            });
            let offer_token = trial
                .map(|(_, o)| o.offer_token.clone())
                .or_else(|| base.map(|o| o.offer_token.clone()))
                .filter(|t| !t.is_empty());
            out.push(ProOffer {
                plan,
                product_id: p.product_id.clone(),
                formatted_price: regular.formatted_price.clone(),
                billing_period: Some(regular.billing_period.clone()),
                trial_days: trial.map(|(d, _)| d),
                offer_token,
            });
        }
    }
    out.sort_by_key(|o| o.plan as u8);
    out
}

/// Store-neutral product shape (mapped from the plugin's `Product`).
#[derive(Debug, Clone)]
pub struct RawProduct {
    pub product_id: String,
    pub formatted_price: Option<String>,
    pub offers: Vec<RawOffer>,
}

#[derive(Debug, Clone)]
pub struct RawOffer {
    pub offer_token: String,
    pub base_plan_id: String,
    pub offer_id: Option<String>,
    pub phases: Vec<RawPhase>,
}

#[derive(Debug, Clone)]
pub struct RawPhase {
    pub formatted_price: String,
    pub price_amount_micros: i64,
    pub billing_period: String,
}

#[cfg(store_iap)]
mod plugin {
    use tauri_plugin_iap::{
        IapExt, ProductStatus, PurchaseOptions, PurchaseRequest, PurchaseStateValue, RestorePurchasesRequest,
    };

    use super::*;

    fn err(e: tauri_plugin_iap::Error) -> crate::errors::AppError {
        crate::errors::AppError::Message(e.to_string())
    }

    fn item_from_status(s: ProductStatus, plan: Option<Plan>) -> Option<OwnedItem> {
        if !s.is_owned {
            return None;
        }
        Some(OwnedItem {
            product_id: s.product_id,
            purchase_token: s.purchase_token,
            plan,
            pending: s.purchase_state == Some(PurchaseStateValue::Pending),
            acknowledged: s.is_acknowledged.unwrap_or(true),
            auto_renewing: s.is_auto_renewing,
            expires_at: s.expiration_time.map(|ms| ms / 1000),
        })
    }

    fn item_from_purchase(p: tauri_plugin_iap::Purchase, plan: Option<Plan>) -> Option<OwnedItem> {
        if p.purchase_state == PurchaseStateValue::Canceled {
            return None;
        }
        Some(OwnedItem {
            product_id: p.product_id,
            purchase_token: Some(p.purchase_token),
            plan,
            pending: p.purchase_state == PurchaseStateValue::Pending,
            acknowledged: p.is_acknowledged,
            auto_renewing: Some(p.is_auto_renewing),
            expires_at: None,
        })
    }

    pub async fn status(app: &tauri::AppHandle) -> AppResult<StoreAnswer> {
        let store = Store::current();
        let iap = app.iap();
        let lifetime = iap
            .get_product_status(store.lifetime_product_id().into(), catalog::PRODUCT_TYPE_INAPP.into())
            .await
            .map_err(err)?;
        let mut answer = StoreAnswer {
            lifetime: item_from_status(lifetime, Some(Plan::Lifetime)),
            subscription: None,
        };
        for id in store.subscription_product_ids() {
            let s = iap
                .get_product_status((*id).into(), catalog::PRODUCT_TYPE_SUBS.into())
                .await
                .map_err(err)?;
            if let Some(item) = item_from_status(s, store.plan_of_subscription_product(id)) {
                answer.subscription = Some(item);
                break;
            }
        }
        Ok(answer)
    }

    pub async fn restore(app: &tauri::AppHandle) -> AppResult<StoreAnswer> {
        let store = Store::current();
        let iap = app.iap();
        let mut answer = StoreAnswer::default();
        for ty in [catalog::PRODUCT_TYPE_INAPP, catalog::PRODUCT_TYPE_SUBS] {
            let req = RestorePurchasesRequest { product_type: ty.into(), service_ticket: None, publisher_user_id: None };
            let restored = iap.restore_purchases(req).await.map_err(err)?;
            for p in restored.purchases {
                if p.product_id == store.lifetime_product_id() {
                    answer.lifetime = answer.lifetime.or(item_from_purchase(p, Some(Plan::Lifetime)));
                } else if store.subscription_product_ids().contains(&p.product_id.as_str()) {
                    let plan = store.plan_of_subscription_product(&p.product_id);
                    answer.subscription = answer.subscription.or(item_from_purchase(p, plan));
                }
            }
        }
        // StoreKit `restore` can miss state that `currentEntitlements` has; trust status when it finds more.
        let status = status(app).await?;
        Ok(StoreAnswer {
            lifetime: status.lifetime.or(answer.lifetime),
            subscription: status.subscription.or(answer.subscription),
        })
    }

    pub async fn purchase(app: &tauri::AppHandle, t: &PurchaseTarget) -> AppResult<PurchaseOutcome> {
        let req = PurchaseRequest {
            product_id: t.product_id.clone(),
            product_type: t.product_type.to_string(),
            options: Some(PurchaseOptions {
                offer_token: t.offer_token.clone(),
                obfuscated_account_id: None,
                obfuscated_profile_id: None,
                app_account_token: None,
                old_product_id: t.replace.clone(),
                subscription_replacement_mode: t.replace.as_ref().and(t.replacement_mode),
                service_ticket: None,
                publisher_user_id: None,
            }),
        };
        match app.iap().purchase(req).await {
            Ok(p) => {
                let plan = Some(t.plan);
                match item_from_purchase(p, plan) {
                    Some(item) if item.pending => Ok(PurchaseOutcome::Pending),
                    Some(item) => Ok(PurchaseOutcome::Purchased(item)),
                    None => Ok(PurchaseOutcome::Cancelled),
                }
            }
            Err(e) => {
                let msg = e.to_string();
                if is_cancel_message(&msg) {
                    Ok(PurchaseOutcome::Cancelled)
                } else if is_pending_message(&msg) {
                    Ok(PurchaseOutcome::Pending)
                } else {
                    Err(crate::errors::AppError::Message(msg))
                }
            }
        }
    }

    pub async fn acknowledge(app: &tauri::AppHandle, token: &str) -> AppResult<()> {
        app.iap().acknowledge_purchase(token.to_string()).await.map_err(err)
    }

    pub async fn products(app: &tauri::AppHandle) -> AppResult<Vec<ProOffer>> {
        let store = Store::current();
        let iap = app.iap();
        let mut raw = Vec::new();
        let subs: Vec<String> = store.subscription_product_ids().iter().map(|s| s.to_string()).collect();
        for (ids, ty) in [
            (subs, catalog::PRODUCT_TYPE_SUBS),
            (vec![store.lifetime_product_id().to_string()], catalog::PRODUCT_TYPE_INAPP),
        ] {
            let resp = iap.get_products(ids, ty.into()).await.map_err(err)?;
            raw.extend(resp.products.into_iter().map(|p| RawProduct {
                product_id: p.product_id,
                formatted_price: p.formatted_price,
                offers: p
                    .subscription_offer_details
                    .unwrap_or_default()
                    .into_iter()
                    .map(|o| RawOffer {
                        offer_token: o.offer_token,
                        base_plan_id: o.base_plan_id,
                        offer_id: o.offer_id,
                        phases: o
                            .pricing_phases
                            .into_iter()
                            .map(|ph| RawPhase {
                                formatted_price: ph.formatted_price,
                                price_amount_micros: ph.price_amount_micros,
                                billing_period: ph.billing_period,
                            })
                            .collect(),
                    })
                    .collect(),
            }));
        }
        Ok(offers_from_products(store, &raw))
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;

    /// Scripted store for tests.
    #[derive(Default)]
    pub struct FakeStore {
        pub answer: StoreAnswer,
        pub offline: bool,
        pub next_purchase: Option<Result<PurchaseOutcome, String>>,
        pub purchases: Vec<PurchaseTarget>,
        pub acknowledged: Vec<String>,
        pub offers: Vec<ProOffer>,
        /// Answer of the paid-app buyer check.
        pub legacy: Option<bool>,
    }

    impl FakeStore {
        pub fn status(&self) -> AppResult<StoreAnswer> {
            if self.offline {
                return Err("Billing client not ready".into());
            }
            Ok(self.answer.clone())
        }

        pub fn purchase(&mut self, t: &PurchaseTarget) -> AppResult<PurchaseOutcome> {
            self.purchases.push(t.clone());
            match self.next_purchase.take() {
                Some(Ok(PurchaseOutcome::Purchased(item))) => {
                    if item.plan == Some(Plan::Lifetime) {
                        self.answer.lifetime = Some(item.clone());
                    } else {
                        self.answer.subscription = Some(item.clone());
                    }
                    Ok(PurchaseOutcome::Purchased(item))
                }
                Some(Ok(other)) => Ok(other),
                Some(Err(e)) => Err(e.into()),
                None => Ok(PurchaseOutcome::Cancelled),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(price: &str, micros: i64, period: &str) -> RawPhase {
        RawPhase { formatted_price: price.into(), price_amount_micros: micros, billing_period: period.into() }
    }

    #[test]
    fn play_offers_pick_base_plans_and_trial() {
        let products = vec![
            RawProduct {
                product_id: "subly_pro".into(),
                formatted_price: None,
                offers: vec![
                    RawOffer { offer_token: "tok-m".into(), base_plan_id: "monthly".into(), offer_id: None,
                               phases: vec![phase("$0.99", 990_000, "P1M")] },
                    RawOffer { offer_token: "tok-y".into(), base_plan_id: "yearly".into(), offer_id: None,
                               phases: vec![phase("$6.99", 6_990_000, "P1Y")] },
                    RawOffer { offer_token: "tok-y-trial".into(), base_plan_id: "yearly".into(), offer_id: Some("trial7".into()),
                               phases: vec![phase("Free", 0, "P1W"), phase("$6.99", 6_990_000, "P1Y")] },
                ],
            },
            RawProduct { product_id: "subly_pro_lifetime".into(), formatted_price: Some("$14.99".into()), offers: vec![] },
        ];
        let offers = offers_from_products(Store::Play, &products);
        assert_eq!(offers.len(), 3);
        assert_eq!(offers[0].plan, Plan::Monthly);
        assert_eq!(offers[0].offer_token.as_deref(), Some("tok-m"));
        assert_eq!(offers[0].trial_days, None);
        assert_eq!(offers[1].plan, Plan::Yearly);
        assert_eq!(offers[1].formatted_price, "$6.99");
        assert_eq!(offers[1].billing_period.as_deref(), Some("P1Y"));
        assert_eq!(offers[1].trial_days, Some(7));
        assert_eq!(offers[1].offer_token.as_deref(), Some("tok-y-trial"));
        assert_eq!(offers[2].plan, Plan::Lifetime);
        assert_eq!(offers[2].formatted_price, "$14.99");
    }

    #[test]
    fn play_without_trial_uses_base_offer() {
        let products = vec![RawProduct {
            product_id: "subly_pro".into(),
            formatted_price: None,
            offers: vec![RawOffer { offer_token: "tok-y".into(), base_plan_id: "yearly".into(), offer_id: None,
                                    phases: vec![phase("$6.99", 6_990_000, "P1Y")] }],
        }];
        let offers = offers_from_products(Store::Play, &products);
        assert_eq!(offers.len(), 1, "monthly base plan missing → no monthly offer");
        assert_eq!(offers[0].offer_token.as_deref(), Some("tok-y"));
        assert_eq!(offers[0].trial_days, None);
    }

    #[test]
    fn app_store_offers_map_products_and_intro_trial() {
        let products = vec![
            RawProduct {
                product_id: "com.s00d.subly.pro.yearly".into(),
                formatted_price: Some("$6.99".into()),
                offers: vec![
                    RawOffer { offer_token: "".into(), base_plan_id: "".into(), offer_id: Some("intro".into()),
                               phases: vec![phase("Free", 0, "P7D")] },
                    RawOffer { offer_token: "".into(), base_plan_id: "".into(), offer_id: Some("".into()),
                               phases: vec![phase("$6.99", 6_990_000, "P1Y")] },
                ],
            },
            RawProduct {
                product_id: "com.s00d.subly.pro.monthly".into(),
                formatted_price: Some("$0.99".into()),
                offers: vec![RawOffer { offer_token: "".into(), base_plan_id: "".into(), offer_id: None,
                                        phases: vec![phase("$0.99", 990_000, "P1M")] }],
            },
        ];
        let mut products = products;
        products.push(RawProduct {
            product_id: "com.s00d.subly.pro.lifetime".into(),
            formatted_price: Some("$14.99".into()),
            offers: vec![],
        });
        // Play's lifetime id is not an App Store product.
        products.push(RawProduct { product_id: "subly_pro_lifetime".into(), formatted_price: Some("$1".into()), offers: vec![] });
        let offers = offers_from_products(Store::AppStore, &products);
        assert_eq!(
            offers.iter().map(|o| o.plan).collect::<Vec<_>>(),
            vec![Plan::Monthly, Plan::Yearly, Plan::Lifetime]
        );
        assert_eq!(offers[2].formatted_price, "$14.99");
        assert_eq!(offers[1].trial_days, Some(7));
        assert_eq!(offers[1].formatted_price, "$6.99");
        assert_eq!(offers[1].offer_token, None, "StoreKit has no offer tokens");
    }

    #[test]
    fn store_error_texts() {
        assert!(is_cancel_message("Purchase cancelled by user"));
        assert!(is_pending_message("Purchase is pending"));
        assert!(!is_cancel_message("Billing client not ready"));
    }
}
