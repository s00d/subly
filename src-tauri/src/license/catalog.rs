#![cfg_attr(not(store_iap), allow(dead_code))]


//! Store product ids for Subly Pro. One place maps plans to store ids for both stores.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Plan {
    Monthly,
    Yearly,
    Lifetime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    /// Google Play: one subscription product with base plans `monthly` / `yearly`.
    Play,
    /// App Store: a subscription group with two products.
    AppStore,
}

pub const PLAY_LIFETIME_ID: &str = "subly_pro_lifetime";
pub const PLAY_SUBSCRIPTION_ID: &str = "subly_pro";
pub const PLAY_BASE_MONTHLY: &str = "monthly";
pub const PLAY_BASE_YEARLY: &str = "yearly";
// App Store product ids are unique per developer account; `subly_pro_*` belong to an unreleased app.
pub const APPLE_LIFETIME_ID: &str = "com.s00d.subly.pro.lifetime";
pub const APPLE_MONTHLY_ID: &str = "com.s00d.subly.pro.monthly";
pub const APPLE_YEARLY_ID: &str = "com.s00d.subly.pro.yearly";

pub const PRODUCT_TYPE_SUBS: &str = "subs";
pub const PRODUCT_TYPE_INAPP: &str = "inapp";

impl Store {
    /// Store this build sells through (only meaningful in `store_iap` builds).
    pub fn current() -> Store {
        if cfg!(target_os = "android") {
            Store::Play
        } else {
            Store::AppStore
        }
    }

    pub fn lifetime_product_id(self) -> &'static str {
        match self {
            Store::Play => PLAY_LIFETIME_ID,
            Store::AppStore => APPLE_LIFETIME_ID,
        }
    }

    pub fn subscription_product_ids(self) -> &'static [&'static str] {
        match self {
            Store::Play => &[PLAY_SUBSCRIPTION_ID],
            Store::AppStore => &[APPLE_MONTHLY_ID, APPLE_YEARLY_ID],
        }
    }

    /// Plan of an owned subscription product. Play does not say which base plan is active, so it is `None` there.
    pub fn plan_of_subscription_product(self, product_id: &str) -> Option<Plan> {
        match (self, product_id) {
            (Store::AppStore, APPLE_MONTHLY_ID) => Some(Plan::Monthly),
            (Store::AppStore, APPLE_YEARLY_ID) => Some(Plan::Yearly),
            _ => None,
        }
    }

    /// Store page where the user cancels or changes a subscription.
    pub fn manage_subscription_url(self) -> String {
        match self {
            Store::Play => format!(
                "https://play.google.com/store/account/subscriptions?sku={PLAY_SUBSCRIPTION_ID}&package=com.s00d.subly"
            ),
            Store::AppStore => "https://apps.apple.com/account/subscriptions".to_string(),
        }
    }
}

/// Play base plan id for a subscription plan.
pub fn play_base_plan(plan: Plan) -> Option<&'static str> {
    match plan {
        Plan::Monthly => Some(PLAY_BASE_MONTHLY),
        Plan::Yearly => Some(PLAY_BASE_YEARLY),
        Plan::Lifetime => None,
    }
}

/// Days in an ISO-8601 period such as `P7D`, `P1W`, `P1M` (month = 30, year = 365).
pub fn iso_period_days(period: &str) -> Option<u32> {
    let body = period.strip_prefix('P')?;
    let mut days = 0u32;
    let mut num = String::new();
    for ch in body.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
            continue;
        }
        let n: u32 = num.parse().ok()?;
        num.clear();
        days += match ch {
            'D' => n,
            'W' => n * 7,
            'M' => n * 30,
            'Y' => n * 365,
            _ => return None,
        };
    }
    if num.is_empty() && days > 0 {
        Some(days)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_ids_per_store() {
        assert_eq!(Store::Play.subscription_product_ids(), &["subly_pro"]);
        assert_eq!(
            Store::AppStore.subscription_product_ids(),
            &["com.s00d.subly.pro.monthly", "com.s00d.subly.pro.yearly"]
        );
        assert_eq!(Store::AppStore.plan_of_subscription_product("com.s00d.subly.pro.monthly"), Some(Plan::Monthly));
        assert_eq!(Store::Play.lifetime_product_id(), "subly_pro_lifetime");
        assert_eq!(Store::AppStore.lifetime_product_id(), "com.s00d.subly.pro.lifetime");
        assert_eq!(Store::Play.plan_of_subscription_product("subly_pro"), None);
    }

    #[test]
    fn iso_periods() {
        assert_eq!(iso_period_days("P7D"), Some(7));
        assert_eq!(iso_period_days("P1W"), Some(7));
        assert_eq!(iso_period_days("P1M"), Some(30));
        assert_eq!(iso_period_days("P1Y"), Some(365));
        assert_eq!(iso_period_days("P"), None);
        assert_eq!(iso_period_days("7D"), None);
        assert_eq!(iso_period_days("P3"), None);
    }
}
