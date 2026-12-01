/**
 * Ebe's TextMate grammar, the one the VS Code extension ships, as a Shiki language named
 * `ebe`: markdown fences tagged ```ebe (astro.config.mjs) and `<Code lang={ebeLanguage}>`
 * on the landing page are both highlighted with it.
 */
import type { CodeLanguage } from 'astro';
import grammar from '../../../editors/vscode/syntaxes/ebe.tmLanguage.json' with { type: 'json' };

export const ebeLanguage = {
  ...grammar,
  name: 'ebe',
  displayName: 'Ebe',
} as unknown as Exclude<CodeLanguage, string>;
