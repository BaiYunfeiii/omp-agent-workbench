import { dlopen } from "bun:ffi";

type Outcome = { status: "attached" } | { status: "unavailable"; reason: string };

export async function activateConsole(isCurrent: () => boolean): Promise<Outcome> {
  if (process.platform !== "win32") return { status: "unavailable", reason: "请切回原生 OMP 终端" };
  const kernel = dlopen("kernel32.dll", { GetConsoleWindow: { args: [], returns: "ptr" } });
  const user = dlopen("user32.dll", {
    GetForegroundWindow: { args: [], returns: "ptr" },
    IsWindowVisible: { args: ["ptr"], returns: "i32" },
    IsIconic: { args: ["ptr"], returns: "i32" },
    SetForegroundWindow: { args: ["ptr"], returns: "i32" },
    ShowWindowAsync: { args: ["ptr", "i32"], returns: "i32" },
  });
  try {
    const handle = kernel.symbols.GetConsoleWindow();
    if (!handle || !user.symbols.IsWindowVisible(handle)) {
      return { status: "unavailable", reason: "已核对原生会话，请手动切回对应终端" };
    }
    const changed: Outcome = { status: "unavailable", reason: "当前原生会话的身份已变化" };
    if (!isCurrent()) return changed;
    // SW_RESTORE requests both restoration and activation. Make one request,
    // then observe the exact console because cross-thread activation is asynchronous.
    if (user.symbols.IsIconic(handle)) user.symbols.ShowWindowAsync(handle, 9);
    else if (user.symbols.GetForegroundWindow() !== handle) user.symbols.SetForegroundWindow(handle);
    const deadline = performance.now() + 240;
    while (performance.now() <= deadline) {
      if (kernel.symbols.GetConsoleWindow() !== handle || !user.symbols.IsWindowVisible(handle)) return changed;
      if (user.symbols.GetForegroundWindow() === handle && !user.symbols.IsIconic(handle)) {
        return isCurrent() ? { status: "attached" } : changed;
      }
      const remaining = deadline - performance.now();
      if (remaining <= 0) break;
      await Bun.sleep(Math.min(20, remaining));
    }
    return isCurrent()
      ? { status: "unavailable", reason: "未确认原生窗口已切到前台，请手动切回对应终端" }
      : changed;
  } finally {
    user.close();
    kernel.close();
  }
}
