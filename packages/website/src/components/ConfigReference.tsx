import cx from 'clsx-tw';
import { Code, FadeIn } from 'nano-ux';
import { ReferenceTable } from './ReferenceTable.tsx';

const example = {
  dist: './dist',
  port: 8080,
  spa: true,
  envJson: 'API_URL,APP_ENV',
  languageRedirect: { default: '/en/home', en: '/en/home', it: '/it/benvenuto' },
  headers: [{ paths: ['/assets/**'], 'Cache-Control': 'public, max-age=86400' }],
  redirects: [{ source: '/old/:path*', destination: '/guide/:path', status: 301 }],
};

const columns = [
  { label: 'Option' },
  { label: 'Type', nowrap: true },
  { label: 'Default', nowrap: true },
  { label: 'Description' },
];

const options: [string, string, string, string][] = [
  ['dist', 'string', 'Required without CLI root', 'Static directory. A positional CLI directory overrides this value.'],
  ['host', 'string', 'HOST or "0.0.0.0"', 'Bind address.'],
  ['port', 'integer', 'PORT or 0', 'Bind TCP port from 0 to 65535. Port 0 lets the OS choose.'],
  [
    'spa',
    'boolean or string',
    'false',
    'Use true for index.html, a file path for a custom fallback, or false to disable it.',
  ],
  ['langs', 'string', 'none', 'Comma-separated language tags, with the default first. Overrides languageRedirect.'],
  ['rewrite', 'string[]', '[]', 'CLI-style rules: ["/from=/to"]. Runs before structured rewrites.'],
  [
    'redirect',
    'string[]',
    '[]',
    'CLI-style rules: ["/old=/new=301"]. Status defaults to 302. Runs before structured redirects.',
  ],
  ['header', 'string[]', '[]', 'Response headers: ["X-Example: value"]. Applies before structured headers.'],
  ['auth', 'string', 'none', 'Basic Auth credentials as user:password or an Apache bcrypt record.'],
  ['authInclude', 'string[]', '[]', 'Protect only matching paths with Basic Auth.'],
  ['authExclude', 'string[]', '[]', 'Exclude matching paths from Basic Auth.'],
  ['cors', 'boolean', 'false', 'Set Access-Control-Allow-Origin.'],
  ['coop', 'boolean', 'false', 'Set Cross-Origin-Opener-Policy.'],
  ['coep', 'boolean', 'false', 'Set Cross-Origin-Opener-Policy and Cross-Origin-Embedder-Policy.'],
  ['pna', 'boolean', 'false', 'Set Access-Control-Allow-Private-Network.'],
  ['immutable', 'boolean', 'false', 'Add immutable to Cache-Control.'],
  ['maxage', 'integer', 'none', 'Cache max-age in seconds, from 0 to 2147483647.'],
  ['timeout', 'integer', '30', 'Idle timeout in seconds, from 0 to 2147483. Use 0 to disable it.'],
  ['envJson', 'string', 'none', 'Comma-separated environment variable names to expose as JSON at /env.'],
  ['quiet', 'boolean', 'false', 'Suppress output and logs.'],
  ['help', 'boolean', 'false', 'Show help and exit. Does not require dist.'],
  ['version', 'boolean', 'false', 'Show the version and exit. Does not require dist.'],
  [
    'basePath',
    'string',
    '"/"',
    'Public URL prefix for static files. Start with / and omit the trailing slash except for /. The health endpoint stays at /health.',
  ],
  [
    'trustedProxies',
    'string[]',
    '[]',
    'IPv4 or IPv6 addresses and CIDR ranges. Fotone uses X-Forwarded-For to determine the client IP only if the direct peer is trusted.',
  ],
  ['extensionFallback', 'boolean', 'true', 'Try the .html file when an extensionless path has no exact file.'],
  ['cleanUrls', 'boolean', 'true', 'Redirect requests for existing .html files to URLs without the extension.'],
  [
    'stripTrailingSlash',
    'boolean',
    'true',
    'Redirect paths with a trailing slash to the path without it. Keep the slash on /.',
  ],
  [
    'spaExcludes',
    'string[]',
    '[]',
    'Public path patterns that skip SPA fallback. Applies when spa or --spa is enabled.',
  ],
  ['headers', 'object[]', '[]', 'Set or remove response headers for matching public paths.'],
  ['rewrites', 'object[]', '[]', 'Serve a local path under the static root without changing the browser URL.'],
  ['redirects', 'object[]', '[]', 'Send the browser to a local path or an absolute HTTP or HTTPS URL.'],
  [
    'languageRedirect',
    'object',
    'off',
    'Redirect requests for / based on Accept-Language. Use langs or --langs to override these destinations. Explicit redirects take precedence.',
  ],
];

const ruleFields: [string, string, string, string][] = [
  [
    'headers[].paths',
    'string[]',
    'Required',
    'One or more public path patterns. Apply the rule once if any pattern matches.',
  ],
  [
    'headers[].<name>',
    'string or null',
    'Optional',
    'Use the header name as the key. Set a string value or use null to remove a value set earlier. Fotone reserves framing and encoding headers.',
  ],
  ['rewrites[].source', 'string', 'Required', 'Public path pattern to match.'],
  ['rewrites[].destination', 'string', 'Required', 'Local path starting with /, relative to the static root.'],
  ['redirects[].source', 'string', 'Required', 'Public path pattern to match.'],
  ['redirects[].destination', 'string', 'Required', 'Local path starting with / or an absolute HTTP or HTTPS URL.'],
  ['redirects[].status', 'number', '302', 'Allowed status codes are 301, 302, 303, 307, and 308.'],
  ['languageRedirect.default', 'string', 'Required', 'Local path to use when no configured language matches.'],
  [
    'languageRedirect.<tag>',
    'string',
    'Optional',
    'Use a lowercase language tag as the key and a local path as its value. The redirect keeps the original query string.',
  ],
];

type ConfigReferenceProps = { className?: string };

export const ConfigReference = ({ className }: ConfigReferenceProps) => {
  const result = (
    <FadeIn id="config-reference" className={cx('doc-section', className)} aria-labelledby="configuration">
      <div>
        <h2 id="configuration">Config Reference</h2>
        <p>
          Fotone loads <code>./fotone.json</code> from the working directory when the file exists. Use{' '}
          <code>--config</code> to select a different file. An explicit config file must exist. All CLI options except{' '}
          <code>config</code> are supported as camelCase keys. Fotone rejects unknown keys and invalid types.
        </p>
        <p>
          Set <code>dist</code> in the config or pass a CLI root directory. Relative paths use the working directory,
          including when the config file is in another directory. CLI values override config values. Repeated CLI
          options replace the corresponding config array.
        </p>
        <p>
          For host and port, the order is CLI, config, environment, then default. Fotone reads <code>.env</code> from
          the working directory; process environment values take priority. <code>envJson</code> selects existing
          variables and fails if a selected variable is missing. CLI <code>--help</code> and <code>--version</code>
          skip config loading.
        </p>
        <Code language="bash" copyable text="npx fotone" />
      </div>
      <ReferenceTable label="JSON configuration options" columns={columns} rows={options} />
      <div>
        <h3 className="mb-3 text-lg font-semibold">Rule fields</h3>
        <ReferenceTable label="JSON configuration rule fields" columns={columns} rows={ruleFields} />
      </div>
      <div className="section-copy">
        <p>
          Rules match public paths using exact paths, globs such as <code>/assets/**</code>, or named segments such as{' '}
          <code>/users/:id</code>. A final <code>:path*</code> captures zero or more segments. Use <code>:path</code> in
          the rewrite or redirect destination to insert the captured value.
        </p>
        <p>
          Redirects run before rewrites. For each rule type, the first match wins. Fotone checks <code>rewrite</code>{' '}
          and <code>redirect</code> rules before their structured <code>rewrites</code> and <code>redirects</code>{' '}
          rules. Header rules run in file order after generated headers and <code>header</code> entries.
        </p>
      </div>
      <Code language="json" copyable text={JSON.stringify(example, null, 2)} />
    </FadeIn>
  );

  return result;
};
