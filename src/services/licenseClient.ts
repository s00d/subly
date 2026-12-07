import { callCommand } from "@/services/commandClient";

export type ProPlan = "monthly" | "yearly" | "lifetime";
export type ProTier = "free" | "pro";
export type EntitlementSource = "paidPlatform" | "store" | "cachedOffline" | "legacyPurchase" | "none";
export type ProFeature = "unlimitedSubscriptions" | "cloudSync" | "aiInput" | "telegram" | "widgets";

/** `license_*` IPC view of the Subly Pro entitlement (Rust `license::commands::LicenseView`). */
export type LicenseView = {
  tier: ProTier;
  source: EntitlementSource;
  plan: ProPlan | null;
  productId: string | null;
  autoRenewing: boolean | null;
  /** Unix seconds; StoreKit only. */
  expiresAt: number | null;
  verifiedAt: number | null;
  pending: boolean;
  storeAvailable: boolean;
  freeSubscriptionLimit: number;
};

export type ProOffer = {
  plan: ProPlan;
  productId: string;
  formattedPrice: string;
  /** ISO-8601 (`P1M`, `P1Y`); null for lifetime. */
  billingPeriod: string | null;
  trialDays: number | null;
};

export const getLicense = () => callCommand<LicenseView>("license_get");
export const refreshLicense = () => callCommand<LicenseView>("license_refresh");
export const restorePurchases = () => callCommand<LicenseView>("license_restore");
export const getProOffers = () => callCommand<ProOffer[]>("license_products");
export const purchasePro = (plan: ProPlan) => callCommand<LicenseView>("license_purchase", { plan });
export const getManageSubscriptionUrl = () => callCommand<string>("license_manage_subscription_url");
