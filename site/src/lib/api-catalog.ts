/**
 * The packages of the API reference in the order the catalog, the sidebar, /api.md and
 * /api/llms.txt list them: Core, then Vendor, each by category, then the C bindings.
 */
import { CORE_CATEGORIES, VENDOR_CATEGORIES, categoryOf, type ApiCategory } from '../api.manifest';
import {
  isBindingsPackage,
  isLibraryRoot,
  loadApi,
  type ApiLibrary,
  type ApiPackage,
  type ApiPackageSummary,
} from './api';

export interface CatalogEntry {
  id: string;
  summary: ApiPackageSummary;
  pkg: ApiPackage;
  library: ApiLibrary | undefined;
  category: ApiCategory;
  bindings: boolean;
  /** The library's version, shown on its root package. */
  version: string | undefined;
}

export interface CatalogGroup {
  key: 'core' | 'vendor' | 'bindings';
  title: string;
  categories: Array<{ category: ApiCategory; entries: CatalogEntry[] }>;
}

let cached: { groups: CatalogGroup[]; entries: Map<string, CatalogEntry> } | undefined;

/** Every package, grouped; fails the build for a package without a category. */
export function loadCatalog(): { groups: CatalogGroup[]; entries: Map<string, CatalogEntry> } {
  if (cached) return cached;
  const data = loadApi();
  const entries = new Map<string, CatalogEntry>();
  for (const summary of data.manifest.packages) {
    const pkg = data.packages.get(summary.id) as ApiPackage;
    const library = data.libraries.get(summary.library);
    entries.set(summary.id, {
      id: summary.id,
      summary,
      pkg,
      library,
      category: categoryOf(summary.id),
      bindings: isBindingsPackage(pkg, summary),
      version: library?.version && isLibraryRoot(summary) ? library.version : undefined,
    });
  }
  const all = [...entries.values()].sort((a, b) => a.id.localeCompare(b.id));
  const group = (
    key: CatalogGroup['key'],
    title: string,
    order: readonly ApiCategory[],
    pick: (entry: CatalogEntry) => boolean,
  ): CatalogGroup => ({
    key,
    title,
    categories: order
      .map((category) => ({ category, entries: all.filter((e) => pick(e) && e.category === category) }))
      .filter((c) => c.entries.length > 0),
  });
  const everyCategory = [...new Set([...CORE_CATEGORIES, ...VENDOR_CATEGORIES])];
  const groups = [
    group('core', 'Core', CORE_CATEGORIES, (e) => e.summary.library === 'core' && !e.bindings),
    group('vendor', 'Vendor', VENDOR_CATEGORIES, (e) => e.summary.library !== 'core' && !e.bindings),
    group('bindings', 'C bindings', everyCategory, (e) => e.bindings),
  ].filter((g) => g.categories.length > 0);
  for (const entry of all) {
    const known = groups.some((g) => g.categories.some((c) => c.entries.includes(entry)));
    if (!known) {
      throw new Error(
        `The API package "${entry.id}" is in category "${entry.category}", which is not a ${entry.summary.library === 'core' ? 'core' : 'vendor'} category in site/src/api.manifest.ts.`,
      );
    }
  }
  cached = { groups, entries };
  return cached;
}

/** The URL-safe name of a category, for anchors and filters. */
export function categorySlug(category: string): string {
  return category
    .toLowerCase()
    .replace(/&/g, 'and')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
}
