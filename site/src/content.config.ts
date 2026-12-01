import { fileURLToPath } from 'node:url';
import { defineCollection, z } from 'astro:content';
import { glob, type Loader } from 'astro/loaders';
import { USER_DOCS, getDocBySourcePath } from './docs.manifest';

/**
 * The guides of `docs.manifest.ts`, read from the repository (docs/ and CHANGELOG.md), each
 * with the manifest's slug as its id.
 */
function guides(): Loader {
  const inner = glob({
    base: '..',
    pattern: USER_DOCS.map((doc) => doc.sourcePath),
    generateId: ({ entry }) => {
      const doc = getDocBySourcePath(entry);
      if (!doc) {
        throw new Error(`${entry} matched the guides but has no entry in docs.manifest.ts`);
      }
      return doc.slug;
    },
  });
  return {
    name: 'ebe-guides',
    load: (context) => {
      const { watcher } = context;
      if (!watcher) return inner.load(context);
      // glob() watches its whole base directory, which is the repository with target/ in
      // it: watch only the guides.
      const root = new URL('../', context.config.root);
      const files = USER_DOCS.map((doc) => fileURLToPath(new URL(doc.sourcePath, root)));
      const scoped = new Proxy(watcher, {
        get(target, property, receiver) {
          if (property === 'add') {
            return () => {
              target.add(files);
              return receiver;
            };
          }
          const value = Reflect.get(target, property, target);
          return typeof value === 'function' ? value.bind(target) : value;
        },
      });
      return inner.load({ ...context, watcher: scoped });
    },
  };
}

const userDocs = defineCollection({
  loader: guides(),
  schema: z.object({
    title: z.string().optional(),
    description: z.string().optional(),
  }),
});

export const collections = {
  docs: userDocs,
};
