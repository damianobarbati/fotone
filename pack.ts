import { chmod, copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import manifest from './packages/fotone/package.json' with { type: 'json' };

const { version } = manifest;
const root = import.meta.dirname;
const packageRoot = join(root, 'packages/fotone');

const binaries = {
  'fotone-darwin-arm64': 'target/release/fotone',
  'fotone-linux-x64': 'target/x86_64-unknown-linux-musl/release/fotone',
  'fotone-linux-arm64': 'target/aarch64-unknown-linux-musl/release/fotone',
};

const syncCargoVersion = async () => {
  const files = [
    { name: 'Cargo.toml', pattern: /^(?<prefix>\[package\]\r?\nname = "fotone"\r?\nversion = ")[^"\r\n]+"$/m },
    { name: 'Cargo.lock', pattern: /^(?<prefix>\[\[package\]\]\r?\nname = "fotone"\r?\nversion = ")[^"\r\n]+"$/m },
  ];

  const updates: { path: string; updated: string }[] = [];

  for (const { name, pattern } of files) {
    const path = join(packageRoot, name);
    const content = await readFile(path, 'utf8');

    if (!pattern.test(content)) {
      throw new Error(`Cannot find the fotone version in ${name}.`);
    }

    const updated = content.replace(pattern, `$<prefix>${version}"`);

    if (updated !== content) {
      updates.push({ path, updated });
    }
  }

  for (const { path, updated } of updates) {
    await writeFile(path, updated);
  }
};

const pack = async () => {
  const sourceReadme = await readFile(join(root, 'README.md'), 'utf8');
  const [intro] = sourceReadme.split(/^## Development[ \t]*\r?$/m, 1);
  const bin = join(packageRoot, 'bin');

  await mkdir(bin, { recursive: true });

  for (const [name, source] of Object.entries(binaries)) {
    const executable = join(bin, name);

    await copyFile(join(packageRoot, source), executable);
    await chmod(executable, 0o755);
  }

  const launcher = join(packageRoot, 'cli.js');

  await copyFile(join(packageRoot, 'npm/cli.js'), launcher);
  await chmod(launcher, 0o755);
  await writeFile(join(packageRoot, 'README.md'), `${intro.trimEnd()}\n`);
};

await syncCargoVersion();

if (process.argv[2] !== '--sync-version') {
  await pack();
}
