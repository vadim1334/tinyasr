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
    @{ Name = 'en-ru-uk.tzf.gz'; MinBytes = 1000000 },
    @{ Name = 'silero_vad.onnx.gz'; MinBytes = 100000 }
)

foreach ($file in $files) {
    $dest = Join-Path $models $file.Name
    if ((Test-Path $dest) -and ((Get-Item $dest).Length -ge $file.MinBytes)) {
        Write-Host "уже есть: $($file.Name)"
        continue
    }
    $url = "$base/$($file.Name)"
    Write-Host "скачиваю $url"
    Invoke-WebRequest -Uri $url -OutFile $dest
    $size = (Get-Item $dest).Length
    if ($size -lt $file.MinBytes) {
        throw "файл $($file.Name) слишком маленький: $size байт"
    }
    Write-Host "готово: $($file.Name) ($size байт)"
}
