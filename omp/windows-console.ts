import { dlopen } from "bun:ffi";

type Outcome = { status: "attached" } | { status: "unavailable"; reason: string };

export function activateConsole(): Outcome {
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
    if (user.symbols.IsIconic(handle)) user.symbols.ShowWindowAsync(handle, 9);
    if (user.symbols.GetForegroundWindow() !== handle) user.symbols.SetForegroundWindow(handle);
    return user.symbols.GetForegroundWindow() === handle
      ? { status: "attached" }
      : { status: "unavailable", reason: "Windows 未允许切换前台，请手动切回对应终端" };
  } finally {
    user.close();
    kernel.close();
  }
}
