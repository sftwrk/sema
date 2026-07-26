import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const apiProxy = {
  "/api/sema": {
    target: process.env.SEMA_API_URL ?? "http://127.0.0.1:8794",
    changeOrigin: false,
  },
};

export default defineConfig({
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 4174,
    strictPort: true,
    proxy: apiProxy,
  },
  preview: {
    host: "127.0.0.1",
    port: 4174,
    strictPort: true,
    proxy: apiProxy,
  },
  build: {
    target: "es2024",
    sourcemap: true,
  },
});
