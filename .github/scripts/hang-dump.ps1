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
$dumps = Join-Path $env:RUNNER_TEMP 'hang-dumps'
New-Item -ItemType Directory -Force $dumps | Out-Null

# A test is a direct child of nextest run with `--exact`, which leaves out the
# build nextest starts first. Its path is no guide: cargo builds test binaries
# under target\debug\build\<crate>\<hash>\out, not deps.
$dog = Start-Job -ArgumentList $cdb, $dumps, $After -ScriptBlock {
  param($cdb, $dumps, $after)
  $seen = @{}
  while ($true) {
    $now = Get-Date
    $all = @(Get-CimInstance Win32_Process)
    $runners = @($all | Where-Object { $_.Name -eq 'cargo-nextest.exe' } | ForEach-Object { $_.ProcessId })
    foreach ($p in $all) {
      if ($runners -notcontains $p.ParentProcessId -or -not $p.CreationDate) { continue }
      if ($p.CommandLine -notmatch ' --exact ') { continue }
      if ($seen.ContainsKey($p.ProcessId)) { continue }
      if (($now - $p.CreationDate).TotalSeconds -lt $after) { continue }
      $seen[$p.ProcessId] = $true
      $out = Join-Path $dumps "$($p.ProcessId).txt"
      "pid $($p.ProcessId), alive past $after s: $($p.CommandLine)" | Out-File $out
      if (Test-Path $cdb) {
        # The test's PDB sits beside it; only the stacks are kept.
        $dir = Split-Path $p.ExecutablePath
        $text = & $cdb -pv -p $p.ProcessId -y $dir -c '.reload /f; ~*kn 40; q' 2>&1 | Out-String
        $from = $text.IndexOf('Reading initial command')
        $to = $text.IndexOf('quit:')
        if ($from -ge 0 -and $to -gt $from) { $text = $text.Substring($from, $to - $from) }
        $text | Out-File -Append $out
      } else {
        'no cdb on this runner, so no stacks' | Out-File -Append $out
      }
    }
    Start-Sleep -Seconds 5
  }
}

& cargo nextest run @args
$code = $LASTEXITCODE

Stop-Job $dog
Receive-Job $dog -ErrorAction Continue
Remove-Job -Force $dog
foreach ($file in Get-ChildItem $dumps -Filter *.txt) {
  "::group::stacks of a test alive past $After s ($($file.Name))"
  Get-Content $file.FullName
  '::endgroup::'
}
exit $code
