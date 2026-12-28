# Gives a test copy its full window size when the display is too small for it. A disconnected Windows
# session has a 640 x 480 display, and a window opened there shrinks to fit, which hides the buttons
# the checks click. Does nothing on a display that is large enough.
# Usage: size.ps1 -ProcessId N
param([int]$ProcessId)
Add-Type -AssemblyName System.Windows.Forms
$area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
if ($area.Width -ge 1400 -and $area.Height -ge 900) { exit }
Add-Type 'using System; using System.Runtime.InteropServices; public struct CobaltRect { public int L, T, R, B; } public class CobaltSize { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out CobaltRect r); [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out CobaltRect r); [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int t, uint flags); }'
foreach ($i in 1..60) {
    $p = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if (-not $p) { exit }
    if ($p.MainWindowHandle -ne 0) {
        Start-Sleep -Milliseconds 500
        # 1400 x 900 inside the frame, as on a large display
        $outer = New-Object CobaltRect; $inner = New-Object CobaltRect
        [void][CobaltSize]::GetWindowRect($p.MainWindowHandle, [ref]$outer)
        [void][CobaltSize]::GetClientRect($p.MainWindowHandle, [ref]$inner)
        $w = 1400 + ($outer.R - $outer.L) - $inner.R
        $h = 900 + ($outer.B - $outer.T) - $inner.B
        # no z-order change, no activation, and no WM_WINDOWPOSCHANGING, which would clamp the size
        [void][CobaltSize]::SetWindowPos($p.MainWindowHandle, [IntPtr]::Zero, 0, 0, $w, $h, 0x414)
        exit
    }
    Start-Sleep -Milliseconds 250
}
