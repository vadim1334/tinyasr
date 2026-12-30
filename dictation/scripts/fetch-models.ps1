# Скачивает две модели tinyasr в папку models рядом с этим репозиторием.
# Запускать из папки dictation:
#   powershell -ExecutionPolicy Bypass -File .\scripts\fetch-models.ps1

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$models = Join-Path $root 'models'
New-Item -ItemType Directory -Force -Path $models | Out-Null

$commit = 'c2e03f26442ab2e4b9e14c3919a85eede2f86d84'
$base = "https://raw.githubusercontent.com/vadim1334/tinyasr/$commit/models"
$files = @(
    @{ Name = 'en-ru-uk.tzf.gz'; Sha256 = '5215D4E6C90B9C119F1267862D83833BA5B6EA9C28C5DF4EBEFE4265E26F2F53' },
    @{ Name = 'silero_vad.onnx.gz'; Sha256 = '4F4FD094F7D05A852D037C5C190C91FD2C0B87047F4F788DA63AD7322E7FBC13' }
)

function Test-ModelHash([string]$Path, [string]$Expected) {
    if (-not (Test-Path $Path)) { return $false }
    $actual = (Get-FileHash -Algorithm SHA256 -Path $Path).Hash
    return $actual -eq $Expected
}

foreach ($file in $files) {
    $dest = Join-Path $models $file.Name
    if (Test-ModelHash $dest $file.Sha256) {
        Write-Host "уже есть: $($file.Name)"
        continue
    }
    $url = "$base/$($file.Name)"
    $tmp = "$dest.part"
    Write-Host "скачиваю $url"
    try {
        Invoke-WebRequest -Uri $url -OutFile $tmp
        if (-not (Test-ModelHash $tmp $file.Sha256)) {
            throw "файл $($file.Name) не совпал с ожидаемым SHA-256"
        }
        Move-Item -Force $tmp $dest
    } catch {
        Remove-Item -Force $tmp -ErrorAction SilentlyContinue
        throw
    }
    Write-Host "готово: $($file.Name)"
}
