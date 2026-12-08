/**
 * The files of the API reference and the agent skill that are copied, not rendered:
 * - `api/**.md`: the markdown twins of the API pages, as `ebe doc --format markdown` wrote
 *   them (same layout as the pages: `api/core/struct.Vec.md` for `/api/core/struct.Vec/`);
 * - `api/data/`: the JSON description, for programs (and the search box's symbols.json);
 * - `skills/ebe/`: the Agent Skill from the repository's skills/ebe/, and, at the root of a
 *   domain, `/.well-known/agent-skills/` with its discovery index.
 *
 * `astro build` writes them into dist/ when it is done; `astro dev` serves them from where
 * they are.
 */
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/** The skill's `description` from the YAML frontmatter of its SKILL.md. */
export function skillDescription(text) {
  const front = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text);
  if (!front) return undefined;
  const line = /^description:[ \t]*(.*)$/m.exec(front[1]);
  if (!line) return undefined;
  const value = line[1].trim();
  if (/^["'].*["']$/.test(value)) return value.slice(1, -1);
  return value;
}

/** The discovery index of the Agent Skills discovery RFC, v0.2.0, for one SKILL.md. */
export function skillIndex(skillBytes) {
  const text = skillBytes.toString('utf8');
  return {
    $schema: 'https://schemas.agentskills.io/discovery/0.2.0/schema.json',
    skills: [
      {
        name: 'ebe',
        type: 'skill-md',
        description: skillDescription(text) ?? 'Write, check, test and document code in the Ebe programming language.',
        url: '/.well-known/agent-skills/ebe/SKILL.md',
        digest: `sha256:${createHash('sha256').update(skillBytes).digest('hex')}`,
      },
    ],
  };
}

function copyTree(from, to, skip = () => false) {
  let count = 0;
  for (const entry of fs.readdirSync(from, { withFileTypes: true })) {
    const source = path.join(from, entry.name);
    const target = path.join(to, entry.name);
    if (skip(source)) continue;
    if (entry.isDirectory()) {
      count += copyTree(source, target, skip);
    } else {
      fs.mkdirSync(to, { recursive: true });
      fs.copyFileSync(source, target);
      count += 1;
    }
  }
  return count;
}

const TYPES = {
  '.md': 'text/markdown; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.sh': 'text/x-shellscript; charset=utf-8',
  '.ps1': 'text/plain; charset=utf-8',
};

/**
 * @param {{ apiDir: string, repoRoot: string, base: string }} options
 */
export default function apiFiles({ apiDir, repoRoot, base }) {
  const skillDir = path.join(repoRoot, 'skills', 'ebe');
  const atRoot = base === '/';

  /** The file a dev request is for, if it is one of these. Astro has taken the base off. */
  function devFile(pathname) {
    const sub = decodeURIComponent(pathname);
    if (sub === '/install.sh' || sub === '/install.ps1') return path.join(repoRoot, 'packaging', sub.slice(1));
    if (sub.startsWith('/api/data/')) return path.join(apiDir, 'json', sub.slice('/api/data/'.length));
    if (sub.startsWith('/api/') && sub.endsWith('.md')) return path.join(apiDir, 'markdown', sub.slice('/api/'.length));
    if (sub.startsWith('/skills/ebe/')) return path.join(skillDir, sub.slice('/skills/ebe/'.length));
    return undefined;
  }

  return {
    name: 'ebe-api-files',
    hooks: {
      'astro:server:setup': ({ server }) => {
        server.middlewares.use((req, res, next) => {
          const pathname = (req.url ?? '').split('?')[0];
          const file = devFile(pathname);
          if (!file || file.includes('..') || !fs.existsSync(file) || !fs.statSync(file).isFile()) return next();
          res.setHeader('Content-Type', TYPES[path.extname(file)] ?? 'text/plain; charset=utf-8');
          fs.createReadStream(file).pipe(res);
        });
      },
      'astro:build:done': ({ dir, logger }) => {
        const distDir = fileURLToPath(dir);
        const markdown = path.join(apiDir, 'markdown');
        // index.md is the generator's list of packages; /api.md, with categories, replaces it.
        const twins = copyTree(markdown, path.join(distDir, 'api'), (p) => p === path.join(markdown, 'index.md'));
        const data = copyTree(path.join(apiDir, 'json'), path.join(distDir, 'api', 'data'));
        logger.info(`API reference: ${twins} markdown files into api/, ${data} JSON files into api/data/ (from ${apiDir}).`);

        for (const installer of ['install.sh', 'install.ps1']) {
          const src = path.join(repoRoot, 'packaging', installer);
          if (fs.existsSync(src)) {
            fs.copyFileSync(src, path.join(distDir, installer));
          }
        }

        const skillFile = path.join(skillDir, 'SKILL.md');
        if (!fs.existsSync(skillFile)) {
          logger.warn('No skills/ebe/SKILL.md in the repository: the Agent Skill is left out.');
          return;
        }
        copyTree(skillDir, path.join(distDir, 'skills', 'ebe'));
        if (atRoot) {
          const wellKnown = path.join(distDir, '.well-known', 'agent-skills');
          copyTree(skillDir, path.join(wellKnown, 'ebe'));
          const index = skillIndex(fs.readFileSync(skillFile));
          fs.writeFileSync(path.join(wellKnown, 'index.json'), `${JSON.stringify(index, null, 2)}\n`);
          logger.info('Agent Skill: skills/ebe/ and /.well-known/agent-skills/ (index.json with its digest).');
        } else {
          logger.info(`Agent Skill: skills/ebe/ (/.well-known/ is only written when the site is at the root of a domain).`);
        }
      },
    },
  };
}
