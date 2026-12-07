<#
.SYNOPSIS
End-to-end test on a real Windows desktop: presses the shortcut with simulated
keys, plays a WAV file in place of the microphone, and checks that the words
land in a text box.

.DESCRIPTION
Covers hold-to-talk, the clipboard being restored, a quick tap being thrown
away, Escape cancelling, double-tap hands-free mode, holding a side mouse
button with an image on the clipboard, and typing instead of pasting
(insert = "type"), which must leave the clipboard alone, and switching a
setting off in the settings panel.

Presswrite runs with its own settings and log in a temporary folder, so yours
aren't touched. Quit Presswrite first if it's running. Don't use the keyboard
or mouse while the test runs.

.EXAMPLE
.\scripts\e2e-test.ps1 -Wav jfk.wav -Expect 'fellow Americans' -Gpu
#>
param(
    [Parameter(Mandatory)] [string] $Wav,
    # A phrase the transcript must contain.
    [Parameter(Mandatory)] [string] $Expect,
    [string] $Model,
    [switch] $Gpu,
    [string] $Exe,
    # How long to hold the shortcut. Make it a little longer than the WAV.
    [double] $HoldSeconds = 12,
    # Saves a picture of the screen here while the live preview is showing.
    [string] $Screenshot,
    # Saves a picture of the screen here with the settings panel open.
    [string] $PanelScreenshot
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $Exe) { $Exe = Join-Path $root 'app\presswrite.exe' }
if (-not $Model) { $Model = Join-Path $root 'app\models\parakeet-tdt-0.6b-v2-int8' }
$Wav = (Resolve-Path $Wav).Path
$Model = (Resolve-Path $Model).Path
$Exe = (Resolve-Path $Exe).Path

$work = Join-Path ([IO.Path]::GetTempPath()) "presswrite-e2e-$PID"
New-Item -ItemType Directory -Force (Join-Path $work 'Presswrite') | Out-Null
$log = Join-Path $work 'Presswrite\presswrite.log'
$output = Join-Path $work 'textbox.txt'
$useGpu = if ($Gpu) { 'true' } else { 'false' }
function Write-Config([string] $insert) {
    # A TOML literal string ('...') keeps the backslashes in a Windows path.
    [IO.File]::WriteAllText((Join-Path $work 'Presswrite\config.toml'),
        "shortcut = `"Ctrl+Shift+Space`"`nmouse_shortcut = `"Mouse4`"`nmodel = '$Model'`nuse_gpu = $useGpu`ninsert = `"$insert`"`n")
}
Write-Config 'paste'

# The text box runs in its own process, like any app you'd dictate into.
# It saves its text to a file a few times a second so this script can read it.
$formScript = Join-Path $work 'textbox.ps1'
@'
param($Output)
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Presswrite end-to-end test'
$form.Width = 900
$form.Height = 300
$form.StartPosition = 'CenterScreen'
$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = 'Fill'
$form.Controls.Add($box)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 200
$timer.Add_Tick({ try { [IO.File]::WriteAllText($Output, $box.Text) } catch {} })
$timer.Start()
$form.Add_Shown({ $form.Activate(); $box.Focus() | Out-Null })
[System.Windows.Forms.Application]::Run($form)
'@ | Set-Content -LiteralPath $formScript

Add-Type -Namespace E2E -Name User32 -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
[DllImport("user32.dll")] public static extern IntPtr FindWindow(string className, string title);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wparam, IntPtr lparam);
public struct RECT { public int Left, Top, Right, Bottom; }
'@

$CTRL = 0x11; $SHIFT = 0x10; $SPACE = 0x20; $ESCAPE = 0x1B; $END = 0x23
function Key([byte] $key, [switch] $Up) {
    [E2E.User32]::keybd_event($key, 0, $(if ($Up) { 2 } else { 0 }), [UIntPtr]::Zero)
}
function Press-Shortcut { Key $CTRL; Key $SHIFT; Key $SPACE }
function Release-Shortcut { Key $SPACE -Up; Key $SHIFT -Up; Key $CTRL -Up }

function Log-Count([string] $text) {
    if (-not (Test-Path $log)) { return 0 }
    @(Select-String -LiteralPath $log -SimpleMatch $text).Count
}
function Box-Count {
    try { $text = [IO.File]::ReadAllText($output) } catch { return 0 }
    [regex]::Matches($text, [regex]::Escape($Expect), 'IgnoreCase').Count
}
function Wait-Until([scriptblock] $condition, [double] $seconds, [string] $what) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        if (& $condition) { return }
        if ($app -and $app.HasExited) { throw "Presswrite exited (code $($app.ExitCode)) while waiting for $what" }
        if ((Log-Count 'Warning:') -gt 0) { throw "Presswrite showed a warning while waiting for $what" }
        Start-Sleep -Milliseconds 200
    }
    throw "Timed out after $seconds s waiting for $what"
}
function Focus-TextBox {
    $window = $form.MainWindowHandle
    [E2E.User32]::SetForegroundWindow($window) | Out-Null
    $rect = New-Object E2E.User32+RECT
    [E2E.User32]::GetWindowRect($window, [ref] $rect) | Out-Null
    # Click inside the text box, the most reliable way to give it focus.
    [E2E.User32]::SetCursorPos([int](($rect.Left + $rect.Right) / 2), [int](($rect.Top + $rect.Bottom) / 2) + 20) | Out-Null
    [E2E.User32]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)
    [E2E.User32]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    if ([E2E.User32]::GetForegroundWindow() -ne $window) { throw 'Could not bring the test text box to the front' }
    # The click put the cursor mid-text. Move it to the end, after earlier dictations.
    Key $CTRL; Key $END; Key $END -Up; Key $CTRL -Up
    Start-Sleep -Milliseconds 100
}
function Last-Delivery {
    (Select-String -LiteralPath $log -SimpleMatch 'after release' | Select-Object -Last 1).Line
}
function Step([string] $name) { Write-Host "-- $name" }
function Start-Presswrite {
    $saved = $env:APPDATA
    $env:APPDATA = $work
    $env:PRESSWRITE_TEST_AUDIO = $Wav
    try { Start-Process $Exe -PassThru } finally {
        $env:APPDATA = $saved
        Remove-Item Env:\PRESSWRITE_TEST_AUDIO
    }
}
function Save-Screen([string] $path) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [System.Drawing.Graphics]::FromImage($image)
    $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $image.Save($path)
    $graphics.Dispose()
    $image.Dispose()
    Write-Host "Saved the screen to $path"
}
# The Windows Forms clipboard needs a single-threaded apartment, so it runs in a child process.
function Invoke-Sta([string] $command) {
    & (Get-Process -Id $PID).Path -NoProfile -STA -Command "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $command"
}

$app = $null
$form = $null
$failed = $false
$started = Get-Date
try {
    Set-Clipboard -Value 'clipboard before dictation'

    Step 'Open a text box'
    $shell = (Get-Process -Id $PID).Path
    $form = Start-Process $shell -PassThru -ArgumentList @(
        '-NoProfile', '-STA', '-ExecutionPolicy', 'Bypass', '-File', "`"$formScript`"", '-Output', "`"$output`"")
    Wait-Until { $form.Refresh(); $form.MainWindowHandle -ne [IntPtr]::Zero } 30 'the text box'

    Step 'Start Presswrite and load the model'
    $app = Start-Presswrite
    Wait-Until { (Log-Count 'Speech model ready') -gt 0 } 180 'the speech model'

    Step 'Hold to talk'
    Focus-TextBox
    Press-Shortcut
    Start-Sleep -Seconds $HoldSeconds
    Release-Shortcut
    Wait-Until { (Log-Count 'after release') -ge 1 } 120 'the first dictation'
    if ((Last-Delivery) -notmatch 'Inserted') { throw "Not inserted: $(Last-Delivery)" }
    Wait-Until { (Box-Count) -ge 1 } 5 "'$Expect' in the text box"
    Start-Sleep -Milliseconds 1500
    $clipboard = Get-Clipboard -Raw
    if ($clipboard -ne 'clipboard before dictation') { throw "The clipboard wasn't restored. It holds: $clipboard" }

    Step 'A quick tap is thrown away'
    $taps = Log-Count 'Quick tap'
    Press-Shortcut
    Start-Sleep -Milliseconds 100
    Release-Shortcut
    Wait-Until { (Log-Count 'Quick tap') -gt $taps } 5 'the tap to be discarded'
    Start-Sleep -Milliseconds 600

    Step 'Escape cancels'
    Press-Shortcut
    Start-Sleep -Seconds 2
    Key $ESCAPE
    Key $ESCAPE -Up
    Start-Sleep -Milliseconds 300
    Release-Shortcut
    Wait-Until { (Log-Count 'Cancelled with Escape') -ge 1 } 5 'Escape to cancel'
    Start-Sleep -Seconds 3
    if ((Box-Count) -ne 1) { throw 'Text arrived from a tap or a cancelled dictation' }

    Step 'Double-tap for hands-free, then tap to stop'
    Focus-TextBox
    Key $CTRL; Key $SHIFT
    Key $SPACE; Start-Sleep -Milliseconds 80; Key $SPACE -Up
    Start-Sleep -Milliseconds 80
    Key $SPACE; Start-Sleep -Milliseconds 80; Key $SPACE -Up
    Key $SHIFT -Up; Key $CTRL -Up
    Start-Sleep -Seconds $HoldSeconds
    # The WAV has ended. Once the pause's decode is done, the preview shows the words.
    if ($Screenshot) {
        Start-Sleep -Seconds 4
        Save-Screen $Screenshot
    }
    Press-Shortcut
    Start-Sleep -Milliseconds 80
    Release-Shortcut
    Wait-Until { (Log-Count 'after release') -ge 2 } 120 'the hands-free dictation'
    if ((Last-Delivery) -notmatch 'Inserted') { throw "Not inserted: $(Last-Delivery)" }
    Wait-Until { (Box-Count) -ge 2 } 5 "'$Expect' twice in the text box"

    Step 'Hold the side mouse button, with an image on the clipboard'
    Invoke-Sta '$image = New-Object System.Drawing.Bitmap 8, 8; $image.SetPixel(1, 1, [System.Drawing.Color]::Red); [System.Windows.Forms.Clipboard]::SetImage($image)'
    Focus-TextBox
    [E2E.User32]::mouse_event(0x80, 0, 0, 1, [UIntPtr]::Zero)   # XBUTTON1 down
    Start-Sleep -Seconds $HoldSeconds
    [E2E.User32]::mouse_event(0x100, 0, 0, 1, [UIntPtr]::Zero)  # XBUTTON1 up
    Wait-Until { (Log-Count 'after release') -ge 3 } 120 'the mouse dictation'
    if ((Last-Delivery) -notmatch 'Inserted') { throw "Not inserted: $(Last-Delivery)" }
    Wait-Until { (Box-Count) -ge 3 } 5 "'$Expect' three times in the text box"
    Start-Sleep -Milliseconds 1500
    $restored = Invoke-Sta '[System.Windows.Forms.Clipboard]::ContainsImage()'
    if ("$restored".Trim() -ne 'True') { throw "The image on the clipboard wasn't restored" }

    Step 'Type instead of paste, leaving the clipboard alone'
    Stop-Process -Id $app.Id -Force
    $app.WaitForExit()
    Write-Config 'type'
    Set-Clipboard -Value 'clipboard before typing'
    $app = Start-Presswrite
    Wait-Until { (Log-Count 'Speech model ready') -ge 2 } 180 'the speech model to load again'
    Focus-TextBox
    Press-Shortcut
    Start-Sleep -Seconds $HoldSeconds
    Release-Shortcut
    Wait-Until { (Log-Count 'after release') -ge 4 } 120 'the typed dictation'
    if ((Last-Delivery) -notmatch 'Typed') { throw "Not typed: $(Last-Delivery)" }
    Wait-Until { (Box-Count) -ge 4 } 10 "'$Expect' four times in the text box"
    $clipboard = Get-Clipboard -Raw
    if ($clipboard -ne 'clipboard before typing') { throw "Typing changed the clipboard. It holds: $clipboard" }

    Step 'Open the settings panel from the tray icon and switch off live preview'
    Add-Type -AssemblyName System.Windows.Forms
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    # The panel opens in the corner nearest the pointer, as by the clock.
    [E2E.User32]::SetCursorPos($screen.Right - 40, $screen.Bottom - 10) | Out-Null
    $main = [E2E.User32]::FindWindow('PresswriteMain', [NullString]::Value)
    # The tray icon's left click: WM_APP + 2 with WM_LBUTTONUP.
    [E2E.User32]::PostMessage($main, 0x8002, [IntPtr]1, [IntPtr]0x202) | Out-Null
    Wait-Until { [E2E.User32]::FindWindow('PresswriteSettings', [NullString]::Value) -ne [IntPtr]::Zero } 5 'the settings panel'
    $panel = [E2E.User32]::FindWindow('PresswriteSettings', [NullString]::Value)
    Start-Sleep -Milliseconds 500
    if ($PanelScreenshot) { Save-Screen $PanelScreenshot }
    $frame = New-Object E2E.User32+RECT
    [E2E.User32]::GetWindowRect($panel, [ref] $frame) | Out-Null
    # The Live preview switch: the header (56), a section (28), three rows (36
    # each) and another section (28) are above it, at 100% scaling.
    $scale = ($frame.Right - $frame.Left) / 360
    [E2E.User32]::SetCursorPos($frame.Left + [int](180 * $scale), $frame.Top + [int](238 * $scale)) | Out-Null
    Start-Sleep -Milliseconds 200
    [E2E.User32]::mouse_event(0x2, 0, 0, 0, [UIntPtr]::Zero)
    [E2E.User32]::mouse_event(0x4, 0, 0, 0, [UIntPtr]::Zero)
    $settings = Join-Path $work 'Presswrite\config.toml'
    Wait-Until { (Get-Content -Raw $settings) -match '(?m)^live_preview = false' } 5 'live_preview = false in the settings file'
    Wait-Until { (Log-Count 'Set live_preview to false') -ge 1 } 5 'the change in the log'
    Key $ESCAPE; Key $ESCAPE -Up
    Wait-Until { [E2E.User32]::FindWindow('PresswriteSettings', [NullString]::Value) -eq [IntPtr]::Zero } 5 'the panel to close'

    Write-Host ''
    Write-Host 'PASSED. The text box holds:'
    Write-Host ([IO.File]::ReadAllText($output))
} catch {
    $failed = $true
    Write-Host ''
    Write-Host "FAILED: $_"
} finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    if ($form -and -not $form.HasExited) { Stop-Process -Id $form.Id -Force }
    Write-Host ''
    Write-Host "Presswrite log ($log):"
    if (Test-Path $log) { Get-Content -LiteralPath $log | ForEach-Object { Write-Host "  $_" } }
    if ($failed) {
        # Windows Error Reporting names the module and code of a crash.
        Get-WinEvent -ErrorAction SilentlyContinue -FilterHashtable @{
            LogName = 'Application'; ProviderName = 'Application Error'; StartTime = $started
        } | ForEach-Object { Write-Host ''; Write-Host $_.Message }
    }
}
if ($failed) { exit 1 }
