<script setup lang="ts">
import { computed } from "vue";
import { storeToRefs } from "pinia";
import { useI18n } from "vue-i18n";
import { Check, Crown } from "@lucide/vue";
import Modal from "@/components/ui/Modal.vue";
import { button } from "@/lib/tv";
import { useToast } from "@/composables/useToast";
import { useLicenseStore } from "@/stores/licenseStore";
import type { ProOffer, ProPlan } from "@/services/licenseClient";
import { formatErrorForToast } from "@/utils/formatError";

const { t } = useI18n();
const { toast } = useToast();
const license = useLicenseStore();
const { view, offers, offersLoading, busy, paywallOpen, paywallFeature, legalDoc, isPro } = storeToRefs(license);

const FEATURES = ["unlimitedSubscriptions", "cloudSync", "aiInput", "telegram", "widgets"] as const;
const PLAN_ORDER: ProPlan[] = ["yearly", "monthly", "lifetime"];

const sortedOffers = computed(() =>
  [...offers.value].sort((a, b) => PLAN_ORDER.indexOf(a.plan) - PLAN_ORDER.indexOf(b.plan)),
);

function periodLabel(o: ProOffer): string {
  if (o.plan === "lifetime") return t("pro_period_lifetime");
  return o.plan === "yearly" ? t("pro_period_year") : t("pro_period_month");
}

function isCurrent(o: ProOffer): boolean {
  return isPro.value && view.value.plan === o.plan;
}

async function buy(plan: ProPlan) {
  try {
    const next = await license.purchase(plan);
    if (next.tier === "pro") toast(t("pro_purchase_done"), "success");
    else if (next.pending) toast(t("pro_purchase_pending"), "info");
  } catch (e) {
    toast(formatErrorForToast(e, t), "error");
  }
}

async function restore() {
  try {
    const next = await license.restore();
    toast(next.tier === "pro" ? t("pro_restore_done") : t("pro_restore_nothing"), next.tier === "pro" ? "success" : "info");
  } catch (e) {
    toast(formatErrorForToast(e, t), "error");
  }
}
</script>

<template>
  <Modal :show="paywallOpen" :title="t('pro_title')" max-width="28rem" @close="license.closePaywall()">
    <div class="flex flex-col gap-4">
      <p v-if="paywallFeature" class="text-sm text-text-primary font-medium">
        {{ t(`pro_reason_${paywallFeature}`, { limit: view.freeSubscriptionLimit }) }}
      </p>
      <ul class="flex flex-col gap-1.5">
        <li v-for="f in FEATURES" :key="f" class="flex items-start gap-2 text-sm text-text-secondary">
          <Check :size="16" class="text-success mt-0.5 shrink-0" />
          <span>{{ t(`pro_feature_${f}`) }}</span>
        </li>
      </ul>

      <p v-if="view.pending" class="text-xs text-warning">{{ t("pro_purchase_pending") }}</p>

      <div v-if="offersLoading && !offers.length" class="text-sm text-text-muted">{{ t("pro_loading_offers") }}</div>
      <div v-else-if="!offers.length" class="text-sm text-text-muted">{{ t("pro_offers_unavailable") }}</div>
      <div v-else class="flex flex-col gap-2">
        <button
          v-for="o in sortedOffers"
          :key="o.plan"
          type="button"
          :disabled="!!busy || isCurrent(o)"
          class="flex items-center justify-between gap-3 rounded-xl border px-4 py-3 text-left transition-colors disabled:opacity-60"
          :class="o.plan === 'yearly' ? 'border-primary bg-primary/6' : 'border-border hover:bg-surface-hover'"
          @click="buy(o.plan)"
        >
          <span class="flex flex-col min-w-0">
            <span class="text-sm font-semibold text-text-primary flex items-center gap-1.5">
              <Crown v-if="o.plan === 'lifetime'" :size="14" class="text-warning" />
              {{ t(`pro_plan_${o.plan}`) }}
              <span v-if="isCurrent(o)" class="text-xs font-normal text-success">· {{ t("pro_current_plan") }}</span>
            </span>
            <span v-if="o.trialDays" class="text-xs text-primary">{{ t("pro_trial_days", { days: o.trialDays }) }}</span>
          </span>
          <span class="text-right shrink-0">
            <span class="block text-sm font-semibold text-text-primary">
              {{ busy === `purchase:${o.plan}` ? "…" : o.formattedPrice }}
            </span>
            <span class="block text-xs text-text-muted">{{ periodLabel(o) }}</span>
          </span>
        </button>
      </div>
      <p class="text-[11px] leading-snug text-text-muted">{{ t("pro_terms_note") }}</p>
      <!-- App Store guideline 3.1.2: the purchase flow links the Terms of Use (EULA) and the privacy policy. -->
      <p class="flex gap-4 text-xs">
        <button type="button" class="text-primary hover:underline" @click="legalDoc = 'terms'">{{ t("pro_link_terms") }}</button>
        <button type="button" class="text-primary hover:underline" @click="legalDoc = 'privacy'">{{ t("pro_link_privacy") }}</button>
      </p>
    </div>
    <template #footer>
      <button :class="button({ intent: 'ghost', size: 'sm' })" :disabled="!!busy" @click="restore">
        {{ busy === "restore" ? "…" : t("pro_restore") }}
      </button>
      <button :class="button({ size: 'sm' })" @click="license.closePaywall()">{{ t("close") }}</button>
    </template>
  </Modal>
</template>
