# Runs nextest and prints the thread stacks of any test process still alive
# past $After seconds, before nextest's 120 s timeout kills it.
#
# nextest ends a timed-out test on Windows through a job object, at once, so
# the test prints nothing about where it was. cdb attaches noninvasively
# (-pv), which pauses the test only while it reads the stacks, then detaches;
# nextest times the test out as it would have. The exit code is nextest's.
#
# Usage: hang-dump.ps1 <nextest args...>

# The runner's wrapper sets 'stop', under which any error from the watch would
# end the script with 1 and hide nextest's code.
$ErrorActionPreference = 'Continue'
$PSNativeCommandUseErrorActionPreference = $false

# Under the ci profile's 120 s, over its slowest test, 59 s.
$After = 100
$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe'
$hasCdb = Test-Path $cdb

# A test is a child of nextest run with `--exact`, which leaves out the build
# nextest starts first. Its path is no guide: cargo builds test binaries under
# target\debug\build\<crate>\<hash>\out, not deps.
$dog = Start-ThreadJob {
  $ErrorActionPreference = 'Continue'
  $seen = @{}
  $scans = 0
  $spent = [TimeSpan]::Zero
  try {
    while ($true) {
      $clock = [Diagnostics.Stopwatch]::StartNew()
      $now = Get-Date
      $runners = @(Get-CimInstance Win32_Process -Filter "Name = 'cargo-nextest.exe'" -Property ProcessId).ProcessId
      $tests = @(Get-CimInstance Win32_Process -Filter "CommandLine LIKE '% --exact %'" `
          -Property ProcessId, ParentProcessId, CreationDate, CommandLine, ExecutablePath)
      $scans++
      $spent += $clock.Elapsed
      foreach ($p in $tests) {
        if ($runners -notcontains $p.ParentProcessId -or $seen.ContainsKey($p.ProcessId)) { continue }
        if (-not $p.CreationDate -or ($now - $p.CreationDate).TotalSeconds -lt $using:After) { continue }
        $seen[$p.ProcessId] = $true
        "::group::stacks of a test alive past $($using:After) s (pid $($p.ProcessId))"
        $p.CommandLine
        if (-not $using:hasCdb) {
          'no cdb on this runner, so no stacks'
        } else {
          # Symbols load lazily for the frames shown, from the PDB beside the
          # test. No stdin, and a time limit, so a stuck attach cannot keep
          # the test paused or stop the scan.
          $none = New-TemporaryFile
          $out = New-TemporaryFile
          $attach = [Diagnostics.Stopwatch]::StartNew()
          $run = Start-Process $using:cdb -PassThru -NoNewWindow -RedirectStandardInput $none `
            -RedirectStandardOutput $out -ArgumentList '-pv', '-p', $p.ProcessId, `
            '-y', "`"$(Split-Path $p.ExecutablePath)`"", '-c', '"~*kn 40; qd"'
          if (-not $run) { 'cdb did not start' }
          elseif (-not $run.WaitForExit(15000)) { $run.Kill(); 'cdb took over 15 s and was stopped' }
          $text = [string](Get-Content -Raw $out)
          Remove-Item $none, $out
          $from = $text.IndexOf('Reading initial command')
          $to = $text.IndexOf('quit:')
          if ($from -ge 0 -and $to -gt $from) { $text.Substring($from, $to - $from) } else { $text }
          "cdb held the test for $([int]$attach.Elapsed.TotalMilliseconds) ms"
        }
        '::endgroup::'
      }
      Start-Sleep -Seconds 10
    }
  } finally {
    "watch: $scans scans, $([int]($spent.TotalMilliseconds / [Math]::Max($scans, 1))) ms each on average"
  }
}

& cargo nextest run @args
$code = $LASTEXITCODE

try {
  Stop-Job $dog
  Receive-Job $dog
  Remove-Job -Force $dog
} catch {
  "watch: $_"
}
exit $code
