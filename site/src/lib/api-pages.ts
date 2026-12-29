/**
 * What an API page shows, in order, worked out before it is rendered so that the page and
 * its "On this page" list agree.
 */
import {
  TYPE_KINDS,
  anchorOf,
  apiMarkdownPath,
  apiPath,
  apiUrl,
  isLibraryRoot,
  kindWord,
  loadApi,
  packageCrumbs,
  readmeHtml,
  rewriteEbeLinks,
  type ApiExample,
  type ApiFile,
  type ApiItem,
  type ApiPackage,
  type ApiPage,
} from './api';
import { fileAnchor, fileName } from './api-render';
import { absoluteUrl, REPO_URL } from './url';

export interface TocEntry {
  depth: 2 | 3;
  id: string;
  text: string;
}

export interface FileSection {
  id: string;
  title: string;
  intro?: string;
  types: ApiItem[];
  free: ApiItem[];
}

export interface KindSection {
  id: string;
  title: string;
  types?: ApiItem[];
  free?: ApiItem[];
}

export interface PackagePlan {
  overview: string;
  /** The examples of the library whose top package this is. */
  examples: ApiExample[];
  readme?: string;
  core?: { featured: ApiItem[]; more: ApiItem[]; traits: ApiItem[]; prims: ApiItem[]; files: FileSection[] };
  files: FileSection[];
  kinds: KindSection[];
  bindings: Array<{ id: string; title: string; items: ApiItem[]; intro?: string }>;
  toc: TocEntry[];
}

/** The types of core a reader looks for first, shown as cards; the rest are a list. */
const CORE_FEATURED = [
  'Vec',
  'String',
  'Map',
  'Set',
  'Option',
  'Result',
  'Box',
  'Cell',
  'SortedMap',
  'SortedSet',
  'Deque',
  'Heap',
  'Ordering',
  'Range',
];

const FREE_KINDS: Array<[ApiItem['kind'], string, string]> = [
  ['fn', 'functions', 'Functions'],
  ['const', 'constants', 'Constants'],
  ['static', 'statics', 'Statics'],
  ['type', 'types', 'Type aliases'],
];

function byName(a: ApiItem, b: ApiItem): number {
  return a.name.localeCompare(b.name);
}

function itemsOf(file: ApiFile, byId: Map<string, ApiItem>): ApiItem[] {
  return file.items.map((id) => byId.get(id)).filter((item): item is ApiItem => item !== undefined);
}

function fileSection(pkg: ApiPackage, file: ApiFile, byId: Map<string, ApiItem>): FileSection {
  const items = itemsOf(file, byId);
  const intro = file.doc_html && file.doc_html !== pkg.doc_html ? rewriteEbeLinks(file.doc_html) : undefined;
  return {
    id: fileAnchor(file),
    title: fileName(file),
    intro,
    types: items.filter((i) => TYPE_KINDS.has(i.kind)),
    free: items.filter((i) => !TYPE_KINDS.has(i.kind)),
  };
}

export function packagePlan(pkg: ApiPackage): PackagePlan {
  const data = loadApi();
  const byId = new Map(pkg.items.map((item) => [item.id, item]));
  const listed = new Set(pkg.files.flatMap((file) => file.items));
  const handFiles = pkg.files.filter((file) => !file.generated && file.items.length > 0);
  const genFiles = pkg.files.filter((file) => file.generated && file.items.length > 0);
  const loose = pkg.items.filter((item) => !listed.has(item.id));
  const toc: TocEntry[] = [];
  const library = data.libraries.get(pkg.library);
  const examples = library && isLibraryRoot(pkg) ? (library.examples ?? []) : [];
  const plan: PackagePlan = { overview: rewriteEbeLinks(pkg.doc_html), examples, files: [], kinds: [], bindings: [], toc };
  if (examples.length) toc.push({ depth: 2, id: 'examples', text: 'Examples' });

  if (library && isLibraryRoot(pkg) && library.readme_html) {
    plan.readme = readmeHtml(library);
    if (plan.readme) toc.push({ depth: 2, id: 'readme', text: 'README' });
  }

  if (pkg.id === 'core') {
    const hand = handFiles.flatMap((file) => itemsOf(file, byId)).concat(loose);
    const types = hand.filter((i) => i.kind === 'struct' || i.kind === 'enum');
    const featured = CORE_FEATURED.map((name) => types.find((t) => t.name === name)).filter(
      (t): t is ApiItem => t !== undefined,
    );
    const more = types.filter((t) => !featured.includes(t)).sort(byName);
    const traits = hand.filter((i) => i.kind === 'trait').sort(byName);
    const prims = hand.filter((i) => i.kind === 'prim').sort(byName);
    const files = handFiles
      .map((file) => fileSection(pkg, file, byId))
      .map((section) => ({ ...section, types: [] }))
      .filter((section) => section.free.length > 0);
    plan.core = { featured, more, traits, prims, files };
    if (types.length) toc.push({ depth: 2, id: 'types', text: 'Types' });
    if (traits.length) toc.push({ depth: 2, id: 'traits', text: 'Traits' });
    if (prims.length) toc.push({ depth: 2, id: 'primitives', text: 'Primitive types' });
    if (files.length) {
      toc.push({ depth: 2, id: 'functions', text: 'Functions and constants' });
      for (const section of files) toc.push({ depth: 3, id: section.id, text: section.title });
    }
  } else if (handFiles.length > 1) {
    plan.files = handFiles.map((file) => fileSection(pkg, file, byId));
    for (const section of plan.files) toc.push({ depth: 2, id: section.id, text: section.title });
    const rest = loose.filter((i) => !i.generated);
    if (rest.length) plan.kinds.push({ id: 'other', title: 'Other items', types: rest.filter((i) => TYPE_KINDS.has(i.kind)), free: rest.filter((i) => !TYPE_KINDS.has(i.kind)) });
  } else {
    const items = handFiles.flatMap((file) => itemsOf(file, byId)).concat(loose.filter((i) => !i.generated));
    const intro = handFiles[0] ? fileSection(pkg, handFiles[0], byId).intro : undefined;
    if (intro) plan.overview += intro;
    const types = items.filter((i) => i.kind === 'struct' || i.kind === 'enum');
    const traits = items.filter((i) => i.kind === 'trait');
    const prims = items.filter((i) => i.kind === 'prim');
    if (types.length) plan.kinds.push({ id: 'types', title: 'Types', types });
    if (traits.length) plan.kinds.push({ id: 'traits', title: 'Traits', types: traits });
    if (prims.length) plan.kinds.push({ id: 'primitives', title: 'Primitive types', types: prims });
    for (const [kind, id, title] of FREE_KINDS) {
      const free = items.filter((i) => i.kind === kind);
      if (free.length) plan.kinds.push({ id, title, free });
    }
  }
  for (const section of plan.kinds) toc.push({ depth: 2, id: section.id, text: section.title });

  if (genFiles.length) {
    plan.bindings = genFiles.map((file) => ({
      id: fileAnchor(file),
      title: fileName(file),
      items: itemsOf(file, byId),
      intro: file.doc_html ? rewriteEbeLinks(file.doc_html) : undefined,
    }));
    toc.push({ depth: 2, id: 'bindings', text: 'C bindings' });
  }
  return plan;
}

export interface TypePlan {
  fields: ApiItem['fields'];
  variants: ApiItem['variants'];
  /** The constants of a trait. */
  consts: ApiItem[];
  /** Methods, or for a trait its required methods. */
  methods: ApiItem[];
  provided: ApiItem[];
  impls: NonNullable<ApiItem['impls']>;
  implementors: NonNullable<ApiItem['implementors']>;
  toc: TocEntry[];
}

/** The most entries "On this page" lists one by one; above it, only the sections. */
const TOC_MEMBERS_LIMIT = 80;

export function typePlan(item: ApiItem): TypePlan {
  const methods = item.methods ?? [];
  const trait = item.kind === 'trait';
  const plan: TypePlan = {
    fields: item.fields,
    variants: item.variants,
    consts: trait ? methods.filter((m) => m.kind === 'const') : [],
    methods: trait ? methods.filter((m) => m.kind !== 'const' && !m.provided) : methods,
    provided: trait ? methods.filter((m) => m.kind !== 'const' && m.provided) : [],
    impls: item.impls ?? [],
    implementors: item.implementors ?? [],
    toc: [],
  };
  const memberCount = (plan.fields?.length ?? 0) + (plan.variants?.length ?? 0) + methods.length;
  const withMembers = memberCount <= TOC_MEMBERS_LIMIT;
  const section = (id: string, text: string, members: Array<{ id: string; name: string }> | undefined) => {
    if (!members || members.length === 0) return;
    plan.toc.push({ depth: 2, id, text });
    if (withMembers) for (const m of members) plan.toc.push({ depth: 3, id: anchorOf(m.id), text: m.name });
  };
  section('fields', 'Fields', plan.fields);
  section('variants', 'Variants', plan.variants);
  section('constants', 'Constants', plan.consts);
  section(trait ? 'required-methods' : 'methods', trait ? 'Required methods' : 'Methods', plan.methods);
  section('provided-methods', 'Provided methods', plan.provided);
  if (plan.impls.length) plan.toc.push({ depth: 2, id: 'implementations', text: 'Trait implementations' });
  if (plan.implementors.length) plan.toc.push({ depth: 2, id: 'implementors', text: 'Implementors' });
  return plan;
}

export interface ExamplePlan {
  doc: string;
  files: Array<{ id: string; path: string; html: string }>;
  output?: string;
  toc: TocEntry[];
}

/** An example's page: what it shows, its files, what it prints. */
export function examplePlan(example: ApiExample): ExamplePlan {
  const files = example.files.map((file, i) => ({ id: `file-${i + 1}`, path: file.path, html: rewriteEbeLinks(file.html) }));
  const toc: TocEntry[] = files.map((file) => ({ depth: 2, id: file.id, text: file.path.split('/').pop() ?? file.path }));
  if (example.output !== undefined) toc.push({ depth: 2, id: 'output', text: 'Output' });
  return { doc: rewriteEbeLinks(example.doc_html), files, output: example.output, toc };
}

/** Breadcrumbs of a page: the package path, then the type or example. */
export function pageCrumbs(page: ApiPage): Array<{ name: string; href?: string }> {
  const crumbs = packageCrumbs(page.pkg.id).map((c) => ({ name: c.name, href: c.id ? apiUrl(c.id) : undefined }));
  if (page.kind === 'item') crumbs.push({ name: page.item.name, href: apiUrl(page.id) });
  if (page.kind === 'example') crumbs.push({ name: `example ${page.example.name}`, href: apiUrl(page.id) });
  return crumbs;
}

/** schema.org data for a page: an APIReference and its breadcrumbs. */
export function pageJsonLd(page: ApiPage, description: string): Record<string, unknown>[] {
  const data = loadApi();
  const url = absoluteUrl(apiPath(page.id));
  const library = data.libraries.get(page.pkg.library);
  const name = page.kind === 'item' ? page.item.path : page.kind === 'example' ? `${page.pkg.name} example ${page.example.name}` : page.pkg.name;
  const crumbs = [
    { name: 'Ebe', item: absoluteUrl('/') },
    { name: 'API reference', item: absoluteUrl('/api/') },
    ...packageCrumbs(page.pkg.id)
      .filter((c) => c.id)
      .map((c) => ({ name: c.name, item: absoluteUrl(apiPath(c.id as string)) })),
    ...(page.kind === 'item' ? [{ name: page.item.name, item: url }] : []),
    ...(page.kind === 'example' ? [{ name: page.example.name, item: url }] : []),
  ];
  return [
    {
      '@context': 'https://schema.org',
      '@type': 'APIReference',
      name,
      headline: page.kind === 'example' ? name : `${kindWord(page.kind === 'item' ? page.item.kind : 'package')} ${name}`,
      description,
      url,
      inLanguage: 'en',
      isPartOf: { '@type': 'WebSite', name: 'Ebe', url: absoluteUrl('/') },
      about: { '@type': 'ComputerLanguage', name: 'Ebe' },
      publisher: { '@type': 'Organization', name: 'Ebe', url: REPO_URL },
      targetPlatform: data.manifest.target,
      ...(library?.version ? { assemblyVersion: library.version } : {}),
      encoding: {
        '@type': 'MediaObject',
        encodingFormat: 'text/markdown',
        contentUrl: absoluteUrl(apiMarkdownPath(page.id)),
      },
    },
    {
      '@context': 'https://schema.org',
      '@type': 'BreadcrumbList',
      itemListElement: crumbs.map((crumb, i) => ({ '@type': 'ListItem', position: i + 1, ...crumb })),
    },
  ];
}
