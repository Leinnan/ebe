/**
 * The commit the site was built from: `GITHUB_SHA` in GitHub Actions, otherwise what git
 * says, otherwise nothing (a build from a source archive).
 */
import { execSync } from 'node:child_process';

export interface BuildCommit {
  sha: string;
  short: string;
}

function readCommit(): BuildCommit | undefined {
  const fromEnv = process.env.GITHUB_SHA?.trim();
  if (fromEnv && /^[0-9a-f]{7,40}$/i.test(fromEnv)) {
    return { sha: fromEnv, short: fromEnv.slice(0, 7) };
  }
  try {
    const sha = execSync('git rev-parse HEAD', { stdio: ['ignore', 'pipe', 'ignore'] })
      .toString()
      .trim();
    const short = execSync('git rev-parse --short HEAD', { stdio: ['ignore', 'pipe', 'ignore'] })
      .toString()
      .trim();
    if (/^[0-9a-f]{40}$/.test(sha) && short) return { sha, short };
  } catch {
    // Not a git checkout, or no git.
  }
  return undefined;
}

export const BUILD_COMMIT = readCommit();
