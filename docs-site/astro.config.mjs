// @ts-check
import { defineConfig, passthroughImageService } from 'astro/config';
import starlight from '@astrojs/starlight';
import fs from 'node:fs';

// Authentic Sema syntax highlighting: reuse the very same TextMate grammar the
// VS Code extension ships (staged into src/grammars by the sync script). This
// keeps highlighting on the docs site identical to the editor experience.
const semaGrammar = JSON.parse(
  fs.readFileSync(new URL('./src/grammars/sema.tmLanguage.json', import.meta.url), 'utf-8'),
);
/** @type {any} */
const semaLang = { ...semaGrammar, name: 'sema', scopeName: 'source.sema' };

// The public host is overridable so the same build deploys to staging/prod.
const SITE = process.env.SEMA_DOCS_SITE ?? 'https://sema.cortex.a2olabs.com';

export default defineConfig({
  site: SITE,
  trailingSlash: 'ignore',
  // No raster image optimization needed (docs are text + inline SVG icons); the
  // passthrough service avoids a native `sharp` build dependency.
  image: { service: passthroughImageService() },
  integrations: [
    starlight({
      title: 'Cortex SEMA',
      description:
        'Cortex SEMA — Semantic Execution & Model Assurance. The AI-native, neurosymbolic programming language.',
      tagline: 'Semantic Execution & Model Assurance.',
      social: [
        { icon: 'github', label: 'GitHub', href: 'https://github.com/Xpitfire/sema' },
      ],
      logo: { src: './src/assets/sema-logo.svg', alt: 'Cortex SEMA' },
      favicon: '/favicon.svg',
      // Rich link previews (Slack / WhatsApp / iMessage / X, …). Starlight already emits
      // og:title/description/url/type/site_name + twitter:card=summary_large_image; the missing
      // piece is the preview image. og:image must be an ABSOLUTE url, hence ${SITE}. The card
      // itself is src/assets/og.svg rasterized to public/og.png (see scripts/gen-og.sh).
      head: [
        { tag: 'meta', attrs: { property: 'og:image', content: `${SITE}/og.png` } },
        { tag: 'meta', attrs: { property: 'og:image:type', content: 'image/png' } },
        { tag: 'meta', attrs: { property: 'og:image:width', content: '1200' } },
        { tag: 'meta', attrs: { property: 'og:image:height', content: '630' } },
        { tag: 'meta', attrs: { property: 'og:image:alt', content: 'Cortex SEMA — Semantic Execution & Model Assurance' } },
        { tag: 'meta', attrs: { name: 'twitter:image', content: `${SITE}/og.png` } },
      ],
      components: {
        // Per-page LLM actions (copy / markdown / ChatGPT / Claude).
        PageTitle: './src/components/PageTitle.astro',
        // "Install skill" CTA in the header nav.
        SocialIcons: './src/components/SocialIcons.astro',
      },
      customCss: ['./src/styles/custom.css'],
      expressiveCode: {
        themes: ['github-dark', 'github-light'],
        shiki: {
          // Register the real Sema grammar so ```sema fences highlight natively.
          langs: [semaLang],
        },
      },
      lastUpdated: true,
      pagination: true,
      sidebar: [
        {
          label: 'Install the Sema Skill',
          link: '/install-skill/',
          badge: { text: 'AI', variant: 'tip' },
        },
        {
          label: 'Start Here',
          items: [
            { label: 'Introduction', link: '/' },
            { label: 'Why Cortex SEMA', link: '/start/why-sema/' },
            { label: 'Installation', link: '/start/installation/' },
            { label: 'Your First Program', link: '/start/first-program/' },
            { label: 'Project Layout', link: '/start/project-layout/' },
            { label: 'The Toolchain', link: '/start/toolchain/' },
            { label: 'Mental Model', link: '/start/mental-model/' },
          ],
        },
        {
          label: 'Quick Reference',
          items: [
            { label: 'Cheat Sheet', link: '/quick/cheat-sheet/' },
            { label: 'Declarations & Keywords', link: '/quick/declarations/' },
            { label: 'Architecture & Best Practices', link: '/quick/architecture/' },
          ],
        },
        {
          label: 'Language',
          items: [
            { label: 'Overview', link: '/language/overview/' },
            { label: 'Types & Values', link: '/language/types/' },
            { label: 'Functions & Effects', link: '/language/functions-and-effects/' },
            { label: 'Traits, Enums & Generics', link: '/language/traits-enums-generics/' },
            { label: 'Control Flow', link: '/language/control-flow/' },
            { label: 'Pattern Matching', link: '/language/pattern-matching/' },
            { label: 'Error Handling', link: '/language/error-handling/' },
            { label: 'Modules & Imports', link: '/language/modules/' },
            { label: 'Operators & Semantic Algebra', link: '/language/operators/' },
            { label: 'Equations & Math', link: '/language/equations/' },
          ],
        },
        {
          label: 'Neurosymbolic Core',
          items: [
            { label: 'Semantic Values', link: '/neurosymbolic/semantic-values/' },
            { label: 'Similarity & semantics()', link: '/neurosymbolic/similarity/' },
            { label: 'simulate & Models', link: '/neurosymbolic/simulate/' },
            { label: 'Semantic Operations', link: '/neurosymbolic/semantic-operations/' },
            { label: 'Schemas & Typed Decode', link: '/neurosymbolic/schemas/' },
            { label: 'Contracts', link: '/neurosymbolic/contracts/' },
            { label: 'Verification & assure', link: '/neurosymbolic/verification/' },
          ],
        },
        {
          label: 'Governance & Ops',
          items: [
            { label: 'Effects & Capabilities', link: '/governance/effects/' },
            { label: 'Policies', link: '/governance/policy/' },
            { label: 'Monitors & Drift', link: '/governance/monitor/' },
            { label: 'Budgets & Metering', link: '/governance/budget/' },
            { label: 'Supervise & Heal', link: '/governance/supervise/' },
            { label: 'Collectors & Taps', link: '/governance/collectors/' },
            { label: 'Protocols & Sessions', link: '/governance/protocols/' },
            { label: 'Events', link: '/governance/events/' },
            { label: 'Provenance & Trust', link: '/governance/provenance/' },
          ],
        },
        {
          label: 'Standard Library',
          items: [
            { label: 'Overview', link: '/stdlib/overview/' },
            { label: 'std.belief', link: '/stdlib/belief/' },
            { label: 'std.cache', link: '/stdlib/cache/' },
            { label: 'std.collections', link: '/stdlib/collections/' },
            { label: 'std.document', link: '/stdlib/document/' },
            { label: 'std.agent_loop', link: '/stdlib/agent_loop/' },
            { label: 'std.usage', link: '/stdlib/usage/' },
            { label: 'std.provenance', link: '/stdlib/provenance/' },
            {
              label: 'API Reference (generated)',
              items: [{ autogenerate: { directory: 'reference/stdlib-api' } }],
            },
            {
              label: 'Native API (generated)',
              items: [{ autogenerate: { directory: 'reference/native-api' } }],
            },
          ],
        },
        {
          label: 'Guides',
          items: [
            { label: 'Native Agents & Circuits', link: '/guides/agents-and-circuits/' },
            { label: 'Building an Agent Loop', link: '/guides/agent-loops/' },
            { label: 'Documents & Reports', link: '/guides/documents/' },
            { label: 'Constraint Solving', link: '/guides/solve/' },
            { label: 'Python Interop', link: '/guides/python-interop/' },
            { label: 'Multimodal', link: '/guides/multimodal/' },
            { label: 'Tools, Skills & MCP', link: '/guides/tools-and-mcp/' },
            { label: 'Reflection & Staged Code', link: '/guides/reflection/' },
            { label: 'Packaging & Providers', link: '/guides/packaging/' },
            { label: 'Long-Stream Processing', link: '/guides/streams/' },
          ],
        },
        {
          label: 'Examples',
          items: [
            { label: 'Overview', link: '/examples/overview/' },
            {
              label: 'Gallery (generated)',
              items: [{ autogenerate: { directory: 'reference/examples-api' } }],
            },
          ],
        },
        {
          label: 'Reference',
          items: [
            { label: 'CLI', link: '/reference/cli/' },
            { label: 'Grammar (EBNF)', link: '/reference/grammar/' },
            { label: 'Effects Catalog', link: '/reference/effects-catalog/' },
            { label: 'Decision Log', link: '/reference/decision-log/' },
            { label: 'Citations & Sources', link: '/reference/citations/' },
            {
              label: 'Language Spec (generated)',
              items: [{ autogenerate: { directory: 'reference/language-spec' } }],
            },
          ],
        },
      ],
    }),
  ],
});
