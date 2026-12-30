param(
    [string]$ExePath,
    [string]$WavPath,
    [string]$ExpectedText,
    [ValidateSet('ru', 'en')]
    [string]$Language = 'ru',
    [int]$TimeoutSeconds = 120
)

$ErrorActionPreference = 'Stop'
$dictationDir = Split-Path -Parent $PSScriptRoot
$tempDir = $null
$process = $null
$exitCode = 1

try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

    if ($ExePath) {
        $ExePath = (Resolve-Path -LiteralPath $ExePath).Path
    } else {
        $installed = Join-Path $env:LOCALAPPDATA 'Programs\TinyASR-Dictation\dictation.exe'
        $candidates = @($installed)
        $built = @(
            'target/release/dictation.exe',
            'target/debug/dictation.exe',
            'target/aarch64-pc-windows-msvc/release/dictation.exe',
            'target/x86_64-pc-windows-msvc/release/dictation.exe',
            'target/aarch64-pc-windows-msvc/debug/dictation.exe',
            'target/x86_64-pc-windows-msvc/debug/dictation.exe'
        )
        foreach ($relative in $built) { $candidates += Join-Path $dictationDir $relative }
        $ExePath = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
        if (-not $ExePath) { throw 'dictation.exe not found. Install or build the app, or pass -ExePath.' }
    }

    $defaultWav = Join-Path $dictationDir 'tests\ru-sample.wav'
    if (-not $WavPath) { $WavPath = $defaultWav }
    $WavPath = (Resolve-Path -LiteralPath $WavPath).Path
    if (-not $ExpectedText -and $WavPath -eq (Resolve-Path -LiteralPath $defaultWav -ErrorAction SilentlyContinue).Path -and $Language -eq 'ru') {
        $ExpectedText = 'во глубине сибирских руд'
    }

    $tempDir = Join-Path ([IO.Path]::GetTempPath()) ('tinyasr-smoke-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tempDir | Out-Null
    $result = Join-Path $tempDir 'result.txt'
    $stdout = Join-Path $tempDir 'stdout.txt'
    $stderr = Join-Path $tempDir 'stderr.txt'

    Write-Host "Executable: $ExePath"
    Write-Host "Audio: $WavPath"
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $ExePath -ArgumentList @('--self-test', ('"' + $WavPath + '"'), ('"' + $result + '"'), '--lang', $Language) -WorkingDirectory (Split-Path -Parent $ExePath) -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    $null = $process.Handle
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
        Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
        throw "Self-test timed out after $TimeoutSeconds seconds."
    }
    $process.WaitForExit()
    $watch.Stop()

    $errors = ''
    if (Test-Path -LiteralPath $stderr) { $errors = [IO.File]::ReadAllText($stderr, [Text.Encoding]::UTF8).Trim() }
    if ($process.ExitCode -ne 0) { throw "Self-test exited with code $($process.ExitCode). $errors" }
    if (-not (Test-Path -LiteralPath $result)) { throw 'Self-test did not write a result file.' }

    $text = [IO.File]::ReadAllText($result, [Text.Encoding]::UTF8).Trim()
    Write-Host "Recognized: $text"
    Write-Host ("Time: {0:N2} s" -f $watch.Elapsed.TotalSeconds)
    if ([string]::IsNullOrWhiteSpace($text)) { throw 'Recognized text is empty.' }

    if ($ExpectedText) {
        $actualNormalized = ([regex]::Replace($text.ToLowerInvariant(), '[^\p{L}\p{N}]+', ' ')).Trim()
        $expectedNormalized = ([regex]::Replace($ExpectedText.ToLowerInvariant(), '[^\p{L}\p{N}]+', ' ')).Trim()
        if (-not $actualNormalized.Contains($expectedNormalized)) {
            throw "Expected text not found: $ExpectedText"
        }
    }
    Write-Host 'PASS'
    $exitCode = 0
} catch {
    Write-Host "FAIL: $($_.Exception.Message)"
    $exitCode = 1
} finally {
    if ($process) { $process.Dispose() }
    if ($tempDir -and (Test-Path -LiteralPath $tempDir)) {
        Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
exit $exitCode
