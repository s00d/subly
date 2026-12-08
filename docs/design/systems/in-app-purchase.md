# In-app purchase (Subly Pro)

Status: design, not implemented.

## Goal

Google Play: Subly becomes a free app. **Subly Pro** is sold inside it as a monthly or yearly subscription, or as a one-time lifetime purchase.

App Store (iOS, macOS): the same app `com.s00d.subly` (widget `com.s00d.subly.widget`) becomes free with StoreKit purchases. People who bought it while it was paid keep Pro forever (see Flows, paid-app buyers).

GitHub desktop builds (dmg, exe, deb, AppImage) stay fully unlocked.

## Decisions

| Topic | Decision |
|---|---|
| Plugin | [`tauri-plugin-iap`](https://github.com/Choochmeque/tauri-plugin-iap) `=0.10.0-rc.10` (MIT; Play Billing 9, StoreKit 2). Pin the exact version because it is a release candidate. |
| Where it is compiled | Always on Android and iOS. On macOS only with the Cargo feature `store-iap` (the Mac App Store build passes `--features store-iap`; GitHub desktop builds stay always-Pro). `build.rs` sets `cfg(store_iap)`. The minimums already fit: macOS 16.0, iOS ≥ 15. |
| Tauri | Bump `tauri` 2.11.1 → 2.12.x (the plugin needs ≥ 2.12.1). Keep `@tauri-apps/cli` and `@tauri-apps/api` in step. |
| Verification | Local, no server, as the app is local-first. The store is the source of truth on every launch and resume. The cache is used only while offline, within the limits below. |
| Sideloaded Android APK | Same code. Without Google Play the purchase is unavailable and the app stays Free. |

## Products

Google Play IDs:

| ID | Store type | Plans | Price (base, USD) |
|---|---|---|---|
| `subly_pro` | subscription (`subs`) | base plans `monthly` and `yearly`. Offer `trial7` on `yearly`: 7-day free trial, new subscribers only. | $0.99 / month, $6.99 / year |
| `subly_pro_lifetime` | one-time (`inapp`), non-consumable | — | $14.99 |

- Prices per country follow the existing tier approach (~70% / ~50% / ~30% of USD by purchasing power). Set them in the Console. The app shows the localized `formattedPrice` from the store and never hard-codes a price.
- App Store mapping (iOS, and macOS with `store-iap`): an auto-renewable subscription group "Subly Pro" with `com.s00d.subly.pro.monthly` and `com.s00d.subly.pro.yearly` (7-day free trial as an introductory offer), plus the non-consumable `com.s00d.subly.pro.lifetime`. App Store product IDs are unique per developer account, and `subly_pro_*` were taken by an unreleased app. `catalog.rs` keeps the per-store ID mapping in one place.

## Free vs Pro

| Feature | Free | Pro |
|---|---|---|
| Active subscriptions | up to **4** | unlimited |
| Expenses, calendar, dashboard, rates, notifications, categories, tags, household | ✓ | ✓ |
| Export / import / local backup | ✓ | ✓ (never lock the user out of their own data) |
| Cloud sync (iCloud, Google Drive, Dropbox, WebDAV) | — | ✓ |
| AI smart input | — | ✓ |
| Telegram notifications | — | ✓ |
| Home-screen widgets | shows "Subly Pro" card | full upcoming list |

Rules:
- **Existing data is never hidden or deleted.** A Free user over 4 subscriptions (after an expired subscription, a refund, an import or a sync pull) keeps all of them visible and editable. Only adding a new one is blocked.
- When Pro ends, sync stops (it does not delete anything remote), AI and Telegram sends stop, and the widgets switch to the Pro card. Settings stay saved, so everything resumes when Pro returns.

## Architecture

### State owner: `License` (Rust, new module `src-tauri/src/license/`)

The entitlement has one owner: the managed `License`. Others read it through `app.state::<License>()`. It lives outside `AppStateInner`, so it is never synced, exported or reset with user data.

```
src-tauri/src/license/
  mod.rs        License (owner), Tier, Entitlement, Feature, Plan, constants
  catalog.rs    ProductCatalog: product ids per store, plan ↔ (product id, base plan id)
  backend.rs    trait StoreBackend; PluginBackend (tauri-plugin-iap); AlwaysPro
  resolve.rs    pure fn resolve(store_answer, cache, now) -> Entitlement (all rules, no I/O)
  commands.rs   license_get, license_products, license_purchase, license_restore,
                license_refresh, license_manage_subscription
```

Core types:

```rust
pub enum Tier { Free, Pro }

pub enum Plan { Monthly, Yearly, Lifetime }

pub enum EntitlementSource {
    PaidPlatform,   // paid App Store app / GitHub desktop builds: always Pro
    Store,          // verified by the store just now
    CachedOffline,  // last verified answer, store unreachable
    None,
}

pub struct Entitlement {
    pub tier: Tier,
    pub source: EntitlementSource,
    pub plan: Option<Plan>,
    pub product_id: Option<String>,
    pub purchase_token: Option<String>,
    pub auto_renewing: Option<bool>,   // subscriptions
    pub expires_at: Option<i64>,       // StoreKit gives it; Play Billing does not (None)
    pub verified_at: Option<i64>,      // unix seconds of the last successful store check
    pub pending: bool,                 // purchase waiting for payment (Play PENDING)
}

pub enum Feature { UnlimitedSubscriptions, CloudSync, AiInput, Telegram, Widgets }

pub const FREE_SUBSCRIPTION_LIMIT: usize = 4;
/// Offline grace for a cached *subscription* (lifetime never expires).
pub const OFFLINE_SUBSCRIPTION_GRACE_SECS: i64 = 7 * 24 * 3600;
```

`License` holds `RwLock<Entitlement>` (private to the owner) and `Box<dyn StoreBackend>`:

```rust
impl License {
    pub fn tier(&self) -> Tier;
    pub fn entitlement(&self) -> Entitlement;
    pub fn require(&self, f: Feature) -> AppResult<()>;              // Err(AppError::ProRequired(f))
    pub async fn refresh(&self, app: &AppHandle) -> AppResult<Entitlement>;
    pub async fn purchase(&self, app: &AppHandle, plan: Plan) -> AppResult<Entitlement>;
    pub async fn restore(&self, app: &AppHandle) -> AppResult<Entitlement>;
    pub async fn products(&self, app: &AppHandle) -> AppResult<Vec<ProOffer>>;
}
```

Every change goes through one private `apply(new)`. It persists the cache, emits `license-changed`, and re-exports the widget snapshot when the tier changed.

### Store backend (the testing seam)

```rust
#[async_trait]
pub trait StoreBackend: Send + Sync {
    /// Active subscription (if any) and lifetime ownership in one answer.
    async fn status(&self) -> AppResult<StoreAnswer>;
    async fn purchase(&self, offer: &PurchaseTarget) -> AppResult<PurchaseOutcome>;
    async fn restore(&self) -> AppResult<StoreAnswer>;
    async fn acknowledge(&self, token: &str) -> AppResult<()>;
    async fn products(&self) -> AppResult<Vec<ProOffer>>;
}

pub struct StoreAnswer { pub lifetime: Option<OwnedItem>, pub subscription: Option<OwnedItem> }
pub enum PurchaseOutcome { Purchased(OwnedItem), Pending(OwnedItem), Cancelled }
pub struct PurchaseTarget { pub product_id: String, pub product_type: &'static str, pub offer_token: Option<String>,
                            pub replace: Option<String> /* old subscription product id */ }
pub struct ProOffer { pub plan: Plan, pub formatted_price: String, pub billing_period: Option<String>,
                      pub trial_days: Option<u32>, pub offer_token: Option<String> }
```

- `PluginBackend` (Android and iOS always; macOS with `store-iap`) wraps `app.iap()`:
  - `status` = `get_product_status(subly_pro, "subs")` plus `get_product_status(subly_pro_lifetime, "inapp")`;
  - `restore` = `restore_purchases("subs")` plus `("inapp")`;
  - `products` = `get_products` for both types. It maps `subscriptionOfferDetails` (`basePlanId`, `offerId`, `pricingPhases`) to `ProOffer`: monthly, yearly, the yearly trial, and lifetime.
  - `acknowledge` = `acknowledge_purchase`. It is a no-op on StoreKit.
- `AlwaysPro`: paid App Store app and GitHub desktop builds.
- `FakeBackend` (tests): scripted answers.

### Resolution rules (`resolve.rs`, pure function)

1. Store answered with a lifetime purchase owned → Pro, plan Lifetime (this wins over a subscription).
2. Store answered with an active subscription → Pro, plan Monthly/Yearly. The plan comes from the cached purchase target or the StoreKit product id. Play gives only the product id, so the last purchased base plan is cached.
3. Store answered with only `pending` → Free, `pending = true`.
4. Store answered with nothing owned → Free (expired, refunded, revoked).
5. Store unreachable:
   - cached Lifetime → Pro;
   - cached subscription → Pro while `now < (expires_at or verified_at + OFFLINE_SUBSCRIPTION_GRACE_SECS)`, then Free;
   - otherwise Free.

Known ceiling: without a server, a rooted device can edit the cache. The upgrade path is server-side verification of the purchase token through the Play Developer API or App Store Server API.

### Persistence

- Redb KV key `license:entitlement` (JSON) plus `license:last_plan` and `license:legacy`, written with the existing `kv_set_in_tx`.
- Excluded from sync payloads, export/backup and `reset_app_data`. Check the builders and add a test.

### Flows

**Startup.** `setup` loads the cache, so the UI and widgets start with the right tier. After `app_ready`, a background `refresh` runs `status()`. Any owned item that is not acknowledged gets `acknowledge` (Play auto-refunds after 3 days without one). Then `resolve` and `apply`.

**Resume.** The frontend calls `license_refresh` on `visibilitychange` → visible, throttled to once every 10 minutes. This catches expiry, renewal, a pending payment that cleared, and promo codes redeemed in Play.

**Purchase(plan).**
- `products()` gives the offer.
- Monthly: base plan `monthly`. Yearly: offer `trial7` when the user is eligible (the store lists it), otherwise base plan `yearly`. Lifetime: the `inapp` product.
- Outcome:
  - `Purchased`: acknowledge, remember the plan, `apply(Pro)`.
  - `Pending`: `apply(pending)`, and the UI says "waiting for payment".
  - `Cancelled`: no change, no error.
  - Error: the existing toast.

**Change plan.**
- Monthly ↔ Yearly: `purchase` with `replace = old product`. Play uses `WITH_TIME_PRORATION` for an upgrade and `DEFERRED` for a downgrade. StoreKit handles it inside the subscription group.
- Subscription → Lifetime: buy Lifetime, then show "Cancel your subscription in Google Play" with the Manage button. A store cannot cancel a subscription from the app.

**Restore.** `restore()`, then the same handling as Purchase.

**Manage subscription.** `license_manage_subscription` opens the store page with the existing opener plugin:
- Play: `https://play.google.com/store/account/subscriptions?sku=subly_pro&package=com.s00d.subly`;
- Apple: `https://apps.apple.com/account/subscriptions`.

**Paid-app buyers (`legacy.rs`).** The app was paid before 1.1.0; those buyers keep Pro forever (`EntitlementSource::LegacyPurchase`, plan Lifetime). The check runs once and its answer is stored in `license:legacy` (`yes` / `no`, outside `config:*`):
- iOS: `AppTransaction.originalAppVersion` (a build number; `< 10012` = paid) through the Swift `@_cdecl` function `subly_original_app_version` in `ios-apple/widget_reload.swift`. Outside production (TestFlight, App Review) it answers `sandbox` = not a buyer, so testers can buy.
- macOS (App Store build): receipt `Contents/_MASReceipt/receipt`, attribute 19 (marketing version; `< 1.1.0` = paid). A non-`Production` environment (attribute 0) = not a buyer.
- Android: no store API. Data from an earlier version (`config:settings` existed before this launch) on the first launch of a free version = buyer. Reinstalling loses it.
- A store error leaves the check open: `refresh` retries it. Answered `no`: `refresh` does not ask again, `restore` does.
- A buyer never calls the store again: `refresh`, `restore` and `purchase` return the legacy entitlement.

### Enforcement (backend is the source of truth)

| Feature | Gate point |
|---|---|
| UnlimitedSubscriptions | `subscriptions_insert`, and `subscriptions_upsert` with a new id: active count ≥ 4 → `ProRequired`. Edits and deletes are never blocked. |
| CloudSync | `sync_enable_provider`, `sync_now`, `sync_push_local`, `sync_force_push_local`, `sync_pull_remote`, and the background sync loop. `check_remote` runs on every window focus, so it is not refused: without Pro the provider is cleared and it answers "no update". |
| AiInput | `ai_smart_input`, `ai_test_connection` |
| Telegram | The Telegram send path in `commands/notifications.rs`: skip the send when Free. |
| Widgets | `WidgetSnapshot` gets `locked: bool` (`#[serde(default)]`, so old readers keep working). When Free: `locked = true`, `items = []`. The Android Glance widget (`UpcomingPaymentsWidget.kt`) shows a "Subly Pro" card that opens the app. The iOS widget shows the same state through its error view (`widget_pro_locked`). |

`AppError::ProRequired(Feature)` serializes as `{ code: "pro_required", feature }`.

### Frontend

Reuse existing parts. No new tabs.

- `src/services/licenseClient.ts`: `getLicense`, `getProducts`, `purchase(plan)`, `restore`, `refresh`, `manageSubscription`.
- `src/stores/licenseStore.ts` (Pinia): `entitlement`, `isPro`, `offers`, `busy`, `paywallFeature`, `openPaywall(feature)`. Listens to `license-changed`.
- `src/components/settings/ProSection.vue`, the first card in the existing **Appearance** tab:
  - Free: the plan picker (monthly / yearly with trial badge / lifetime) plus Restore.
  - Pro: plan, renewal state, Manage subscription, "Upgrade to yearly/lifetime".
  - Hidden for `PaidPlatform`.
- Paywall: the existing `Modal.vue` with the feature list, the same plan picker (a shared `ProPlanPicker.vue`, used by both), Buy, Restore, and the store's subscription terms text (required by both stores).
- `commandClient.ts`: a `pro_required` error opens the paywall for that feature.
- Terms of Use and Privacy Policy (App Store guideline 3.1.2): the paywall and the Pro card link to them; `LegalModal.vue` renders the repo's `TERMS.md` / `PRIVACY.md` in a modal over the paywall (`licenseStore.legalDoc`). The landing site serves the same files at `/terms` and `/privacy`.
- Lock badges on the AI, Cloud Sync and Telegram settings sections. A "N of 4 free" hint on the Subscriptions page header for Free users.
- i18n: new `pro_*` keys in all 12 locales. The Android widget strings are in `res/values*/strings.xml`.

## Store setup (owner confirms each)

Google Play:
1. Monetize → Subscriptions: create `subly_pro`, base plans `monthly` and `yearly`, offer `trial7` on yearly, prices + country tiers, activate.
2. Monetize → In-app products: create `subly_pro_lifetime`, price + tiers, activate.
3. App pricing: **Paid → Free. This cannot be undone.** Do it only together with the release that contains the purchase.
4. License testing: add tester accounts (test purchases, accelerated renewals).
5. Data safety: re-check "Purchase history" (handled by Google Play).
6. Closed test round 2 (AppTesters): upload the build to Alpha. It installs for free, so no promo codes are needed.

App Store, for the app `com.s00d.subly`: the subscription group plus the non-consumable, the In-App Purchase capability, and the review notes.

## Tests

- `resolve.rs`: a table test over all rules above (lifetime wins; pending; nothing owned; offline lifetime; offline subscription inside and after the grace, and with StoreKit `expires_at`).
- `License` with `FakeBackend`:
  - acknowledge happens once per token;
  - purchase outcomes (purchased / pending / cancelled / error);
  - plan change passes `replace`;
  - the `apply` side effects (event, cache, widget re-export on a tier change).
- Gates: `subscriptions_insert` → `ProRequired` at 4; edits still work over the limit; sync, AI and Telegram are refused or skipped when Free.
- The sync payload, export and reset do not contain `license:*`.
- Widget contract: `pnpm test:android-widget` and `pnpm test:ios-widget` cover `locked` (old snapshots without the field still parse).
- Device, with a signed Alpha build and a license-tester account:
  - buy monthly → upgrade to yearly → buy lifetime;
  - restore after reinstall;
  - let a test subscription expire (accelerated renewals) → Free after resume;
  - refund in the Console → Free;
  - widget switches between the Pro card and the list.

## Implementation order

1. Bump Tauri; add the plugin (Android and iOS always, macOS behind `store-iap`); create the `license` module with `catalog`, `resolve`, `AlwaysPro`, `FakeBackend`, and the unit tests.
2. `PluginBackend`, the commands, startup and resume refresh, persistence plus exclusions.
3. Gates in subscriptions, sync, AI and Telegram; the widget `locked` field in Rust, the Glance widget and the iOS widget; `ProRequired`.
4. Frontend: client, store, `ProPlanPicker`, `ProSection`, paywall, locks, i18n.
5. Play Console: the subscription with its base plans and trial, the lifetime product, license testers; then a signed Alpha build and the device test list above.
6. Release 1.1.0: switch the app to Free (owner confirms), upload to Alpha, start AppTesters round 2.
