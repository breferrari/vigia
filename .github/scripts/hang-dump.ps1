# Runs nextest and prints the thread stacks of any test process still alive
# past $After seconds, before nextest's 120 s timeout kills it.
#
# nextest ends a timed-out test on Windows through a job object, at once, so
# the test prints nothing about where it was. cdb attaches without stopping it
# (-pv), prints every thread's stack, and detaches; nextest then times the
# test out as it would have. The exit code is nextest's.
#
# Usage: hang-dump.ps1 <nextest args...>

# Under the ci profile's 120 s, over its slowest test, 59 s.
$After = 100
$cdb = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe'
$hasCdb = Test-Path $cdb

# A test is a child of nextest run with `--exact`, which leaves out the build
# nextest starts first. Its path is no guide: cargo builds test binaries under
# target\debug\build\<crate>\<hash>\out, not deps.
$dog = Start-ThreadJob {
  $seen = @{}
  while ($true) {
    $now = Get-Date
    $runners = @(Get-CimInstance Win32_Process -Filter "Name = 'cargo-nextest.exe'" -Property ProcessId).ProcessId
    $tests = Get-CimInstance Win32_Process -Filter "CommandLine LIKE '% --exact %'" `
      -Property ProcessId, ParentProcessId, CreationDate, CommandLine, ExecutablePath
    foreach ($p in $tests) {
      if ($runners -notcontains $p.ParentProcessId -or $seen.ContainsKey($p.ProcessId)) { continue }
      if (-not $p.CreationDate -or ($now - $p.CreationDate).TotalSeconds -lt $using:After) { continue }
      $seen[$p.ProcessId] = $true
      "::group::stacks of a test alive past $($using:After) s (pid $($p.ProcessId))"
      $p.CommandLine
      if ($using:hasCdb) {
        # The test's PDB sits beside it; only the stacks are kept.
        $text = & $using:cdb -pv -p $p.ProcessId -y (Split-Path $p.ExecutablePath) -c '.reload /f; ~*kn 40; q' 2>&1 | Out-String
        $from = $text.IndexOf('Reading initial command')
        $to = $text.IndexOf('quit:')
        if ($from -ge 0 -and $to -gt $from) { $text.Substring($from, $to - $from) } else { $text }
      } else {
        'no cdb on this runner, so no stacks'
      }
      '::endgroup::'
    }
    Start-Sleep -Seconds 10
  }
}

& cargo nextest run @args
$code = $LASTEXITCODE

Stop-Job $dog
Receive-Job $dog -ErrorAction Continue
Remove-Job -Force $dog
exit $code
