// Loopback-only development token issuer for the MCP Streamable HTTP server (AP-05, ADR 0044).
//
// Serves a JWKS on 127.0.0.1 and prints one access token for MCP Inspector's bearer token field.
// It is not an authorization server: there is no OAuth flow, no client registration and no Client
// ID Metadata Documents. It stands in only until TSIX configures a real one.
//
//   node tools/scripts/mcp-dev-issuer.mjs --resource http://127.0.0.1:8787/mcp --subject acme/worker
//
// Keep it running while the MCP server is up; the signing key lives only in this process.
import { createServer } from "node:http";
import { once } from "node:events";
import { createRequire } from "node:module";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const LOOPBACK = /^http:\/\/127\.0\.0\.1:\d+\//;

async function loadJose() {
  const require = createRequire(join(repoRoot, "apps", "mcp-server", "package.json"));
  return import(pathToFileURL(require.resolve("jose")).href);
}

/** Starts the JWKS server and returns the issuer, its JWKS URL and a token signer. */
export async function startDevIssuer({ port = 0 } = {}) {
  const { SignJWT, exportJWK, generateKeyPair } = await loadJose();
  const { publicKey, privateKey } = await generateKeyPair("ES256");
  const jwks = JSON.stringify({ keys: [{ ...(await exportJWK(publicKey)), kid: "tsix-dev", alg: "ES256", use: "sig" }] });
  const server = createServer((request, response) => {
    if (request.url !== "/jwks.json") {
      response.statusCode = 404;
      response.end();
      return;
    }
    response.setHeader("content-type", "application/json");
    response.end(jwks);
  }).listen(port, "127.0.0.1");
  await once(server, "listening");
  const issuer = `http://127.0.0.1:${server.address().port}`;
  const sign = ({ resource, subject, scope = "budget:read", expires = "1h" }) => {
    if (!LOOPBACK.test(resource)) throw new Error("the development issuer signs tokens only for a loopback resource URL");
    return new SignJWT({ scope })
      .setProtectedHeader({ alg: "ES256", kid: "tsix-dev" })
      .setIssuer(issuer)
      .setAudience(resource)
      .setSubject(subject)
      .setIssuedAt()
      .setExpirationTime(expires)
      .sign(privateKey);
  };
  return { issuer, jwksUrl: `${issuer}/jwks.json`, sign, close: () => server.close() };
}

const isMain = process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isMain) {
  const { values } = parseArgs({
    options: {
      resource: { type: "string", default: "http://127.0.0.1:8787/mcp" },
      subject: { type: "string" },
      scope: { type: "string", default: "budget:read" },
      port: { type: "string", default: "8788" },
    },
  });
  if (!values.subject) throw new Error("--subject <organization_id>/<agent_id> is required");
  const issuer = await startDevIssuer({ port: Number(values.port) });
  const token = await issuer.sign({ resource: values.resource, subject: values.subject, scope: values.scope });
  console.log(`TSIX_MCP_RESOURCE_URL=${values.resource}`);
  console.log(`TSIX_MCP_OAUTH_ISSUER=${issuer.issuer}`);
  console.log(`TSIX_MCP_OAUTH_JWKS_URL=${issuer.jwksUrl}`);
  console.log(`\nBearer token (1 hour, sub ${values.subject}, scope ${values.scope}):\n${token}`);
  console.log("\nLeave this running; Ctrl+C stops the JWKS server and invalidates the token.");
}
