#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const site = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const astro = path.join(site, 'node_modules/astro/bin/astro.mjs');
const env = { ...process.env, npm_config_arch: process.arch };
const result = spawnSync(process.execPath, [astro, 'build'], {
  cwd: site,
  env,
  stdio: 'inherit',
});
process.exit(result.status ?? 1);
