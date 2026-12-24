# Temporary (docs-shots branch only, never merged): the pictures of one pull request.
param([string]$Exe, [string]$Server, [string]$Torrent, [string]$Work, [string]$At, [int]$Port, [string]$UrlHost, [string]$OutDir, [switch]$Dark, [string]$Lang, [string[]]$Only)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$out = Join-Path $env:RUNNER_TEMP "shots\pr"
if (Test-Path $out) { return }
New-Item -ItemType Directory -Force $out | Out-Null
$Exe = (Resolve-Path $Exe).Path
$source = (Resolve-Path "tools\lab\Open Movie Night.torrent").Path
$hash = "2cb6a1b1239ceed4c77821576cf13a2405bc7107"
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class PR1 {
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
function Take([int]$Id, [string]$Name, [string]$Title) {
  for ($try = 0; $try -lt 4; $try++) {
    Start-Sleep -Milliseconds 1500
    & "$PSScriptRoot\cap-own.ps1" -ProcessId $Id -Title $Title -Out "$out\$Name.png" | Out-Null
  }
  "  $Name.png ($Title)"
}
# One copy of MDM of its own; $Steps gets its process id and does the rest.
function Invoke-Copy([string]$Name, [string]$Language, [bool]$Night, [string]$Phone, [hashtable]$More, [array]$Items, [scriptblock]$Steps) {
  $dir = "C:\Demo\$Name"
  New-Item -ItemType Directory -Force "$dir\data\torrents\files", "$dir\Watched" | Out-Null
  Copy-Item $source "$dir\data\torrents\files\$hash.torrent"
  $dirs = @("General", "Compressed", "Documents", "Music", "Programs", "Video", "Torrents") |
    ForEach-Object { , @($_, $(if ($_ -eq "General") { "C:\Demo\Downloads" } else { "C:\Demo\Downloads\$_" })) }
  $settings = [ordered]@{
    language = $Language; language_asked = $true; helpers_asked = $true; extension_never_ask = $true
    dark_mode_support = $Night; always_dark = $Night; update_check = $false; category_dirs = $dirs
    torrent_incoming = $false; torrent_upnp = $false; torrent_dht = $false; torrent_lsd = $false
    torrent_excluded = @("*.srt", "readme.txt")
  }
  foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }
  $list = [ordered]@{ next_id = 1 + $Items.Count; version = 2; items = $Items; settings = $settings }
  [IO.File]::WriteAllText("$dir\data\downloads.json", ($list | ConvertTo-Json -Depth 8))
  $env:MDM_DATA_DIR = "$dir\data"; $env:MDM_OFFSCREEN = "1"; $env:MDM_TEST_ACTIVE = "1"; $env:MDM_OFFSCREEN_AT = "40,40"
  if ($Phone) { $env:MDM_PHONE = $Phone } else { Remove-Item Env:MDM_PHONE -ErrorAction SilentlyContinue }
  $app = Start-Process -PassThru $Exe
  try { Start-Sleep 5; & $Steps $app.Id $dir }
  catch { Write-Warning "${Name}: $_" }
  finally { Stop-Process -Id $app.Id -ErrorAction SilentlyContinue; Start-Sleep 1 }
}
function New-Titles([int]$Id, [string[]]$Before) {
  for ($i = 0; $i -lt 40; $i++) {
    $new = @([PR1]::Of([uint32]$Id) | Where-Object { $Before -notcontains $_ })
    if ($new.Count) { return $new }
    Start-Sleep -Milliseconds 250
  }
  throw "no new window"
}
foreach ($l in "en", "de", "ar") {
  foreach ($night in $false, $true) {
    $tag = "$l-" + $(if ($night) { "dark" } else { "light" })
    Invoke-Copy "add-$tag" $l $night "" @{} @() {
      param($id, $dir)
      $was = @([PR1]::Of([uint32]$id))
      & $Exe $source
      $add = @(New-Titles $id $was)[0]
      Start-Sleep 2
      Take $id "add-$tag" $add
      $was = @([PR1]::Of([uint32]$id))
      & $Exe /show "add-torrent:excluded"
      $names = @(New-Titles $id $was)[0]
      Take $id "names-$tag" $names
    }
    # In the list, its excluded files left out: Torrent, Files... and the progress window.
    $item = @{
      id = 1; url = "magnet:?xt=urn:btih:$hash&dn=Open+Movie+Night"; file_name = "Open Movie Night"
      dest = "C:\Demo\Downloads\Torrents\Open Movie Night"; size = 125829119; downloaded = 0
      status = "Stopped"; category = "Torrents"; description = ""; last_try = $null; error = $null
      resumable = $null; torrent = @{ hash = $hash; files = @(0, 1, 2); folder = "C:\Demo\Downloads\Torrents\Open Movie Night" }
    }
    Invoke-Copy "files-$tag" $l $night "" @{} @($item) {
      param($id, $dir)
      $was = @([PR1]::Of([uint32]$id))
      & $Exe /show "torrent-files"
      $w = @(New-Titles $id $was)[0]
      Take $id "files-$tag" $w
      $was = @([PR1]::Of([uint32]$id))
      & $Exe /show "progress"
      $w = @(New-Titles $id $was)[0]
      Take $id "progress-$tag" $w
    }
    Invoke-Copy "phone-$tag" $l $night "1" @{} @() {
      param($id, $dir)
      & $Exe $source
      Start-Sleep 3
      Take $id "phone-add-$tag" "Mister Download Manager"
    }
    # The watched folder, every file excluded: not added, and why.
    Invoke-Copy "none-$tag" $l $night "" @{ torrent_watch_dir = "C:\Demo\none-$tag\Watched"; torrent_watch_quiet = $true; torrent_excluded = @("*.mkv", "*.mp4", "*.srt", "*.txt") } @() {
      param($id, $dir)
      $was = @([PR1]::Of([uint32]$id))
      Copy-Item $source "$dir\Watched\Open Movie Night.torrent"
      Start-Sleep 12
      "$tag none: " + ([PR1]::Of([uint32]$id) -join " | ") | Tee-Object -Append "$out\result.txt"
      # A window of its own, or drawn in the main one.
      $w = try { @(New-Titles $id $was)[0] } catch { "Mister Download Manager" }
      Take $id "none-$tag" $w
    }
  }
}
# The real run: a .torrent dropped into the watched folder of a running copy; what its list says.
Invoke-Copy "watch" "en" $false "" @{ torrent_watch_dir = "C:\Demo\watch\Watched"; torrent_watch_quiet = $true } @() {
  param($id, $dir)
  Copy-Item $source "$dir\Watched\Open Movie Night.torrent"
  Start-Sleep 20
  $j = Get-Content -Raw "$dir\data\downloads.json" | ConvertFrom-Json
  foreach ($i in $j.items) {
    "watched folder: " + $i.file_name + ", size " + $i.size + ", files [" + ($i.torrent.files -join ",") + "]" | Tee-Object -Append "$out\result.txt"
    foreach ($e in $i.log) { "  log: " + ($e -join " ") | Tee-Object -Append "$out\result.txt" }
  }
  if (-not $j.items) { "watched folder: nothing in the list" | Tee-Object -Append "$out\result.txt" }
  Take $id "watch-main" "Mister Download Manager"
}
Remove-Item Env:MDM_DATA_DIR, Env:MDM_OFFSCREEN, Env:MDM_TEST_ACTIVE, Env:MDM_OFFSCREEN_AT, Env:MDM_PHONE -ErrorAction SilentlyContinue
