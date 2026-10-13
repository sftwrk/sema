import terms from '../public/legal/sema-terms-2026-10-12.txt?raw';
import license from '../public/legal/sema-license-2026-10-12.txt?raw';
import notice from '../public/legal/sema-notice-2026-10-12.txt?raw';
import extensionLicense from '../public/legal/vscode-license-2026-10-12.txt?raw';
import extensionNotice from '../public/legal/vscode-notice-2026-10-12.txt?raw';

// Bundler-owned exact text inputs shared by rendered pages and raw/LLM routes.
export const releaseLegalTexts = { terms, license, notice, extensionLicense, extensionNotice } as const;
