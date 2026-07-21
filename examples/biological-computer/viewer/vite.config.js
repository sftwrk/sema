import { defineConfig } from "vite";

const semaOrigin = process.env.SEMA_ORIGIN ?? "http://127.0.0.1:8790";
const proxy = {
  "/api/sema": {
    target: semaOrigin,
  },
};

export default defineConfig({
  server: { proxy },
  preview: { proxy },
});
