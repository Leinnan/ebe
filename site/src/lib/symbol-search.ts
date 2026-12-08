/**
 * Finding names in the API reference's symbols.json, in the browser: the search box's
 * "Symbols" group. Pure functions, tested with `node --test` (tests/symbol-search.test.mjs).
 *
 * A row is `[name, qualified name, kind, id, flags]`; flags & 1 marks a C binding.
 */

export type SymbolRow = [name: string, qualified: string, kind: string, id: string, flags: number];

export interface PreparedSymbol {
  row: SymbolRow;
  name: string;
  qualified: string;
  /** `::` before the qualified name, for matching whole trailing segments. */
  path: string;
  pkg: string;
  core: boolean;
  binding: boolean;
  kindRank: number;
}

const KIND_RANK: Record<string, number> = {
  package: 0,
  example: 1,
  struct: 1,
  enum: 1,
  trait: 1,
  prim: 1,
  fn: 2,
  const: 2,
  static: 2,
  method: 3,
  field: 4,
  variant: 4,
};

/** The site path of an id, without the base: `/api/core/struct.Vec/#method.push`. */
export function apiPathOf(id: string): string {
  const hash = id.indexOf('#');
  const page = hash === -1 ? id : id.slice(0, hash);
  const anchor = hash === -1 ? '' : id.slice(hash);
  return page ? `/api/${page}/${anchor}` : `/api/${anchor}`;
}

/** The package an id is in: `core/http` for `core/http/struct.Request#method.header`. */
export function packageOf(id: string): string {
  const hash = id.indexOf('#');
  const page = hash === -1 ? id : id.slice(0, hash);
  const slash = page.lastIndexOf('/');
  const last = page.slice(slash + 1);
  return last.includes('.') ? page.slice(0, Math.max(slash, 0)) : page;
}

export function prepareSymbols(rows: SymbolRow[]): PreparedSymbol[] {
  return rows.map((row) => {
    const [name, qualified, kind, id, flags] = row;
    const pkg = packageOf(id);
    return {
      row,
      name: name.toLowerCase(),
      qualified: qualified.toLowerCase(),
      path: `::${qualified.toLowerCase()}`,
      pkg,
      core: pkg === 'core' || pkg.startsWith('core/'),
      binding: (flags & 1) === 1,
      kindRank: KIND_RANK[kind] ?? 5,
    };
  });
}

/**
 * How well a symbol matches, lower is better: 0 the name (or, for `a::b`, the whole path),
 * 1 the start of the name, 2 the last segments of the path (`vec::push`, `vec::pu`),
 * 3 anywhere in the path. Undefined when it does not match.
 */
export function matchTier(symbol: PreparedSymbol, query: string): number | undefined {
  const isPath = query.includes('::');
  if (isPath ? symbol.qualified === query : symbol.name === query) return 0;
  if (!isPath && symbol.name.startsWith(query)) return 1;
  if (isPath) {
    const at = symbol.path.lastIndexOf(`::${query}`);
    if (at !== -1 && !symbol.path.slice(at + 2 + query.length).includes('::')) return 2;
  }
  if (symbol.qualified.includes(query)) return 3;
  return undefined;
}

export interface SymbolSearchOptions {
  /** Only symbols of this package. */
  scope?: string;
  limit?: number;
}

/**
 * The best matches: by tier, then hand-written before C bindings, core before vendor, then
 * packages and types before functions before members, then the shorter path.
 */
export function searchSymbols(
  symbols: PreparedSymbol[],
  rawQuery: string,
  options: SymbolSearchOptions = {},
): SymbolRow[] {
  const query = rawQuery.trim().toLowerCase().replace(/\s+/g, '');
  if (!query) return [];
  const hits: Array<{ symbol: PreparedSymbol; tier: number }> = [];
  for (const symbol of symbols) {
    if (options.scope !== undefined && symbol.pkg !== options.scope) continue;
    const tier = matchTier(symbol, query);
    if (tier !== undefined) hits.push({ symbol, tier });
  }
  hits.sort(
    (a, b) =>
      a.tier - b.tier ||
      Number(a.symbol.binding) - Number(b.symbol.binding) ||
      Number(b.symbol.core) - Number(a.symbol.core) ||
      a.symbol.kindRank - b.symbol.kindRank ||
      a.symbol.qualified.length - b.symbol.qualified.length ||
      a.symbol.qualified.localeCompare(b.symbol.qualified),
  );
  return hits.slice(0, options.limit ?? 8).map((hit) => hit.symbol.row);
}
