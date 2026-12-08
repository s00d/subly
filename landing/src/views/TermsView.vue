<script setup lang="ts">
import MarkdownPage from "@/components/layout/MarkdownPage.vue";
import termsRaw from "../../../TERMS.md?raw";
</script>

<template>
  <MarkdownPage :markdown="termsRaw" />
</template>
