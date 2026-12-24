# The progress window of a video and of a torrent, for the docs (progress-video.png,
# progress-torrent.png: docs/images/*.webp through `tools/shots/make.py docs`), at 1x and off the screens, as docs-shots.ps1 takes the others. Each
# runs in a Mister Download Manager instance of its own (MDM_DATA_DIR, MDM_OFFSCREEN) whose list
# holds that one download; the automation API starts it and /show progress opens its window,
# so nothing is clicked or typed. The video comes from the labserver through yt-dlp (copied
# from your own MDM's tools folder: Tasks → Download video from a page installs it); the
# torrent from the swarm example (seeders and a tracker on this computer):
#
#   cargo build --release -p mdm-app -p mdm-cli -p mdm-labserver
#   cargo build --release -p mdm-torrent --example swarm
#   tools\lab\progress-shots.ps1 -Bin target\release
#
# On a machine without MDM (GitHub's runner, docs-shots.yml), yt-dlp comes from -YtDlp:
#
#   tools\lab\progress-shots.ps1 -Bin target\debug -YtDlp <yt-dlp.exe> -Work C:\Demo\p -At 40,40
param(
  [string]$Bin = "target\release",
  [string]$OutDir = "docs\images",
  [int]$Port = 8099,
  [int]$TrackerPort = 6969,
  # Only these shots ("video", "torrent"); both when empty.
  [string[]]$Only = @(),
  # The torrent's other details tabs too ("peers", "trackers", "pieces", "general"), each
  # as progress-torrent-<tab>.png (/show progress:<tab>).
  [string[]]$TorrentTabs = @(),
  # Dark mode (View → Always dark, whatever Windows' own mode); the same file names, or with
  # -Suffix ("-dark") after each.
  [switch]$Dark,
  [string]$Suffix = "",
  # A yt-dlp.exe to use instead of your own MDM's (its tools folder): on a machine without MDM
  # (GitHub's runner, docs-shots.yml).
  [string]$YtDlp = "",
  # The run's temporary folder (its path shows in the torrent's window); default
  # target\progress-shots in this checkout.
  [string]$Work = "",
  # Where the windows open instead of far off the screens (MDM_OFFSCREEN_AT, as docs-shots.ps1).
  [string]$At = ""
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$bin = (Resolve-Path (Join-Path $root $Bin)).Path
$exe = Join-Path $bin "misterdownloadmanager.exe"
$cli = Join-Path $bin "misterdownloadmanager-cli.exe"
$out = if ([IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $root $OutDir }
# Under the repository (ignored target/): the temp folder's path names the user.
$work = if ($Work) { $Work } else { Join-Path $root "target\progress-shots" }
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class PS2 {
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P f, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  public static List<string> Of(uint pid) {
    var r = new List<string>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { var sb = new StringBuilder(512); GetWindowText(h, sb, 512); if (sb.Length > 0) r.Add(sb.ToString()); }
      return true; }, IntPtr.Zero);
    return r;
  }
}
"@
function Want([string]$name) { $Only.Count -eq 0 -or $Only -contains $name }
# Is the shot's client area (below the caption) one colour, not yet painted? As docs-shots.ps1.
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


$after = $false
function Save-Windows([int]$appId, [string]$tag) {
  for ($try = 0; $try -lt 12; $try++) {
    Start-Sleep -Milliseconds 1500
    $n = 0; $blank = $false
    foreach ($title in ([PS2]::Of([uint32]$appId) | Sort-Object)) {
      $n++
      $pattern = [WildcardPattern]::Escape($title) -replace '\d+(\.\d+)?', '*'
      $file = Join-Path $out "$tag-$n.png"
      try { & "$PSScriptRoot\cap-own.ps1" -ProcessId $appId -Title $pattern -Out $file | Out-Null; if (Blank $file) { $blank = $true } }
      catch { $blank = $true }
      "  $tag-$n.png  $title"
    }
    if ($n -gt 0 -and -not $blank) { return }
  }
}
function Save-Language([string]$lang, [string]$hash, [string]$torrent) {
  $tag = "$lang-" + $(if ($Dark) { "dark" } else { "light" })
  $dir = Join-Path $work $tag
  New-Item -ItemType Directory -Force "$dir\data\torrents\files" | Out-Null
  Copy-Item $torrent "$dir\data\torrents\files\$hash.torrent"
  $dirs = @("General", "Compressed", "Documents", "Music", "Programs", "Video", "Torrents") |
    ForEach-Object { , @($_, $(if ($_ -eq "General") { "$dir\Downloads" } else { "$dir\Downloads\$_" })) }
  $name = "Open Movie Night"; $folder = "$dir\Downloads\Torrents\$name"
  $items = @(
    @{ id = 1; url = "magnet:?xt=urn:btih:$hash&dn=Open+Movie+Night"; file_name = $name; dest = $folder
      size = 629145600 + 50 * 1024; downloaded = 0; status = "Queued"; category = "Torrents"; description = ""
      last_try = $null; error = $null; resumable = $null; torrent = @{ hash = $hash; files = $null; folder = $folder } },
    @{ id = 2; url = "magnet:?xt=urn:btih:" + ("ab" * 20); file_name = "Open Music Collection"; dest = "$dir\Downloads\Torrents\Open Music Collection"
      size = 734003200; downloaded = 73400320; status = "Stopped"; category = "Torrents"; description = ""
      last_try = $null; error = $null; resumable = $null
      torrent = @{ hash = ("ab" * 20); files = $null; folder = "$dir\Downloads\Torrents\Open Music Collection"; other_seeds = 1284 } },
    @{ id = 3; url = "http://127.0.0.1:9/annual-report.pdf"; file_name = "annual-report.pdf"; dest = "$dir\Downloads\Documents\annual-report.pdf"
      size = 4194304; downloaded = 0; status = "Stopped"; category = "Documents"; description = ""
      last_try = $null; error = $null; resumable = $null }
  )
  # /show progress opens the last one: the running torrent.
  $items = @($items[1], $items[2], $items[0])
  $list = [ordered]@{
    next_id = 4; version = 2; items = $items
    settings = [ordered]@{
      language = $lang; language_asked = $true; helpers_asked = $true; extension_never_ask = $true
      dark_mode_support = [bool]$Dark; always_dark = [bool]$Dark; update_check = $false; category_dirs = $dirs
      torrent_incoming = $false; torrent_upnp = $false; torrent_dht = $false; torrent_lsd = $false
    }
  }
  if ($after) {
    $list.columns = [ordered]@{
      order = @(0, 2, 3, 5, 9, 10, 11, 4, 1, 6, 7, 8, 12, 13, 14, 15)
      widths = @(170, 20, 75, 110, 75, 85, 65, 200, 145, 62, 55, 80, 100, 220, 150, 125)
      visible = @($true, $false, $true, $true, $true, $true, $false, $false, $false, $true, $true, $true, $false, $false, $false, $false)
      sort = $null; status_fits = $true; number = $null
      seeds = @{ at = 5; width = 64; visible = $true }
    }
  }
  [IO.File]::WriteAllText("$dir\data\downloads.json", ($list | ConvertTo-Json -Depth 8))
  $env:MDM_DATA_DIR = "$dir\data"; $env:MDM_OFFSCREEN = "1"; $env:MDM_TEST_ACTIVE = "1"
  if ($At) { $env:MDM_OFFSCREEN_AT = $At }
  $app = Start-Process -PassThru $exe
  try {
    Start-Sleep 5
    & $cli api on | Out-Null
    & $cli start 1 | Out-Null
    Start-Sleep 25
    & $exe /show progress:peers
    Save-Windows $app.Id "$tag-peers"
    & $exe /show progress:general
    Save-Windows $app.Id "$tag-general"
    & $exe /show columns
    Save-Windows $app.Id "$tag-columns"
  } finally {
    Stop-Process -Id $app.Id -ErrorAction SilentlyContinue
    Remove-Item Env:MDM_DATA_DIR, Env:MDM_OFFSCREEN, Env:MDM_OFFSCREEN_AT -ErrorAction SilentlyContinue
  }
}
$swarm = $null
try {
  if (Test-Path $work) { Remove-Item $work -Recurse -Force }
  New-Item -ItemType Directory -Force $work, $out | Out-Null
  $env:MDM_SWARM_OWN_ADDRESSES = "1"
  $log = Join-Path $work "swarm.txt"
  $swarm = Start-Process -PassThru -WindowStyle Hidden (Join-Path $bin "examples\swarm.exe") `
    -ArgumentList "`"$work\swarm`" 600 4 $TrackerPort" -RedirectStandardOutput $log
  for ($i = 0; $i -lt 300; $i++) {
    Start-Sleep 1
    $lines = @(Get-Content $log -ErrorAction SilentlyContinue)
    if ($lines.Count -ge 3) { break }
    if ($swarm.HasExited) { throw "the swarm stopped" }
  }
  if ($lines.Count -lt 3) { throw "the swarm never got ready" }
  $lines
  $hash = ([regex]::Match($lines[1], '[0-9a-f]{40}')).Value
  $env:MDM_LAB_PEERS = $lines[2] -replace '^peers ', ''
  $langs = if ($Dark) { @("en") } else { @("en", "de", "ar") }
  foreach ($lang in $langs) { Save-Language $lang $hash $lines[0] }
} finally {
  if ($swarm) { Stop-Process -Id $swarm.Id -ErrorAction SilentlyContinue }
  Remove-Item Env:MDM_LAB_PEERS -ErrorAction SilentlyContinue
}
