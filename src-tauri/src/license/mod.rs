//! Subly Pro entitlement. `License` is the single owner; everything else reads it through
//! `app.state::<License>()`. Design: docs/design/systems/in-app-purchase.md.

pub mod backend;
pub mod catalog;
pub mod commands;
pub mod legacy;
pub mod resolve;

use std::sync::{Arc, RwLock};

use redb::{Database, ReadableDatabase};
use serde::{Deserialize, Serialize};

use crate::errors::{AppError, AppResult};
use backend::{Backend, ProOffer, PurchaseOutcome, PurchaseTarget, REPLACE_DEFERRED, REPLACE_WITH_TIME_PRORATION};
use catalog::{Plan, Store};
use resolve::{resolve, StoreAnswer};

/// Free users can keep this many active subscriptions.
pub const FREE_SUBSCRIPTION_LIMIT: usize = 4;

const KV_ENTITLEMENT: &str = "license:entitlement";
const KV_LAST_PLAN: &str = "license:last_plan";
/// Paid-app buyer check result: "yes" / "no"; absent = not checked yet.
const KV_LEGACY: &str = "license:legacy";
pub const EVENT_LICENSE_CHANGED: &str = "license-changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tier {
    Free,
    Pro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntitlementSource {
    /// Build not sold through a store (GitHub desktop builds): always Pro.
    PaidPlatform,
    /// Verified by the store.
    Store,
    /// Last verified answer; the store could not be reached.
    CachedOffline,
    /// Bought the app while it was paid (before 1.1.0): Pro forever.
    LegacyPurchase,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entitlement {
    pub tier: Tier,
    pub source: EntitlementSource,
    pub plan: Option<Plan>,
    pub product_id: Option<String>,
    pub purchase_token: Option<String>,
    pub auto_renewing: Option<bool>,
    pub expires_at: Option<i64>,
    pub verified_at: Option<i64>,
    pub pending: bool,
}

impl Entitlement {
    pub fn free() -> Self {
        Entitlement {
            tier: Tier::Free,
            source: EntitlementSource::None,
            plan: None,
            product_id: None,
            purchase_token: None,
            auto_renewing: None,
            expires_at: None,
            verified_at: None,
            pending: false,
        }
    }

    pub fn paid_platform() -> Self {
        Entitlement { tier: Tier::Pro, source: EntitlementSource::PaidPlatform, ..Entitlement::free() }
    }

    pub fn legacy_purchase() -> Self {
        Entitlement {
            tier: Tier::Pro,
            source: EntitlementSource::LegacyPurchase,
            plan: Some(Plan::Lifetime),
            ..Entitlement::free()
        }
    }

    pub fn is_pro(&self) -> bool {
        self.tier == Tier::Pro
    }

    fn active_subscription(&self) -> Option<Plan> {
        self.plan.filter(|p| self.is_pro() && *p != Plan::Lifetime)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Feature {
    UnlimitedSubscriptions,
    CloudSync,
    AiInput,
    Telegram,
    Widgets,
}

impl Feature {
    pub fn as_str(self) -> &'static str {
        match self {
            Feature::UnlimitedSubscriptions => "unlimitedSubscriptions",
            Feature::CloudSync => "cloudSync",
            Feature::AiInput => "aiInput",
            Feature::Telegram => "telegram",
            Feature::Widgets => "widgets",
        }
    }
}

impl std::fmt::Display for Feature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub struct License {
    state: RwLock<Entitlement>,
    backend: Backend,
    db: Arc<Database>,
    /// `None` in tests: no events, no widget export.
    app: Option<tauri::AppHandle>,
}

impl License {
    /// Builds the owner for this target: store builds start from the cache, others are always Pro.
    /// `prior_data`: user data existed before this launch (Android paid-app buyer marker).
    pub fn for_app(app: &tauri::AppHandle, db: Arc<Database>, prior_data: bool) -> License {
        #[cfg(store_iap)]
        let backend = Backend::Plugin(app.clone());
        #[cfg(not(store_iap))]
        let backend = Backend::AlwaysPro;
        let license = License::new(backend, db, Some(app.clone()));
        if cfg!(target_os = "android") {
            license.seed_legacy_from_prior_data(prior_data);
        }
        license
    }

    pub(crate) fn new(backend: Backend, db: Arc<Database>, app: Option<tauri::AppHandle>) -> License {
        let initial = if !backend.is_store() {
            Entitlement::paid_platform()
        } else if kv_get(&db, KV_LEGACY).as_deref() == Some("yes") {
            Entitlement::legacy_purchase()
        } else {
            kv_get(&db, KV_ENTITLEMENT)
                .and_then(|raw| serde_json::from_str::<Entitlement>(&raw).ok())
                .unwrap_or_else(Entitlement::free)
        };
        License { state: RwLock::new(initial), backend, db, app }
    }

    pub fn entitlement(&self) -> Entitlement {
        self.state.read().map(|e| e.clone()).unwrap_or_else(|_| Entitlement::free())
    }

    pub fn is_pro(&self) -> bool {
        self.entitlement().is_pro()
    }

    pub fn require(&self, feature: Feature) -> AppResult<()> {
        if self.is_pro() {
            Ok(())
        } else {
            Err(AppError::ProRequired(feature))
        }
    }

    /// Adding one more active subscription when `active_count` already exist.
    pub fn require_subscription_slot(&self, active_count: usize) -> AppResult<()> {
        if active_count < FREE_SUBSCRIPTION_LIMIT {
            Ok(())
        } else {
            self.require(Feature::UnlimitedSubscriptions)
        }
    }

    /// Android has no store record of the original version: data from an earlier (paid) version is
    /// the marker. Decided once, on the first launch of a free version.
    pub(crate) fn seed_legacy_from_prior_data(&self, prior_data: bool) {
        if self.backend.is_store() && kv_get(&self.db, KV_LEGACY).is_none() {
            self.mark_legacy(prior_data);
        }
    }

    fn is_legacy(&self) -> bool {
        self.entitlement().source == EntitlementSource::LegacyPurchase
    }

    fn mark_legacy(&self, granted: bool) {
        if let Err(e) = kv_set(&self.db, KV_LEGACY, if granted { "yes" } else { "no" }) {
            eprintln!("[subly][license] cannot save legacy flag: {e}");
        }
        if granted {
            self.apply(Entitlement::legacy_purchase());
        }
    }

    /// Runs the platform paid-app buyer check when `force` or not answered yet. True when granted.
    async fn check_legacy(&self, force: bool) -> bool {
        if !force && kv_get(&self.db, KV_LEGACY).is_some() {
            return false;
        }
        match self.backend.legacy_probe().await {
            Ok(Some(granted)) => {
                self.mark_legacy(granted);
                granted
            }
            Ok(None) => false,
            Err(e) => {
                eprintln!("[subly][license] paid-app buyer check unavailable: {e}");
                false
            }
        }
    }

    /// Re-checks the store. Store errors keep the cached state (offline rules in `resolve`).
    pub async fn refresh(&self) -> AppResult<Entitlement> {
        if !self.backend.is_store() || self.is_legacy() || self.check_legacy(false).await {
            return Ok(self.entitlement());
        }
        let answer = match self.backend.status().await {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("[subly][license] store status unavailable: {e}");
                None
            }
        };
        if let Some(a) = &answer {
            self.acknowledge_all(a).await;
        }
        Ok(self.settle(answer.as_ref()))
    }

    /// User-initiated restore: store errors are reported.
    pub async fn restore(&self) -> AppResult<Entitlement> {
        if !self.backend.is_store() || self.is_legacy() || self.check_legacy(true).await {
            return Ok(self.entitlement());
        }
        let answer = self.backend.restore().await?;
        self.acknowledge_all(&answer).await;
        Ok(self.settle(Some(&answer)))
    }

    pub async fn products(&self) -> AppResult<Vec<ProOffer>> {
        self.backend.products().await
    }

    pub async fn purchase(&self, plan: Plan) -> AppResult<Entitlement> {
        let current = self.entitlement();
        if matches!(current.source, EntitlementSource::PaidPlatform | EntitlementSource::LegacyPurchase)
            || (current.plan == Some(Plan::Lifetime) && current.is_pro()) {
            return Ok(current);
        }
        if current.active_subscription() == Some(plan) {
            return Ok(current);
        }
        let offers = self.backend.products().await?;
        let offer = offers
            .iter()
            .find(|o| o.plan == plan)
            .ok_or_else(|| AppError::Message("This plan is not available in the store right now.".into()))?;
        let (replace, replacement_mode) = match (current.active_subscription(), plan) {
            (Some(old), Plan::Monthly | Plan::Yearly) if old != plan => (
                current.product_id.clone(),
                Some(if plan == Plan::Yearly { REPLACE_WITH_TIME_PRORATION } else { REPLACE_DEFERRED }),
            ),
            _ => (None, None),
        };
        let target = PurchaseTarget {
            plan,
            product_id: offer.product_id.clone(),
            product_type: if plan == Plan::Lifetime { catalog::PRODUCT_TYPE_INAPP } else { catalog::PRODUCT_TYPE_SUBS },
            offer_token: offer.offer_token.clone(),
            replace,
            replacement_mode,
        };
        match self.backend.purchase(&target).await? {
            PurchaseOutcome::Purchased(item) => {
                if let (false, Some(token)) = (item.acknowledged, item.purchase_token.as_deref()) {
                    self.backend.acknowledge(token).await?;
                }
                if let Err(e) = kv_set(&self.db, KV_LAST_PLAN, &serde_json::to_string(&plan)?) {
                    eprintln!("[subly][license] cannot save last plan: {e}");
                }
                let answer = match self.backend.status().await {
                    Ok(a) if a.items().any(|i| i.product_id == item.product_id && !i.pending) => a,
                    // Store not caught up yet: trust the purchase we just got.
                    _ => {
                        let mut a = StoreAnswer::default();
                        if plan == Plan::Lifetime {
                            a.lifetime = Some(item);
                        } else {
                            a.subscription = Some(item);
                        }
                        a
                    }
                };
                Ok(self.settle(Some(&answer)))
            }
            PurchaseOutcome::Pending => Ok(self.apply(Entitlement { pending: true, ..current })),
            PurchaseOutcome::Cancelled => Ok(current),
        }
    }

    pub fn manage_subscription_url(&self) -> String {
        Store::current().manage_subscription_url()
    }

    async fn acknowledge_all(&self, answer: &StoreAnswer) {
        for item in answer.items().filter(|i| !i.pending && !i.acknowledged) {
            if let Some(token) = item.purchase_token.as_deref() {
                if let Err(e) = self.backend.acknowledge(token).await {
                    eprintln!("[subly][license] acknowledge failed: {e}");
                }
            }
        }
    }

    fn settle(&self, answer: Option<&StoreAnswer>) -> Entitlement {
        let last_plan = kv_get(&self.db, KV_LAST_PLAN).and_then(|raw| serde_json::from_str::<Plan>(&raw).ok());
        let next = resolve(answer, &self.entitlement(), last_plan, chrono::Utc::now().timestamp());
        self.apply(next)
    }

    /// The only place that changes the entitlement: cache, event, widgets.
    fn apply(&self, next: Entitlement) -> Entitlement {
        let prev = match self.state.write() {
            Ok(mut guard) => std::mem::replace(&mut *guard, next.clone()),
            Err(_) => return next,
        };
        if self.backend.is_store() {
            match serde_json::to_string(&next) {
                Ok(raw) => {
                    if let Err(e) = kv_set(&self.db, KV_ENTITLEMENT, &raw) {
                        eprintln!("[subly][license] cannot persist entitlement: {e}");
                    }
                }
                Err(e) => eprintln!("[subly][license] cannot encode entitlement: {e}"),
            }
        }
        if let Some(app) = &self.app {
            use tauri::Emitter;
            let _ = app.emit(EVENT_LICENSE_CHANGED, &next);
            #[cfg(any(target_os = "ios", target_os = "android"))]
            if prev.tier != next.tier {
                crate::widget_snapshot::export_widget_snapshot_from_app(app);
            }
        }
        let _ = prev;
        next
    }
}

fn kv_get(db: &Database, key: &str) -> Option<String> {
    let tx = db.begin_read().ok()?;
    let table = tx.open_table(crate::KV_TABLE).ok()?;
    let value = table.get(key).ok()??;
    Some(value.value().to_string())
}

fn kv_set(db: &Database, key: &str, value: &str) -> AppResult<()> {
    crate::state::run_write_transaction(db, |tx| crate::state::kv_set_in_tx(tx, key, value))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::backend::fake::FakeStore;
    use super::resolve::OwnedItem;
    use super::*;

    fn owned(product: &str, plan: Option<Plan>, acknowledged: bool) -> OwnedItem {
        OwnedItem {
            product_id: product.into(),
            purchase_token: Some(format!("tok-{product}")),
            plan,
            pending: false,
            acknowledged,
            auto_renewing: Some(plan != Some(Plan::Lifetime)),
            expires_at: None,
        }
    }

    fn offers() -> Vec<ProOffer> {
        [(Plan::Monthly, "subly_pro"), (Plan::Yearly, "subly_pro"), (Plan::Lifetime, "subly_pro_lifetime")]
            .into_iter()
            .map(|(plan, id)| ProOffer {
                plan,
                product_id: id.into(),
                formatted_price: "$1".into(),
                billing_period: None,
                trial_days: None,
                offer_token: Some(format!("offer-{plan:?}")),
            })
            .collect()
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        db: Arc<Database>,
        store: Arc<Mutex<FakeStore>>,
    }

    impl Fixture {
        fn new() -> Fixture {
            let (dir, db) = crate::test_support::temp_db().unwrap();
            let db = Arc::new(db);
            crate::state::run_write_transaction(&db, |tx| {
                let _ = tx.open_table(crate::KV_TABLE).map_err(AppError::from)?;
                Ok(())
            })
            .unwrap();
            let store = Arc::new(Mutex::new(FakeStore { offers: offers(), ..Default::default() }));
            Fixture { _dir: dir, db, store }
        }

        fn license(&self) -> License {
            License::new(Backend::Fake(self.store.clone()), self.db.clone(), None)
        }
    }

    fn block<F: std::future::Future>(f: F) -> F::Output {
        tauri::async_runtime::block_on(f)
    }

    #[test]
    fn not_store_build_is_always_pro() {
        let fx = Fixture::new();
        let lic = License::new(Backend::AlwaysPro, fx.db.clone(), None);
        assert!(lic.is_pro());
        assert_eq!(lic.entitlement().source, EntitlementSource::PaidPlatform);
        assert!(lic.require(Feature::CloudSync).is_ok());
        assert!(lic.require_subscription_slot(100).is_ok());
    }

    #[test]
    fn free_user_limits() {
        let fx = Fixture::new();
        let lic = fx.license();
        assert!(!lic.is_pro());
        assert!(lic.require_subscription_slot(FREE_SUBSCRIPTION_LIMIT - 1).is_ok());
        let err = lic.require_subscription_slot(FREE_SUBSCRIPTION_LIMIT).unwrap_err();
        assert_eq!(err.to_string(), "pro_required:unlimitedSubscriptions");
        assert_eq!(lic.require(Feature::AiInput).unwrap_err().to_string(), "pro_required:aiInput");
    }

    #[test]
    fn refresh_acknowledges_once_and_persists() {
        let fx = Fixture::new();
        fx.store.lock().unwrap().answer.subscription = Some(owned("subly_pro", None, false));
        let lic = fx.license();
        let e = block(lic.refresh()).unwrap();
        assert!(e.is_pro());
        assert_eq!(fx.store.lock().unwrap().acknowledged, vec!["tok-subly_pro".to_string()]);

        // Acknowledged now: a second refresh does not acknowledge again.
        fx.store.lock().unwrap().answer.subscription = Some(owned("subly_pro", None, true));
        block(lic.refresh()).unwrap();
        assert_eq!(fx.store.lock().unwrap().acknowledged.len(), 1);

        // Cache survives a restart.
        let reopened = fx.license();
        assert!(reopened.is_pro());
    }

    #[test]
    fn refresh_offline_keeps_cache_and_store_revocation_drops_it() {
        let fx = Fixture::new();
        fx.store.lock().unwrap().answer.lifetime = Some(owned("subly_pro_lifetime", Some(Plan::Lifetime), true));
        let lic = fx.license();
        assert!(block(lic.refresh()).unwrap().is_pro());

        fx.store.lock().unwrap().offline = true;
        let e = block(lic.refresh()).unwrap();
        assert!(e.is_pro());
        assert_eq!(e.source, EntitlementSource::CachedOffline);

        let mut s = fx.store.lock().unwrap();
        s.offline = false;
        s.answer = StoreAnswer::default();
        drop(s);
        assert!(!block(lic.refresh()).unwrap().is_pro());
    }

    #[test]
    fn purchase_outcomes() {
        let fx = Fixture::new();
        let lic = fx.license();

        // Cancelled: nothing changes, no error.
        assert!(!block(lic.purchase(Plan::Yearly)).unwrap().is_pro());

        // Error from the store surfaces.
        fx.store.lock().unwrap().next_purchase = Some(Err("network down".into()));
        assert_eq!(block(lic.purchase(Plan::Yearly)).unwrap_err().to_string(), "network down");

        // Pending: flagged, still Free.
        fx.store.lock().unwrap().next_purchase = Some(Ok(PurchaseOutcome::Pending));
        let e = block(lic.purchase(Plan::Yearly)).unwrap();
        assert!(!e.is_pro() && e.pending);

        // Purchased: acknowledged, Pro, plan remembered (Play does not report base plans).
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro", Some(Plan::Yearly), false))));
        let e = block(lic.purchase(Plan::Yearly)).unwrap();
        assert!(e.is_pro());
        assert_eq!(e.plan, Some(Plan::Yearly));
        assert!(!e.pending);
        let s = fx.store.lock().unwrap();
        assert_eq!(s.acknowledged, vec!["tok-subly_pro".to_string()]);
        let last = s.purchases.last().unwrap();
        assert_eq!(last.offer_token.as_deref(), Some("offer-Yearly"));
        assert_eq!(last.product_type, "subs");
        assert_eq!(last.replace, None);
    }

    #[test]
    fn plan_change_replaces_old_subscription() {
        let fx = Fixture::new();
        let lic = fx.license();
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro", Some(Plan::Monthly), true))));
        block(lic.purchase(Plan::Monthly)).unwrap();

        // Same plan again: no store call.
        let calls = fx.store.lock().unwrap().purchases.len();
        block(lic.purchase(Plan::Monthly)).unwrap();
        assert_eq!(fx.store.lock().unwrap().purchases.len(), calls);

        // Upgrade to yearly: replaces with proration.
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro", Some(Plan::Yearly), true))));
        let e = block(lic.purchase(Plan::Yearly)).unwrap();
        assert_eq!(e.plan, Some(Plan::Yearly));
        let s = fx.store.lock().unwrap();
        let t = s.purchases.last().unwrap();
        assert_eq!(t.replace.as_deref(), Some("subly_pro"));
        assert_eq!(t.replacement_mode, Some(REPLACE_WITH_TIME_PRORATION));
        drop(s);

        // Lifetime: plain in-app purchase, no replacement, wins over the subscription.
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro_lifetime", Some(Plan::Lifetime), false))));
        let e = block(lic.purchase(Plan::Lifetime)).unwrap();
        assert_eq!(e.plan, Some(Plan::Lifetime));
        let s = fx.store.lock().unwrap();
        let t = s.purchases.last().unwrap();
        assert_eq!((t.product_type, t.replace.clone()), ("inapp", None));
    }

    #[test]
    fn downgrade_to_monthly_is_deferred() {
        let fx = Fixture::new();
        let lic = fx.license();
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro", Some(Plan::Yearly), true))));
        block(lic.purchase(Plan::Yearly)).unwrap();
        fx.store.lock().unwrap().next_purchase =
            Some(Ok(PurchaseOutcome::Purchased(owned("subly_pro", Some(Plan::Monthly), true))));
        block(lic.purchase(Plan::Monthly)).unwrap();
        let s = fx.store.lock().unwrap();
        assert_eq!(s.purchases.last().unwrap().replacement_mode, Some(REPLACE_DEFERRED));
    }

    #[test]
    fn restore_reports_store_errors() {
        let fx = Fixture::new();
        fx.store.lock().unwrap().offline = true;
        let lic = fx.license();
        assert!(block(lic.restore()).is_err());
    }

    #[test]
    fn legacy_buyer_is_pro_forever_without_store_calls() {
        let fx = Fixture::new();
        fx.store.lock().unwrap().legacy = Some(true);
        let lic = fx.license();
        let e = block(lic.refresh()).unwrap();
        assert_eq!((e.tier, e.source, e.plan), (Tier::Pro, EntitlementSource::LegacyPurchase, Some(Plan::Lifetime)));

        // The store says nothing is owned and is offline: still Pro, no purchase sheet.
        let mut s = fx.store.lock().unwrap();
        s.legacy = None;
        s.offline = true;
        drop(s);
        assert!(block(lic.refresh()).unwrap().is_pro());
        assert!(block(lic.restore()).unwrap().is_pro());
        assert!(block(lic.purchase(Plan::Yearly)).unwrap().is_pro());
        assert!(fx.store.lock().unwrap().purchases.is_empty());

        // Survives a restart before any store call.
        assert_eq!(fx.license().entitlement().source, EntitlementSource::LegacyPurchase);
    }

    #[test]
    fn legacy_check_runs_until_answered_and_restore_rechecks() {
        let fx = Fixture::new();
        fx.store.lock().unwrap().offline = true;
        let lic = fx.license();
        assert!(!block(lic.refresh()).unwrap().is_pro());
        assert_eq!(kv_get(&fx.db, KV_LEGACY), None, "offline: not decided");

        let mut s = fx.store.lock().unwrap();
        s.offline = false;
        s.legacy = Some(false);
        drop(s);
        assert!(!block(lic.refresh()).unwrap().is_pro());
        assert_eq!(kv_get(&fx.db, KV_LEGACY).as_deref(), Some("no"));

        // Answered "no": refresh does not ask again; restore does (other account, sandbox install).
        fx.store.lock().unwrap().legacy = Some(true);
        assert!(!block(lic.refresh()).unwrap().is_pro());
        assert_eq!(block(lic.restore()).unwrap().source, EntitlementSource::LegacyPurchase);
    }

    #[test]
    fn android_prior_data_marker_is_decided_once() {
        let fx = Fixture::new();
        let lic = fx.license();
        lic.seed_legacy_from_prior_data(false);
        // Later launches of a fresh free install have data, but the answer stays.
        lic.seed_legacy_from_prior_data(true);
        assert!(!lic.is_pro());

        let fx = Fixture::new();
        let lic = fx.license();
        lic.seed_legacy_from_prior_data(true);
        assert_eq!(lic.entitlement().source, EntitlementSource::LegacyPurchase);
        assert_eq!(fx.license().entitlement().source, EntitlementSource::LegacyPurchase);
    }

    #[test]
    fn license_keys_are_outside_config_prefix() {
        // reset_app_data clears only `config:*`; the license must survive a data reset.
        assert!(!KV_ENTITLEMENT.starts_with("config:"));
        assert!(!KV_LAST_PLAN.starts_with("config:"));
        assert!(!KV_LEGACY.starts_with("config:"));
    }
}
