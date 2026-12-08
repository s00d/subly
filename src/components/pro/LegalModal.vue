<script setup lang="ts">
import { computed } from "vue";
import { storeToRefs } from "pinia";
import { useI18n } from "vue-i18n";
import { marked } from "marked";
import { openUrl } from "@tauri-apps/plugin-opener";
import Modal from "@/components/ui/Modal.vue";
import { button } from "@/lib/tv";
import { useLicenseStore } from "@/stores/licenseStore";
import privacyRaw from "../../../PRIVACY.md?raw";
import termsRaw from "../../../TERMS.md?raw";

/** Privacy Policy and Terms of Use, bundled from the repo's PRIVACY.md / TERMS.md (also served by the landing site). */
const { t } = useI18n();
const { legalDoc } = storeToRefs(useLicenseStore());

const title = computed(() => t(legalDoc.value === "terms" ? "pro_link_terms" : "pro_link_privacy"));
const html = computed(() => {
  if (!legalDoc.value) return "";
  const md = legalDoc.value === "terms" ? termsRaw : privacyRaw;
  // The modal header already shows the title.
  return marked.parse(md.replace(/^# .*\n/, ""), { gfm: true }) as string;
});

/** Links in the documents open in the system browser, not inside the webview. */
function onClick(e: MouseEvent) {
  const a = (e.target as HTMLElement).closest("a");
  if (!a?.href.startsWith("http")) return;
  e.preventDefault();
  openUrl(a.href).catch(() => window.open(a.href, "_blank"));
}
</script>

<template>
  <Modal :show="!!legalDoc" :title="title" max-width="40rem" @close="legalDoc = null">
    <!-- eslint-disable-next-line vue/no-v-html -- trusted text bundled from the repository -->
    <article class="legal" @click="onClick" v-html="html" />
    <template #footer>
      <button :class="button({ size: 'sm' })" @click="legalDoc = null">{{ t("close") }}</button>
    </template>
  </Modal>
</template>

<style scoped>
.legal :deep(h2) { font-size: 1rem; font-weight: 600; margin: 1.25rem 0 0.5rem; color: var(--color-text-primary); }
.legal :deep(h3) { font-size: 0.9rem; font-weight: 600; margin: 1rem 0 0.4rem; color: var(--color-text-primary); }
.legal :deep(p), .legal :deep(li) { font-size: 0.85rem; line-height: 1.6; color: var(--color-text-secondary); }
.legal :deep(p) { margin: 0 0 0.75rem; }
.legal :deep(ul), .legal :deep(ol) { margin: 0 0 0.75rem; padding-left: 1.25rem; list-style: disc; }
.legal :deep(li) { margin-bottom: 0.25rem; }
.legal :deep(a) { color: var(--color-primary); text-decoration: underline; word-break: break-word; }
.legal :deep(strong) { color: var(--color-text-primary); }
.legal :deep(hr) { border: none; border-top: 1px solid var(--color-border); margin: 1.25rem 0; }
</style>
