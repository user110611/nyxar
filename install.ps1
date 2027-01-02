# nyxar installer for Windows.
#   irm https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.ps1 | iex
# Installs the latest release to %LOCALAPPDATA%\Programs\nyxar, adds it to the
# user PATH and creates a Start menu shortcut.

$ErrorActionPreference = 'Stop'
$repo = 'nyxar-project/nyxar'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\nyxar'

Write-Host 'nyxar: finding the latest release...'
$release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -Headers @{ 'User-Agent' = 'nyxar-installer' }
$asset = $release.assets | Where-Object { $_.name -like '*x86_64-pc-windows-msvc.zip' } | Select-Object -First 1
if (-not $asset) { throw "No Windows build in release $($release.tag_name)" }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("nyxar-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $tmp | Out-Null
$zip = Join-Path $tmp $asset.name
Write-Host "nyxar: downloading $($asset.name)..."
Invoke-WebRequest $asset.browser_download_url -OutFile $zip -UseBasicParsing
Expand-Archive $zip -DestinationPath $tmp -Force
$exe = Get-ChildItem $tmp -Recurse -Filter nyxar.exe | Select-Object -First 1

New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item $exe.FullName (Join-Path $dir 'nyxar.exe') -Force
Remove-Item $tmp -Recurse -Force

$path = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($path -split ';') -notcontains $dir) {
  [Environment]::SetEnvironmentVariable('Path', ($path.TrimEnd(';') + ";$dir").TrimStart(';'), 'User')
  Write-Host "nyxar: added $dir to your PATH (open a new terminal)"
}

$exePath = Join-Path $dir 'nyxar.exe'
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'nyxar.lnk'
$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$wt = Get-Command wt.exe -ErrorAction SilentlyContinue
if ($wt) {
  $s.TargetPath = $wt.Source
  $s.Arguments = "--title nyxar `"$exePath`""
} else {
  $s.TargetPath = $exePath
}
$s.WorkingDirectory = $env:USERPROFILE
$s.IconLocation = "$exePath,0"
$s.Description = 'nyxar - agentic coding CLI'
$s.Save()

Write-Host "nyxar $($release.tag_name) installed. Run 'nyxar' or open it from the Start menu."
