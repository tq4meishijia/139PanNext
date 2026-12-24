<script setup lang="ts">
import { onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

const version = ref("0.1.0");
onMounted(async () => {
  try {
    version.value = await invoke<string>("app_version");
  } catch {
    // Browser-only preview fallback.
  }
});
</script>

<template>
  <main class="boot-shell">
    <h1>139PanNext</h1>
    <p>中国移动云盘桌面客户端 · 工程骨架 v{{ version }}</p>
  </main>
</template>

<style>
body {
  margin: 0;
  font-family: "Segoe UI", "Microsoft YaHei", system-ui, sans-serif;
}
.boot-shell {
  max-width: 720px;
  margin: 15vh auto;
  padding: 32px;
}
</style>
