# Move or close one window of a test copy, as its title bar would, also while the screen is locked.
# Usage: window.ps1 -ProcessId 123 -Title "Plan" -Do rect|close|move [-X 100 -Y 100 -W 800 -H 600]
param([int]$ProcessId, [string]$Title, [string]$Do = 'rect', [int]$X, [int]$Y, [int]$W, [int]$H)
Add-Type -TypeDefinition @'
using System; using System.Text; using System.Runtime.InteropServices;
public static class Win {
  public delegate bool Each(IntPtr h, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static string Run(uint pid, string title, string what, int x, int y, int w, int t) {
    SetProcessDPIAware();
    string said = "none";
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != pid || !IsWindowVisible(h)) return true;
      var s = new StringBuilder(300); GetWindowText(h, s, 300);
      if (!s.ToString().StartsWith(title)) return true;
      if (what == "close") PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero);
      if (what == "move") SetWindowPos(h, IntPtr.Zero, x, y, w, t, 0x14);
      Rect r; GetWindowRect(h, out r);
      said = r.L + " " + r.T + " " + (r.R - r.L) + " " + (r.B - r.T);
      return false;
    }, IntPtr.Zero);
    return said;
  }
}
'@
[Win]::Run($ProcessId, $Title, $Do, $X, $Y, $W, $H)
