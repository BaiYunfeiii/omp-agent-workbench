// Local source adapter. Keep the Gateway source credential in this process.
import { timingSafeEqual } from "node:crypto";

const configured = process.env.OMP_WORKBENCH_URL;
const sourceToken = process.env.OMP_WORKBENCH_SOURCE_TOKEN ?? "";
const incomingToken = process.env.OMP_WORKBENCH_LISTENER_TOKEN ?? "";
const port = Number(process.env.OMP_WORKBENCH_LISTENER_PORT ?? "0");
const origin = new URL(configured ?? "http://127.0.0.1:41741");
const validToken = /^[!-~]{24,}$/;

if (origin.protocol !== "http:" || origin.hostname !== "127.0.0.1" ||
    !origin.port || origin.pathname !== "/" || origin.username || origin.password ||
    origin.search || origin.hash) {
  throw new Error("Gateway must be a numeric loopback HTTP origin");
}
if (!validToken.test(sourceToken) || !validToken.test(incomingToken) || sourceToken === incomingToken) {
  throw new Error("set distinct source and listener credentials");
}
if (!Number.isInteger(port) || port < 0 || port > 65535) throw new Error("invalid listener port");

const bearer = Buffer.from(`Bearer ${incomingToken}`);
const server = Bun.serve({
  hostname: "127.0.0.1",
  port,
  maxRequestBodySize: 64 * 1024,
  async fetch(request) {
    if (request.method !== "POST" || new URL(request.url).pathname !== "/events") {
      return new Response(null, { status: 404 });
    }
    const supplied = Buffer.from(request.headers.get("authorization") ?? "");
    if (supplied.length !== bearer.length || !timingSafeEqual(supplied, bearer)) {
      return new Response(null, { status: 401 });
    }
    try {
      const accepted = await fetch(new URL("/v2/inbox", origin), {
        method: "POST",
        headers: {
          authorization: `Bearer ${sourceToken}`,
          "content-type": request.headers.get("content-type") ?? "application/json",
        },
        body: await request.arrayBuffer(),
        redirect: "error",
        signal: AbortSignal.timeout(3500),
      });
      return new Response(accepted.body, {
        status: accepted.status,
        headers: { "content-type": accepted.headers.get("content-type") ?? "application/json" },
      });
    } catch {
      return Response.json({ error: "Gateway response unavailable. Retry with the same event ID." },
        { status: 503 });
    }
  },
});
console.log(`OMP_WORKBENCH_LISTENER_URL=http://127.0.0.1:${server.port}`);
