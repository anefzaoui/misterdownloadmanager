# Screenshots for the README and docs/ (raw PNGs; `python tools/shots/make.py docs <run>` makes
# docs/images/<name>.webp of them, tools/website/screens.py the site's). The published ones are taken on
# GitHub's Windows runner (.github/workflows/docs-shots.yml), a stock Windows whose file icons are
# Windows' own; a run here shows this PC's. At 1x: MDM_ZOOM=2 draws the content
# twice as large but Windows keeps the title bar at the display's scale, out of proportion. Runs its
# own Mister Download Manager instance (its own data folder, MDM_DATA_DIR) and its own labserver,
# both addressed by process id: the user's own instance and anything else running are never
# touched. Nothing shows on the screen: with MDM_OFFSCREEN=1 the app opens every window far off
# the screens, without focus, taskbar button, tray icon or sound, and PrintWindow captures them
# there (cap-own.ps1). Dialogs open through the app's
# own command line (/show <window>), so nothing is clicked or typed on the screen.
#
#   tools\lab\docs-shots.ps1 -Exe target\release\misterdownloadmanager.exe -Server target\release\labserver.exe
#   tools\lab\docs-shots.ps1 ... -Lang ar -Only arabic-main
param(
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Server,
  [string]$OutDir = "docs\images",
  [string]$Lang = "en",
  [int]$Port = 8099,
  # The name the downloads' addresses use for the lab server (it listens on 127.0.0.1): one the
  # hosts file points there gives the shots a neutral address (docs-shots.yml: downloads.example).
  [string]$UrlHost = "127.0.0.1",
  [double]$Zoom = 1,
  # A .torrent file: its Add torrent window becomes add-torrent.png.
  [string]$Torrent = "",
  # Only these shots (names without .png); all when empty.
  [string[]]$Only = @(),
  # Dark mode for every window (View → Always dark: Windows' own mode doesn't matter).
  [switch]$Dark,
  # Where the main window opens instead of far off the screens (MDM_OFFSCREEN_AT, "x,y"): on a
  # machine nobody watches whose OpenGL is software (GitHub's runner, docs-shots.yml), which
  # draws nothing off the screens.
  [string]$At = "",
  # The run's temporary folder, whose path shows in some windows (Add torrent's); default
  # target\docs-shots in this checkout. From a worktree, the main checkout's target keeps it short.
  [string]$Work = "",
  # Other shots than the built-in list, each "<name>=<what>" (the help pages' shot list,
  # tools/shots/make.py): <what> is a /show argument (options:connection), "@main" (the main
  # window), "@menu:<show argument>" (a menu: every window of ours, composed), or
  # "@download:<path>" (Download File Info for the lab server's <path>, as a browser hands it),
  # "@complete:<path>" (the Download complete window once that small file is in), or
  # "@open:<show argument>" (a popup the app opens itself, combo-open:<id>: every window of ours
  # composed, "@download:<path>+@open:combo-open:category" over Download File Info).
  # With -Torrent, "@torrent" is its Add torrent window. "a+b" runs /show a first, then shoots b
  # ("theme:metro+@main").
  [string[]]$Show = @(),
  # Beside each picture, <name>.ui.json: its controls' names and places (ui-rects.ps1).
  [switch]$Ui,
  # More settings for the run, as JSON members added to downloads.json's settings
  # ('"video_cookies":"firefox"': Options, Sites Logins, with a browser chosen).
  [string]$Settings = "",
  # A folder with Mesa's opengl32.dll (and libgallium_wgl.dll): the run's new data folder takes
  # it as its installed Mesa, so MDM_RENDERER=llvmpipe draws with it (the theme matrix,
  # tools/shots/matrix.py), and the run stops if MDM doesn't load it.
  [string]$Mesa = ""
)
$ErrorActionPreference = "Stop"
# With -Show, its list instead of the built-in one (unless -Only names some of those too). From
# `powershell -File`, a list comes as one string: split at its commas.
$Show = @($Show | ForEach-Object { $_ -split "," } | Where-Object { $_ })
if ($Show.Count -and $Only.Count -eq 0) { $Only = @("-") }
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$Exe = (Resolve-Path $Exe).Path
$Server = (Resolve-Path $Server).Path
$out = if ([IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $root $OutDir }
New-Item -ItemType Directory -Force $out | Out-Null
# Under the repository (ignored target/): the temp folder's path names the user.
$work = if ($Work) { $Work } else { Join-Path $root "target\docs-shots" }
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class DS {
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P f, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static List<KeyValuePair<IntPtr,string>> Of(uint pid) {
    var r = new List<KeyValuePair<IntPtr,string>>();
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) {
        var sb = new StringBuilder(512); GetWindowText(h, sb, 512);
        if (sb.Length > 0) r.Add(new KeyValuePair<IntPtr,string>(h, sb.ToString()));
      }
      return true; }, IntPtr.Zero);
    return r;
  }
}
"@
function Want([string]$name) { $Only.Count -eq 0 -or $Only -contains $name }
function Titles([int]$procId) { [DS]::Of([uint32]$procId) | ForEach-Object { $_.Value } }
# Close our windows whose title matches (WM_CLOSE), never another process's.
function Close-Ours([int]$procId, [string]$like) {
  [DS]::Of([uint32]$procId) | Where-Object { $_.Value -like $like } |
    ForEach-Object { [DS]::PostMessage($_.Key, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }
}
# The window that appeared since `$before` (a dialog), by title; waits up to 10 s (a first
# window in Chinese, Japanese or Korean loads their large fonts).
function New-Window([int]$procId, [string[]]$before) {
  for ($i = 0; $i -lt 50; $i++) {
    $new = @(Titles $procId | Where-Object { $before -notcontains $_ })
    if ($new.Count) { return $new[0] }
    Start-Sleep -Milliseconds 200
  }
  throw "no new window"
}
# Waits (up to $Seconds, an error naming what was waited for after that) until `$Test` answers
# true: the places that waited a fixed time for something the app can tell (#2916).
function Wait-Until([scriptblock]$Test, [string]$What, [double]$Seconds = 30) {
  $until = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Test)) {
    if ((Get-Date) -gt $until) { throw "$What not seen within $Seconds s" }
    Start-Sleep -Milliseconds 100
  }
}
# After `/show theme:<id>`: waits until the window says the theme is on it. The app (MDM_LAB_THEME,
# theme.rs lab_report) writes the active theme's id to that file once a whole frame is drawn with
# it; a theme that can't apply (unknown, unreadable file) leaves another id there, and the wait
# ends in an error at the deadline instead of a picture of the previous theme.
function Wait-Theme([string]$id, [double]$Seconds = 30) {
  $file = $env:MDM_LAB_THEME
  $script:themeSeen = ""
  try {
    Wait-Until -What "theme '$id' on the window" -Seconds $Seconds -Test {
      $script:themeSeen = try { (Get-Content -Raw -ErrorAction Stop $file).Trim() } catch { "" }
      $script:themeSeen -eq $id
    }
  } catch { throw "$_ (the window reports '$($script:themeSeen)')" }
}
# Is the shot's client area (below the 31 px caption, inside the border) one colour, not yet
# painted? Sampled every 4 px.
function Blank([string]$file) {
  Add-Type -AssemblyName System.Drawing
  $bmp = [System.Drawing.Bitmap]::FromFile($file)
  try {
    $first = $bmp.GetPixel(4, 40).ToArgb()
    for ($y = 40; $y -lt $bmp.Height - 4; $y += 4) {
      for ($x = 4; $x -lt $bmp.Width - 4; $x += 4) {
        if ($bmp.GetPixel($x, $y).ToArgb() -ne $first) { return $false }
      }
    }
    return $true
  } finally { $bmp.Dispose() }
}
function Shot([int]$procId, [string]$title, [string]$name, [switch]$All) {
  # A progress window's title starts with its percentage, which changes as it downloads: match
  # what follows it. Wildcard characters in a title are taken literally. In a right-to-left
  # language the title carries direction marks (U+200E, U+200F, U+061C, U+202A-202E) around the
  # number and may write it in that language's digits and percent sign (U+066A), so those count.
  $marks = '[\u200E\u200F\u061C\u202A-\u202E]*'
  $title = [WildcardPattern]::Escape($title) -replace "^${marks}\d+([.,\u066B\u066C]\d+)?${marks}[%\u066A]${marks}\s+", '*'
  # -All: every window of ours composed (a menu over the main window), not one by its title.
  $by = if ($All) { @{} } else { @{ Title = $title } }
  # A window off the screens can take a moment to paint: shot again until its client area isn't
  # a single colour (up to 10 s).
  $file = Join-Path $out "$name.png"
  for ($try = 0; $try -lt 20; $try++) {
    Start-Sleep -Milliseconds 500
    & "$PSScriptRoot\cap-own.ps1" -ProcessId $procId @by -Out $file | Out-Null
    if (-not (Blank $file)) { break }
  }
  if ($Ui) {
    try { & "$PSScriptRoot\ui-rects.ps1" -ProcessId $procId @by -Out (Join-Path $out "$name.ui.json") | Out-Null }
    catch { Write-Warning "${name}: no controls ($_)" }
  }
  "  $name.png  ($title)"
}

# MDM starts itself again when its renderer fails (a lost Direct3D device, renderer.rs): the
# shots go on in the new copy, ours too (our program, started after this run with /updated).
$started = Get-Date
function Ours { Get-CimInstance Win32_Process -Filter "Name='$(Split-Path -Leaf $Exe)'" |
  Where-Object { $_.ExecutablePath -eq $Exe -and $_.CreationDate -ge $started } }
function Follow {
  if (-not $script:app.HasExited) { return }
  $n = @(Ours | Where-Object { $_.CommandLine -like "*/updated*" })[0]
  if (-not $n) { throw "MDM ended" }
  Write-Warning "MDM started again (pid $($n.ProcessId)); the shots go on there"
  $script:app = Get-Process -Id $n.ProcessId
  Wait-Until -What "the main window of the new copy" -Seconds 30 -Test { @(Titles $script:app.Id | Where-Object { $_ -like "Mister Download Manager*" }).Count -gt 0 }
  $script:main = @(Titles $script:app.Id | Where-Object { $_ -like "Mister Download Manager*" })[0]
}
$srv = $null; $app = $null
$Settings = '"branches":[false,false,false,true],"view":{"Queue":0},"window":[60,60,960,560]'
try {
  if (Test-Path $work) { Remove-Item $work -Recurse -Force }
  New-Item -ItemType Directory -Force "$work\data", "$work\Downloads" | Out-Null
  if ($Mesa) {
    # As MDM's own install leaves it (mdm_tools::mesa): tools\mesa\current.json naming the DLL.
    $gl = Join-Path (Resolve-Path $Mesa).Path "opengl32.dll"
    if (-not (Test-Path $gl)) { throw "no opengl32.dll in $Mesa" }
    New-Item -ItemType Directory -Force "$work\data\tools\mesa" | Out-Null
    # Without a byte-order mark (PowerShell 5's utf8 writes one, which the JSON reader refuses).
    [IO.File]::WriteAllText("$work\data\tools\mesa\current.json", (@{ version = "0.0.0"; exe = $gl } | ConvertTo-Json))
  }
  # The language is chosen (no first-start picker); light mode unless asked, dark with View →
  # Always dark, whatever Windows' own mode. Every category's folder is under $work, so no shot
  # shows the user's own folders (or name). Nothing reaches out: no update check, and the torrent
  # engine neither listens nor uses the DHT, UPnP or local discovery (no firewall prompt).
  $dark = $Dark -or ($Only -contains "main-dark")
  $q = { param($s) ($s | ConvertTo-Json) }
  $dirs = @("General", "Compressed", "Documents", "Music", "Programs", "Video", "Torrents") |
    ForEach-Object {
      $d = if ($_ -eq "General") { "$work\Downloads" } else { "$work\Downloads\$_" }
      "[" + (& $q $_) + "," + (& $q $d) + "]"
    }
  Set-Content -Encoding utf8 "$work\data\downloads.json" (
    '{"next_id":1,"items":[],"version":2,"settings":{"language":' + (& $q $Lang) +
    ',"language_asked":true,"helpers_asked":true,"extension_never_ask":true,"dark_mode_support":' + $dark.ToString().ToLower() +
    ',"always_dark":' + $dark.ToString().ToLower() +
    ',"update_check":false,"torrent_incoming":false,"torrent_upnp":false,"torrent_dht":false,"torrent_lsd":false,"torrent_stop_idle":true' +
    ',"category_dirs":[' + ($dirs -join ",") + ']' + $(if ($Settings) { ",$Settings" } else { "" }) + '}}')

  $srv = Start-Process -PassThru -WindowStyle Hidden $Server -ArgumentList "--bind 127.0.0.1:$Port"
  $base = if ($Port -eq 80) { "http://$UrlHost" } else { "http://${UrlHost}:$Port" }
  # /show crash-test:freeze for the crash report window's shot.
  $env:MDM_CRASH_TEST = "1"
  $env:MDM_DATA_DIR = "$work\data"
  # Only when asked: MDM_ZOOM overrides View → Interface size (-Settings '"interface_size":150').
  if ($Zoom -ne 1) { $env:MDM_ZOOM = $Zoom.ToString([Globalization.CultureInfo]::InvariantCulture) } else { Remove-Item Env:MDM_ZOOM -ErrorAction SilentlyContinue }
  $env:MDM_OFFSCREEN = "1"
  # Off-screen windows never have the focus: every title bar is drawn as the active window's.
  $env:MDM_TEST_ACTIVE = "1"
  if ($At) { $env:MDM_OFFSCREEN_AT = $At }
  # The app tells which theme is on its window (see Wait-Theme); off-screen runs only.
  $env:MDM_LAB_THEME = (Join-Path $work "theme-applied.txt")
  # The Scheduler's "Once at" shows this day, not the day the pictures were taken (off-screen
  # runs only, scheduler.rs).
  $env:MDM_LAB_TODAY = "2026-06-01"
  $app = Start-Process -PassThru $Exe
  Wait-Until -What "the main window" -Seconds 60 -Test { @(Titles $app.Id | Where-Object { $_ -like "Mister Download Manager*" }).Count -gt 0 }
  $main = @(Titles $app.Id | Where-Object { $_ -like "Mister Download Manager*" })[0]
  if ($Mesa -and -not ((Get-Process -Id $app.Id).Modules | Where-Object { $_.ModuleName -eq "libgallium_wgl.dll" })) {
    throw "MDM isn't drawing with Mesa's llvmpipe (MDM_RENDERER=$env:MDM_RENDERER)"
  }

  $files = @("holiday-photos.zip", "project-report-2026.pdf", "big-buck-bunny-1080p.mp4", "podcast-episode-42.mp3",
    "open-data-2026.csv", "ubuntu-26.04-desktop-amd64.iso", "lecture-07.mp4", "sample-library.7z")
  foreach ($f in $files) { & $Exe /d "$base/gen/64M/$f" /p "$work\Downloads" /n /a; Start-Sleep -Milliseconds 700 }
  Start-Sleep 5
  Add-Type @"
using System; using System.Runtime.InteropServices;
public static class QD {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT p);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int n);
}
"@
  function Get-Rows([string]$n) {
    $main = @(Titles $app.Id | Where-Object { $_ -like "Mister Download Manager*" })[0]
    & "$PSScriptRoot\ui-rects.ps1" -ProcessId $app.Id -Title ([WildcardPattern]::Escape($main)) -Out "$out\$n.ui.json" | Out-Null
    $h = @([DS]::Of([uint32]$app.Id) | Where-Object { $_.Value -eq $main })[0].Key
    $v = New-Object QD+RECT; [QD]::DwmGetWindowAttribute($h, 9, [ref]$v, 16) | Out-Null
    $pt = New-Object QD+PT; [QD]::ClientToScreen($h, [ref]$pt) | Out-Null
    $dx = $pt.X - $v.L - 1; $dy = $pt.Y - $v.T - 1
    $all = Get-Content -Raw -Encoding utf8 "$out\$n.ui.json" | ConvertFrom-Json
    $rows = @()
    foreach ($c in $all) {
      foreach ($f in $files) {
        if ($c.name -like "*$f*" -and $c.type -match "Item") {
          $x = if ($Lang -eq "ar") { $c.rect[0] + $c.rect[2] - 60 } else { $c.rect[0] + 60 }
          $rows += [pscustomobject]@{ file = $f; x = $x - $dx; y = $c.rect[1] - $dy; h = $c.rect[3] }
        }
      }
    }
    $rows = @($rows | Sort-Object y)
    "  rows ${n}: " + (($rows | ForEach-Object { "$($_.file)@$($_.x),$($_.y)" }) -join " ") | Write-Host
    , $rows
  }
  function Send-Drag($rows, [int]$from, [int]$to, [int]$ms) {
    $a = $rows[$from]; $b = $rows[$to]; $y = $a.y + 8
    & $Exe /show "pointer:m:$($a.x),$y;w:200;d:$($a.x),$y;w:200;m:$($a.x + 12),$y;w:200;m:$($b.x + 30),$($b.y + 2);w:$ms;u:$($b.x + 30),$($b.y + 2)"
  }
  $m = @(Titles $app.Id | Where-Object { $_ -like "Mister Download Manager*" })[0]
  $pre = "$Lang$(if ($Dark) { '-dark' })"
  $rows = Get-Rows "$pre-1"
  Shot $app.Id $m "$pre-queue"
  Send-Drag $rows 5 1 9000
  Start-Sleep 4; Shot $app.Id $m "$pre-drag-mark"
  Start-Sleep 9; Shot $app.Id $m "$pre-dropped"
  $rows = Get-Rows "$pre-2"
  & $Exe /show "pointer:m:600,420"; Start-Sleep 2
  & $Exe /show "select:3"; Start-Sleep 1
  & $Exe /show context; Start-Sleep 3
  Shot $app.Id "" "$pre-context" -All
  Close-Ours $app.Id "misterdownloadmanager menu*"; Start-Sleep 1
  & $Exe /show "menu:3:arrange"; Start-Sleep 3
  Shot $app.Id "" "$pre-arrange" -All
  Close-Ours $app.Id "misterdownloadmanager menu*"; Start-Sleep 1
  # File Name's title: sorted by it, then a drag that can't land.
  $hy = $rows[0].y - 12; $hx = if ($Lang -eq "ar") { $rows[0].x - 50 } else { $rows[0].x + 50 }
  & $Exe /show "pointer:m:$hx,$hy;w:300;d:$hx,$hy;w:200;u:$hx,$hy;w:200;m:600,420"
  Start-Sleep 3
  $rows = Get-Rows "$pre-3"
  Send-Drag $rows 5 1 9000
  Start-Sleep 4; Shot $app.Id "" "$pre-sorted-tip" -All
  Start-Sleep 8
  & $Exe /show shortcuts; Start-Sleep 3
  $t = @(Titles $app.Id | Where-Object { $_ -ne $m })[0]
  if ($t) { Shot $app.Id $t "$pre-shortcuts" }
  # The main window last: by now every small file has finished (a fresh .zip can sit at 100%
  # for a moment while an antivirus scan holds it).
  if ((Want "main-light") -or (Want "main-dark") -or (Want "arabic-main")) {
    $name = if ($Lang -eq "ar") { "arabic-main" } elseif ($dark) { "main-dark" } else { "main-light" }
    # Shot alone (no windows before it): give the last small files their moment too.
    if ($Only.Count -eq 1) { Start-Sleep 10 }
    if (Want $name) { Shot $app.Id $main $name }
  }
  # The crash report window, from a freeze on purpose (MDM_CRASH_TEST): last, as it leaves MDM
  # frozen. The window is the crash monitor's, a process of its own, found by its title.
  $crashShot = if ($dark) { "crash-report-dark" } else { "crash-report" }
  if (Want $crashShot) {
    & $Exe /show "crash-test:freeze" | Out-Null
    $title = "Mister Download Manager crash report"
    $mon = 0
    for ($i = 0; $i -lt 60 -and -not $mon; $i++) {
      Start-Sleep -Milliseconds 500
      # Our app's own monitor (its child): never another copy's report window, which this run
      # would shoot and then close.
      $mon = (Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" -ErrorAction SilentlyContinue |
        Where-Object { (Titles $_.ProcessId) -contains $title } | Select-Object -First 1).ProcessId
    }
    if (-not $mon) { throw "no crash report window" }
    # The dump read and GitHub searched.
    Start-Sleep 8
    Shot $mon $title $crashShot
    Stop-Process -Id $mon -ErrorAction SilentlyContinue
  }
} finally {
  if ($app) { Stop-Process -Id $app.Id -ErrorAction SilentlyContinue }
  # A copy started again by itself, and its crash monitor: ours as well.
  Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -ErrorAction SilentlyContinue }
  if ($srv) { Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue }
  Remove-Item Env:MDM_DATA_DIR, Env:MDM_LAB_THEME, Env:MDM_LAB_TODAY, Env:MDM_ZOOM, Env:MDM_OFFSCREEN, Env:MDM_TEST_ACTIVE, Env:MDM_OFFSCREEN_AT, Env:MDM_CRASH_TEST -ErrorAction SilentlyContinue
  # The downloads (a 6 GB file partly fetched) don't stay behind.
  Start-Sleep 1
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
