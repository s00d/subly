<script setup lang="ts">
import { storeToRefs } from "pinia";
import { useI18n } from "vue-i18n";
import { Lock } from "@lucide/vue";
import { useLicenseStore } from "@/stores/licenseStore";
import type { ProFeature } from "@/services/licenseClient";

/** "Pro" lock chip for a feature the free tier lacks; hidden for Pro and non-store builds. Opens the paywall. */
const props = defineProps<{ feature: ProFeature }>();
const { t } = useI18n();
const license = useLicenseStore();
const { isPro, storeBuild } = storeToRefs(license);
</script>

<template>
  <button
    v-if="storeBuild && !isPro"
    type="button"
    class="inline-flex items-center gap-1 rounded-full bg-warning/15 px-2 py-0.5 text-[11px] font-semibold text-warning hover:bg-warning/25"
    @click.stop="license.openPaywall(props.feature)"
  >
    <Lock :size="11" />
    {{ t("pro_badge") }}
  </button>
</template>
