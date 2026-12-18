<#
.SYNOPSIS
Measures CPU and GPU load of SideGlow builds against a full-screen test pattern.

.DESCRIPTION
For every build and every pattern mode (static, slow, fast) this starts the test
pattern on the primary monitor, starts SideGlow, waits for it to settle and then
samples its CPU time and 3D GPU engine utilization. Don't use the computer while it
runs: anything else on screen changes what is being captured.

A run takes Warmup + Seconds + about 4 s; the total is printed before the start.

A build made with `--features alloc-stats` also reports heap allocations per second
(read from its log next to the config); other builds show NaN there.

.EXAMPLE
cargo build --release --examples
./scripts/bench.ps1 -Modes slow

.EXAMPLE
./scripts/bench.ps1 -Builds ([ordered]@{ old = 'old/SideGlow.exe'; new = 'target/release/SideGlow.exe' }) -Rounds 2

.EXAMPLE
# Same build, different settings: a scenario is a pattern mode plus the config to run with
# (a scenario without Config uses -Config). Only the scenarios matching -Only are run.
./scripts/bench.ps1 -Scenarios ([ordered]@{
    'bars off'  = @{ Mode = 'letterbox'; Config = 'bench/bars-off.toml' }
    'bars glow' = @{ Mode = 'letterbox'; Config = 'bench/bars-glow.toml' }
}) -Only 'bars glow'
#>
param(
    [System.Collections.IDictionary] $Builds = [ordered]@{ current = 'target/release/SideGlow.exe' },
    [string] $Pattern = 'target/release/examples/test_pattern.exe',
    # Shorthand for scenarios that differ only in the pattern mode.
    [string[]] $Modes = @('static', 'slow', 'fast'),
    # Overrides -Modes: name -> @{ Mode = <pattern mode>; Config = <toml path, optional> }.
    [System.Collections.IDictionary] $Scenarios,
    # Run only the scenarios (or modes) whose name matches one of these wildcards.
    [string[]] $Only,
    [int] $Seconds = 12,
    [int] $Warmup = 5,
    [int] $Rounds = 1,
    # A fixed config for every run, so the results don't depend on (or change) your own
    # settings. Needs a build that understands --config; older builds use your config.
    [string] $Config = (Join-Path $env:TEMP 'sideglow-bench.toml'),
    # Skip the confirmation dialog (it is there so that a run never starts by surprise).
    [switch] $NoConfirm
)

$ErrorActionPreference = 'Stop'

# The composition of the glow windows is billed to the window manager, not to SideGlow, so
# its load is part of what the glow costs.
function Get-GpuAverage($samples, [int] $processId) {
    if (-not $samples) { return [double]::NaN }
    # Each sample has one value per engine instance; sum them per sample, then average.
    ($samples | ForEach-Object {
        ($_.CounterSamples | Where-Object { $_.Path -like "*pid_${processId}_*" } |
            Measure-Object CookedValue -Sum).Sum
    } | Measure-Object -Average).Average
}

# Heap allocations per second over the measurement window, from the lines a build with
# `--features alloc-stats` writes to its log (next to the config); NaN for other builds.
function Get-AllocRates([string] $config) {
    $none = [pscustomobject]@{ AllocsPerSec = [double]::NaN; AllocKBPerSec = [double]::NaN }
    $log = Join-Path (Split-Path -Parent $config) 'sideglow.log'
    if (-not (Test-Path $log)) { return $none }
    $ms = 0.0; $allocs = 0.0; $bytes = 0.0
    foreach ($line in Get-Content $log) {
        if ($line -match '^\[\s*([\d.]+) .*alloc-stats ms=(\d+) allocs=(\d+) bytes=(\d+)' -and
            [double]$Matches[1] -gt $Warmup) {
            $ms += [double]$Matches[2]; $allocs += [double]$Matches[3]; $bytes += [double]$Matches[4]
        }
    }
    if ($ms -eq 0) { return $none }
    [pscustomobject]@{
        AllocsPerSec = [math]::Round($allocs / $ms * 1000)
        AllocKBPerSec = [math]::Round($bytes / $ms * 1000 / 1KB, 1)
    }
}

function Measure-Run([string] $exe, [string] $mode, [string] $config) {
    $pattern = Start-Process -FilePath $Pattern -ArgumentList $mode -PassThru
    Start-Sleep -Seconds 2
    $app = Start-Process -FilePath $exe -ArgumentList @('--config', "`"$config`"") -PassThru
    try {
        Start-Sleep -Seconds $Warmup
        $proc = Get-Process -Id $app.Id
        $session = (Get-Process -Id $PID).SessionId
        $dwm = Get-Process -Name dwm | Where-Object SessionId -eq $session | Select-Object -First 1
        $cpuBefore = $proc.TotalProcessorTime
        $dwmCpuBefore = $dwm.TotalProcessorTime
        # Sampling the GPU counters once per second doubles as the measurement window.
        $counters = @(
            "\GPU Engine(pid_$($app.Id)_*engtype_3D)\Utilization Percentage",
            "\GPU Engine(pid_$($dwm.Id)_*engtype_3D)\Utilization Percentage"
        )
        $samples = Get-Counter -Counter $counters -SampleInterval 1 -MaxSamples $Seconds -ErrorAction SilentlyContinue
        $proc.Refresh()
        $dwm.Refresh()
        $cpu = ($proc.TotalProcessorTime - $cpuBefore).TotalSeconds / $Seconds * 100
        $dwmCpu = ($dwm.TotalProcessorTime - $dwmCpuBefore).TotalSeconds / $Seconds * 100
        $alloc = Get-AllocRates $config
        [pscustomobject]@{
            CpuPercent = [math]::Round($cpu, 1)
            GpuPercent = [math]::Round((Get-GpuAverage $samples $app.Id), 1)
            DwmCpuPercent = [math]::Round($dwmCpu, 1)
            DwmGpuPercent = [math]::Round((Get-GpuAverage $samples $dwm.Id), 1)
            WorkingSetMB = [math]::Round($proc.WorkingSet64 / 1MB)
            AllocsPerSec = $alloc.AllocsPerSec
            AllocKBPerSec = $alloc.AllocKBPerSec
        }
    } finally {
        Stop-Process -Id $app.Id -ErrorAction SilentlyContinue
        Stop-Process -Id $pattern.Id -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 2
    }
}

foreach ($path in @($Pattern) + @($Builds.Values)) {
    if (-not (Test-Path $path)) { throw "not found: $path (run cargo build --release --examples)" }
}

if (-not (Test-Path $Config)) {
    # Defaults, and the default settings write the file as soon as one is changed.
    New-Item -ItemType File -Path $Config -Force | Out-Null
}

if (-not $Scenarios) {
    $Scenarios = [ordered]@{}
    foreach ($m in $Modes) { $Scenarios[$m] = @{ Mode = $m } }
}
$selected = [ordered]@{}
foreach ($key in $Scenarios.Keys) {
    if (-not $Only -or ($Only | Where-Object { $key -like $_ })) { $selected[$key] = $Scenarios[$key] }
}
if ($selected.Count -eq 0) { throw "no scenario matches -Only; have: $($Scenarios.Keys -join ', ')" }
foreach ($s in $selected.Values) {
    if ($s.Config -and -not (Test-Path $s.Config)) { throw "not found: $($s.Config)" }
}
$runs = $selected.Count * $Builds.Count * $Rounds
$perRun = $Warmup + $Seconds + 4
Write-Host ("{0} runs x ~{1} s = about {2:N1} min: {3}" -f $runs, $perRun, ($runs * $perRun / 60), ($selected.Keys -join ', '))

if (-not $NoConfirm) {
    Add-Type -AssemblyName System.Windows.Forms
    # An owner that is always on top, so the box is not hidden behind the test windows.
    $owner = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true }
    $text = "The benchmark takes about {0:N1} min and fills the screen with a test pattern.`nDon't use the computer until it is done.`n`nStart it now?" -f ($runs * $perRun / 60)
    $answer = [System.Windows.Forms.MessageBox]::Show($owner, $text, 'SideGlow benchmark', 'YesNo', 'Question')
    $owner.Dispose()
    if ($answer -ne 'Yes') { Write-Host 'Cancelled.'; return }
}

$results = foreach ($round in 1..$Rounds) {
    foreach ($mode in $selected.Keys) {
        # Alternate the build order between rounds to spread out drift in background load.
        $names = @($Builds.Keys)
        if ($round % 2 -eq 0) { [array]::Reverse($names) }
        foreach ($name in $names) {
            Write-Host "round $round, $mode, $name..."
            $scenario = $selected[$mode]
            $config = if ($scenario.Config) { $scenario.Config } else { $Config }
            $run = Measure-Run $Builds[$name] $scenario.Mode $config
            [pscustomobject]@{
                Build = $name; Mode = $mode; Round = $round
                CpuPercent = $run.CpuPercent; GpuPercent = $run.GpuPercent
                DwmCpuPercent = $run.DwmCpuPercent; DwmGpuPercent = $run.DwmGpuPercent
                WorkingSetMB = $run.WorkingSetMB
                AllocsPerSec = $run.AllocsPerSec; AllocKBPerSec = $run.AllocKBPerSec
            }
        }
    }
}

$results | Format-Table -AutoSize
$results | Group-Object Build, Mode | ForEach-Object {
    [pscustomobject]@{
        Build = $_.Group[0].Build
        Mode = $_.Group[0].Mode
        'CPU % (one core)' = [math]::Round(($_.Group | Measure-Object CpuPercent -Average).Average, 1)
        'GPU 3D %' = [math]::Round(($_.Group | Measure-Object GpuPercent -Average).Average, 1)
        'dwm CPU %' = [math]::Round(($_.Group | Measure-Object DwmCpuPercent -Average).Average, 1)
        'dwm GPU 3D %' = [math]::Round(($_.Group | Measure-Object DwmGpuPercent -Average).Average, 1)
        'allocs/s' = [math]::Round(($_.Group | Measure-Object AllocsPerSec -Average).Average)
        'alloc KB/s' = [math]::Round(($_.Group | Measure-Object AllocKBPerSec -Average).Average, 1)
    }
} | Sort-Object Mode, Build | Format-Table -AutoSize
