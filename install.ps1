# Installs or updates T3 Companion on Windows from this repository's latest GitHub release.
# Usage: irm https://github.com/avillagran/t3-companion/releases/latest/download/install.ps1 | iex
# Set $env:T3_COMPANION_TAG (for example v0.2.0) to install a specific release.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = 'avillagran/t3-companion'
$tag = $env:T3_COMPANION_TAG
$asset = 't3-companion-windows-x86_64.zip'
$base = if ($tag) { "https://github.com/$repo/releases/download/$tag" } else { "https://github.com/$repo/releases/latest/download" }
$root = Join-Path $env:LOCALAPPDATA 'T3 Companion'
$bin = Join-Path $root 'bin'
$state = Join-Path $root 'state'
$config = Join-Path $state 'config.json'
$t3Home = if ($env:T3CODE_HOME) { $env:T3CODE_HOME } else { Join-Path $env:USERPROFILE '.t3' }
$t3 = Join-Path $t3Home 'bin\t3.cmd'
$runtimeFile = Join-Path $t3Home 'userdata\server-runtime.json'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

function Say($message) { Write-Host "t3-companion: $message" }
function Die($message) { throw "t3-companion: $message" }

function Test-ServerRunning {
  try {
    $runtime = Get-Content -Raw $runtimeFile | ConvertFrom-Json
    return [bool](Get-Process -Id ([int]$runtime.pid) -ErrorAction SilentlyContinue)
  } catch { return $false }
}

# The launcher's run line is "<T3 Code.exe>" "<server entry>" %*; the companion opens the app with it.
function Get-AppExecutable {
  if (-not (Test-Path $t3)) { return $null }
  foreach ($line in Get-Content $t3) {
    if ($line -match '^"([^"]+)" "([^"]+)" %\*') { return $Matches[1].Replace('%%', '%') }
  }
  return $null
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("t3-companion-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
  foreach ($file in @($asset, "$asset.sha256")) {
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$file" -OutFile (Join-Path $work $file)
  }
  $expected = ((Get-Content -Raw (Join-Path $work "$asset.sha256")).Trim() -split '\s+')[0].ToLower()
  $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $work $asset)).Hash.ToLower()
  if ($expected -ne $actual) { Die "checksum mismatch for $asset" }
  Expand-Archive -Path (Join-Path $work $asset) -DestinationPath $work -Force
  $pkg = Join-Path $work 't3-companion-windows-x86_64'

  New-Item -ItemType Directory -Force -Path $bin, $state | Out-Null

  # Stop the running manager so its executable can be replaced; the T3 server is not touched.
  $managerRuntime = Join-Path $state 'runtime.json'
  if (Test-Path $managerRuntime) {
    try {
      $old = Get-Content -Raw $managerRuntime | ConvertFrom-Json
      Stop-Process -Id ([int]$old.pid) -Force -ErrorAction SilentlyContinue
      Start-Sleep -Milliseconds 500
    } catch {}
  }
  Get-Process -Name 't3-companion-panel' -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -like "$bin\*" } | Stop-Process -Force -ErrorAction SilentlyContinue
  foreach ($exe in @('t3-companion-manager.exe', 't3-companion-panel.exe')) {
    Copy-Item -Force (Join-Path $pkg "bin\$exe") (Join-Path $bin $exe)
  }

  if (-not (Test-Path $config)) {
    if (-not (Test-ServerRunning)) {
      Die "start T3 Code first (the desktop app, or 't3 serve' in a terminal), then run this installer again"
    }
    if (-not (Test-Path $t3)) { Die "open T3 Code once so it installs its t3 command, then run this installer again" }
    $session = Join-Path $state 'session.json'
    if (-not (Test-Path $session) -or (Get-Item $session).Length -eq 0) {
      $json = & $t3 auth session issue --scope orchestration:read --scope orchestration:operate --subject mcp-client `
        --label "T3 Companion on $env:COMPUTERNAME" --ttl 365d --json
      if ($LASTEXITCODE -ne 0) { Die "t3 auth session issue failed" }
      $issued = ($json -join "`n") | ConvertFrom-Json
      if (-not $issued.token) { Die "t3 auth session issue did not return a token" }
      [IO.File]::WriteAllText($session, ($json -join "`n"))
    }
    $app = Get-AppExecutable
    $value = [ordered]@{
      live = $true
      variant = 'rs-fused-fltkrust'
      root = $root
      binaries = @{ fltkrust = (Join-Path $bin 't3-companion-panel.exe') }
      managerRuntimeFile = $managerRuntime
      preferencesFile = (Join-Path $state 'preferences.json')
      servers = @(@{
        label = $env:COMPUTERNAME
        runtimeFile = $runtimeFile
        tokenFile = $session
        canSend = $true
      })
      presentation = 'tray'
      barStatusFile = (Join-Path $state 'bar-status.json')
    }
    if ($app) { $value.appExecutable = $app }
    if ((Get-UICulture).TwoLetterISOLanguageName -eq 'es') { $value.environment = @{ T3_COMPANION_LIVE = '1' } }
    [IO.File]::WriteAllText($config, ($value | ConvertTo-Json -Depth 6))
    Say "wrote $config"
  } else {
    Say "kept existing $config"
  }

  $manager = Join-Path $bin 't3-companion-manager.exe'
  Set-ItemProperty -Path $runKey -Name 'T3 Companion' -Value "`"$manager`" `"$config`""
  Start-Process -FilePath $manager -ArgumentList "`"$config`"" -WorkingDirectory $root
  Say "installed $(if ($tag) { $tag } else { 'the latest release' }); it starts when you sign in"
  $check = & $manager --check $config 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0) { Say "the connection check failed: $check" } else { Say "connection check: $($check.Trim())" }
} finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
