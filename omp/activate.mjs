let result;
try {
  const { activation, ...target } = JSON.parse(await Bun.stdin.text());
  const match = /^(\d{1,5}):([0-9a-f-]{36})$/i.exec(activation ?? "");
  const port = Number(match?.[1]);
  if (!match || port < 1 || port > 65535) {
    result = { status: "unavailable", reason: "原生会话没有可验证的本机入口" };
  } else {
    const response = await fetch(`http://127.0.0.1:${port}/open`, {
      method: "POST",
      headers: { authorization: `Bearer ${match[2]}`, "content-type": "application/json" },
      body: JSON.stringify(target),
      redirect: "error",
      signal: AbortSignal.timeout(1200),
    });
    if (!response.ok) throw new Error();
    result = await response.json();
    if (result.status !== "attached" && result.status !== "unavailable") throw new Error();
  }
} catch {
  result = { status: "unavailable", reason: "原生会话未能确认入口，请从原窗口继续" };
}
console.log(JSON.stringify(result));
