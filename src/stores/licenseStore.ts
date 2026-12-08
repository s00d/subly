import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";

import { setProRequiredHandler } from "@/services/commandClient";
import {
  getLicense,
  getManageSubscriptionUrl,
  getProOffers,
  purchasePro,
  refreshLicense,
  restorePurchases,
  type LicenseView,
  type ProFeature,
  type ProOffer,
  type ProPlan,
} from "@/services/licenseClient";

/** Store re-check when the app comes back to the foreground, at most this often. */
const FOREGROUND_REFRESH_MS = 10 * 60 * 1000;

/** Browser mock / missing backend: behave as the paid desktop build (everything unlocked). */
const UNLOCKED: LicenseView = {
  tier: "pro",
  source: "paidPlatform",
  plan: null,
  productId: null,
  autoRenewing: null,
  expiresAt: null,
  verifiedAt: null,
  pending: false,
  storeAvailable: false,
  freeSubscriptionLimit: 4,
};

/**
 * Subly Pro entitlement. The backend (`license::License`) owns the truth; this store mirrors it
 * from `license_*` replies and the `license-changed` event, and owns the paywall state.
 */
export const useLicenseStore = defineStore("license", () => {
  const view = ref<LicenseView>(UNLOCKED);
  const offers = ref<ProOffer[]>([]);
  const offersLoading = ref(false);
  /** `purchase:<plan>` / `restore` while a store call runs. */
  const busy = ref<string | null>(null);
  const paywallOpen = ref(false);
  /** Feature that triggered the paywall (null = opened from Settings). */
  const paywallFeature = ref<ProFeature | null>(null);
  /** Terms of Use / Privacy Policy shown in a modal (over the paywall when opened from it). */
  const legalDoc = ref<"terms" | "privacy" | null>(null);
  let lastRefresh = 0;
  let started = false;

  const isPro = computed(() => view.value.tier === "pro");
  /** Store build: purchases possible and Pro UI shown (desktop GitHub builds are always Pro). */
  const storeBuild = computed(() => view.value.source !== "paidPlatform" && view.value.storeAvailable);
  const freeLimit = computed(() => view.value.freeSubscriptionLimit);

  function apply(next: LicenseView | null | undefined) {
    if (next && typeof next === "object" && "tier" in next) view.value = next;
  }

  async function start() {
    if (started) return;
    started = true;
    setProRequiredHandler((feature) => openPaywall(feature as ProFeature));
    apply(await getLicense().catch(() => null));
    await listen<Omit<LicenseView, "storeAvailable" | "freeSubscriptionLimit">>("license-changed", (e) => {
      view.value = { ...view.value, ...e.payload };
    }).catch(() => {});
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden && storeBuild.value && Date.now() - lastRefresh > FOREGROUND_REFRESH_MS) void refresh();
    });
  }

  async function refresh() {
    lastRefresh = Date.now();
    apply(await refreshLicense().catch(() => null));
  }

  async function loadOffers() {
    if (offersLoading.value || !storeBuild.value) return;
    offersLoading.value = true;
    try {
      offers.value = (await getProOffers()) ?? [];
    } finally {
      offersLoading.value = false;
    }
  }

  function openPaywall(feature: ProFeature | null = null) {
    if (!storeBuild.value) return;
    paywallFeature.value = feature;
    paywallOpen.value = true;
    void loadOffers().catch(() => {});
  }

  function closePaywall() {
    paywallOpen.value = false;
  }

  /** Returns the new view; throws store errors (cancel is not an error: tier just stays free). */
  async function purchase(plan: ProPlan) {
    busy.value = `purchase:${plan}`;
    try {
      apply(await purchasePro(plan));
      if (isPro.value) paywallOpen.value = false;
      return view.value;
    } finally {
      busy.value = null;
    }
  }

  async function restore() {
    busy.value = "restore";
    try {
      apply(await restorePurchases());
      if (isPro.value) paywallOpen.value = false;
      return view.value;
    } finally {
      busy.value = null;
    }
  }

  async function manageSubscription() {
    await openUrl(await getManageSubscriptionUrl());
  }

  /** True when the feature is usable; otherwise opens the paywall. */
  function guard(feature: ProFeature): boolean {
    if (isPro.value) return true;
    openPaywall(feature);
    return false;
  }

  return {
    view,
    offers,
    offersLoading,
    busy,
    paywallOpen,
    paywallFeature,
    legalDoc,
    isPro,
    storeBuild,
    freeLimit,
    start,
    refresh,
    loadOffers,
    openPaywall,
    closePaywall,
    purchase,
    restore,
    manageSubscription,
    guard,
  };
});
