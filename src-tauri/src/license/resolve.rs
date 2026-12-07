//! Pure entitlement rules: store answer + cache + clock → entitlement. No I/O.

use super::catalog::Plan;
use super::{Entitlement, EntitlementSource, Tier};

/// Offline grace for a cached subscription without a store expiry (Play gives none).
pub const OFFLINE_SUBSCRIPTION_GRACE_SECS: i64 = 7 * 24 * 3600;

/// One owned store item, as the store reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnedItem {
    pub product_id: String,
    pub purchase_token: Option<String>,
    /// Known plan (App Store product ids, lifetime); Play subscriptions are `None`.
    pub plan: Option<Plan>,
    pub pending: bool,
    pub acknowledged: bool,
    pub auto_renewing: Option<bool>,
    /// Unix seconds (StoreKit); `None` on Play.
    pub expires_at: Option<i64>,
}

/// What the store says the user owns right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoreAnswer {
    pub lifetime: Option<OwnedItem>,
    pub subscription: Option<OwnedItem>,
}

impl StoreAnswer {
    pub fn items(&self) -> impl Iterator<Item = &OwnedItem> {
        self.lifetime.iter().chain(self.subscription.iter())
    }
}

/// `answer = None` means the store could not be reached.
/// `last_plan` is the plan of the last purchase made on this device (Play does not report the base plan).
pub fn resolve(answer: Option<&StoreAnswer>, cached: &Entitlement, last_plan: Option<Plan>, now: i64) -> Entitlement {
    let Some(answer) = answer else {
        return offline(cached, now);
    };

    if let Some(item) = answer.lifetime.as_ref().filter(|i| !i.pending) {
        return pro(item, Some(Plan::Lifetime), now);
    }
    if let Some(item) = answer.subscription.as_ref().filter(|i| !i.pending) {
        let plan = item
            .plan
            .or(last_plan.filter(|p| *p != Plan::Lifetime))
            .or(cached.plan.filter(|p| *p != Plan::Lifetime));
        return pro(item, plan, now);
    }
    Entitlement {
        tier: Tier::Free,
        source: EntitlementSource::Store,
        pending: answer.items().any(|i| i.pending),
        verified_at: Some(now),
        ..Entitlement::free()
    }
}

fn pro(item: &OwnedItem, plan: Option<Plan>, now: i64) -> Entitlement {
    Entitlement {
        tier: Tier::Pro,
        source: EntitlementSource::Store,
        plan,
        product_id: Some(item.product_id.clone()),
        purchase_token: item.purchase_token.clone(),
        auto_renewing: item.auto_renewing,
        expires_at: item.expires_at,
        verified_at: Some(now),
        pending: false,
    }
}

fn offline(cached: &Entitlement, now: i64) -> Entitlement {
    if cached.tier != Tier::Pro {
        return Entitlement { source: EntitlementSource::None, ..cached.clone() };
    }
    if cached.plan == Some(Plan::Lifetime) {
        return Entitlement { source: EntitlementSource::CachedOffline, ..cached.clone() };
    }
    let until = cached
        .expires_at
        .or_else(|| cached.verified_at.map(|v| v + OFFLINE_SUBSCRIPTION_GRACE_SECS))
        .unwrap_or(i64::MIN);
    if now < until {
        Entitlement { source: EntitlementSource::CachedOffline, ..cached.clone() }
    } else {
        Entitlement { verified_at: cached.verified_at, ..Entitlement::free() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn item(product: &str, plan: Option<Plan>) -> OwnedItem {
        OwnedItem {
            product_id: product.into(),
            purchase_token: Some(format!("tok-{product}")),
            plan,
            pending: false,
            acknowledged: true,
            auto_renewing: Some(true),
            expires_at: None,
        }
    }

    fn cached_pro(plan: Plan, verified_at: i64, expires_at: Option<i64>) -> Entitlement {
        Entitlement {
            tier: Tier::Pro,
            source: EntitlementSource::Store,
            plan: Some(plan),
            verified_at: Some(verified_at),
            expires_at,
            ..Entitlement::free()
        }
    }

    #[test]
    fn lifetime_wins_over_subscription() {
        let a = StoreAnswer {
            lifetime: Some(item("subly_pro_lifetime", Some(Plan::Lifetime))),
            subscription: Some(item("subly_pro", None)),
        };
        let e = resolve(Some(&a), &Entitlement::free(), Some(Plan::Yearly), NOW);
        assert_eq!(e.tier, Tier::Pro);
        assert_eq!(e.plan, Some(Plan::Lifetime));
        assert_eq!(e.source, EntitlementSource::Store);
        assert_eq!(e.verified_at, Some(NOW));
    }

    #[test]
    fn play_subscription_takes_plan_from_last_purchase_then_cache() {
        let a = StoreAnswer { subscription: Some(item("subly_pro", None)), ..Default::default() };
        let e = resolve(Some(&a), &Entitlement::free(), Some(Plan::Yearly), NOW);
        assert_eq!((e.tier, e.plan), (Tier::Pro, Some(Plan::Yearly)));

        let cached = cached_pro(Plan::Monthly, NOW - 10, None);
        let e = resolve(Some(&a), &cached, None, NOW);
        assert_eq!(e.plan, Some(Plan::Monthly));

        let e = resolve(Some(&a), &Entitlement::free(), None, NOW);
        assert_eq!((e.tier, e.plan), (Tier::Pro, None));
    }

    #[test]
    fn app_store_subscription_plan_comes_from_product() {
        let mut i = item("subly_pro_monthly", Some(Plan::Monthly));
        i.expires_at = Some(NOW + 100);
        let a = StoreAnswer { subscription: Some(i), ..Default::default() };
        let e = resolve(Some(&a), &Entitlement::free(), Some(Plan::Yearly), NOW);
        assert_eq!(e.plan, Some(Plan::Monthly));
        assert_eq!(e.expires_at, Some(NOW + 100));
    }

    #[test]
    fn pending_only_is_free_and_flagged() {
        let mut i = item("subly_pro_lifetime", Some(Plan::Lifetime));
        i.pending = true;
        let a = StoreAnswer { lifetime: Some(i), ..Default::default() };
        let e = resolve(Some(&a), &Entitlement::free(), None, NOW);
        assert_eq!(e.tier, Tier::Free);
        assert!(e.pending);
    }

    #[test]
    fn nothing_owned_drops_cached_pro() {
        let cached = cached_pro(Plan::Lifetime, NOW - 10, None);
        let e = resolve(Some(&StoreAnswer::default()), &cached, None, NOW);
        assert_eq!(e.tier, Tier::Free);
        assert_eq!(e.source, EntitlementSource::Store);
        assert!(!e.pending);
    }

    #[test]
    fn offline_lifetime_stays_pro_forever() {
        let cached = cached_pro(Plan::Lifetime, NOW - 10 * 365 * 86400, None);
        let e = resolve(None, &cached, None, NOW);
        assert_eq!(e.tier, Tier::Pro);
        assert_eq!(e.source, EntitlementSource::CachedOffline);
    }

    #[test]
    fn offline_subscription_grace_window() {
        let inside = cached_pro(Plan::Monthly, NOW - OFFLINE_SUBSCRIPTION_GRACE_SECS + 1, None);
        assert_eq!(resolve(None, &inside, None, NOW).tier, Tier::Pro);

        let after = cached_pro(Plan::Monthly, NOW - OFFLINE_SUBSCRIPTION_GRACE_SECS, None);
        let e = resolve(None, &after, None, NOW);
        assert_eq!(e.tier, Tier::Free);
        assert_eq!(e.source, EntitlementSource::None);
    }

    #[test]
    fn offline_subscription_uses_store_expiry_when_known() {
        let valid = cached_pro(Plan::Yearly, NOW - 30 * 86400, Some(NOW + 1));
        assert_eq!(resolve(None, &valid, None, NOW).tier, Tier::Pro);
        let expired = cached_pro(Plan::Yearly, NOW - 1, Some(NOW));
        assert_eq!(resolve(None, &expired, None, NOW).tier, Tier::Free);
    }

    #[test]
    fn offline_free_stays_free() {
        let e = resolve(None, &Entitlement::free(), None, NOW);
        assert_eq!(e.tier, Tier::Free);
    }
}
