# Fotone

⚡ The fastest one-command static web server in the world. ⚡  
One command. All the power.

**Fotone** is built in Rust and runs on Apple Silicon, Linux x64, and Linux ARM64.

[Documentation and benchmarks here.](https://damianobarbati.github.io/fotone/)

## Why Fotone

Fotone is a minimal static web server written in Rust. It runs without Node.js and serves "Hello, world!" from a Docker
image under 4 MB. In our benchmarks, Fotone outperformed every static web server from npm that we tested.  
Fotone can redirect visitors from `/` to a language your site supports based on their browser preferences.  
It serves precompressed Brotli and gzip assets and supports SPA fallback, cache headers, COOP and COEP headers.  
If your app needs different settings in staging and production, Fotone can expose selected environment variables to the
browser at runtime, so you can use the same image in both.

## Usage

```sh
npx fotone ./dist --port 8080
npx fotone --help
```

## CLI Reference

```text
Usage:
  fotone <root> [options]

Options:
  Option                                   Default  Description
  --host <host>                            0.0.0.0  Bind address
  --port <port>                            0        Bind TCP port (0 lets the OS choose)
  --spa[=<file>]                           off      Enable SPA fallback to index.html
  --langs <tags>                           none     Redirect / by browser language. Use comma-separated tags with the default first.
  --rewrite <pattern>=<replacement>        none     Rewrite matching URLs to local paths (repeatable)
  --redirect <source>=<target>[=<status>]  none     Redirect matching URLs (repeatable, default status: 302)
  -H, --header <name:value>                none     Add a response header (repeatable)
  --auth <user:password|htpasswd>          none     Enable Basic Auth with a password or htpasswd bcrypt record
  --auth-include <path-or-glob>            none     Include Basic Auth only for matching paths (repeatable)
  --auth-exclude <path-or-glob>            none     Exclude Basic Auth for matching paths (repeatable)
  --cors                                   off      Set Access-Control-Allow-Origin
  --coop                                   off      Set Cross-Origin-Opener-Policy
  --coep                                   off      Set Cross-Origin-Opener-Policy and Cross-Origin-Embedder-Policy
  --pna                                    off      Set Access-Control-Allow-Private-Network
  -i, --immutable                          off      Set Cache-Control: immutable
  -m, --maxage <seconds>                   none     Set Cache-Control: max-age=<seconds>
  -t, --timeout <seconds>                  30       Set idle timeout in seconds (0 disables it)
  --env-json <names>                       none     Expose comma-separated environment variables as JSON at /env
  -q, --quiet                              off      Suppress output and logs
  -c, --config <file>                      none     Load a JSON configuration file
  -h, --help                               off      Show help
  -v, --version                            off      Show version
```

## Development

Use pnpm 12.31.0 from the repository root.

| Command                         | Purpose                           |
| ------------------------------- | --------------------------------- |
| `pnpm install`                  | Install workspace dependencies.   |
| `pnpm dev`                      | Start development.                |
| `pnpm build`                    | Build all packages.               |
| `pnpm lint`                     | Apply safe fixes and check types. |
| `pnpm test`                     | Run the test suites.              |
| `pnpm bump <patch/minor/major>` | Increment the patch version.      |
| `pnpm release`                  | Publish to npm in GitHub Actions. |

Run `pnpm build` before the first check. CI fails if lint changes tracked files.

Install Rust and Cargo before building. Run `pnpm dev` to start the demo and the [website](http://localhost:3001).
See the [reference and benchmarks](https://damianobarbati.github.io/fotone/). Run `pnpm benchmark` for local measurements.
The release job collects the macOS ARM64, Linux x64 and Linux ARM64 executables before packaging.

## Release

1. Start with a clean working tree. Run one `pnpm bump` command and check that the root and public package versions match.
2. Commit the changes and merge them into `main`.
3. On the merged commit, create and push the matching tag.

```sh
tag="v$(node -p 'JSON.parse(process.getBuiltinModule("fs").readFileSync("package.json")).version')"
git tag "$tag"
git push origin "$tag"
```

GitHub Actions runs `test`, checks the tag and runs `pnpm release`.
Set the repository secret `NPM_TOKEN` and set `NPM_PACKAGE_MANIFEST` to `packages/fotone/package.json`.
Set `PAGES_PATH` to `packages/website/dist` for the `pages` job on pushes to `main`.
