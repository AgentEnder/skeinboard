# Install the latest Skeinboard on Windows:
#
#   irm https://github.com/AgentEnder/skeinboard/releases/latest/download/install.ps1 | iex
#
# $env:SKBD_VERSION picks a release, and $env:SKBD_INSTALL_DIR the folder the app goes in.
& {
  $ErrorActionPreference = 'Stop'
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

  $releases = 'https://github.com/AgentEnder/skeinboard/releases'
  $from = if ($env:SKBD_RELEASE_URL) { $env:SKBD_RELEASE_URL }
    elseif ($env:SKBD_VERSION) { "$releases/download/v$($env:SKBD_VERSION.TrimStart('v'))" }
    else { "$releases/latest/download" }
  $archive = 'skeinboard-x86_64-pc-windows-msvc.zip'
  $app = if ($env:SKBD_INSTALL_DIR) { Join-Path $env:SKBD_INSTALL_DIR 'Skeinboard' }
    else { Join-Path $env:LOCALAPPDATA 'Programs\Skeinboard' }

  $tmp = Join-Path ([IO.Path]::GetTempPath()) "skeinboard-$([guid]::NewGuid())"
  New-Item -ItemType Directory $tmp | Out-Null
  try {
    Write-Output "downloading $archive"
    $web = New-Object Net.WebClient
    $web.DownloadFile("$from/$archive", "$tmp\$archive")
    $web.DownloadFile("$from/SHA256SUMS", "$tmp\SHA256SUMS")
    $line = Get-Content "$tmp\SHA256SUMS" | Where-Object { $_.EndsWith(" $archive") }
    $sum = (Get-FileHash "$tmp\$archive" -Algorithm SHA256).Hash
    if (-not $line -or $line.Split(' ')[0] -ne $sum) { throw "$archive does not match its checksum" }
    Expand-Archive "$tmp\$archive" "$tmp\new"

    # A running copy can be moved aside but not deleted, so it is cleared by the next install.
    if (Test-Path $app) {
      try { Remove-Item -Recurse -Force "$app.old" -ErrorAction Ignore; Rename-Item $app 'Skeinboard.old' }
      catch { throw 'An older Skeinboard is still running. Close the board, run `skbd daemon stop`, and install again.' }
    }
    New-Item -ItemType Directory -Force (Split-Path $app) | Out-Null
    Move-Item "$tmp\new\Skeinboard" $app
    Remove-Item -Recurse -Force "$app.old" -ErrorAction Ignore
    Write-Output "installed $app"
  } finally { Remove-Item -Recurse -Force $tmp }

  $link = (New-Object -ComObject WScript.Shell).CreateShortcut(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Skeinboard.lnk'))
  $link.TargetPath = "$app\skeinboard.exe"
  $link.Save()

  # Read unexpanded, so entries such as %USERPROFILE%\bin stay as they are.
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
  $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
  if ($path.Split(';') -notcontains $app) {
    $key.SetValue('Path', (@($path.TrimEnd(';'), $app) -ne '' -join ';'), 'ExpandString')
    # Setting any variable this way tells open programs to read the new PATH.
    [Environment]::SetEnvironmentVariable('SKBD_INSTALLING', $null, 'User')
    Write-Output 'added it to your PATH, which new terminals read'
  }
  $key.Close()
  if ($env:Path.Split(';') -notcontains $app) { $env:Path += ";$app" }
}
