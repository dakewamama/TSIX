const loopback = new Set(["127.0.0.1", "[::1]"]);

export function isLoopbackHost(hostname) {
  return loopback.has(hostname);
}

export function endpointUrl(value) {
  const url = URL.parse(value ?? "");
  if (!url || url.username || url.password || url.search || url.hash) return undefined;
  return url.protocol === "https:" || (url.protocol === "http:" && loopback.has(url.hostname)) ? url : undefined;
}
