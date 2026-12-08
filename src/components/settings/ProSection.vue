<script setup lang="ts">
import { computed } from "vue";
import { storeToRefs } from "pinia";
import { useI18n } from "vue-i18n";
import { Crown } from "@lucide/vue";
import UiCard from "@/components/ui/UiCard.vue";
import { button } from "@/lib/tv";
import { useLicenseStore } from "@/stores/licenseStore";

const { t } = useI18n();
const license = useLicenseStore();
const { view, isPro } = storeToRefs(license);

const status = computed(() => {
  if (!isPro.value) return t("pro_status_free", { limit: view.value.freeSubscriptionLimit });
  if (view.value.source === "legacyPurchase") return t("pro_status_legacy");
  if (view.value.plan) return t("pro_status_active", { plan: t(`pro_plan_${view.value.plan}`) });
  return t("pro_status_active_unknown");
});
const isSubscription = computed(() => isPro.value && view.value.plan !== "lifetime");
</script>

<template>
  <UiCard :title="t('pro_title')" :icon="Crown" tone="warning">
    <p class="text-sm text-text-secondary">{{ status }}</p>
    <p v-if="view.source === 'cachedOffline'" class="text-xs text-text-muted mt-1">{{ t("pro_status_offline") }}</p>
    <p v-if="view.pending" class="text-xs text-warning mt-1">{{ t("pro_purchase_pending") }}</p>
    <div class="flex flex-wrap gap-2 mt-3">
      <button v-if="!isPro" :class="button({ intent: 'primary', size: 'sm' })" @click="license.openPaywall()">
        {{ t("pro_upgrade") }}
      </button>
      <template v-else-if="isSubscription">
        <button :class="button({ size: 'sm' })" @click="license.openPaywall()">{{ t("pro_change_plan") }}</button>
        <button :class="button({ intent: 'ghost', size: 'sm' })" @click="license.manageSubscription()">
          {{ t("pro_manage") }}
        </button>
      </template>
    </div>
    <p class="flex gap-4 text-xs mt-3">
      <button type="button" class="text-primary hover:underline" @click="license.legalDoc = 'terms'">{{ t("pro_link_terms") }}</button>
      <button type="button" class="text-primary hover:underline" @click="license.legalDoc = 'privacy'">{{ t("pro_link_privacy") }}</button>
    </p>
  </UiCard>
</template>
