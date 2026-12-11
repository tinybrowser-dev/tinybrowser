import { createReadStream, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize, resolve, sep } from "node:path";

const TYPES = new Map([
  [".css", "text/css; charset=utf-8"],
  [".gif", "image/gif"],
  [".htm", "text/html; charset=utf-8"],
  [".html", "text/html; charset=utf-8"],
  [".ico", "image/x-icon"],
  [".js", "text/javascript; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".md", "text/markdown; charset=utf-8"],
  [".png", "image/png"],
  [".svg", "image/svg+xml"],
  [".txt", "text/plain; charset=utf-8"],
  [".wasm", "application/wasm"],
  [".xml", "application/xml; charset=utf-8"],
]);

function target(root, pathname) {
  let path = decodeURIComponent(pathname.split("?")[0]);
  if (path.startsWith("/extensions/api_test/")) path = path.slice("/extensions/api_test".length);
  else if (path.startsWith("/extensions/")) path = path.slice("/extensions".length);
  const file = resolve(root, `.${normalize(path)}`);
  if (file !== root && !file.startsWith(`${root}${sep}`)) return null;
  try {
    return statSync(file).isFile() ? file : null;
  } catch {
    return null;
  }
}

export async function startTestServer(root) {
  const missing = new Set();
  const server = createServer((request, response) => {
    const file = target(resolve(root), request.url ?? "/");
    if (file === null) {
      missing.add(request.url ?? "/");
      response.writeHead(404, { "content-type": "text/plain" });
      response.end("not found");
      return;
    }
    response.writeHead(200, {
      "access-control-allow-origin": "*",
      "cache-control": "no-store",
      "content-type": TYPES.get(extname(file).toLowerCase()) ?? "application/octet-stream",
    });
    createReadStream(file).pipe(response);
  });
  await new Promise((resolveListening, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolveListening);
  });
  const address = server.address();
  return {
    origin: `http://127.0.0.1:${address.port}`,
    port: address.port,
    missingRequests: () => [...missing],
    close: () => new Promise((resolveClose) => server.close(resolveClose)),
  };
}
