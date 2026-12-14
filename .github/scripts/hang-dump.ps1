# Runs nextest and prints the thread stacks of a test still alive past $After
# seconds. nextest kills a timed-out test on Windows at once, so it leaves no
# trace of its own. Exits with nextest's code.
#
# Usage: hang-dump.ps1 <nextest args...>

# The runner's wrapper sets 'stop', under which any error from the watch would
# end the script with 1 and hide nextest's code.
$ErrorActionPreference = 'Continue'
$PSNativeCommandUseErrorActionPreference = $false

# Under the ci profile's timeout with a scan and an attach to spare, and over
# its slowest test, 59 s.
$After = 90
$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe'
$hasCdb = Test-Path $cdb

# A test is a child of nextest run with `--exact`, which leaves out the build
# nextest starts first. This toolchain builds test binaries under
# target\debug\build\<crate>\<hash>\out, not deps, so the path is no guide.
$watch = Start-ThreadJob {
  $ErrorActionPreference = 'Continue'
  $seen = @{}
  while ($true) {
    $now = Get-Date
    $runners = @(Get-CimInstance Win32_Process -Filter "Name = 'cargo-nextest.exe'" -Property ProcessId).ProcessId
    $tests = @(Get-CimInstance Win32_Process -Filter "CommandLine LIKE '% --exact %'" `
        -Property ProcessId, ParentProcessId, CreationDate, CommandLine, ExecutablePath)
    foreach ($p in $tests) {
      if ($runners -notcontains $p.ParentProcessId -or $seen.ContainsKey($p.ProcessId)) { continue }
      if (-not $p.CreationDate -or ($now - $p.CreationDate).TotalSeconds -lt $using:After) { continue }
      $seen[$p.ProcessId] = $true
      "::group::stacks of a test alive past $($using:After) s (pid $($p.ProcessId))"
      $p.CommandLine
      if (-not $using:hasCdb) {
        'no cdb on this runner, so no stacks'
      } else {
        # -pv pauses the test while cdb reads it. No stdin and a time limit,
        # so a stuck attach cannot keep it paused or stop the scan.
        $emptyIn = New-TemporaryFile
        $out = New-TemporaryFile
        $attach = [Diagnostics.Stopwatch]::StartNew()
        $run = Start-Process $using:cdb -PassThru -NoNewWindow -RedirectStandardInput $emptyIn `
          -RedirectStandardOutput $out -ArgumentList '-pv', '-p', $p.ProcessId, `
          '-y', "`"$(Split-Path $p.ExecutablePath)`"", '-c', '"~*kn 40; qd"'
        if (-not $run) { 'cdb did not start' }
        elseif (-not $run.WaitForExit(15000)) { $run.Kill(); 'cdb took over 15 s and was stopped' }
        $text = [string](Get-Content -Raw $out)
        Remove-Item $emptyIn, $out
        $from = $text.IndexOf('Reading initial command')
        $to = $text.IndexOf('quit:')
        if ($from -ge 0 -and $to -gt $from) { $text.Substring($from, $to - $from) } else { $text }
        "cdb held the test for $([int]$attach.Elapsed.TotalMilliseconds) ms"
      }
      '::endgroup::'
    }
    Start-Sleep -Seconds 10
  }
}

& cargo nextest run @args
$code = $LASTEXITCODE

try {
  Stop-Job $watch
  Receive-Job $watch
  Remove-Job -Force $watch
} catch {
  "watch: $_"
}
exit $code
