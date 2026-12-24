# Pictures of the missing-file pull request (throwaway branch, never merged).
param([string]$Exe, [string]$Server, [string]$OutDir, [int]$Port = 80, [string]$UrlHost = "127.0.0.1",
  [string]$At = "", [string]$Work = "C:\Demo")
$ErrorActionPreference = "Stop"
$Exe = (Resolve-Path $Exe).Path; $Server = (Resolve-Path $Server).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class ML {
  public delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(P f, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static List<KeyValuePair<IntPtr,string>> Of(uint pid) {
    var r = new List<KeyValuePair<IntPtr,string>>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { var sb = new StringBuilder(512); GetWindowText(h, sb, 512);
        if (sb.Length > 0) r.Add(new KeyValuePair<IntPtr,string>(h, sb.ToString())); }
      return true; }, IntPtr.Zero);
    return r; } }
"@
$script:app = $null
function Get-Wins { [ML]::Of([uint32]$script:app.Id) }
function Close-Others { Get-Wins | Where-Object { $_.Value -notlike "Mister Download Manager*" } |
  ForEach-Object { [ML]::PostMessage($_.Key, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null } }
function Start-Mdm {
  $script:app = Start-Process -PassThru $Exe
  for ($i = 0; $i -lt 300; $i++) { if (@(Get-Wins | Where-Object { $_.Value -like "Mister Download Manager*" }).Count) { break }; Start-Sleep -Milliseconds 200 }
  Start-Sleep 5
}
function Stop-Mdm {
  & $Exe /exit | Out-Null
  if (-not $script:app.WaitForExit(20000)) { Stop-Process -Id $script:app.Id }
  Start-Sleep 1
}
function Send-Show([string]$what) { & $Exe /show $what | Out-Null; Start-Sleep -Milliseconds 2500 }
function Save-Shot([string]$name) {
  try { & "$PSScriptRoot\cap-own.ps1" -ProcessId $script:app.Id -Out "$OutDir\$name.png" | Out-Null; "  $name" } catch { Write-Warning "${name}: $_" }
}
function Set-Json([string]$lang, [bool]$dark) {
  $f = "$Work\data\downloads.json"
  $t = [IO.File]::ReadAllText("$Work\template.json")
  $d = $dark.ToString().ToLower()
  $t = $t -replace '"language":\s*"[a-z]+"', ('"language":"' + $lang + '"')
  $t = $t -replace '"always_dark":\s*(true|false)', ('"always_dark":' + $d) -replace '"dark_mode_support":\s*(true|false)', ('"dark_mode_support":' + $d)
  [IO.File]::WriteAllText($f, $t)
}
if (Test-Path $Work) { Remove-Item $Work -Recurse -Force }
New-Item -ItemType Directory -Force "$Work\data", "$Work\Downloads", "$Work\Old" | Out-Null
$q = { param($s) ($s | ConvertTo-Json) }
$dirs = @("General", "Compressed", "Documents", "Music", "Programs", "Video", "Torrents") | ForEach-Object { "[" + (& $q $_) + "," + (& $q "$Work\Downloads") + "]" }
[IO.File]::WriteAllText("$Work\data\downloads.json", '{"next_id":1,"items":[],"version":2,"settings":{"language":"en","language_asked":true,"helpers_asked":true,"extension_never_ask":true,"dark_mode_support":false,"always_dark":false,"update_check":false,"torrent_incoming":false,"torrent_upnp":false,"torrent_dht":false,"torrent_lsd":false,"torrent_stop_idle":true,"category_dirs":[' + ($dirs -join ",") + ']}}')
$srv = Start-Process -PassThru -WindowStyle Hidden $Server -ArgumentList "--bind 127.0.0.1:$Port"
$base = if ($Port -eq 80) { "http://$UrlHost" } else { "http://${UrlHost}:$Port" }
$env:MDM_DATA_DIR = "$Work\data"; $env:MDM_OFFSCREEN = "1"; $env:MDM_TEST_ACTIVE = "1"
if ($At) { $env:MDM_OFFSCREEN_AT = $At }
try {
  Start-Mdm
  foreach ($f in @("zipgen/6M/holiday-photos.zip"), @("gen/3M/podcast-episode-42.mp3"), @("gen/2M/project-report-2026.pdf"), @("gen/9M/big-buck-bunny.mp4"), @("gen/1M/open-data-2026.csv")) {
    & $Exe /d "$base/$f" /p "$Work\Downloads" /n | Out-Null; Start-Sleep 2 }
  for ($i = 0; $i -lt 15; $i++) { Start-Sleep 1; Close-Others }
  Stop-Mdm
  Copy-Item "$Work\data\downloads.json" "$Work\template.json"
  # Moved in Explorer, as a person does; and another file with other contents.
  Move-Item "$Work\Downloads\holiday-photos.zip" "$Work\Old"
  Move-Item "$Work\Downloads\podcast-episode-42.mp3" "$Work\Old"
  Set-Content "$Work\Old\notes.txt" "notes"
  foreach ($m in @("en", $false), @("en", $true), @("de", $false), @("ar", $false), @("ar", $true)) {
    $lang, $dark = $m; $pre = "$lang$(if ($dark) { '-dark' })"
    $env:MDM_TEST_LOCATE = "$Work\Old\notes.txt"
    Set-Json $lang $dark; Start-Mdm
    Send-Show "preview"; Send-Show "shot-select:holiday-photos.zip"; Start-Sleep 2; Save-Shot "$pre-list"
    Send-Show "preview:off"
    Send-Show "shot-menu:holiday-photos.zip"; Save-Shot "$pre-menu"; Send-Show "shot-select:holiday-photos.zip"
    Send-Show "shot-filter"; Save-Shot "$pre-filter"; Send-Show "shot-filter:off"
    Send-Show "shot-properties:holiday-photos.zip"; Save-Shot "$pre-properties"; Close-Others; Start-Sleep 1
    Send-Show "shot-locate:holiday-photos.zip"; Start-Sleep 2; Save-Shot "$pre-question"
    Stop-Mdm
    $env:MDM_TEST_LOCATE = "$Work\Old\holiday-photos.zip"
    Set-Json $lang $dark; Start-Mdm
    Send-Show "shot-locate:holiday-photos.zip"; Start-Sleep 2; Save-Shot "$pre-found"
    Stop-Mdm
    $env:MDM_PHONE = "1"; $env:MDM_TEST_LOCATE = "$Work\Old\notes.txt"
    Set-Json $lang $dark; Start-Mdm; Save-Shot "$pre-phone-list"
    Send-Show "shot-menu:holiday-photos.zip"; Save-Shot "$pre-phone-menu"
    Send-Show "shot-locate:holiday-photos.zip"; Start-Sleep 2; Save-Shot "$pre-phone-question"
    Stop-Mdm; Remove-Item Env:MDM_PHONE
  }
} finally {
  if ($script:app) { Stop-Process -Id $script:app.Id -ErrorAction SilentlyContinue }
  Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue
  Remove-Item Env:MDM_DATA_DIR, Env:MDM_OFFSCREEN, Env:MDM_TEST_ACTIVE, Env:MDM_OFFSCREEN_AT, Env:MDM_TEST_LOCATE, Env:MDM_PHONE -ErrorAction SilentlyContinue
}
